//! Eject a reader's volume (F-307 "弹出"). std only, so this file type-checks for every target on its own.
//!
//! * macOS: `diskutil eject <root>` (synchronous).
//! * Linux: the block device of `root` from `/proc/self/mountinfo`, `udisksctl unmount` then a best-effort
//!   `udisksctl power-off` of the whole disk (no polkit prompts); without udisksctl (or when it refuses),
//!   `gio mount -e <root>`. Then waits until `root` is no longer a mount point.
//! * Windows: what Explorer's "Eject" does, by hand — open `\\.\E:`, lock (retried while files are open),
//!   dismount, allow removal, eject the media. If the volume can't be opened (policy / rights), the shell
//!   verb `Shell.Application…InvokeVerb('Eject')` through a windowless PowerShell. Then waits until the
//!   drive has no media.
//!
//! Errors display as UI error codes (`E:EJECT_BUSY`, …; app side wraps them as `E:EJECT_FAILED`, the UI's errMsg translates);
//! `Failed` carries the tool's / OS's own text.

use std::path::Path;
#[cfg(not(target_os = "macos"))]
use std::time::{Duration, Instant};

/// Why an eject failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EjectError {
    /// Files on the device are open in some program (Explorer window, indexer, another app…).
    Busy,
    /// Linux without udisksctl and gio.
    NoTool,
    /// The command reported success but the volume is still there.
    StillMounted,
    /// Anything else: text from the OS / tool.
    Failed(String),
}

impl std::fmt::Display for EjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EjectError::Busy => f.write_str("E:EJECT_BUSY"),
            EjectError::NoTool => f.write_str("E:EJECT_NO_TOOL"),
            EjectError::StillMounted => f.write_str("E:EJECT_STILL_MOUNTED"),
            EjectError::Failed(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for EjectError {}

/// Unmount / eject the volume mounted at `root` so the device can be unplugged.
pub fn eject(root: &Path) -> Result<(), EjectError> {
    imp::eject(root)
}

/// Text a tool printed (stderr first), trimmed.
#[allow(dead_code)]
fn tool_text(o: &std::process::Output) -> String {
    let mut s = String::from_utf8_lossy(&o.stderr).trim().to_string();
    let out = String::from_utf8_lossy(&o.stdout);
    if s.is_empty() {
        s = out.trim().to_string();
    }
    s
}

/// Does a tool's error text say the volume is in use?
#[allow(dead_code)]
fn looks_busy(s: &str) -> bool {
    let l = s.to_lowercase();
    ["busy", "in use", "dissent", "being used"].iter().any(|k| l.contains(k))
}

/// Poll `gone` for up to `secs` seconds.
#[cfg(not(target_os = "macos"))]
fn wait_until(secs: u64, mut gone: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if gone() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Decode the octal escapes of `/proc/self/mountinfo` (`\040` space, `\011` tab, `\012` newline, `\134` backslash).
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn unescape_octal(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `(mount point, source)` of each line of `/proc/self/mountinfo`, escapes decoded.
/// Line: `id parent maj:min root mountpoint opts [optional…] - fstype source superopts`.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn parse_mountinfo(s: &str) -> Vec<(String, String)> {
    s.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            let mp = f.get(4)?;
            let dash = f.iter().skip(6).position(|x| *x == "-")? + 6;
            let src = f.get(dash + 2)?;
            Some((unescape_octal(mp), unescape_octal(src)))
        })
        .collect()
}

/// Source (e.g. `/dev/sdb1`) of the mount at `root`; the last one wins (later mounts shadow earlier).
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn mount_source(info: &str, root: &Path) -> Option<String> {
    parse_mountinfo(info).into_iter().rev().find(|(mp, _)| Path::new(mp) == root).map(|(_, src)| src)
}

/// `E:\`, `E:` → `'E'`.
#[cfg(any(test, windows))]
fn drive_letter(root: &Path) -> Option<char> {
    let s = root.to_str()?;
    let mut c = s.chars();
    let l = c.next()?.to_ascii_uppercase();
    let rest: String = c.collect();
    (l.is_ascii_uppercase() && (rest == ":" || rest == ":\\" || rest == ":/")).then_some(l)
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    pub fn eject(root: &Path) -> Result<(), EjectError> {
        let o = std::process::Command::new("/usr/sbin/diskutil").arg("eject").arg(root).output().map_err(|e| EjectError::Failed(e.to_string()))?;
        if o.status.success() {
            return Ok(());
        }
        let s = tool_text(&o);
        Err(if looks_busy(&s) { EjectError::Busy } else { EjectError::Failed(s) })
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use super::*;
    use std::io::ErrorKind;
    use std::process::{Command, Output};

    fn mounted(root: &Path) -> bool {
        std::fs::read_to_string("/proc/self/mountinfo").map(|i| mount_source(&i, root).is_some()).unwrap_or(false)
    }

    /// `/dev/sdb1` → `/dev/sdb` (via sysfs); anything else unchanged.
    fn whole_disk(dev: &str) -> String {
        let Some(name) = dev.strip_prefix("/dev/") else { return dev.to_string() };
        let sys = Path::new("/sys/class/block").join(name);
        if sys.join("partition").is_file() {
            if let Some(p) = std::fs::canonicalize(&sys).ok().and_then(|p| p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned())) {
                return format!("/dev/{p}");
            }
        }
        dev.to_string()
    }

    fn udisks(args: &[&str]) -> std::io::Result<Output> {
        Command::new("udisksctl").args(args).arg("--no-user-interaction").output()
    }

    fn gio(root: &Path) -> Result<(), EjectError> {
        match Command::new("gio").arg("mount").arg("-e").arg(root).output() {
            Err(e) if e.kind() == ErrorKind::NotFound => Err(EjectError::NoTool),
            Err(e) => Err(EjectError::Failed(e.to_string())),
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => {
                let s = tool_text(&o);
                Err(if looks_busy(&s) { EjectError::Busy } else { EjectError::Failed(s) })
            }
        }
    }

    fn unmount(root: &Path) -> Result<(), EjectError> {
        let info = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        let Some(dev) = mount_source(&info, root).filter(|d| d.starts_with("/dev/")) else { return gio(root) };
        match udisks(&["unmount", "-b", &dev]) {
            Ok(o) if o.status.success() => {
                // best effort: the volume is already safe to unplug once unmounted
                let _ = udisks(&["power-off", "-b", &whole_disk(&dev)]);
                Ok(())
            }
            Ok(o) => {
                let s = tool_text(&o);
                if looks_busy(&s) {
                    return Err(EjectError::Busy);
                }
                // not authorised / not managed by udisks (fstab): gio may still manage it
                gio(root).map_err(|e| if matches!(e, EjectError::NoTool) { EjectError::Failed(s) } else { e })
            }
            Err(e) if e.kind() == ErrorKind::NotFound => gio(root),
            Err(e) => Err(EjectError::Failed(e.to_string())),
        }
    }

    pub fn eject(root: &Path) -> Result<(), EjectError> {
        unmount(root)?;
        if wait_until(5, || !mounted(root)) {
            Ok(())
        } else {
            Err(EjectError::StillMounted)
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::io;
    use std::ptr::{null, null_mut};

    type Handle = isize;
    const INVALID_HANDLE_VALUE: Handle = -1;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const OPEN_EXISTING: u32 = 3;
    const FSCTL_LOCK_VOLUME: u32 = 0x0009_0018;
    const FSCTL_DISMOUNT_VOLUME: u32 = 0x0009_0020;
    const IOCTL_STORAGE_MEDIA_REMOVAL: u32 = 0x002D_4804;
    const IOCTL_STORAGE_EJECT_MEDIA: u32 = 0x002D_4808;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, security: *mut c_void, disposition: u32, flags: u32, template: Handle) -> Handle;
        fn DeviceIoControl(dev: Handle, code: u32, inbuf: *const c_void, insize: u32, outbuf: *mut c_void, outsize: u32, returned: *mut u32, overlapped: *mut c_void) -> i32;
        fn CloseHandle(h: Handle) -> i32;
    }

    struct Volume(Handle);

    impl Drop for Volume {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    impl Volume {
        fn open(letter: char) -> io::Result<Volume> {
            let name: Vec<u16> = format!("\\\\.\\{letter}:").encode_utf16().chain(Some(0)).collect();
            let h = unsafe { CreateFileW(name.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, null_mut(), OPEN_EXISTING, 0, 0) };
            if h == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(Volume(h))
        }

        fn ioctl(&self, code: u32, input: &[u8]) -> io::Result<()> {
            let mut n = 0u32;
            let inp: *const c_void = if input.is_empty() { null() } else { input.as_ptr().cast() };
            if unsafe { DeviceIoControl(self.0, code, inp, input.len() as u32, null_mut(), 0, &mut n, null_mut()) } != 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }

    /// Lock, dismount, allow removal, eject media. `Ok(false)`: the volume couldn't be opened (try the shell).
    fn ioctl_eject(letter: char) -> Result<bool, EjectError> {
        let v = match Volume::open(letter) {
            Ok(v) => v,
            Err(_) => return Ok(false),
        };
        // the lock fails while any file on the volume is open: retry ~5 s
        let mut locked = Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED));
        for i in 0..20 {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(250));
            }
            locked = v.ioctl(FSCTL_LOCK_VOLUME, &[]);
            if locked.is_ok() {
                break;
            }
        }
        if let Err(e) = locked {
            return Err(match e.raw_os_error() {
                Some(ERROR_ACCESS_DENIED) | Some(ERROR_SHARING_VIOLATION) => EjectError::Busy,
                _ => EjectError::Failed(e.to_string()),
            });
        }
        v.ioctl(FSCTL_DISMOUNT_VOLUME, &[]).map_err(|e| EjectError::Failed(e.to_string()))?;
        // PREVENT_MEDIA_REMOVAL { PreventMediaRemoval: FALSE }; not every device implements it
        let _ = v.ioctl(IOCTL_STORAGE_MEDIA_REMOVAL, &[0u8]);
        v.ioctl(IOCTL_STORAGE_EJECT_MEDIA, &[]).map_err(|e| EjectError::Failed(e.to_string()))?;
        Ok(true)
    }

    /// Explorer's "Eject" verb, through PowerShell without a console window.
    fn shell_eject(letter: char) -> Result<(), EjectError> {
        use std::os::windows::process::CommandExt;
        let script = format!("(New-Object -ComObject Shell.Application).Namespace(17).ParseName('{letter}:').InvokeVerb('Eject')");
        let o = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script.as_str()]).creation_flags(CREATE_NO_WINDOW).output().map_err(|e| EjectError::Failed(e.to_string()))?;
        if o.status.success() {
            Ok(())
        } else {
            Err(EjectError::Failed(tool_text(&o)))
        }
    }

    pub fn eject(root: &Path) -> Result<(), EjectError> {
        let letter = drive_letter(root).ok_or_else(|| EjectError::Failed(format!("E:NOT_A_DRIVE|{{\"path\":\"{}\"}}", root.display().to_string().replace('\\', "\\\\").replace('"', "\\\""))))?;
        if !ioctl_eject(letter)? {
            shell_eject(letter)?;
        }
        // ejected media: the letter may stay, but the root can't be read any more
        if wait_until(5, || std::fs::metadata(root).is_err()) {
            Ok(())
        } else {
            Err(EjectError::StillMounted)
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::*;

    pub fn eject(_root: &Path) -> Result<(), EjectError> {
        Err(EjectError::NoTool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = "\
22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
36 22 0:32 / /run/user/1000 rw,nosuid,nodev shared:20 - tmpfs tmpfs rw,size=1620848k,mode=700
512 36 0:48 / /run/user/1000/gvfs rw,nosuid,nodev,relatime shared:250 - fuse.gvfsd-fuse gvfsd-fuse rw,user_id=1000
601 22 8:17 / /media/ann/KOBOeReader rw,nosuid,nodev,relatime shared:300 - vfat /dev/sdb1 rw,uid=1000,gid=1000,fmask=0022,codepage=437
602 22 8:33 / /run/media/ann/Kindle\\040Paperwhite rw,nosuid,nodev,relatime shared:301 master:7 - vfat /dev/sdc1 rw,uid=1000
603 22 8:49 / /media/ann/tab\\011and\\134slash rw,relatime - vfat /dev/sdd1 rw
";

    #[test]
    fn octal_escapes() {
        assert_eq!(unescape_octal(r"Kindle\040Paperwhite"), "Kindle Paperwhite");
        assert_eq!(unescape_octal(r"a\011b\012c\134d"), "a\tb\nc\\d");
        // not an escape: left alone
        assert_eq!(unescape_octal(r"a\09b\"), r"a\09b\");
        assert_eq!(unescape_octal("Kobo"), "Kobo");
    }

    #[test]
    fn mountinfo_lines() {
        let v = parse_mountinfo(INFO);
        assert_eq!(v.len(), 6);
        assert_eq!(v[0], ("/".into(), "/dev/sda2".into()));
        assert_eq!(v[2], ("/run/user/1000/gvfs".into(), "gvfsd-fuse".into()));
        // optional fields (shared:/master:) before the separator
        assert_eq!(v[4], ("/run/media/ann/Kindle Paperwhite".into(), "/dev/sdc1".into()));
        assert_eq!(v[5].0, "/media/ann/tab\tand\\slash");
        assert!(parse_mountinfo("garbage\n\n1 2 3").is_empty());
    }

    #[test]
    fn source_of_root() {
        assert_eq!(mount_source(INFO, Path::new("/media/ann/KOBOeReader")).as_deref(), Some("/dev/sdb1"));
        assert_eq!(mount_source(INFO, Path::new("/media/ann/KOBOeReader/")).as_deref(), Some("/dev/sdb1"));
        assert_eq!(mount_source(INFO, Path::new("/run/media/ann/Kindle Paperwhite")).as_deref(), Some("/dev/sdc1"));
        assert_eq!(mount_source(INFO, Path::new("/media/ann")), None);
        // stacked mounts: the last one is what the path shows
        let stacked = format!("{INFO}700 601 8:65 / /media/ann/KOBOeReader rw - vfat /dev/sde1 rw\n");
        assert_eq!(mount_source(&stacked, Path::new("/media/ann/KOBOeReader")).as_deref(), Some("/dev/sde1"));
    }

    #[test]
    fn drive_letters() {
        assert_eq!(drive_letter(Path::new("E:\\")), Some('E'));
        assert_eq!(drive_letter(Path::new("f:")), Some('F'));
        assert_eq!(drive_letter(Path::new("E:\\Kobo")), None);
        assert_eq!(drive_letter(Path::new("/media/ann/E:")), None);
        assert_eq!(drive_letter(Path::new("")), None);
    }

    #[test]
    fn busy_texts() {
        assert!(looks_busy("Error unmounting /dev/sdb1: GDBus.Error:org.freedesktop.UDisks2.Error.DeviceBusy: Error unmounting /dev/sdb1: target is busy"));
        assert!(looks_busy("Volume KOBOeReader on disk4 failed to eject: dissented by PID 123"));
        assert!(!looks_busy("Not authorized to perform operation"));
        assert_eq!(EjectError::Failed("x".into()).to_string(), "x");
    }
}
