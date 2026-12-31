//! Linux: which device a mounted disc is, whether it's mounted read-only,
//! and putting things right when the writer had to run as root.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::path::{Path, PathBuf};

/// One mounted filesystem, from /proc/self/mountinfo.
#[derive(Debug, PartialEq)]
pub struct Mount {
    /// The folder it's mounted on.
    pub point: PathBuf,
    /// The kernel's device number, "major:minor" (e.g. "8:17").
    pub dev: String,
    /// Mounted read-only.
    pub ro: bool,
    /// The filesystem itself is read-only, even if the mount isn't: Linux
    /// does this when it finds a problem with the filesystem ("errors=remount-ro").
    pub fs_ro: bool,
    /// The device (e.g. /dev/sdb1) and filesystem type (e.g. vfat).
    pub source: String,
    pub fstype: String,
}

/// Why a disc can't be written, for the log and the person.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReadOnly {
    /// The recorder tells Linux the disc can't be written (write-protect).
    Device,
    /// Linux made the filesystem read-only, usually after finding a problem with it.
    Filesystem,
    /// Only the mount is read-only (as the desktop chose to mount it).
    Mount,
}

impl ReadOnly {
    pub fn explain(self) -> &'static str {
        match self {
            ReadOnly::Device => "the recorder tells Linux the disc is write-protected",
            ReadOnly::Filesystem => "Linux switched the disc's filesystem to read-only, usually after finding something it didn't like on the disc",
            ReadOnly::Mount => "the disc was mounted read-only",
        }
    }
}

impl Mount {
    /// One line for the log: where, what, and which parts are read-only.
    pub fn describe(&self, dev_ro: bool) -> String {
        let rw = |ro: bool| if ro { "read-only" } else { "writable" };
        format!(
            "{} on {} ({}): mount {}, filesystem {}, device {}",
            self.source,
            self.point.display(),
            self.fstype,
            rw(self.ro),
            rw(self.fs_ro),
            rw(dev_ro)
        )
    }

    /// The deepest reason the disc is read-only, if it is.
    pub fn read_only(&self, dev_ro: bool) -> Option<ReadOnly> {
        if dev_ro {
            Some(ReadOnly::Device)
        } else if self.fs_ro && !self.ro {
            // Mounted writable, yet the filesystem went read-only by itself.
            Some(ReadOnly::Filesystem)
        } else if self.ro || self.fs_ro {
            Some(ReadOnly::Mount)
        } else {
            None
        }
    }
}

/// Undo mountinfo's escapes ("\040" is a space).
fn unescape(s: &str) -> String {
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

/// The mount holding `root`: the one whose folder is `root` itself, or else
/// the deepest one containing it.
pub fn parse(mountinfo: &str, root: &Path) -> Option<Mount> {
    mountinfo
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            let point = PathBuf::from(unescape(f.get(4)?));
            let ro = f.get(5)?.split(',').any(|o| o == "ro");
            // After the optional fields: "-", type, source, filesystem options.
            let dash = f.iter().position(|x| *x == "-")?;
            let fstype = f.get(dash + 1).copied().unwrap_or_default().to_string();
            let source = unescape(f.get(dash + 2).copied().unwrap_or_default());
            let fs_ro = f.get(dash + 3).is_some_and(|o| o.split(',').any(|o| o == "ro"));
            Some(Mount { point, dev: f.get(2)?.to_string(), ro, fs_ro, source, fstype })
        })
        .filter(|m| root.starts_with(&m.point))
        .max_by_key(|m| m.point.components().count())
}

#[cfg(target_os = "linux")]
pub fn mount_of(root: &Path) -> Option<Mount> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    parse(&std::fs::read_to_string("/proc/self/mountinfo").ok()?, &root)
}

/// The whole disk behind a device number (sdb for sdb1), as /dev/sdb:
/// the recorder takes its commands on the disk, not on a partition.
#[cfg(target_os = "linux")]
pub fn whole_disk(dev: &str) -> Option<PathBuf> {
    let sys = std::fs::canonicalize(format!("/sys/dev/block/{dev}")).ok()?;
    let disk = if sys.join("partition").exists() { sys.parent()? } else { &sys };
    Some(Path::new("/dev").join(disk.file_name()?))
}

/// The kernel has the device (or its whole disk) marked read-only, as it
/// does when the recorder reports the disc as write-protected.
#[cfg(target_os = "linux")]
pub fn dev_read_only(dev: &str) -> bool {
    let ro = |p: PathBuf| std::fs::read_to_string(p.join("ro")).is_ok_and(|s| s.trim() == "1");
    let Ok(sys) = std::fs::canonicalize(format!("/sys/dev/block/{dev}")) else { return false };
    ro(sys.clone()) || (sys.join("partition").exists() && sys.parent().is_some_and(|d| ro(d.to_path_buf())))
}

/// What the system says about writing there (covers every kind of read-only).
#[cfg(target_os = "linux")]
pub fn statvfs_read_only(point: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(point.as_os_str().as_bytes()) else { return false };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    unsafe { libc::statvfs(c.as_ptr(), &mut s) == 0 && s.f_flag & libc::ST_RDONLY != 0 }
}

/// Recent kernel messages about the disc (root only), for the log.
#[cfg(target_os = "linux")]
pub fn kernel_notes(source: &str) -> Vec<String> {
    let name = Path::new(source).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let disk: String = name.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    let Ok(out) = std::process::Command::new("dmesg").output() else { return Vec::new() };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut v: Vec<String> = text
        .lines()
        .filter(|l| {
            let l2 = l.to_ascii_lowercase();
            (!disk.is_empty() && l.contains(&disk)) && (l2.contains("fat") || l2.contains("protect") || l2.contains("read-only") || l2.contains("error"))
        })
        .map(str::to_string)
        .collect();
    let keep = v.len().saturating_sub(12);
    v.drain(..keep);
    v
}

/// Clear the kernel's read-only mark on a device (root only).
#[cfg(target_os = "linux")]
pub fn set_rw(dev: &str) {
    if let Ok(sys) = std::fs::canonicalize(format!("/sys/dev/block/{dev}")) {
        let mut names = vec![sys.clone()];
        if sys.join("partition").exists() {
            names.extend(sys.parent().map(Path::to_path_buf));
        }
        for n in names.iter().rev().filter_map(|p| p.file_name()) {
            let _ = std::process::Command::new("blockdev").arg("--setrw").arg(Path::new("/dev").join(n)).status();
        }
    }
}

/// Keeps writing in step with the disc. Linux holds written data in memory
/// and sends it to the disc later, so without this a track reaches 99% at
/// once and the real writing (a minute or more on a MiniDisc) happens in one
/// go at the end. After each chunk this starts that chunk on its way and
/// waits for the one before, so the drive stays busy and progress is real.
/// (Windows writes to removable drives straight away, so it does nothing there.)
pub struct Pace {
    at: u64,
    prev: Option<(u64, u64)>,
}

impl Pace {
    /// Writing starts at this offset in the file.
    pub fn new(at: u64) -> Pace {
        Pace { at, prev: None }
    }

    /// `n` more bytes were just written to `f`.
    #[cfg(target_os = "linux")]
    pub fn wrote(&mut self, f: &std::fs::File, n: usize) {
        use std::os::unix::io::AsRawFd;
        let fd = f.as_raw_fd();
        let (start, len) = (self.at, n as u64);
        self.at += len;
        // SAFETY: plain calls on an open file; failures only lose the pacing.
        unsafe {
            libc::sync_file_range(fd, start as i64, len as i64, libc::SYNC_FILE_RANGE_WRITE);
            if let Some((s, l)) = self.prev {
                libc::sync_file_range(
                    fd,
                    s as i64,
                    l as i64,
                    libc::SYNC_FILE_RANGE_WAIT_BEFORE | libc::SYNC_FILE_RANGE_WRITE | libc::SYNC_FILE_RANGE_WAIT_AFTER,
                );
            }
        }
        self.prev = Some((start, len));
    }

    #[cfg(not(target_os = "linux"))]
    pub fn wrote(&mut self, _f: &std::fs::File, n: usize) {
        self.at += n as u64;
        let _ = self.prev;
    }
}

/// Ask Linux to let the disc be written to (only root may).
#[cfg(target_os = "linux")]
pub fn remount_rw(point: &Path) -> Result<(), String> {
    let out = std::process::Command::new("mount")
        .args(["-o", "remount,rw"])
        .arg(point)
        .output()
        .map_err(|e| format!("Couldn't run mount: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Running as root, started through pkexec for the person.
#[cfg(target_os = "linux")]
pub fn as_root_for() -> Option<u32> {
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    std::env::var("PKEXEC_UID").ok()?.parse().ok()
}

/// Give files the writer made as root (its log, backups) back to the person,
/// so later runs without root can still use them.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn give_back(dir: &Path, uid: u32) {
    use std::os::unix::fs::MetadataExt;
    let gid = std::fs::metadata(dir.parent().unwrap_or(dir)).map(|m| m.gid()).unwrap_or(uid);
    let mut todo = vec![dir.to_path_buf()];
    while let Some(p) = todo.pop() {
        let Ok(m) = std::fs::symlink_metadata(&p) else { continue };
        if m.uid() == 0 {
            let _ = std::os::unix::fs::lchown(&p, Some(uid), Some(gid));
        }
        if m.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                todo.extend(rd.flatten().map(|e| e.path()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = "\
22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
40 22 0:35 / /media rw,relatime shared:5 - tmpfs tmpfs rw
48 40 8:17 / /media/rob/HI-MD\\040DISC ro,nosuid,nodev,relatime shared:9 - vfat /dev/sdb1 ro,uid=1000
49 40 8:33 / /media/rob/OTHER rw,nosuid,nodev,relatime shared:10 master:3 - vfat /dev/sdc1 ro,uid=1000,errors=remount-ro
";

    #[test]
    fn finds_the_mount_of_a_disc() {
        let m = parse(INFO, Path::new("/media/rob/HI-MD DISC")).unwrap();
        assert_eq!(
            m,
            Mount {
                point: "/media/rob/HI-MD DISC".into(),
                dev: "8:17".into(),
                ro: true,
                fs_ro: true,
                source: "/dev/sdb1".into(),
                fstype: "vfat".into()
            }
        );
        assert_eq!(m.read_only(false), Some(ReadOnly::Mount));
        assert_eq!(m.read_only(true), Some(ReadOnly::Device));
        // Mounted writable, but Linux made the filesystem read-only after an error.
        let other = parse(INFO, Path::new("/media/rob/OTHER")).unwrap();
        assert_eq!((other.ro, other.fs_ro, other.read_only(false)), (false, true, Some(ReadOnly::Filesystem)));
        assert_eq!(other.describe(false), "/dev/sdc1 on /media/rob/OTHER (vfat): mount writable, filesystem read-only, device writable");
        // A folder inside it belongs to it too; anything else to the root.
        assert_eq!(parse(INFO, Path::new("/media/rob/HI-MD DISC/HMDHIFI")).unwrap().dev, "8:17");
        let home = parse(INFO, Path::new("/home/rob")).unwrap();
        assert_eq!((home.dev.as_str(), home.ro), ("8:2", false));
    }

    #[test]
    fn unescapes_names() {
        assert_eq!(unescape("a\\040b\\134c"), "a b\\c");
        assert_eq!(unescape("plain\\04"), "plain\\04");
    }
}
