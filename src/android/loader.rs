//! One image job and at most one panel refresh, sharing a JNI worker.
//! Only owned data crosses threads. Slint Images stay on the event loop.
use super::{Android, Launcher, RawApp, load_icon};
pub(super) use i_slint_renderer_skia::RasterBuffer as Pixels;
use jni::objects::GlobalRef;
use std::sync::{Arc, mpsc};

pub(super) struct Poster {
    pub title: String,
    pub poster: String,
    pub section: String,
    pub link: String,
    pub video: String,
    pub refreshing: bool,
    pub detail: String,
    pub progress: f32,
    pub continuation: bool,
    pub pixels: Option<Pixels>,
}

pub(super) enum Job {
    Panel,
    Catalogue,
    Icons(Vec<(usize, GlobalRef)>),
    Cards,
    Neighbor,
    SwitcherPreview {
        package: String,
        width: u32,
        height: u32,
    },
    SwitcherIcon {
        package: String,
        entry: GlobalRef,
    },
}

pub(super) enum Neighbor {
    Pending,
    Ready(Option<Pixels>),
}

pub(super) enum Output {
    Icons(Vec<(usize, Option<(Pixels, [u8; 3])>)>),
    Cards(Option<Vec<Poster>>),
    Neighbor(Neighbor),
    SwitcherPreview {
        package: String,
        width: u32,
        pixels: Option<Pixels>,
    },
    SwitcherIcon {
        package: String,
        icon: Option<(Pixels, [u8; 3])>,
    },
}

struct Request {
    job: Job,
    ui: slint::Weak<Launcher>,
    epoch: u64,
}

pub(super) struct Loader {
    send: mpsc::Sender<Request>,
    receive: mpsc::Receiver<(u64, Output)>,
    catalogue_rx: mpsc::Receiver<Result<(Vec<RawApp>, String), String>>,
    pub busy: bool,
    panel_pending: Arc<std::sync::atomic::AtomicBool>,
    catalogue_pending: Arc<std::sync::atomic::AtomicBool>,
}

impl Loader {
    pub fn new(android: Arc<Android>) -> std::io::Result<Self> {
        let (send, requests) = mpsc::channel::<Request>();
        let (results, receive) = mpsc::channel();
        let (catalogue_tx, catalogue_rx) = mpsc::channel();
        let panel_pending = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let catalogue_pending = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let pending = panel_pending.clone();
        let cat_pending = catalogue_pending.clone();
        std::thread::Builder::new()
            .name("altvos-images".into())
            .spawn(move || {
                // Keep JNI attached across jobs, including the release of GlobalRefs.
                let Ok(_guard) = android.vm.attach_current_thread() else {
                    return;
                };
                for Request { job, ui, epoch } in requests {
                    let output = match job {
                        Job::Panel => {
                            // Binder calls and date formatter initialization can block.
                            // Keep the last snapshot visible while getting fresh values.
                            let network = android.caption("connection").ok();
                            let today = android.caption("dateText").ok();
                            let parental = android
                                .call(|env, a| {
                                    env.call_method(a, "hasParentalControls", "()Z", &[])?.z()
                                })
                                .ok();
                            pending.store(false, std::sync::atomic::Ordering::Release);
                            let _ = ui.upgrade_in_event_loop(move |ui| {
                                if !ui.get_active() {
                                    return;
                                }
                                if let Some(value) = network {
                                    if ui.get_network() != value.as_str() {
                                        ui.set_network(value.into());
                                    }
                                }
                                if let Some(value) = today {
                                    if ui.get_today() != value.as_str() {
                                        ui.set_today(value.into());
                                    }
                                }
                                if let Some(value) = parental {
                                    ui.set_parental(value);
                                }
                            });
                            continue;
                        }
                        Job::Catalogue => {
                            let res = android.raw_apps().map_err(|e| e.to_string());
                            cat_pending.store(false, std::sync::atomic::Ordering::Release);
                            if catalogue_tx.send(res).is_err()
                                || ui
                                    .upgrade_in_event_loop(|ui| ui.invoke_images_ready())
                                    .is_err()
                            {
                                break;
                            }
                            continue;
                        }
                        Job::Icons(entries) => Output::Icons(
                            entries
                                .into_iter()
                                .map(|(slot, entry)| {
                                    (slot, load_icon(&android, &entry).ok().flatten())
                                })
                                .collect(),
                        ),
                        Job::Neighbor => Output::Neighbor(
                            android.neighbor(epoch).unwrap_or(Neighbor::Ready(None)),
                        ),
                        Job::Cards => {
                            Output::Cards(android.cards(epoch).unwrap_or_else(|_| Some(vec![])))
                        }
                        Job::SwitcherPreview {
                            package,
                            width,
                            height,
                        } => {
                            let pixels = android.load_switcher_preview(&package, width, height);
                            Output::SwitcherPreview {
                                package,
                                width,
                                pixels,
                            }
                        }
                        Job::SwitcherIcon { package, entry } => Output::SwitcherIcon {
                            package,
                            icon: load_icon(&android, &entry).ok().flatten(),
                        },
                    };
                    if results.send((epoch, output)).is_err()
                        || ui
                            .upgrade_in_event_loop(|ui| ui.invoke_images_ready())
                            .is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            send,
            receive,
            catalogue_rx,
            busy: false,
            panel_pending,
            catalogue_pending,
        })
    }

    pub fn refresh_catalogue(&self, ui: &Launcher) {
        use slint::ComponentHandle;
        use std::sync::atomic::Ordering;
        if !self.catalogue_pending.swap(true, Ordering::AcqRel) {
            let request = Request {
                job: Job::Catalogue,
                ui: ui.as_weak(),
                epoch: 0,
            };
            if self.send.send(request).is_err() {
                self.catalogue_pending.store(false, Ordering::Release);
            }
        }
    }

    pub fn completed_catalogue(&mut self) -> Option<Result<(Vec<RawApp>, String), String>> {
        let mut latest = None;
        while let Ok(res) = self.catalogue_rx.try_recv() {
            latest = Some(res);
        }
        latest
    }

    pub fn refresh_panel(&self, ui: &Launcher) {
        use slint::ComponentHandle;
        use std::sync::atomic::Ordering;
        if !self.panel_pending.swap(true, Ordering::AcqRel) {
            let request = Request {
                job: Job::Panel,
                ui: ui.as_weak(),
                epoch: 0,
            };
            if self.send.send(request).is_err() {
                self.panel_pending.store(false, Ordering::Release);
            }
        }
    }

    pub fn submit(&mut self, ui: &Launcher, epoch: u64, job: Job) {
        use slint::ComponentHandle;
        debug_assert!(!self.busy);
        self.busy = self
            .send
            .send(Request {
                ui: ui.as_weak(),
                epoch,
                job,
            })
            .is_ok();
    }

    pub fn completed(&mut self) -> Option<(u64, Output)> {
        let result = self.receive.try_recv().ok()?;
        self.busy = false;
        Some(result)
    }
}
