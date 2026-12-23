//! USB device enumeration for F-304 (Kindle over MTP): just enough to see an Amazon device that is
//! plugged in but not mounted. std only, so this file type-checks for every target on its own
//! (`rustc --edition 2021 --crate-type lib --emit metadata --target x86_64-pc-windows-msvc src/usb.rs`).
//!
//! * macOS: IOKit registry (`IOUSBHostDevice` nubs + their `IOUSBHostInterface` children). No process, ~1 ms.
//! * Windows: SetupAPI over the present devices of the `USB` enumerator (incl. composite children `&MI_xx`).
//!   No process; properties are read only for `VID_1949` entries.
//! * Linux: `/sys/bus/usb/devices` (a `read_dir` + a few tiny reads per device).
//!
//! The OS parts only collect raw facts; [`from_setupapi`], [`read_sysfs`] and [`classify`] are pure and tested
//! with fixtures. `crate::mtp` turns the result into devices.

#[allow(unused_imports)]
use std::path::Path;

/// Amazon's USB vendor id (Kindles over mass storage *and* MTP, Fire tablets).
pub const AMAZON_VID: u16 = 0x1949;

/// What a USB device exposes, as far as F-304 cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Iface {
    /// Has a mass-storage interface (class 8): an older Kindle, shown by the mount scan.
    Storage,
    /// Has a Still Image / MTP interface (class 6, or an interface / driver named MTP / WPD).
    Mtp,
    /// Interfaces not known (not configured yet, or the enumeration can't see them).
    Unknown,
}

/// A USB device seen on the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbDev {
    pub vid: u16,
    pub pid: u16,
    /// Product string ("Kindle Paperwhite"), or the OS's friendly name.
    pub name: Option<String>,
    pub serial: Option<String>,
    pub iface: Iface,
}

/// Interface list → [`Iface`]. Each entry: (bInterfaceClass, interface string).
pub fn classify(ifaces: &[(u8, Option<String>)]) -> Iface {
    if ifaces.iter().any(|(c, _)| *c == 8) {
        return Iface::Storage;
    }
    let mtp_name = |n: &Option<String>| n.as_deref().is_some_and(|s| s.to_ascii_uppercase().contains("MTP"));
    if ifaces.iter().any(|(c, n)| *c == 6 || mtp_name(n)) {
        return Iface::Mtp;
    }
    Iface::Unknown
}

/// One SetupAPI device (Windows): instance id plus a few registry properties.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WinDev {
    /// `USB\VID_1949&PID_9981\G0000000000000` or a composite child `USB\VID_1949&PID_9981&MI_00\6&1a2b3c&0&0000`.
    pub instance_id: String,
    /// Setup class name (`SPDRP_CLASS`): `WPD`, `USB`, `USBDevice`, …
    pub class: String,
    /// Driver service (`SPDRP_SERVICE`): `WUDFWpdMtp`, `USBSTOR`, `usbccgp`, …
    pub service: String,
    /// `SPDRP_FRIENDLYNAME`, else `SPDRP_DEVICEDESC`.
    pub name: String,
}

/// `USB\VID_1949&PID_9981&MI_00\…` → (vid, pid, is an interface child, last segment).
fn parse_instance(id: &str) -> Option<(u16, u16, bool, &str)> {
    let mut parts = id.split('\\');
    if !parts.next()?.eq_ignore_ascii_case("USB") {
        return None;
    }
    let hw = parts.next()?;
    let rest = parts.next().unwrap_or("");
    let (mut vid, mut pid, mut mi) = (None, None, false);
    for f in hw.split('&') {
        let u = f.to_ascii_uppercase();
        if let Some(v) = u.strip_prefix("VID_") {
            vid = u16::from_str_radix(v, 16).ok();
        } else if let Some(v) = u.strip_prefix("PID_") {
            pid = u16::from_str_radix(v, 16).ok();
        } else if u.starts_with("MI_") {
            mi = true;
        }
    }
    Some((vid?, pid?, mi, rest))
}

/// SetupAPI devices → USB devices (Amazon only). Composite children (`&MI_xx`) count as interfaces of the
/// parent with the same VID/PID: a WPD class / MTP driver child makes it MTP, a `USBSTOR` one mass storage.
pub fn from_setupapi(devs: &[WinDev]) -> Vec<UsbDev> {
    let kind = |d: &WinDev| {
        let svc = d.service.to_ascii_uppercase();
        if svc == "USBSTOR" || svc == "UASPSTOR" {
            Iface::Storage
        } else if d.class.eq_ignore_ascii_case("WPD") || svc.contains("WPDMTP") || d.name.to_ascii_uppercase().contains("MTP") {
            Iface::Mtp
        } else {
            Iface::Unknown
        }
    };
    let generic = |n: &str| n.is_empty() || n.to_ascii_lowercase().contains("composite") || n.to_ascii_lowercase().starts_with("usb ");
    let mut out = Vec::new();
    for d in devs {
        let Some((vid, pid, false, rest)) = parse_instance(&d.instance_id) else { continue };
        if vid != AMAZON_VID {
            continue;
        }
        let kids: Vec<&WinDev> = devs.iter().filter(|c| matches!(parse_instance(&c.instance_id), Some((v, p, true, _)) if v == vid && p == pid)).collect();
        let kinds: Vec<Iface> = std::iter::once(kind(d)).chain(kids.iter().map(|c| kind(c))).collect();
        let iface = if kinds.contains(&Iface::Storage) {
            Iface::Storage
        } else if kinds.contains(&Iface::Mtp) {
            Iface::Mtp
        } else {
            Iface::Unknown
        };
        // the WPD child usually carries the real name ("Kindle Scribe"); the composite parent a generic one
        let name = std::iter::once(d).chain(kids.iter().copied()).map(|x| x.name.trim()).find(|n| !generic(n)).map(String::from);
        // a real serial has no '&' (generated ids look like `6&1a2b3c&0&1`)
        let serial = (!rest.is_empty() && !rest.contains('&')).then(|| rest.to_string());
        out.push(UsbDev { vid, pid, name, serial, iface });
    }
    out
}

/// Linux: USB devices under a sysfs folder (normally `/sys/bus/usb/devices`). Only Amazon devices are read
/// beyond `idVendor`.
pub fn read_sysfs(root: &Path) -> Vec<UsbDev> {
    let read = |p: &Path| std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else { return out };
    let mut dirs: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for d in dirs {
        let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.contains(':') {
            continue; // an interface
        }
        let Some(vid) = read(&d.join("idVendor")).and_then(|s| u16::from_str_radix(&s, 16).ok()) else { continue };
        if vid != AMAZON_VID {
            continue;
        }
        let pid = read(&d.join("idProduct")).and_then(|s| u16::from_str_radix(&s, 16).ok()).unwrap_or(0);
        let mut ifaces = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if !e.file_name().to_string_lossy().starts_with(&format!("{name}:")) {
                    continue;
                }
                if let Some(c) = read(&p.join("bInterfaceClass")).and_then(|s| u8::from_str_radix(&s, 16).ok()) {
                    ifaces.push((c, read(&p.join("interface"))));
                }
            }
        }
        out.push(UsbDev { vid, pid, name: read(&d.join("product")), serial: read(&d.join("serial")), iface: classify(&ifaces) });
    }
    out
}

/// Amazon USB devices present now. `Err` when the OS enumeration itself failed (the caller may fall back).
pub fn enumerate() -> Result<Vec<UsbDev>, String> {
    imp::enumerate()
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use super::*;
    pub fn enumerate() -> Result<Vec<UsbDev>, String> {
        let root = Path::new("/sys/bus/usb/devices");
        if !root.is_dir() {
            return Err("no /sys/bus/usb/devices".into());
        }
        Ok(read_sysfs(root))
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::*;
    pub fn enumerate() -> Result<Vec<UsbDev>, String> {
        Err("unsupported OS".into())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use std::ffi::{c_char, c_void, CStr};

    type CFTypeRef = *const c_void;
    type IoObject = u32;
    const UTF8: u32 = 0x0800_0100;
    const SINT64: isize = 4;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOServiceMatching(name: *const c_char) -> *mut c_void;
        fn IOServiceGetMatchingServices(main_port: u32, matching: *const c_void, existing: *mut IoObject) -> i32;
        fn IOIteratorNext(it: IoObject) -> IoObject;
        fn IOObjectRelease(o: IoObject) -> i32;
        fn IOObjectConformsTo(o: IoObject, class: *const c_char) -> i32;
        fn IORegistryEntryCreateCFProperty(entry: IoObject, key: CFTypeRef, alloc: CFTypeRef, options: u32) -> CFTypeRef;
        fn IORegistryEntryGetChildIterator(entry: IoObject, plane: *const c_char, it: *mut IoObject) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(alloc: CFTypeRef, s: *const c_char, enc: u32) -> CFTypeRef;
        fn CFGetTypeID(o: CFTypeRef) -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFNumberGetValue(n: CFTypeRef, t: isize, out: *mut c_void) -> u8;
        fn CFStringGetLength(s: CFTypeRef) -> isize;
        fn CFStringGetMaximumSizeForEncoding(len: isize, enc: u32) -> isize;
        fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, size: isize, enc: u32) -> u8;
        fn CFRelease(o: CFTypeRef);
    }

    /// An io_object_t released on drop.
    struct Obj(IoObject);
    impl Drop for Obj {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe { IOObjectRelease(self.0) };
            }
        }
    }

    fn iter_next(it: &Obj) -> Option<Obj> {
        let o = unsafe { IOIteratorNext(it.0) };
        (o != 0).then_some(Obj(o))
    }

    /// A registry property (CF number or string).
    enum Val {
        Num(i64),
        Str(String),
    }

    fn prop(o: &Obj, key: &CStr) -> Option<Val> {
        unsafe {
            let k = CFStringCreateWithCString(std::ptr::null(), key.as_ptr(), UTF8);
            if k.is_null() {
                return None;
            }
            let v = IORegistryEntryCreateCFProperty(o.0, k, std::ptr::null(), 0);
            CFRelease(k);
            if v.is_null() {
                return None;
            }
            let tid = CFGetTypeID(v);
            let out = if tid == CFNumberGetTypeID() {
                let mut n: i64 = 0;
                (CFNumberGetValue(v, SINT64, (&mut n as *mut i64).cast()) != 0).then_some(Val::Num(n))
            } else if tid == CFStringGetTypeID() {
                let cap = CFStringGetMaximumSizeForEncoding(CFStringGetLength(v), UTF8) + 1;
                let mut buf = vec![0u8; cap.max(1) as usize];
                (CFStringGetCString(v, buf.as_mut_ptr().cast(), cap, UTF8) != 0).then(|| Val::Str(CStr::from_bytes_until_nul(&buf).map(|c| c.to_string_lossy().into_owned()).unwrap_or_default()))
            } else {
                None
            };
            CFRelease(v);
            out
        }
    }

    fn num(o: &Obj, key: &CStr) -> Option<i64> {
        match prop(o, key) {
            Some(Val::Num(n)) => Some(n),
            _ => None,
        }
    }

    fn text(o: &Obj, keys: &[&CStr]) -> Option<String> {
        keys.iter().find_map(|k| match prop(o, k) {
            Some(Val::Str(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
            _ => None,
        })
    }

    pub fn enumerate() -> Result<Vec<UsbDev>, String> {
        let mut out = Vec::new();
        unsafe {
            let matching = IOServiceMatching(c"IOUSBHostDevice".as_ptr());
            if matching.is_null() {
                return Err("IOServiceMatching failed".into());
            }
            let mut it: IoObject = 0;
            // consumes `matching`; 0 = kIOMainPortDefault
            let kr = IOServiceGetMatchingServices(0, matching, &mut it);
            if kr != 0 {
                return Err(format!("IOServiceGetMatchingServices: {kr:#x}"));
            }
            let it = Obj(it);
            while let Some(dev) = iter_next(&it) {
                if num(&dev, c"idVendor") != Some(AMAZON_VID as i64) {
                    continue;
                }
                let pid = num(&dev, c"idProduct").unwrap_or(0) as u16;
                let mut ifaces = Vec::new();
                let mut kids: IoObject = 0;
                if IORegistryEntryGetChildIterator(dev.0, c"IOService".as_ptr(), &mut kids) == 0 {
                    let kids = Obj(kids);
                    while let Some(k) = iter_next(&kids) {
                        if IOObjectConformsTo(k.0, c"IOUSBHostInterface".as_ptr()) == 0 {
                            continue;
                        }
                        if let Some(c) = num(&k, c"bInterfaceClass") {
                            ifaces.push((c as u8, text(&k, &[c"kUSBString", c"USB Interface Name"])));
                        }
                    }
                }
                out.push(UsbDev {
                    vid: AMAZON_VID,
                    pid,
                    name: text(&dev, &[c"kUSBProductString", c"USB Product Name"]),
                    serial: text(&dev, &[c"kUSBSerialNumberString", c"USB Serial Number"]),
                    iface: classify(&ifaces),
                });
            }
        }
        Ok(out)
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;

    type HDevInfo = isize;
    const INVALID: HDevInfo = -1;
    const DIGCF_PRESENT: u32 = 0x2;
    const DIGCF_ALLCLASSES: u32 = 0x4;
    const SPDRP_DEVICEDESC: u32 = 0x0;
    const SPDRP_SERVICE: u32 = 0x4;
    const SPDRP_CLASS: u32 = 0x7;
    const SPDRP_FRIENDLYNAME: u32 = 0xC;

    #[repr(C)]
    struct SpDevinfoData {
        cb_size: u32,
        class_guid: [u8; 16],
        dev_inst: u32,
        reserved: usize,
    }

    #[link(name = "setupapi")]
    extern "system" {
        fn SetupDiGetClassDevsW(class_guid: *const c_void, enumerator: *const u16, parent: isize, flags: u32) -> HDevInfo;
        fn SetupDiEnumDeviceInfo(set: HDevInfo, index: u32, data: *mut SpDevinfoData) -> i32;
        fn SetupDiGetDeviceInstanceIdW(set: HDevInfo, data: *const SpDevinfoData, buf: *mut u16, size: u32, required: *mut u32) -> i32;
        fn SetupDiGetDeviceRegistryPropertyW(set: HDevInfo, data: *const SpDevinfoData, prop: u32, reg_type: *mut u32, buf: *mut u8, size: u32, required: *mut u32) -> i32;
        fn SetupDiDestroyDeviceInfoList(set: HDevInfo) -> i32;
    }

    struct Set(HDevInfo);
    impl Drop for Set {
        fn drop(&mut self) {
            unsafe { SetupDiDestroyDeviceInfoList(self.0) };
        }
    }

    fn wide_to_string(w: &[u16]) -> String {
        let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }

    fn reg_prop(set: &Set, d: &SpDevinfoData, prop: u32) -> String {
        let mut buf = [0u16; 512];
        let ok = unsafe { SetupDiGetDeviceRegistryPropertyW(set.0, d, prop, std::ptr::null_mut(), buf.as_mut_ptr().cast(), (buf.len() * 2) as u32, std::ptr::null_mut()) };
        if ok == 0 {
            return String::new();
        }
        wide_to_string(&buf)
    }

    pub fn enumerate() -> Result<Vec<UsbDev>, String> {
        let usb: Vec<u16> = "USB".encode_utf16().chain(Some(0)).collect();
        let h = unsafe { SetupDiGetClassDevsW(std::ptr::null(), usb.as_ptr(), 0, DIGCF_PRESENT | DIGCF_ALLCLASSES) };
        if h == INVALID {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let set = Set(h);
        let mut devs = Vec::new();
        for i in 0.. {
            let mut d = SpDevinfoData { cb_size: std::mem::size_of::<SpDevinfoData>() as u32, class_guid: [0; 16], dev_inst: 0, reserved: 0 };
            if unsafe { SetupDiEnumDeviceInfo(set.0, i, &mut d) } == 0 {
                break; // ERROR_NO_MORE_ITEMS
            }
            let mut buf = [0u16; 512];
            if unsafe { SetupDiGetDeviceInstanceIdW(set.0, &d, buf.as_mut_ptr(), buf.len() as u32, std::ptr::null_mut()) } == 0 {
                continue;
            }
            let instance_id = wide_to_string(&buf);
            if !instance_id.to_ascii_uppercase().contains("VID_1949") {
                continue;
            }
            let mut name = reg_prop(&set, &d, SPDRP_FRIENDLYNAME);
            if name.is_empty() {
                name = reg_prop(&set, &d, SPDRP_DEVICEDESC);
            }
            devs.push(WinDev { instance_id, class: reg_prop(&set, &d, SPDRP_CLASS), service: reg_prop(&set, &d, SPDRP_SERVICE), name });
        }
        Ok(from_setupapi(&devs))
    }
}
