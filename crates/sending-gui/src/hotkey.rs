//! Global push-to-talk.
//!
//! Watching a key while another app is in front. The key is not taken away
//! from that app. Nothing here runs until the user turns the option on, and
//! nothing here asks macOS for Accessibility or Input Monitoring.
//!
//! On macOS this is `CGEventSourceKeyState` (a read of the current key, not
//! an event tap). On Windows it is `GetAsyncKeyState`. On Linux it is
//! `XQueryKeymap` through X11 or XWayland. A pure Wayland session with no
//! X11 display cannot see the key; the in-window Space bar still works.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalKey {
    Space,
    Alt,
    Ctrl,
    F13,
}

impl GlobalKey {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "space" => GlobalKey::Space,
            "ctrl" | "control" => GlobalKey::Ctrl,
            "f13" => GlobalKey::F13,
            _ => GlobalKey::Alt,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            GlobalKey::Space => "space",
            GlobalKey::Alt => "alt",
            GlobalKey::Ctrl => "ctrl",
            GlobalKey::F13 => "f13",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GlobalKey::Space => "Space",
            GlobalKey::Alt => "Right Alt",
            GlobalKey::Ctrl => "Right Ctrl",
            GlobalKey::F13 => "F13",
        }
    }
}

impl fmt::Display for GlobalKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Whether this machine can see a key while Sending is in the background.
/// Call this only after the user opts in. It does not show a permission dialog.
pub fn available() -> bool {
    platform::available()
}

/// Is `key` held right now? Call this only while global push-to-talk is on.
pub fn down(key: GlobalKey) -> bool {
    platform::down(key)
}

#[cfg(target_os = "macos")]
mod platform {
    use super::GlobalKey;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    }

    /// Hardware state for the whole session. A query, not a tap.
    const HID: i32 = 1;

    pub fn available() -> bool {
        true
    }

    pub fn down(key: GlobalKey) -> bool {
        let code: u16 = match key {
            GlobalKey::Space => 0x31,
            GlobalKey::Alt => 0x3d,
            GlobalKey::Ctrl => 0x3e,
            GlobalKey::F13 => 0x69,
        };
        // SAFETY: CGEventSourceKeyState only reads whether a known virtual key
        // is down. It does not install a listener and does not prompt.
        unsafe { CGEventSourceKeyState(HID, code) }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::GlobalKey;

    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(vkey: i32) -> i16;
    }

    pub fn available() -> bool {
        true
    }

    pub fn down(key: GlobalKey) -> bool {
        let vk = match key {
            GlobalKey::Space => 0x20,
            GlobalKey::Alt => 0xa5,
            GlobalKey::Ctrl => 0xa3,
            GlobalKey::F13 => 0x7c,
        };
        // SAFETY: GetAsyncKeyState reads one virtual-key bit. It does not hook
        // the keyboard.
        unsafe { (GetAsyncKeyState(vk) as u16) & 0x8000 != 0 }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use super::GlobalKey;
    use std::ffi::{c_char, c_int, c_ulong, c_void, CStr};
    use std::sync::Mutex;

    #[link(name = "dl")]
    extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    const RTLD_LAZY: c_int = 1;

    #[derive(Clone, Copy)]
    struct X {
        display: *mut c_void,
        query: unsafe extern "C" fn(*mut c_void, *mut u8) -> c_int,
        keycode: unsafe extern "C" fn(*mut c_void, c_ulong) -> u8,
    }

    // The display pointer is only used while this mutex is held.
    unsafe impl Send for X {}

    static X11: Mutex<Option<Option<X>>> = Mutex::new(None);

    fn lib() -> Option<X> {
        let mut slot = X11.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = slot.as_ref() {
            return *cached;
        }
        let opened = open();
        *slot = Some(opened);
        opened
    }

    fn open() -> Option<X> {
        unsafe {
            let handle = dlopen(c"libX11.so.6".as_ptr(), RTLD_LAZY);
            if handle.is_null() {
                return None;
            }
            let sym = |name: &CStr| {
                let p = dlsym(handle, name.as_ptr());
                if p.is_null() {
                    None
                } else {
                    Some(p)
                }
            };
            if let Some(p) = sym(c"XInitThreads") {
                let init = std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> c_int>(p);
                init();
            }
            let open_display = std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*const c_char) -> *mut c_void,
            >(sym(c"XOpenDisplay")?);
            let query = std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*mut c_void, *mut u8) -> c_int,
            >(sym(c"XQueryKeymap")?);
            let keycode = std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*mut c_void, c_ulong) -> u8,
            >(sym(c"XKeysymToKeycode")?);
            let display = open_display(std::ptr::null());
            if display.is_null() {
                return None;
            }
            Some(X {
                display,
                query,
                keycode,
            })
        }
    }

    pub fn available() -> bool {
        lib().is_some()
    }

    pub fn down(key: GlobalKey) -> bool {
        let Some(x) = lib() else {
            return false;
        };
        let sym: c_ulong = match key {
            GlobalKey::Space => 0x0020,
            GlobalKey::Alt => 0xffea,
            GlobalKey::Ctrl => 0xffe4,
            GlobalKey::F13 => 0xffca,
        };
        unsafe {
            let code = (x.keycode)(x.display, sym) as usize;
            if code == 0 {
                return false;
            }
            let mut map = [0u8; 32];
            (x.query)(x.display, map.as_mut_ptr());
            map.get(code / 8)
                .is_some_and(|b| b & (1 << (code % 8)) != 0)
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", unix)))]
mod platform {
    use super::GlobalKey;

    pub fn available() -> bool {
        false
    }

    pub fn down(_key: GlobalKey) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_roundtrip() {
        for key in [
            GlobalKey::Space,
            GlobalKey::Alt,
            GlobalKey::Ctrl,
            GlobalKey::F13,
        ] {
            assert_eq!(GlobalKey::parse(key.as_str()), key);
        }
        assert_eq!(GlobalKey::parse("control"), GlobalKey::Ctrl);
        assert_eq!(GlobalKey::parse("nope"), GlobalKey::Alt);
        assert_eq!(GlobalKey::Alt.label(), "Right Alt");
    }
}
