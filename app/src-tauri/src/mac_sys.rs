//! macOS system calls shared by the macOS parts of Tandem (input_mac.rs, uia_mac.rs,
//! hotkey_mac.rs): the window list from Quartz Window Services, the Accessibility API
//! (AXUIElement, the same tree VoiceOver reads) and the privacy permission checks.
#![allow(non_upper_case_globals, non_snake_case, dead_code)]
use core_foundation::array::{CFArray, CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex, CFArrayRef};
use core_foundation::base::{CFGetTypeID, CFRelease, CFRetain, CFType, CFTypeID, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use std::ffi::c_void;

pub type AXUIElementRef = *const c_void;
pub type AXError = i32;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Pair {
    a: f64,
    b: f64,
}

const AX_VALUE_POINT: u32 = 1;
const AX_VALUE_SIZE: u32 = 2;
const AX_VALUE_ERROR: u32 = 5;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(el: AXUIElementRef, attr: CFStringRef, value: *mut CFTypeRef) -> AXError;
    fn AXUIElementSetAttributeValue(el: AXUIElementRef, attr: CFStringRef, value: CFTypeRef) -> AXError;
    fn AXUIElementPerformAction(el: AXUIElementRef, action: CFStringRef) -> AXError;
    fn AXUIElementCopyActionNames(el: AXUIElementRef, names: *mut CFArrayRef) -> AXError;
    fn AXUIElementIsAttributeSettable(el: AXUIElementRef, attr: CFStringRef, settable: *mut u8) -> AXError;
    fn AXUIElementCopyElementAtPosition(app: AXUIElementRef, x: f32, y: f32, el: *mut AXUIElementRef) -> AXError;
    fn AXUIElementGetPid(el: AXUIElementRef, pid: *mut i32) -> AXError;
    fn AXUIElementSetMessagingTimeout(el: AXUIElementRef, secs: f32) -> AXError;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXValueGetValue(v: CFTypeRef, kind: u32, out: *mut c_void) -> u8;
    fn AXValueGetTypeID() -> CFTypeID;
    fn AXValueGetType(v: CFTypeRef) -> u32;
    /// Private but long-stable (window managers like Rectangle use it): the window number of an
    /// accessibility window, the same number the window list and screenshots use.
    fn _AXUIElementGetWindow(el: AXUIElementRef, id: *mut u32) -> AXError;
    fn AXUIElementCopyMultipleAttributeValues(el: AXUIElementRef, attrs: CFArrayRef, options: u32, values: *mut CFArrayRef) -> AXError;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
    fn CGWindowListCopyWindowInfo(option: u32, relative: u32) -> CFArrayRef;
}

/// kCGEventSourceStateHIDSystemState: what the keyboard really has held down right now.
const HID_STATE: i32 = 1;

/// The modifier keys held right now (CGEventFlags bits).
pub fn flags_now() -> u64 {
    unsafe { CGEventSourceFlagsState(HID_STATE) }
}

/// Whether a key (a macOS virtual key code) is held right now.
pub fn key_down(code: u16) -> bool {
    unsafe { CGEventSourceKeyState(HID_STATE, code) }
}

/// Accessibility permission (System Settings > Privacy & Security > Accessibility). With `ask`,
/// macOS shows its own prompt the first time.
pub fn ax_trusted(ask: bool) -> bool {
    let key = CFString::from_static_string("AXTrustedCheckOptionPrompt");
    let val = if ask { CFBoolean::true_value() } else { CFBoolean::false_value() };
    let opts = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), val.as_CFType())]);
    unsafe { AXIsProcessTrustedWithOptions(opts.as_concrete_TypeRef()) != 0 }
}

/// Screen Recording permission, needed for screenshots and window titles.
pub fn screen_trusted(ask: bool) -> bool {
    unsafe {
        if CGPreflightScreenCaptureAccess() {
            return true;
        }
        if ask {
            CGRequestScreenCaptureAccess()
        } else {
            false
        }
    }
}

/// Input Monitoring permission, needed to notice the hold-to-talk key in other apps.
pub fn listen_trusted(ask: bool) -> bool {
    unsafe {
        if CGPreflightListenEventAccess() {
            return true;
        }
        if ask {
            CGRequestListenEventAccess()
        } else {
            false
        }
    }
}

/// One accessibility element (an app, a window, a button...). Owns one reference.
pub struct Ax(AXUIElementRef);

unsafe impl Send for Ax {}
unsafe impl Sync for Ax {}

impl Drop for Ax {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0 as CFTypeRef) };
        }
    }
}

impl Clone for Ax {
    fn clone(&self) -> Self {
        unsafe { CFRetain(self.0 as CFTypeRef) };
        Ax(self.0)
    }
}

fn cfstr(s: &str) -> CFString {
    CFString::new(s)
}

impl Ax {
    fn from_create(p: AXUIElementRef) -> Option<Ax> {
        (!p.is_null()).then_some(Ax(p))
    }

    /// Takes a new reference to an element held by someone else.
    fn from_get(p: CFTypeRef) -> Option<Ax> {
        if p.is_null() || unsafe { CFGetTypeID(p) != AXUIElementGetTypeID() } {
            return None;
        }
        unsafe { CFRetain(p) };
        Some(Ax(p as AXUIElementRef))
    }

    pub fn app(pid: i32) -> Option<Ax> {
        let a = Self::from_create(unsafe { AXUIElementCreateApplication(pid) })?;
        a.set_timeout(0.6);
        Some(a)
    }

    pub fn system() -> Option<Ax> {
        Self::from_create(unsafe { AXUIElementCreateSystemWide() })
    }

    pub fn set_timeout(&self, secs: f32) {
        unsafe {
            AXUIElementSetMessagingTimeout(self.0, secs);
        }
    }

    fn raw(&self, name: &str) -> Option<CFType> {
        let mut v: CFTypeRef = std::ptr::null();
        let k = cfstr(name);
        let e = unsafe { AXUIElementCopyAttributeValue(self.0, k.as_concrete_TypeRef(), &mut v) };
        if e != 0 || v.is_null() {
            return None;
        }
        Some(unsafe { CFType::wrap_under_create_rule(v) })
    }

    pub fn string(&self, name: &str) -> Option<String> {
        let v = self.raw(name)?;
        if let Some(s) = v.downcast::<CFString>() {
            return Some(s.to_string());
        }
        if let Some(n) = v.downcast::<CFNumber>() {
            return n.to_f64().map(|f| if f.fract() == 0.0 { format!("{}", f as i64) } else { format!("{f}") });
        }
        None
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        self.raw(name)?.downcast::<CFNumber>()?.to_f64()
    }

    pub fn boolean(&self, name: &str) -> Option<bool> {
        let v = self.raw(name)?;
        if let Some(b) = v.downcast::<CFBoolean>() {
            return Some(bool::from(b));
        }
        v.downcast::<CFNumber>()?.to_i64().map(|n| n != 0)
    }

    pub fn element(&self, name: &str) -> Option<Ax> {
        let v = self.raw(name)?;
        Self::from_get(v.as_CFTypeRef())
    }

    pub fn elements(&self, name: &str) -> Vec<Ax> {
        let Some(v) = self.raw(name) else { return Vec::new() };
        let p = v.as_CFTypeRef();
        if unsafe { CFGetTypeID(p) != CFArrayGetTypeID() } {
            return Vec::new();
        }
        let arr = p as CFArrayRef;
        let n = unsafe { CFArrayGetCount(arr) };
        (0..n)
            .filter_map(|i| Self::from_get(unsafe { CFArrayGetValueAtIndex(arr, i) } as CFTypeRef))
            .collect()
    }

    fn pair(&self, name: &str, kind: u32) -> Option<(f64, f64)> {
        let v = self.raw(name)?;
        let p = v.as_CFTypeRef();
        if unsafe { CFGetTypeID(p) != AXValueGetTypeID() } {
            return None;
        }
        let mut out = Pair::default();
        let ok = unsafe { AXValueGetValue(p, kind, &mut out as *mut Pair as *mut c_void) };
        (ok != 0).then_some((out.a, out.b))
    }

    /// (x, y, width, height) on the screen, in the same points the mouse uses.
    pub fn frame(&self) -> Option<(i32, i32, i32, i32)> {
        let (x, y) = self.pair("AXPosition", AX_VALUE_POINT)?;
        let (w, h) = self.pair("AXSize", AX_VALUE_SIZE)?;
        Some((x.round() as i32, y.round() as i32, w.round() as i32, h.round() as i32))
    }

    pub fn set_string(&self, name: &str, value: &str) -> bool {
        let k = cfstr(name);
        let v = cfstr(value);
        unsafe { AXUIElementSetAttributeValue(self.0, k.as_concrete_TypeRef(), v.as_CFTypeRef()) == 0 }
    }

    pub fn set_bool(&self, name: &str, value: bool) -> bool {
        let k = cfstr(name);
        let v = if value { CFBoolean::true_value() } else { CFBoolean::false_value() };
        unsafe { AXUIElementSetAttributeValue(self.0, k.as_concrete_TypeRef(), v.as_CFTypeRef()) == 0 }
    }

    pub fn settable(&self, name: &str) -> bool {
        let k = cfstr(name);
        let mut s: u8 = 0;
        unsafe { AXUIElementIsAttributeSettable(self.0, k.as_concrete_TypeRef(), &mut s) == 0 && s != 0 }
    }

    pub fn perform(&self, action: &str) -> bool {
        let k = cfstr(action);
        unsafe { AXUIElementPerformAction(self.0, k.as_concrete_TypeRef()) == 0 }
    }

    pub fn actions(&self) -> Vec<String> {
        let mut arr: CFArrayRef = std::ptr::null();
        if unsafe { AXUIElementCopyActionNames(self.0, &mut arr) } != 0 || arr.is_null() {
            return Vec::new();
        }
        let arr: CFArray<CFString> = unsafe { CFArray::wrap_under_create_rule(arr) };
        arr.iter().map(|s| s.to_string()).collect()
    }

    pub fn pid(&self) -> i32 {
        let mut p = 0;
        unsafe {
            AXUIElementGetPid(self.0, &mut p);
        }
        p
    }

    /// The window number of a window element (0 when it has none).
    pub fn window_id(&self) -> u32 {
        let mut id = 0u32;
        if unsafe { _AXUIElementGetWindow(self.0, &mut id) } == 0 {
            id
        } else {
            0
        }
    }

    /// The deepest element at a screen point, asked of an app or of the whole system.
    pub fn at(&self, x: i32, y: i32) -> Option<Ax> {
        let mut el: AXUIElementRef = std::ptr::null();
        let e = unsafe { AXUIElementCopyElementAtPosition(self.0, x as f32, y as f32, &mut el) };
        if e != 0 {
            return None;
        }
        Self::from_create(el)
    }

    /// Several attributes in one call (one trip to the app instead of one per attribute). Each is
    /// None when the element doesn't have it.
    pub fn many(&self, names: &[&str]) -> Vec<Option<CFType>> {
        let keys: Vec<CFString> = names.iter().map(|n| cfstr(n)).collect();
        let arr = CFArray::from_CFTypes(&keys);
        let mut out: CFArrayRef = std::ptr::null();
        let e = unsafe { AXUIElementCopyMultipleAttributeValues(self.0, arr.as_concrete_TypeRef(), 0, &mut out) };
        if e != 0 || out.is_null() {
            return names.iter().map(|_| None).collect();
        }
        let vals: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(out) };
        (0..names.len())
            .map(|i| {
                let v = vals.get(i as isize)?.clone();
                // A missing attribute comes back as an error value.
                let p = v.as_CFTypeRef();
                if unsafe { CFGetTypeID(p) == AXValueGetTypeID() && AXValueGetType(p) == AX_VALUE_ERROR } {
                    None
                } else {
                    Some(v)
                }
            })
            .collect()
    }

    pub fn ptr_eq(&self, other: &Ax) -> bool {
        unsafe { core_foundation::base::CFEqual(self.0 as CFTypeRef, other.0 as CFTypeRef) != 0 }
    }
}

/// One window from the window list, front-most first.
#[derive(Clone, Debug)]
pub struct CgWin {
    pub id: u32,
    pub pid: i32,
    pub layer: i64,
    pub title: String,
    pub owner: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

fn dict_num(d: &CFDictionary<CFString, CFType>, key: &'static str) -> Option<f64> {
    d.find(CFString::from_static_string(key))?.downcast::<CFNumber>()?.to_f64()
}

fn dict_str(d: &CFDictionary<CFString, CFType>, key: &'static str) -> String {
    d.find(CFString::from_static_string(key))
        .and_then(|v| v.downcast::<CFString>())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// Every on-screen window, front to back (menu bar, Dock and desktop included; filter on `layer`).
pub fn window_list() -> Vec<CgWin> {
    // kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements
    let arr = unsafe { CGWindowListCopyWindowInfo(1 | 16, 0) };
    if arr.is_null() {
        return Vec::new();
    }
    let arr: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(arr) };
    let mut out = Vec::new();
    for item in arr.iter() {
        let p = item.as_CFTypeRef();
        let d: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(p as CFDictionaryRef) };
        let Some(id) = dict_num(&d, "kCGWindowNumber") else { continue };
        let bounds = d
            .find(CFString::from_static_string("kCGWindowBounds"))
            .and_then(|b| b.downcast::<CFDictionary>())
            .map(|b| {
                let b: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(b.as_concrete_TypeRef()) };
                (
                    dict_num(&b, "X").unwrap_or(0.0),
                    dict_num(&b, "Y").unwrap_or(0.0),
                    dict_num(&b, "Width").unwrap_or(0.0),
                    dict_num(&b, "Height").unwrap_or(0.0),
                )
            })
            .unwrap_or((0.0, 0.0, 0.0, 0.0));
        out.push(CgWin {
            id: id as u32,
            pid: dict_num(&d, "kCGWindowOwnerPID").unwrap_or(0.0) as i32,
            layer: dict_num(&d, "kCGWindowLayer").unwrap_or(0.0) as i64,
            title: dict_str(&d, "kCGWindowName"),
            owner: dict_str(&d, "kCGWindowOwnerName"),
            x: bounds.0.round() as i32,
            y: bounds.1.round() as i32,
            w: bounds.2.round() as i32,
            h: bounds.3.round() as i32,
        });
    }
    out
}

/// The app in front, from the Accessibility API (None without the permission).
pub fn front_pid() -> Option<i32> {
    let sys = Ax::system()?;
    let app = sys.element("AXFocusedApplication")?;
    let pid = app.pid();
    (pid > 0).then_some(pid)
}

/// The accessibility element of a window, found by its window number.
pub fn ax_window(pid: i32, id: u32) -> Option<Ax> {
    let app = Ax::app(pid)?;
    let wins = app.elements("AXWindows");
    if let Some(w) = wins.iter().find(|w| w.window_id() == id) {
        return Some(w.clone());
    }
    // Without the private call, match on the frame instead.
    let cg = window_list().into_iter().find(|w| w.id == id)?;
    wins.into_iter().find(|w| w.frame().map(|f| f == (cg.x, cg.y, cg.w, cg.h)).unwrap_or(false))
}

/// Reading values that came back from `Ax::many`.
pub fn cf_string(v: &CFType) -> Option<String> {
    if let Some(s) = v.downcast::<CFString>() {
        return Some(s.to_string());
    }
    v.downcast::<CFNumber>()?.to_f64().map(|f| if f.fract() == 0.0 { format!("{}", f as i64) } else { format!("{f}") })
}

pub fn cf_bool(v: &CFType) -> Option<bool> {
    if let Some(b) = v.downcast::<CFBoolean>() {
        return Some(bool::from(b));
    }
    v.downcast::<CFNumber>()?.to_i64().map(|n| n != 0)
}

pub fn cf_pair(v: &CFType) -> Option<(f64, f64)> {
    let p = v.as_CFTypeRef();
    if unsafe { CFGetTypeID(p) != AXValueGetTypeID() } {
        return None;
    }
    let kind = unsafe { AXValueGetType(p) };
    if kind != AX_VALUE_POINT && kind != AX_VALUE_SIZE {
        return None;
    }
    let mut out = Pair::default();
    let ok = unsafe { AXValueGetValue(p, kind, &mut out as *mut Pair as *mut c_void) };
    (ok != 0).then_some((out.a, out.b))
}

pub fn cf_elements(v: &CFType) -> Vec<Ax> {
    let p = v.as_CFTypeRef();
    if unsafe { CFGetTypeID(p) != CFArrayGetTypeID() } {
        return Vec::new();
    }
    let arr = p as CFArrayRef;
    let n = unsafe { CFArrayGetCount(arr) };
    (0..n)
        .filter_map(|i| Ax::from_get(unsafe { CFArrayGetValueAtIndex(arr, i) } as CFTypeRef))
        .collect()
}

pub fn cf_element(v: &CFType) -> Option<Ax> {
    Ax::from_get(v.as_CFTypeRef())
}
