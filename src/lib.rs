#[cfg(any(target_os = "android", test))]
mod grid;

#[cfg(any(target_os = "android", test))]
mod folders;

#[cfg(target_os = "android")]
mod android;

#[cfg(test)]
mod corners;

#[cfg(any(target_os = "android", test))]
mod window;

#[cfg(test)]
mod visibility;

// API 25 shims for locale-aware parsers used by NDK 27 libc++ (API 26+).
// The locale argument is ignored; Android's C locale is the only one
// these code paths use.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtod_l(
    s: *const core::ffi::c_char,
    end: *mut *mut core::ffi::c_char,
    _locale: *mut core::ffi::c_void,
) -> f64 {
    unsafe extern "C" {
        fn strtod(s: *const core::ffi::c_char, end: *mut *mut core::ffi::c_char) -> f64;
    }
    unsafe { strtod(s, end) }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtof_l(
    s: *const core::ffi::c_char,
    end: *mut *mut core::ffi::c_char,
    _locale: *mut core::ffi::c_void,
) -> f32 {
    unsafe extern "C" {
        fn strtof(s: *const core::ffi::c_char, end: *mut *mut core::ffi::c_char) -> f32;
    }
    unsafe { strtof(s, end) }
}

// mallopt is API 26+ in bionic; Slint's idle trim calls mallopt(M_PURGE)
// unconditionally, which made dlopen fail on API 25 (tank). Provide a
// local no-op so the library loads; page purging is simply skipped.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mallopt(_option: core::ffi::c_int, _value: core::ffi::c_int) -> core::ffi::c_int {
    0
}
#[cfg(any(target_os = "android", test))]
mod transition;

#[cfg(any(target_os = "android", test))]
mod switcher;
