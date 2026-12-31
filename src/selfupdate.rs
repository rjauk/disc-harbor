//! Updating Disc Harbor by itself: download the new version's file for this
//! computer from its GitHub release, check it against the release's
//! checksums, unpack it and put it in place of this copy (and the programs
//! that go with it), then start the new copy.
//!
//! Windows: the running program can't be written over, but it can be moved
//! aside; the moved copy is tidied away on the next start. Linux: a new file
//! is written next to each program and renamed over it, which a running
//! program allows. Mac: the disk image is opened out of sight, the new
//! "Disc Harbor.app" copied next to this one, and the two swapped (a running
//! app can be moved). Your music and settings aren't touched.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

const TAG_URL: &str = "https://api.github.com/repos/rjauk/disc-harbor/releases/tags/v";

/// Can this copy update itself? (Windows and Linux on x86-64, and a Mac
/// app in a folder it can be replaced in; a copy being built shouldn't
/// replace itself.)
pub fn supported() -> bool {
    let os = (cfg!(any(target_os = "windows", target_os = "linux")) && cfg!(target_arch = "x86_64")) || cfg!(target_os = "macos");
    os && std::env::current_exe().is_ok_and(|p| !crate::install::is_build_copy(&p) && !mac_read_only(&p))
}

/// A Mac app run straight from the download (macOS runs it from a hidden,
/// read-only copy until it's moved into a folder such as Applications) or
/// from the disk image can't be replaced.
pub fn mac_read_only(exe: &Path) -> bool {
    let s = exe.to_string_lossy();
    cfg!(target_os = "macos") && (s.contains("/AppTranslocation/") || s.starts_with("/Volumes/"))
}

/// The end of this computer's download's name.
fn asset_suffix() -> &'static str {
    if cfg!(target_os = "windows") {
        "-windows-x64.zip"
    } else if cfg!(target_os = "macos") {
        "-macos.dmg"
    } else {
        "-linux-x86_64.tar.gz"
    }
}

/// How an update is going.
pub enum Step {
    /// Downloading: done so far, of this many bytes.
    Downloading(u64, u64),
    Checking,
    Unpacking,
    Installing,
}

/// One file in the release.
struct Asset {
    name: String,
    url: String,
    size: u64,
}

fn assets(release: &Value) -> Vec<Asset> {
    release["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some(Asset {
                        name: x["name"].as_str()?.to_string(),
                        url: x["browser_download_url"].as_str()?.to_string(),
                        size: x["size"].as_u64().unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The checksum for `name` in a SHA256SUMS.txt ("<hex>  <name>" lines).
fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut p = l.split_whitespace();
        let (hash, file) = (p.next()?, p.next()?);
        (file.trim_start_matches('*') == name && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

/// The SHA-256 of a file, worked out by the computer's own tool.
fn sha256_of(path: &Path) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    let out = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("certutil").arg("-hashfile").arg(path).arg("SHA256").creation_flags(0x0800_0000).output()
    };
    // A Mac has shasum (sha256sum only on newer macOS).
    #[cfg(target_os = "macos")]
    let out = std::process::Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(path).output();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let out = std::process::Command::new("sha256sum").arg(path).output();
    let out = out.map_err(|e| format!("Couldn't check the download ({e})"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    // certutil: a line of hex (older Windows puts spaces between the pairs);
    // sha256sum: "<hex>  <file>".
    text.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find_map(|w| {
            let joined: String = if w.len() > 2 && w.iter().all(|x| x.len() == 2) { w.concat() } else { w.first()?.to_string() };
            (joined.len() == 64 && joined.chars().all(|c| c.is_ascii_hexdigit())).then(|| joined.to_ascii_lowercase())
        })
        .ok_or_else(|| "Couldn't check the download".to_string())
}

/// Download `url` into `to`, reporting progress.
fn download(agent: &ureq::Agent, url: &str, to: &Path, size: u64, report: &dyn Fn(Step)) -> Result<(), String> {
    let resp = agent.get(url).call().map_err(|e| format!("Couldn't download the update ({e})"))?;
    let total = resp.header("Content-Length").and_then(|s| s.parse().ok()).unwrap_or(size);
    let mut body = resp.into_reader();
    let mut f = std::fs::File::create(to).map_err(|e| format!("Couldn't save the download: {e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| format!("The download stopped ({e})"))?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut f, &buf[..n]).map_err(|e| format!("Couldn't save the download: {e}"))?;
        got += n as u64;
        report(Step::Downloading(got, total));
    }
    if total > 0 && got != total {
        return Err("The download was cut short; try again".into());
    }
    Ok(())
}

/// Unpack the download with the computer's own tar. Windows 10 and 11 come
/// with one (in System32) that also unpacks zip files; it's named in full so
/// another tar on the PATH (Git's, say, which can't) isn't picked instead.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn unpack(archive: &Path, into: &Path) -> std::io::Result<bool> {
    #[cfg(target_os = "windows")]
    let mut tar = {
        use std::os::windows::process::CommandExt;
        let sys = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32").join("tar.exe")).filter(|p| p.is_file());
        let mut c = std::process::Command::new(sys.unwrap_or_else(|| PathBuf::from("tar")));
        c.arg("-xf").creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut tar = {
        let mut c = std::process::Command::new("tar");
        c.arg("-xzf");
        c
    };
    Ok(tar.arg(archive).arg("-C").arg(into).status()?.success())
}

/// The folder an archive unpacked into (it holds one folder).
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn single_folder(dir: &Path) -> Result<PathBuf, String> {
    let dirs: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    match dirs.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err("The update's file isn't laid out as expected".into()),
    }
}

/// Fetch version `v` and put it in place of this copy. Gives the program
/// file to start.
pub fn update_to(v: &str, report: &dyn Fn(Step)) -> Result<PathBuf, String> {
    if !supported() {
        return Err("This copy can't update itself; download the new version from the GitHub page".into());
    }
    let agent = crate::lookup::download_agent()?;
    let release: Value = agent
        .get(&format!("{TAG_URL}{v}"))
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Couldn't find version {v} on GitHub ({e})"))?
        .into_json()
        .map_err(|e| format!("GitHub sent something unreadable ({e})"))?;
    let list = assets(&release);
    let file = list.iter().find(|a| a.name.ends_with(asset_suffix())).ok_or(if cfg!(target_os = "macos") {
        "This release's Mac download isn't ready yet (it's sometimes added a few hours later); try again later"
    } else {
        "This release has no download for this computer"
    })?;
    let sums = list.iter().find(|a| a.name == "SHA256SUMS.txt").ok_or("This release has no checksums to check the download with")?;

    // As the system gave it (on Windows, canonicalising adds a "\\?\" prefix).
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    let bundle = mac::bundle_of(&exe)?;

    let work = std::env::temp_dir().join("disc-harbor").join(format!("update-{v}-{}", crate::library::now_secs()));
    std::fs::create_dir_all(&work).map_err(|e| format!("Couldn't make a temporary folder: {e}"))?;
    let archive = work.join(&file.name);
    download(&agent, &file.url, &archive, file.size, report)?;

    report(Step::Checking);
    let sums_text = agent.get(&sums.url).call().map_err(|e| format!("Couldn't download the checksums ({e})"))?.into_string().map_err(|e| e.to_string())?;
    let want = sum_for(&sums_text, &file.name).ok_or("The checksums don't list this download")?;
    if sha256_of(&archive)? != want {
        return Err("The download doesn't match its checksum, so it wasn't used; try again".into());
    }

    #[cfg(target_os = "macos")]
    {
        report(Step::Unpacking);
        let staged = mac::stage_app(&archive, &work, &bundle)?;
        report(Step::Installing);
        mac::swap(&staged, &bundle)?;
        Ok(exe)
    }
    #[cfg(not(target_os = "macos"))]
    {
        report(Step::Unpacking);
        let unpacked = work.join("unpacked");
        std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
        let ok = unpack(&archive, &unpacked).map_err(|e| format!("Couldn't unpack the update ({e})"))?;
        if !ok {
            return Err("Couldn't unpack the update".into());
        }
        let new = single_folder(&unpacked)?;

        report(Step::Installing);
        let dir = exe.parent().ok_or("Couldn't find this program's folder")?.to_path_buf();
        put_in_place(&new, &exe, &dir)?;
        Ok(exe)
    }
}

/// The Mac's way: the new app comes in a disk image.
#[cfg(target_os = "macos")]
mod mac {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// "…/Disc Harbor.app" from "…/Disc Harbor.app/Contents/MacOS/disc-harbor",
    /// after checking its folder can be written to (Applications can, for
    /// the computer's administrators).
    pub fn bundle_of(exe: &Path) -> Result<PathBuf, String> {
        let bundle = exe
            .ancestors()
            .nth(3)
            .filter(|b| b.extension().is_some_and(|e| e == "app"))
            .ok_or("This copy isn't inside Disc Harbor.app, so it can't update itself; download the new version from the GitHub page")?
            .to_path_buf();
        let parent = bundle.parent().ok_or("Couldn't find the app's folder")?;
        let probe = parent.join(format!(".disc-harbor-update-{}", std::process::id()));
        std::fs::write(&probe, b"").map_err(|_| {
            format!(
                "macOS won't let Disc Harbor change {}: download the new version from the GitHub page and drag it there instead",
                parent.display()
            )
        })?;
        let _ = std::fs::remove_file(&probe);
        Ok(bundle)
    }

    /// Open the disk image (without showing it in Finder), copy the app in
    /// it next to this one, and close the image again. Gives the copy.
    pub fn stage_app(dmg: &Path, work: &Path, bundle: &Path) -> Result<PathBuf, String> {
        let mnt = work.join("image");
        std::fs::create_dir_all(&mnt).map_err(|e| format!("Couldn't make a temporary folder: {e}"))?;
        let attached = Command::new("/usr/bin/hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-noverify", "-quiet", "-mountpoint"])
            .arg(&mnt)
            .arg(dmg)
            .status()
            .map_err(|e| format!("Couldn't open the update's disk image ({e})"))?;
        if !attached.success() {
            return Err("Couldn't open the update's disk image".into());
        }
        let copied = (|| {
            let app = std::fs::read_dir(&mnt)
                .map_err(|e| e.to_string())?
                .flatten()
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == "app") && p.join("Contents/MacOS/disc-harbor").is_file())
                .ok_or("The update doesn't hold Disc Harbor")?;
            let name = bundle.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let staged = bundle.with_file_name(format!(".{name}.new-{}", crate::library::now_secs()));
            // ditto copies an app as it is: signatures, links and all.
            let ok = Command::new("/usr/bin/ditto").arg(&app).arg(&staged).status().map(|s| s.success()).unwrap_or(false);
            if !ok || !staged.join("Contents/MacOS/disc-harbor").is_file() {
                let _ = std::fs::remove_dir_all(&staged);
                return Err("Couldn't copy the new version next to this one".to_string());
            }
            Ok(staged)
        })();
        let detached = Command::new("/usr/bin/hdiutil").args(["detach", "-quiet"]).arg(&mnt).status().map(|s| s.success()).unwrap_or(false);
        if !detached {
            let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&mnt).status();
        }
        copied
    }

    /// Put the new app where this one is (this one is moved aside first,
    /// and put back if that fails), then throw the old one away.
    pub fn swap(staged: &Path, bundle: &Path) -> Result<(), String> {
        let name = bundle.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let aside = bundle.with_file_name(format!(".{name}.old-{}", crate::library::now_secs()));
        if let Err(e) = std::fs::rename(bundle, &aside) {
            let _ = std::fs::remove_dir_all(staged);
            return Err(format!("Couldn't move the old version aside: {e}"));
        }
        if let Err(e) = std::fs::rename(staged, bundle) {
            let _ = std::fs::rename(&aside, bundle);
            let _ = std::fs::remove_dir_all(staged);
            return Err(format!("Couldn't put the new version in place: {e}"));
        }
        // The running copy keeps what it has open; the files can go.
        let _ = std::fs::remove_dir_all(&aside);
        Ok(())
    }

    /// Start the app again through macOS (as a new copy, as this one is
    /// still closing).
    pub fn start(bundle: &Path, from_version: &str) -> Result<(), String> {
        Command::new("/usr/bin/open")
            .arg("-n")
            .arg(bundle)
            .args(["--args", "--updated-from", from_version])
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Updated, but couldn't start the new version ({e}); open Disc Harbor again"))
    }
}

/// Windows: "Disc Harbor.exe" (or however this copy is named), the Hi-MD
/// writer, the Read me and the licences.
#[cfg(target_os = "windows")]
fn put_in_place(new: &Path, exe: &Path, dir: &Path) -> Result<(), String> {
    let main = new.join(format!("{}.exe", crate::install::NAME));
    if !main.is_file() {
        return Err("The update doesn't hold Disc Harbor".into());
    }
    replace(&main, exe)?;
    let helper = crate::himd_write::HELPER_FILE;
    if new.join(helper).is_file() {
        replace(&new.join(helper), &dir.join(helper))?;
    }
    // The rest only matters in a folder of its own (not when run from elsewhere).
    for name in ["Read me.txt"] {
        if new.join(name).is_file() && dir.join(name).is_file() {
            let _ = std::fs::copy(new.join(name), dir.join(name));
        }
    }
    if new.join("Licences").is_dir() && dir.join("Licences").is_dir() {
        copy_tree(&new.join("Licences"), &dir.join("Licences"));
    }
    Ok(())
}

/// Linux: the program, the Hi-MD writer and atracdenc (the encoder only if
/// Disc Harbor put it there; one the person installed is left alone).
#[cfg(not(target_os = "windows"))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn put_in_place(new: &Path, exe: &Path, dir: &Path) -> Result<(), String> {
    let main = new.join("disc-harbor");
    if !main.is_file() {
        return Err("The update doesn't hold Disc Harbor".into());
    }
    replace(&main, exe)?;
    let helper = crate::himd_write::HELPER_FILE;
    if new.join(helper).is_file() {
        replace(&new.join(helper), &dir.join(helper))?;
    }
    let enc = dir.join("atracdenc");
    let mark = dir.join(".atracdenc-from-disc-harbor");
    if new.join("atracdenc").is_file() && (!enc.exists() || mark.exists()) {
        replace(&new.join("atracdenc"), &enc)?;
        let _ = std::fs::write(&mark, b"");
    }
    Ok(())
}

/// Put `from` at `to`, even while `to` is running.
#[cfg(target_os = "windows")]
fn replace(from: &Path, to: &Path) -> Result<(), String> {
    let dir = to.parent().ok_or("Couldn't find the program's folder")?;
    let stem = to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let part = dir.join(format!("{stem}.exe.part"));
    std::fs::copy(from, &part).map_err(|e| format!("Couldn't copy the new version: {e}"))?;
    if to.exists() {
        let aside = dir.join(format!("{stem}.old-{}.exe", crate::library::now_secs()));
        std::fs::rename(to, &aside).map_err(|e| format!("Couldn't move the old version aside: {e}"))?;
        if let Err(e) = std::fs::rename(&part, to) {
            // Put the old one back, so this copy still starts.
            let _ = std::fs::rename(&aside, to);
            return Err(format!("Couldn't put the new version in place: {e}"));
        }
        return Ok(());
    }
    std::fs::rename(&part, to).map_err(|e| format!("Couldn't put the new version in place: {e}"))
}

#[cfg(not(target_os = "windows"))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let dir = to.parent().ok_or("Couldn't find the program's folder")?;
    let name = to.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let part = dir.join(format!(".{name}.part"));
    std::fs::copy(from, &part).map_err(|e| format!("Couldn't copy the new version: {e}"))?;
    let _ = std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755));
    std::fs::rename(&part, to).map_err(|e| format!("Couldn't put the new version in place: {e}"))
}

#[cfg(target_os = "windows")]
fn copy_tree(from: &Path, to: &Path) {
    let Ok(rd) = std::fs::read_dir(from) else { return };
    let _ = std::fs::create_dir_all(to);
    for e in rd.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_tree(&src, &dst);
        } else {
            let _ = std::fs::copy(&src, &dst);
        }
    }
}

/// Start the new copy (it tidies the old one away), so this one can close.
pub fn start(exe: &Path, from_version: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Some(bundle) = exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app")) {
        return mac::start(bundle, from_version);
    }
    std::process::Command::new(exe)
        .arg("--updated-from")
        .arg(from_version)
        .current_dir(exe.parent().unwrap_or(exe))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Updated, but couldn't start the new version ({e}); open Disc Harbor again"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_checksums() {
        let sums = "\
60758398ffe664e3adcda31a41364de31da6778c8bc30cd6afb5db68dcd79db3  DiscHarbor-0.1.4-windows-x64.zip
14c2b36d10c57dfe9031f80d76c7a8a36f15badcde53ce0d69d0571a78cb9908  disc-harbor-0.1.4-linux-x86_64.tar.gz
";
        assert_eq!(sum_for(sums, "disc-harbor-0.1.4-linux-x86_64.tar.gz").as_deref(), Some("14c2b36d10c57dfe9031f80d76c7a8a36f15badcde53ce0d69d0571a78cb9908"));
        assert_eq!(sum_for(sums, "other.zip"), None);
    }

    #[test]
    fn finds_this_computers_download() {
        let v = serde_json::json!({"assets": [
            {"name": "DiscHarbor-0.1.4-windows-x64.zip", "browser_download_url": "https://x/w.zip", "size": 10},
            {"name": "disc-harbor-0.1.4-linux-x86_64.tar.gz", "browser_download_url": "https://x/l.tgz", "size": 20},
            {"name": "DiscHarbor-0.1.4-macos.dmg", "browser_download_url": "https://x/m.dmg", "size": 30},
            {"name": "SHA256SUMS.txt", "browser_download_url": "https://x/s.txt", "size": 1}
        ]});
        let a = assets(&v);
        assert_eq!(a.len(), 4);
        let mine = a.iter().find(|x| x.name.ends_with(asset_suffix())).unwrap();
        assert!(mine.url.starts_with("https://x/"));
    }

    /// A Mac app run from the download or the disk image can't replace itself.
    #[test]
    fn a_mac_app_run_from_the_download_is_read_only() {
        let translocated = Path::new("/private/var/folders/x/T/AppTranslocation/ABC/d/Disc Harbor.app/Contents/MacOS/disc-harbor");
        let image = Path::new("/Volumes/Disc Harbor 0.1.13/Disc Harbor.app/Contents/MacOS/disc-harbor");
        let installed = Path::new("/Applications/Disc Harbor.app/Contents/MacOS/disc-harbor");
        let mac = cfg!(target_os = "macos");
        assert_eq!(mac_read_only(translocated), mac);
        assert_eq!(mac_read_only(image), mac);
        assert!(!mac_read_only(installed));
    }

    /// The computer's own checksum tool gives the known SHA-256 of "abc".
    #[test]
    fn checks_a_file_with_the_systems_tool() {
        let p = std::env::temp_dir().join(format!("dh-sha-{}.txt", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        let got = sha256_of(&p);
        let _ = std::fs::remove_file(&p);
        assert_eq!(got.unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// Unpacks a real release with the system's tar (run with --ignored; downloads ~15 MB).
    #[test]
    #[ignore]
    fn unpacks_a_real_release() {
        let release: Value = crate::lookup::download_agent()
            .unwrap()
            .get(&format!("{TAG_URL}0.1.4"))
            .call()
            .unwrap()
            .into_json()
            .unwrap();
        let list = assets(&release);
        let file = list.iter().find(|a| a.name.ends_with(asset_suffix())).unwrap();
        let work = std::env::temp_dir().join(format!("dh-update-test-{}", std::process::id()));
        std::fs::create_dir_all(work.join("unpacked")).unwrap();
        let archive = work.join(&file.name);
        download(&crate::lookup::download_agent().unwrap(), &file.url, &archive, file.size, &|_| {}).unwrap();
        let sums = list.iter().find(|a| a.name == "SHA256SUMS.txt").unwrap();
        let text = crate::lookup::download_agent().unwrap().get(&sums.url).call().unwrap().into_string().unwrap();
        assert_eq!(sha256_of(&archive).unwrap(), sum_for(&text, &file.name).unwrap());
        assert!(unpack(&archive, &work.join("unpacked")).unwrap());
        let new = single_folder(&work.join("unpacked")).unwrap();
        let main = if cfg!(target_os = "windows") { new.join("Disc Harbor.exe") } else { new.join("disc-harbor") };
        assert!(main.is_file(), "{}", main.display());
        eprintln!("unpacked into {}", new.display());
    }
}
