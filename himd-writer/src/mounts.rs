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
            Some(Mount { point, dev: f.get(2)?.to_string(), ro })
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
#[cfg(target_os = "linux")]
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
";

    #[test]
    fn finds_the_mount_of_a_disc() {
        let m = parse(INFO, Path::new("/media/rob/HI-MD DISC")).unwrap();
        assert_eq!(m, Mount { point: "/media/rob/HI-MD DISC".into(), dev: "8:17".into(), ro: true });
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
