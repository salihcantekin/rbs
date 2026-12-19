//! The built-in add-on catalog and where add-ons are kept (ADR-0145, add-ons spec):
//! the studio host's part (`rbs_studio_host::add_ons`) and the OS's HTTPS, unpack and
//! file system, which stay in this composition root (ADR-0159 decision 2).

use std::sync::Arc;

pub use rbs_studio_host::add_ons::*;

/// The built-in catalog with the OS's HTTPS, unpack and file system, under
/// [`default_root`]. Opens nothing: `SysFetch` builds its agent here, which makes no
/// connection. A free function, as it stays in the app when [`AddOnsSetup`] moves to
/// the studio host crate (ADR-0159 decision 2).
pub fn system_setup() -> Option<AddOnsSetup> {
    Some(AddOnsSetup {
        catalog: catalog(target()),
        root: default_root()?,
        fs: Arc::new(rbs_add_ons_sys::SysFs),
        fetch: Arc::new(rbs_add_ons_sys::SysFetch::new()),
        unpack: Arc::new(rbs_add_ons_sys::SysUnpack),
        clock: Arc::new(rbs_core::time::MonotonicClock::new()),
        shipped_languages: crate::languages::dir(),
    })
}

/// The language packs installed from Settings › Add-ons (ADR-0273 decision 10), for
/// the Language row: one listing of the add-ons folder and one marker read per pack.
/// The Language row compares them with the shipped files itself.
pub fn installed_language_packs() -> Vec<crate::languages::Pack> {
    let Some(root) = default_root() else {
        return Vec::new();
    };
    let store = rbs_add_ons::AddOns::new(root, Arc::new(rbs_add_ons_sys::SysFs));
    store
        .installed_languages()
        .into_iter()
        .filter_map(|p| {
            Some(crate::languages::Pack {
                tag: p.file.file_stem()?.to_str()?.to_owned(),
                version: p.version.as_str().parse().ok()?,
                path: p.file,
            })
        })
        .collect()
}
