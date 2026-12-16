//! Web pages opened in the system's browser. iPad and Mac have one; Apple TV
//! and other platforms do not, so there an address stays text.

/// Whether this device can open a web page.
pub const OPENS: bool = cfg!(any(target_os = "ios", target_os = "macos"));

/// Opens `url` in the system's browser where [`OPENS`]. A URL with a NUL
/// byte, or one the system cannot parse, opens nothing, as does every URL
/// elsewhere. Call it on the main thread.
pub fn open(url: &str) {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        bridge::open(url);
    }
    #[cfg(not(any(target_os = "ios", target_os = "macos")))]
    {
        let _ = url;
    }
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
#[allow(unsafe_code)]
mod bridge {
    use std::ffi::{CString, c_char};

    unsafe extern "C" {
        fn aftermine_apple_bridge_open_link(url: *const c_char);
    }

    pub(super) fn open(url: &str) {
        let Ok(url) = CString::new(url) else {
            return;
        };
        // SAFETY: the bridge reads the NUL-terminated string during the
        // call and keeps no pointer to it.
        unsafe { aftermine_apple_bridge_open_link(url.as_ptr()) }
    }
}
