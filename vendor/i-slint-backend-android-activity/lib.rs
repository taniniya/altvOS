// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

#![doc = include_str!("README.md")]
#![doc(html_logo_url = "https://slint.dev/logo/slint-logo-square-light.svg")]
#![cfg_attr(not(target_os = "android"), allow(rustdoc::broken_intra_doc_links))]
#![cfg(target_os = "android")]
#![cfg_attr(slint_nightly_test, feature(non_exhaustive_omitted_patterns_lint))]
#![cfg_attr(slint_nightly_test, warn(non_exhaustive_omitted_patterns))]

mod androidwindowadapter;
mod javahelper;

#[cfg(all(not(feature = "aa-06"), feature = "aa-05"))]
pub use android_activity_05 as android_activity;
#[cfg(feature = "aa-06")]
pub use android_activity_06 as android_activity;

pub use android_activity::AndroidApp;
use android_activity::PollEvent;
use androidwindowadapter::AndroidWindowAdapter;
use core::ops::ControlFlow;
use core::time::Duration;
use i_slint_core::api::{EventLoopError, PlatformError};
use i_slint_core::platform::{Clipboard, WindowAdapter};
use i_slint_renderer_skia::SkiaRendererExt;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

// Android NDK AChoreographer (API 24+, minSdk is 26). Attaches directly to the
// native activity thread's ALooper so sustained animations start right on VSync
// with the full frame budget instead of sleeping past the VSync deadline.
#[repr(C)]
struct AChoreographer {
    _private: [u8; 0],
}

type AChoreographerFrameCallback =
    unsafe extern "C" fn(frame_time_nanos: std::ffi::c_long, data: *mut std::ffi::c_void);

#[link(name = "android")]
unsafe extern "C" {
    fn AChoreographer_getInstance() -> *mut AChoreographer;
    fn AChoreographer_postFrameCallback(
        choreographer: *mut AChoreographer,
        callback: AChoreographerFrameCallback,
        data: *mut std::ffi::c_void,
    );
}

unsafe extern "C" fn on_choreographer_vsync(
    _frame_time_nanos: std::ffi::c_long,
    data: *mut std::ffi::c_void,
) {
    // SAFETY: `data` points to a heap-pinned Cell<u8> owned by `run_event_loop`.
    let state = unsafe { &*(data as *const Cell<u8>) };
    state.set(2);
}

thread_local! {
    static CURRENT_WINDOW: RefCell<Weak<AndroidWindowAdapter>> = RefCell::new(Default::default());
}

pub struct AndroidPlatform {
    app: AndroidApp,
    window: Rc<AndroidWindowAdapter>,
    event_listener: Option<Box<dyn Fn(&PollEvent<'_>)>>,
}

impl AndroidPlatform {
    /// Instantiate a new Android backend given the [`android_activity::AndroidApp`]
    ///
    /// Pass the returned value to [`slint::platform::set_platform()`](`i_slint_core::platform::set_platform()`)
    ///
    /// # Example
    /// ```
    /// #[cfg(target_os = "android")]
    /// #[unsafe(no_mangle)]
    /// fn android_main(app: i_slint_backend_android_activity::AndroidApp) {
    ///     slint::platform::set_platform(Box::new(
    ///         i_slint_backend_android_activity::AndroidPlatform::new(app),
    ///     ))
    ///     .unwrap();
    ///     // ... your slint application ...
    /// }
    /// ```
    pub fn new(app: AndroidApp) -> Self {
        let window = AndroidWindowAdapter::new(app.clone());
        CURRENT_WINDOW.set(Rc::downgrade(&window));
        Self { app, window, event_listener: None }
    }

    /// Instantiate a new Android backend given the [`android_activity::AndroidApp`]
    /// and a function to process the events.
    ///
    /// This is the same as [`AndroidPlatform::new()`], but it allow you to get notified
    /// of events.
    ///
    /// Pass the returned value to [`slint::platform::set_platform()`](`i_slint_core::platform::set_platform()`)
    ///
    /// # Example
    /// ```
    /// #[cfg(target_os = "android")]
    /// #[unsafe(no_mangle)]
    /// fn android_main(app: i_slint_backend_android_activity::AndroidApp) {
    ///     slint::platform::set_platform(Box::new(
    ///         i_slint_backend_android_activity::AndroidPlatform::new_with_event_listener(
    ///             app,
    ///             |event| { eprintln!("got event {event:?}") }
    ///         ),
    ///     ))
    ///     .unwrap();
    ///     // ... your slint application ...
    /// }
    /// ```
    pub fn new_with_event_listener(
        app: AndroidApp,
        listener: impl Fn(&PollEvent<'_>) + 'static,
    ) -> Self {
        let mut this = Self::new(app);
        this.event_listener = Some(Box::new(listener));
        this
    }
}

impl i_slint_core::platform::Platform for AndroidPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
    fn run_event_loop(&self) -> Result<(), PlatformError> {
        // altvOS: pace sustained animations on Android's hardware AChoreographer VSync
        // so every frame starts at VSync t=0 with the full 16.67 ms budget, while idle
        // input draws immediately with zero VSync delay and zero idle wakeups.
        let choreographer = unsafe { AChoreographer_getInstance() };
        // 0 = idle, 1 = vsync callback posted for next frame, 2 = vsync callback fired.
        let vsync_state = Box::new(Cell::new(0u8));
        let vsync_ptr = (&*vsync_state as *const Cell<u8>) as *mut std::ffi::c_void;
        let mut vsync_posted_at = None::<std::time::Instant>;
        let mut trim_at = None::<(std::time::Instant, bool)>;
        loop {
            let animating =
                self.window.pending_redraw.get() || self.window.window.has_active_animations();
            if !animating && vsync_state.get() == 2 {
                vsync_state.set(0);
                vsync_posted_at = None;
            }
            let mut timeout = i_slint_core::platform::duration_until_next_timer_update();
            if animating {
                if !choreographer.is_null() {
                    if vsync_state.get() == 1 {
                        // Watchdog timeout in case a headless display stalls DisplayEventReceiver.
                        let fallback = vsync_posted_at
                            .map_or(Duration::from_millis(24), |t| {
                                Duration::from_millis(24).saturating_sub(t.elapsed())
                            });
                        timeout = Some(timeout.map_or(fallback, |x| x.min(fallback)));
                    } else {
                        // Ready to render immediately (idle input or VSync already fired).
                        timeout = Some(Duration::ZERO);
                    }
                } else {
                    let frame_duration = vsync_posted_at
                        .map_or(Duration::ZERO, |start| {
                            Duration::from_millis(16).saturating_sub(start.elapsed())
                        });
                    timeout = Some(timeout.map_or(frame_duration, |x| x.min(frame_duration)));
                }
            }
            if let Some((deadline, _)) = trim_at {
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                timeout = Some(timeout.map_or(left, |t| t.min(left)));
            }
            let mut r = Ok(ControlFlow::Continue(()));
            self.app.poll_events(timeout, |e| {
                i_slint_core::platform::update_timers_and_animations();
                r = self.window.process_event(&e);
                match &e {
                    android_activity::PollEvent::Main(android_activity::MainEvent::Stop) => {
                        trim_at = Some((std::time::Instant::now() + Duration::from_millis(300), true));
                    }
                    android_activity::PollEvent::Main(
                        android_activity::MainEvent::Start
                        | android_activity::MainEvent::Resume { .. },
                    ) => {
                        if trim_at.is_some_and(|(_, bg)| bg) {
                            trim_at = None;
                        }
                    }
                    _ => {}
                }
                if let Some(event_listener) = &self.event_listener {
                    event_listener(&e)
                }
            });
            if r?.is_break() {
                break;
            }
            let vsync_ready = if choreographer.is_null() {
                true
            } else if vsync_state.get() != 1 {
                true
            } else {
                vsync_posted_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(24))
            };
            if vsync_ready && self.window.pending_redraw.take() {
                // Post the next VSync callback BEFORE do_render() so if eglSwapBuffers blocks
                // until the upcoming VSync, that callback is already pending in ALooper when
                // do_render() returns and the next frame starts immediately at 60 FPS.
                if !choreographer.is_null() {
                    if vsync_state.get() != 1 {
                        vsync_state.set(1);
                        vsync_posted_at = Some(std::time::Instant::now());
                        unsafe {
                            AChoreographer_postFrameCallback(
                                choreographer,
                                on_choreographer_vsync,
                                vsync_ptr,
                            );
                        }
                    }
                } else {
                    vsync_posted_at = Some(std::time::Instant::now());
                }
                self.window.do_render()?;
                trim_at = Some((std::time::Instant::now() + Duration::from_millis(750), false));
            } else if !self.window.pending_redraw.get()
                && !self.window.window.has_active_animations()
                && let Some((deadline, background)) = trim_at
                && std::time::Instant::now() >= deadline
            {
                trim_at = None;
                if background {
                    self.window.renderer.trim_background();
                    // Bionic M_PURGE returns unused allocator pages when stopped in background.
                    unsafe extern "C" { fn mallopt(option: i32, value: i32) -> i32; }
                    unsafe { mallopt(-101, 0); }
                } else {
                    self.window.renderer.trim_idle();
                }
            }
        }
        Ok(())
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn i_slint_core::platform::EventLoopProxy>> {
        Some(Box::new(AndroidEventLoopProxy {
            event_queue: self.window.event_queue.clone(),
            waker: self.app.create_waker(),
        }))
    }

    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        if clipboard == Clipboard::DefaultClipboard {
            self.window
                .java_helper
                .set_clipboard(text)
                .unwrap_or_else(|e| javahelper::print_jni_error(&self.app, e));
        }
    }

    fn clipboard_text(&self, clipboard: Clipboard) -> Option<String> {
        if clipboard == Clipboard::DefaultClipboard {
            Some(
                self.window
                    .java_helper
                    .get_clipboard()
                    .unwrap_or_else(|e| javahelper::print_jni_error(&self.app, e)),
            )
        } else {
            None
        }
    }

    fn long_press_interval(&self, _: i_slint_core::InternalToken) -> Duration {
        self.window.java_helper.long_press_timeout().unwrap_or(Duration::from_millis(500))
    }
}

enum Event {
    Quit,
    Other(Box<dyn FnOnce() + Send + 'static>),
}

type EventQueue = Arc<Mutex<Vec<Event>>>;

struct AndroidEventLoopProxy {
    event_queue: EventQueue,
    waker: android_activity::AndroidAppWaker,
}

impl i_slint_core::platform::EventLoopProxy for AndroidEventLoopProxy {
    fn quit_event_loop(&self) -> Result<(), EventLoopError> {
        self.event_queue.lock().unwrap().push(Event::Quit);
        self.waker.wake();
        Ok(())
    }

    fn invoke_from_event_loop(
        &self,
        event: Box<dyn FnOnce() + Send>,
    ) -> Result<(), EventLoopError> {
        self.event_queue.lock().unwrap().push(Event::Other(event));
        self.waker.wake();
        Ok(())
    }
}

pub fn set_requested_graphics_api(
    requested_graphics_api: Option<i_slint_core::graphics::RequestedGraphicsAPI>,
) -> Result<(), PlatformError> {
    let Some(adapter) = CURRENT_WINDOW.with_borrow(|x| x.upgrade()) else {
        return Err(format!("On Android a graphics API for Slint can only be requested after calling slint::android::init()").into());
    };
    adapter.set_requested_graphics_api(requested_graphics_api);
    Ok(())
}
