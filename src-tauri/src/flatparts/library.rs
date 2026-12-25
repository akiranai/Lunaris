//! The list of unused parts, from Flatpak's own library. The library is loaded while running, if it is there, and only
//! in a short-lived process of its own (`lunaris --flatpak-parts`): one that hangs or crashes takes nothing with it, and
//! its memory is given back. That process only reads, prints one line of JSON and ends, so nothing here is freed.

use super::{Found, Part, Place};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::path::PathBuf;

type Ptr = *mut c_void;

#[repr(C)]
struct PtrArray {
    data: *const Ptr,
    len: c_uint,
}

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

struct Library(Ptr);

impl Library {
    fn open() -> Option<Library> {
        // SAFETY: a constant C string; the handle stays open until the process ends.
        let h = unsafe { libc::dlopen(c"libflatpak.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        (!h.is_null()).then_some(Library(h))
    }

    /// The address of a function of the library or of one it needs (GLib). `F` must be its type.
    unsafe fn get<F: Copy>(&self, name: &CStr) -> Option<F> {
        const { assert!(std::mem::size_of::<F>() == std::mem::size_of::<Ptr>()) };
        let p = libc::dlsym(self.0, name.as_ptr());
        (!p.is_null()).then(|| std::mem::transmute_copy::<Ptr, F>(&p))
    }
}

unsafe fn text(p: *const c_char) -> Option<String> {
    (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned()).filter(|s| !s.is_empty())
}

unsafe fn all(a: *const PtrArray) -> Vec<Ptr> {
    if a.is_null() || (*a).data.is_null() { vec![] } else { std::slice::from_raw_parts((*a).data, (*a).len as usize).to_vec() }
}

unsafe fn said(e: *const GError) -> String {
    if e.is_null() { "no reason given".into() } else { text((*e).message).unwrap_or_default() }
}

/// The signatures are the ones of Flatpak's public headers (the last of these functions came with Flatpak 1.1.2).
struct Calls {
    system: unsafe extern "C" fn(Ptr, *mut *const GError) -> *const PtrArray,
    user: unsafe extern "C" fn(Ptr, *mut *const GError) -> Ptr,
    unused: unsafe extern "C" fn(Ptr, *const c_char, Ptr, *mut *const GError) -> *const PtrArray,
    id: unsafe extern "C" fn(Ptr) -> *const c_char,
    path: unsafe extern "C" fn(Ptr) -> Ptr,
    file_path: unsafe extern "C" fn(Ptr) -> *const c_char,
    reference: unsafe extern "C" fn(Ptr) -> *const c_char,
    title: unsafe extern "C" fn(Ptr) -> *const c_char,
    version: unsafe extern "C" fn(Ptr) -> *const c_char,
    size: unsafe extern "C" fn(Ptr) -> u64,
    dir: unsafe extern "C" fn(Ptr) -> *const c_char,
}

impl Calls {
    /// None with a library that is too old for one of them.
    fn of(l: &Library) -> Option<Calls> {
        // SAFETY: each field has the type its function has in the headers.
        unsafe {
            Some(Calls {
                system: l.get(c"flatpak_get_system_installations")?,
                user: l.get(c"flatpak_installation_new_user")?,
                unused: l.get(c"flatpak_installation_list_unused_refs")?,
                id: l.get(c"flatpak_installation_get_id")?,
                path: l.get(c"flatpak_installation_get_path")?,
                file_path: l.get(c"g_file_get_path")?,
                reference: l.get(c"flatpak_ref_format_ref")?,
                title: l.get(c"flatpak_installed_ref_get_appdata_name")?,
                version: l.get(c"flatpak_installed_ref_get_appdata_version")?,
                size: l.get(c"flatpak_installed_ref_get_installed_size")?,
                dir: l.get(c"flatpak_installed_ref_get_deploy_dir")?,
            })
        }
    }

    unsafe fn place(&self, i: Ptr, user: bool) -> Option<Place> {
        let file = (self.path)(i);
        let path = if file.is_null() { None } else { text((self.file_path)(file)) }?;
        // `--system` means the one with this name; others are looked at, never touched.
        let main = user || text((self.id)(i)).as_deref() == Some("default");
        Some(Place { user, main, path: path.into() })
    }

    unsafe fn parts(&self, i: Ptr, user: bool) -> Result<Vec<Part>, String> {
        let mut e = std::ptr::null();
        let list = (self.unused)(i, std::ptr::null(), std::ptr::null_mut(), &mut e);
        if list.is_null() {
            return Err(said(e));
        }
        let one = |r: Ptr| Some(Part { user, reference: text((self.reference)(r))?, title: text((self.title)(r)), version: text((self.version)(r)), size: (self.size)(r), dir: text((self.dir)(r))?.into() });
        Ok(all(list).into_iter().filter_map(one).collect())
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Where the two installations are. Opening one that does not exist would make its folders, so it is looked for first.
fn there(user: bool) -> bool {
    let at = if user {
        env_path("FLATPAK_USER_DIR").or_else(|| env_path("XDG_DATA_HOME").or_else(|| env_path("HOME").map(|h| h.join(".local/share"))).map(|d| d.join("flatpak")))
    } else {
        env_path("FLATPAK_SYSTEM_DIR").or_else(|| Some("/var/lib/flatpak".into()))
    };
    at.is_some_and(|p| p.join("repo/config").is_file())
}

/// `Err`: the library is there, but could not tell.
pub(super) fn ask() -> Result<Found, String> {
    let on_path = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("flatpak").is_file()));
    // Without the program nothing could be removed.
    let Some(calls) = on_path.then(Library::open).flatten().as_ref().and_then(Calls::of) else { return Ok(Found::default()) };
    let mut found = Found { library: true, ..Default::default() };
    // SAFETY: the calls are as in the headers; every pointer comes from the library and is checked; nothing is freed.
    unsafe {
        let mut e = std::ptr::null();
        let mut places = vec![];
        if there(false) {
            let list = (calls.system)(std::ptr::null_mut(), &mut e);
            if list.is_null() {
                return Err(said(e));
            }
            places.extend(all(list).into_iter().map(|i| (i, false)));
        }
        if there(true) {
            let i = (calls.user)(std::ptr::null_mut(), &mut e);
            if i.is_null() {
                return Err(said(e));
            }
            places.push((i, true));
        }
        for (i, user) in places {
            let place = calls.place(i, user).ok_or("an installation without a folder")?;
            if place.main {
                found.parts.extend(calls.parts(i, user)?);
            }
            found.places.push(place);
        }
    }
    Ok(found)
}
