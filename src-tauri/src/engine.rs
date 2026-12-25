//! The web engine's frame rate. WebKit keeps page updates near 60 a second by default
//! (its `PreferPageRenderingUpdatesNear60FPS` feature) even on a faster screen. Lunaris turns
//! that off for its windows, so wherever the engine can follow the screen's own refresh (a
//! 144 Hz screen with a working vblank signal) the sky, the page turns and scrolling do too.
//! On a PC where WebKitGTK falls back to its 60 Hz timer (NVIDIA today) this changes nothing.
//!
//! The feature switch exists from WebKitGTK 2.42 on. It is looked up in the running engine by
//! name, so an older engine, or one without this feature, is simply left as it is.

use std::ffi::{c_char, c_int, c_void, CStr};

/// WebKit's name for the feature that holds page updates near 60 a second.
pub const NEAR_60_FPS: &str = "PreferPageRenderingUpdatesNear60FPS";

/// What became of the request (for the log).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The feature was found and switched off.
    Off,
    /// The engine has no feature list (older than 2.42).
    NoFeatureApi,
    /// The engine has a feature list without this feature.
    NotFound,
}

type GetAll = unsafe extern "C" fn() -> *mut c_void;
type ListLen = unsafe extern "C" fn(*mut c_void) -> usize;
type ListGet = unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void;
type ListUnref = unsafe extern "C" fn(*mut c_void);
type Ident = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type SetEnabled = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int);

/// The engine's feature functions, if this engine has them.
struct FeatureApi {
    get_all: GetAll,
    len: ListLen,
    get: ListGet,
    unref: ListUnref,
    ident: Ident,
    set_enabled: SetEnabled,
}

/// A symbol of the already loaded engine, or null.
fn lookup(name: &CStr) -> *mut c_void {
    // SAFETY: dlsym with RTLD_DEFAULT only searches the libraries already loaded; it does not run code.
    unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) }
}

impl FeatureApi {
    fn load() -> Option<Self> {
        let p = [
            lookup(c"webkit_settings_get_all_features"),
            lookup(c"webkit_feature_list_get_length"),
            lookup(c"webkit_feature_list_get"),
            lookup(c"webkit_feature_list_unref"),
            lookup(c"webkit_feature_get_identifier"),
            lookup(c"webkit_settings_set_feature_enabled"),
        ];
        if p.iter().any(|x| x.is_null()) {
            return None;
        }
        // SAFETY: each pointer is the named public C function of WebKitGTK (2.42 and later), whose
        // signature is the one given to it here.
        unsafe {
            Some(Self {
                get_all: std::mem::transmute::<*mut c_void, GetAll>(p[0]),
                len: std::mem::transmute::<*mut c_void, ListLen>(p[1]),
                get: std::mem::transmute::<*mut c_void, ListGet>(p[2]),
                unref: std::mem::transmute::<*mut c_void, ListUnref>(p[3]),
                ident: std::mem::transmute::<*mut c_void, Ident>(p[4]),
                set_enabled: std::mem::transmute::<*mut c_void, SetEnabled>(p[5]),
            })
        }
    }

    /// Calls `f` with each feature's identifier and handle until it returns true; whether it did.
    fn find(&self, mut f: impl FnMut(&str, *mut c_void) -> bool) -> bool {
        // SAFETY: the list is owned by us until unref; each feature stays valid while the list does.
        unsafe {
            let list = (self.get_all)();
            if list.is_null() {
                return false;
            }
            let mut hit = false;
            for i in 0..(self.len)(list) {
                let feature = (self.get)(list, i);
                if feature.is_null() {
                    continue;
                }
                let id = (self.ident)(feature);
                if id.is_null() {
                    continue;
                }
                if f(&CStr::from_ptr(id).to_string_lossy(), feature) {
                    hit = true;
                    break;
                }
            }
            (self.unref)(list);
            hit
        }
    }
}

/// Every feature identifier the running engine knows (empty before 2.42).
pub fn feature_names() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(api) = FeatureApi::load() {
        api.find(|id, _| {
            out.push(id.to_string());
            false
        });
    }
    out
}

/// Switches the feature `name` off in the `WebKitSettings` at `settings`.
///
/// # Safety
/// `settings` must point to a live `WebKitSettings`, and this must run on the GTK main thread.
unsafe fn switch_off(settings: *mut c_void, name: &str) -> Outcome {
    let Some(api) = FeatureApi::load() else { return Outcome::NoFeatureApi };
    let set = api.set_enabled;
    let found = api.find(|id, feature| {
        if id != name {
            return false;
        }
        // SAFETY: as promised by the caller; the feature handle is valid inside `find`.
        unsafe { set(settings, feature, 0) };
        true
    });
    if found {
        Outcome::Off
    } else {
        Outcome::NotFound
    }
}

/// Lets the window's page follow the screen's refresh rate where the engine can (see the module note).
pub fn prefer_screen_rate<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) {
    #[cfg(target_os = "linux")]
    {
        let label = window.label().to_string();
        let _ = window.with_webview(move |wv| {
            use webkit2gtk::glib::object::ObjectType;
            use webkit2gtk::WebViewExt;
            let Some(settings) = wv.inner().settings() else { return };
            // SAFETY: `settings` is the live WebKitSettings of this window's view; with_webview runs on the main thread.
            let outcome = unsafe { switch_off(settings.as_ptr().cast(), NEAR_60_FPS) };
            if outcome != Outcome::Off {
                eprintln!("lunaris: {label}: the engine keeps its own frame rate ({outcome:?})");
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = window;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine takes the first thread that calls it for its main thread and stops the whole program when another one
    /// is there in the middle of that, so the tests that call it go one after the other. (The app calls it from the GTK
    /// main thread only.)
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn a_missing_symbol_is_none_not_a_crash() {
        assert!(lookup(c"webkit_no_such_function_anywhere").is_null());
    }

    #[test]
    fn the_engine_lists_the_near_60_fps_feature_when_it_has_a_feature_list() {
        let _one = alone();
        // Only an engine of 2.42 or later has the list; older ones are left alone (empty list).
        // The version is read from the engine itself, so a 2.42+ engine must give a full list.
        type Version = unsafe extern "C" fn() -> u32;
        let (major, minor) = (lookup(c"webkit_get_major_version"), lookup(c"webkit_get_minor_version"));
        assert!(!major.is_null() && !minor.is_null(), "the engine is linked into the tests");
        // SAFETY: both are `guint (void)` functions of WebKitGTK.
        let version = unsafe { (std::mem::transmute::<*mut c_void, Version>(major)(), std::mem::transmute::<*mut c_void, Version>(minor)()) };
        let names = feature_names();
        if version >= (2, 42) {
            assert!(FeatureApi::load().is_some(), "WebKitGTK {version:?} has the feature API");
            assert!(names.len() > 100, "WebKitGTK {version:?} lists only {} features", names.len());
            assert!(names.iter().any(|n| n == NEAR_60_FPS), "{} features, none named {NEAR_60_FPS}", names.len());
        } else {
            assert!(names.is_empty());
        }
    }

    #[test]
    fn an_unknown_feature_is_reported_not_found() {
        let _one = alone();
        if FeatureApi::load().is_none() {
            return;
        }
        // The settings pointer is never touched when no feature matches.
        let outcome = unsafe { switch_off(std::ptr::null_mut(), "NoSuchFeatureInAnyWebKit") };
        assert_eq!(outcome, Outcome::NotFound);
    }
}
