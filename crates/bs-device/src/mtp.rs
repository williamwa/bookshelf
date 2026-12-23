//! F-304: Kindles connected over MTP (2024+ models) — recognised, shown as unsupported.
//!
//! Newer Kindles don't mount as a USB drive; they talk MTP, and Bookshelf has no MTP stack (no file
//! transfer here, by design). We still want the devices page to say "your Kindle is connected, but
//! use Send to Kindle (email)". So on every OS the same thing happens:
//!
//! 1. [`crate::usb::enumerate`] lists Amazon USB devices (vendor 0x1949) with what their interfaces say
//!    (mass storage / MTP / unknown) — IOKit, SetupAPI or sysfs, no process spawned.
//! 2. [`detect`] (pure) turns them into [`Device`]s of kind [`Kind::Mtp`], `supported: false`:
//!    mass-storage interfaces are skipped (an older Kindle, which the mount scan shows), and a device
//!    whose interfaces are unknown counts only while no mass-storage Kindle is mounted.
//!
//! macOS falls back to `system_profiler -json` ([`parse_system_profiler`]) if IOKit enumeration fails.
//! `BS_FAKE_MTP=1` (or `=<product name>`) adds a fake MTP Kindle, for tests and invisible screenshots.

use crate::usb::{self, Iface, UsbDev, AMAZON_VID};
use crate::{fnv64, Device, Kind};
use std::path::PathBuf;

/// Amazon devices → unsupported MTP Kindles. `mounted_kindles`: Kindles the mount scan already found.
pub fn detect(devs: &[UsbDev], mounted_kindles: usize) -> Vec<Device> {
    let mut out = Vec::new();
    for (i, u) in devs.iter().enumerate() {
        if u.vid != AMAZON_VID || u.iface == Iface::Storage || (u.iface == Iface::Unknown && mounted_kindles > 0) {
            continue;
        }
        let product = u.name.as_deref().map(str::trim).filter(|s| !s.is_empty());
        // Fire tablets are Amazon MTP devices too, but not e-readers
        if product.is_some_and(|p| p.to_lowercase().contains("fire") || p.starts_with("KF")) {
            continue;
        }
        let key = match &u.serial {
            Some(s) => format!("{:04x}:{:04x}:{s}", u.vid, u.pid),
            None => format!("{:04x}:{:04x}#{i}", u.vid, u.pid),
        };
        let name = product.filter(|p| p.to_lowercase().contains("kindle")).unwrap_or("Kindle").to_string();
        out.push(Device {
            id: format!("mtp-{:012x}", fnv64(&key) & 0xffff_ffff_ffff),
            kind: Kind::Mtp,
            name,
            model: product.map(String::from),
            serial: u.serial.clone(),
            firmware: None,
            root: PathBuf::new(),
            free: None,
            total: None,
            supported: false,
            formats: vec![],
        });
    }
    out
}

/// `system_profiler -json SPUSBDataType` (and the newer `SPUSBHostDataType`) → Amazon USB devices.
/// A device with a `Media` list is mass storage; otherwise its interfaces are unknown.
pub fn parse_system_profiler(json: &str) -> Vec<UsbDev> {
    fn hex(v: Option<&serde_json::Value>) -> Option<u16> {
        let s = v?.as_str()?.split_whitespace().next()?;
        u16::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()
    }
    fn s(o: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> Option<String> {
        keys.iter().find_map(|k| o.get(*k)?.as_str().map(str::trim).filter(|v| !v.is_empty()).map(String::from))
    }
    fn walk(v: &serde_json::Value, out: &mut Vec<UsbDev>) {
        match v {
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            serde_json::Value::Object(o) => {
                let vid = hex(o.get("vendor_id").or_else(|| o.get("USBDeviceKeyVendorID")));
                if vid == Some(AMAZON_VID) {
                    out.push(UsbDev {
                        vid: AMAZON_VID,
                        pid: hex(o.get("product_id").or_else(|| o.get("USBDeviceKeyProductID"))).unwrap_or(0),
                        name: s(o, &["USBDeviceKeyProductName", "_name"]),
                        serial: s(o, &["serial_num", "USBDeviceKeySerialNumber"]),
                        iface: if o.get("Media").is_some_and(|m| m.as_array().is_some_and(|a| !a.is_empty())) { Iface::Storage } else { Iface::Unknown },
                    });
                }
                o.values().for_each(|x| walk(x, out));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(json) {
        walk(&v, &mut out);
    }
    out
}

/// The `BS_FAKE_MTP` device, if set (`1` → "Kindle Paperwhite", else the value is the product name).
fn fake() -> Option<UsbDev> {
    let v = std::env::var("BS_FAKE_MTP").ok().filter(|v| !v.is_empty() && v != "0")?;
    let name = if v == "1" { "Kindle Paperwhite".to_string() } else { v };
    Some(UsbDev { vid: AMAZON_VID, pid: 0x9981, name: Some(name), serial: Some("G000FAKE00000000".into()), iface: Iface::Mtp })
}

/// macOS fallback when IOKit enumeration fails: `system_profiler`, at most every 30 s.
#[cfg(target_os = "macos")]
fn fallback() -> Vec<UsbDev> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Vec<UsbDev>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, v)) = c.as_ref() {
        if t.elapsed() < Duration::from_secs(30) {
            return v.clone();
        }
    }
    let v = std::process::Command::new("/usr/sbin/system_profiler")
        .args(["-json", "-detailLevel", "mini", "SPUSBDataType", "SPUSBHostDataType"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| parse_system_profiler(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    *c = Some((Instant::now(), v.clone()));
    v
}

#[cfg(not(target_os = "macos"))]
fn fallback() -> Vec<UsbDev> {
    Vec::new()
}

/// MTP Kindles connected now. Cheap enough for the 3 s device poll.
pub fn scan(mounted_kindles: usize) -> Vec<Device> {
    let mut devs = usb::enumerate().unwrap_or_else(|_| fallback());
    devs.extend(fake());
    detect(&devs, mounted_kindles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::{classify, from_setupapi, read_sysfs, WinDev};

    fn dev(name: Option<&str>, serial: Option<&str>, iface: Iface) -> UsbDev {
        UsbDev { vid: AMAZON_VID, pid: 0x9981, name: name.map(String::from), serial: serial.map(String::from), iface }
    }

    #[test]
    fn detect_rules() {
        let v = detect(&[dev(Some("Kindle Paperwhite"), Some("G0001"), Iface::Mtp)], 0);
        assert_eq!(v.len(), 1);
        let d = &v[0];
        assert_eq!((d.kind, d.supported, d.name.as_str(), d.model.as_deref(), d.serial.as_deref()), (Kind::Mtp, false, "Kindle Paperwhite", Some("Kindle Paperwhite"), Some("G0001")));
        assert!(d.id.starts_with("mtp-") && d.formats.is_empty() && d.root.as_os_str().is_empty());
        // stable id
        assert_eq!(detect(&[dev(Some("other name"), Some("G0001"), Iface::Mtp)], 3)[0].id, d.id);
        // mass storage: the mount scan's business
        assert!(detect(&[dev(Some("Kindle"), Some("G0002"), Iface::Storage)], 0).is_empty());
        // unknown interfaces: only while no USB-drive Kindle is mounted
        assert_eq!(detect(&[dev(Some("Kindle"), None, Iface::Unknown)], 0).len(), 1);
        assert!(detect(&[dev(Some("Kindle"), None, Iface::Unknown)], 1).is_empty());
        // MTP is MTP even next to a mounted Kindle
        assert_eq!(detect(&[dev(Some("Kindle"), None, Iface::Mtp), dev(Some("Kindle"), None, Iface::Storage)], 1).len(), 1);
        // Fire tablets, other vendors
        assert!(detect(&[dev(Some("Fire"), None, Iface::Mtp), dev(Some("KFTRWI"), None, Iface::Mtp)], 0).is_empty());
        assert!(detect(&[UsbDev { vid: 0x04e8, ..dev(Some("Kindle"), None, Iface::Mtp) }], 0).is_empty());
        // no / odd product name → "Kindle"
        let v = detect(&[dev(None, None, Iface::Mtp), dev(Some("Amazon MTP Device"), None, Iface::Mtp)], 0);
        assert_eq!(v.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Kindle", "Kindle"]);
        assert_ne!(v[0].id, v[1].id, "two serial-less devices stay distinct");
    }

    #[test]
    fn interface_classes() {
        assert_eq!(classify(&[(8, None)]), Iface::Storage);
        assert_eq!(classify(&[(6, Some("MTP".into()))]), Iface::Mtp);
        assert_eq!(classify(&[(0xff, Some("MTP".into())), (0xff, Some("ADB Interface".into()))]), Iface::Mtp);
        assert_eq!(classify(&[(0xff, Some("ADB Interface".into()))]), Iface::Unknown);
        assert_eq!(classify(&[]), Iface::Unknown);
    }

    /// Captured shape of `system_profiler -json SPUSBDataType` (macOS 15): an MTP Kindle, a USB-drive Kindle, a mouse.
    const SP: &str = r#"{"SPUSBDataType":[{"_name":"USB31Bus","host_controller":"AppleT8112USBXHCI","_items":[
      {"_name":"Kindle Scribe","bcd_device":"1.00","bus_power":"900","location_id":"0x01100000 / 1","manufacturer":"Amazon","product_id":"0x9981","serial_num":"G8T1ABCDEF123456","speed":"high_speed","vendor_id":"0x1949  (Amazon.com Services LLC)"},
      {"_name":"USB2.0 Hub","vendor_id":"0x05e3  (Genesys Logic, Inc.)","product_id":"0x0610","_items":[
        {"_name":"Kindle Internal Storage","manufacturer":"Amazon Kindle","product_id":"0x0004","serial_num":"B024160512345678","vendor_id":"0x1949  (Amazon.com Services LLC)",
         "Media":[{"_name":"Kindle Internal Storage","bsd_name":"disk4","volumes":[{"_name":"Kindle","mount_point":"/Volumes/Kindle"}]}]},
        {"_name":"USB Receiver","product_id":"0xc52b","vendor_id":"0x046d  (Logitech Inc.)"}]}]}]}"#;

    #[test]
    fn system_profiler_json() {
        let v = parse_system_profiler(SP);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].pid, v[0].name.as_deref(), v[0].serial.as_deref(), v[0].iface), (0x9981, Some("Kindle Scribe"), Some("G8T1ABCDEF123456"), Iface::Unknown));
        assert_eq!((v[1].pid, v[1].iface), (0x0004, Iface::Storage));
        let d = detect(&v, 1);
        assert!(d.is_empty(), "the old Kindle is mounted, so the unknown one is not trusted: {d:?}");
        let d = detect(&v[..1], 0);
        assert_eq!(d[0].name, "Kindle Scribe");
        // macOS 26 style keys
        let v = parse_system_profiler(r#"{"SPUSBHostDataType":[{"_items":[{"USBDeviceKeyVendorID":"0x1949","USBDeviceKeyProductID":"0x9981","USBDeviceKeyProductName":"Kindle","_name":"Kindle"}]}]}"#);
        assert_eq!((v.len(), v[0].pid), (1, 0x9981));
        assert!(parse_system_profiler("not json").is_empty());
        assert!(parse_system_profiler(r#"{"SPUSBDataType":[{"_name":"USB31Bus"}]}"#).is_empty());
    }

    fn w(id: &str, class: &str, service: &str, name: &str) -> WinDev {
        WinDev { instance_id: id.into(), class: class.into(), service: service.into(), name: name.into() }
    }

    #[test]
    fn setupapi_lists() {
        // single-interface MTP Kindle: the device itself is the WPD node
        let v = from_setupapi(&[w(r"USB\VID_1949&PID_9981\G000ABCD12345678", "WPD", "WUDFWpdMtp", "Kindle Paperwhite"), w(r"USB\VID_046D&PID_C52B\5&1a&0&2", "USB", "usbccgp", "USB Composite Device")]);
        assert_eq!(v, vec![UsbDev { vid: 0x1949, pid: 0x9981, name: Some("Kindle Paperwhite".into()), serial: Some("G000ABCD12345678".into()), iface: Iface::Mtp }]);
        // composite: parent usbccgp, MTP child carries the name; generated child id is not a serial
        let v = from_setupapi(&[
            w(r"USB\VID_1949&PID_9981\G000ABCD12345678", "USB", "usbccgp", "USB Composite Device"),
            w(r"USB\VID_1949&PID_9981&MI_00\6&2c3d&0&0000", "WPD", "WUDFWpdMtp", "Kindle Scribe"),
            w(r"USB\VID_1949&PID_9981&MI_01\6&2c3d&0&0001", "AndroidUsbDeviceClass", "WinUSB", "ADB Interface"),
        ]);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].name.as_deref(), v[0].serial.as_deref(), v[0].iface), (Some("Kindle Scribe"), Some("G000ABCD12345678"), Iface::Mtp));
        // USB-drive Kindle
        let v = from_setupapi(&[w(r"USB\VID_1949&PID_0004\B024160512345678", "USB", "USBSTOR", "USB Mass Storage Device")]);
        assert_eq!((v[0].iface, v[0].name.as_deref()), (Iface::Storage, None));
        assert!(detect(&v, 1).is_empty());
        // driverless / unknown, generated id
        let v = from_setupapi(&[w(r"USB\VID_1949&PID_9981\5&1234&0&1", "", "", "")]);
        assert_eq!((v[0].iface, v[0].serial.as_deref()), (Iface::Unknown, None));
        assert!(from_setupapi(&[w(r"HID\VID_1949&PID_9981\x", "HIDClass", "", "")]).is_empty());
    }

    #[test]
    #[cfg(not(windows))] // sysfs names contain ':' which Windows paths can't
    fn sysfs_tree() {
        let t = tempfile::tempdir().unwrap();
        let mk = |dir: &str, files: &[(&str, &str)]| {
            let d = t.path().join(dir);
            std::fs::create_dir_all(&d).unwrap();
            for (f, v) in files {
                std::fs::write(d.join(f), format!("{v}\n")).unwrap();
            }
        };
        mk("1-2", &[("idVendor", "1949"), ("idProduct", "9981"), ("product", "Kindle Colorsoft"), ("serial", "G0C1XYZ")]);
        mk("1-2/1-2:1.0", &[("bInterfaceClass", "06"), ("interface", "MTP")]);
        mk("1-3", &[("idVendor", "1949"), ("idProduct", "0004"), ("product", "Amazon Kindle")]);
        mk("1-3/1-3:1.0", &[("bInterfaceClass", "08")]);
        mk("1-4", &[("idVendor", "046d"), ("idProduct", "c52b")]);
        mk("1-2:1.0", &[("bInterfaceClass", "06")]); // the top-level interface symlink
        mk("usb1", &[("idVendor", "1d6b")]);
        let v = read_sysfs(t.path());
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].name.as_deref(), v[0].serial.as_deref(), v[0].iface), (Some("Kindle Colorsoft"), Some("G0C1XYZ"), Iface::Mtp));
        assert_eq!(v[1].iface, Iface::Storage);
        let d = detect(&v, 1);
        assert_eq!((d.len(), d[0].name.as_str()), (1, "Kindle Colorsoft"));
        assert!(read_sysfs(&t.path().join("missing")).is_empty());
    }

    #[test]
    fn fake_device_and_scan() {
        // the real enumeration must not panic, whatever is plugged in
        let _ = scan(0);
        std::env::set_var("BS_FAKE_MTP", "1");
        let v = scan(1);
        std::env::remove_var("BS_FAKE_MTP");
        let f = v.iter().find(|d| d.serial.as_deref() == Some("G000FAKE00000000")).expect("fake MTP Kindle");
        assert_eq!((f.kind, f.supported, f.name.as_str()), (Kind::Mtp, false, "Kindle Paperwhite"));
    }
}
