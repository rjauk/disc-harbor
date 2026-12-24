//! Putting Disc Harbor on a computer, and taking it off again.
//!
//! The app is one program file. Run from anywhere (a download, a USB
//! stick), it offers to install itself for the person using the computer:
//! it copies itself to their own programs folder
//! (%LOCALAPPDATA%\Programs\Disc Harbor), adds a Start menu entry (and,
//! if asked, a desktop one) and lists itself under Windows Settings ›
//! Apps, from where it can be uninstalled. No administrator rights are
//! needed. Uninstalling leaves the music alone, and keeps the settings and
//! saved library unless asked to forget them.

use std::path::{Path, PathBuf};

/// The program's name once installed, and in shortcuts.
pub const NAME: &str = "Disc Harbor";
/// Its key under Windows' list of installed apps.
#[cfg(target_os = "windows")]
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DiscHarbor";

/// Where it's installed: the person's own programs folder.
pub fn install_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("Programs").join(NAME))
}

/// The installed program file.
pub fn installed_exe() -> Option<PathBuf> {
    install_dir().map(|d| d.join(format!("{NAME}.exe")))
}

/// The Start menu entry.
fn start_menu_link() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{NAME}.lnk")))
}

/// The desktop shortcut.
fn desktop_link() -> Option<PathBuf> {
    dirs::desktop_dir().map(|d| d.join(format!("{NAME}.lnk")))
}

/// Where this copy runs from, as the computer sees it.
fn this_exe() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|p| p.canonicalize().unwrap_or(p))
}

fn same_file(a: &Path, b: &Path) -> bool {
    let c = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().to_lowercase();
    c(a) == c(b)
}

/// This is the installed copy.
pub fn running_installed() -> bool {
    match (this_exe(), installed_exe()) {
        (Some(a), Some(b)) => same_file(&a, &b),
        _ => false,
    }
}

/// An installed copy is on this computer.
pub fn is_installed() -> bool {
    installed_exe().is_some_and(|p| p.is_file())
}

/// A copy being built and tried out (in a "target" folder), which
/// shouldn't nag about installing.
pub fn is_build_copy(exe: &Path) -> bool {
    let parts: Vec<String> = exe.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
    parts.windows(2).any(|w| w[0] == "target" && (w[1] == "debug" || w[1] == "release"))
}

/// Offer to install: on Windows, run from somewhere else than the
/// installed copy, and not a copy being built.
pub fn worth_offering() -> bool {
    cfg!(target_os = "windows") && !running_installed() && this_exe().is_some_and(|p| !is_build_copy(&p))
}

/// The LP2/LP4 encoder (a 32-bit program) needs Microsoft's Visual C++
/// runtime, which most computers have but a new one may not.
pub fn encoder_runtime_missing() -> bool {
    #[cfg(target_os = "windows")]
    {
        let Some(win) = std::env::var_os("SystemRoot").map(PathBuf::from) else { return false };
        // 32-bit system files live in SysWOW64 on 64-bit Windows.
        let dir = if win.join("SysWOW64").is_dir() { win.join("SysWOW64") } else { win.join("System32") };
        !(dir.join("msvcp140.dll").is_file() && dir.join("vcruntime140.dll").is_file())
    }
    #[cfg(not(target_os = "windows"))]
    false
}

/// Microsoft's download of that runtime (32-bit, as the encoder is).
pub const RUNTIME_URL: &str = "https://aka.ms/vs/17/release/vc_redist.x86.exe";

/// Install this copy (or update the installed one with it). `desktop`:
/// also a desktop shortcut. Gives the installed program file.
#[cfg(target_os = "windows")]
pub fn install(desktop: bool) -> Result<PathBuf, String> {
    let from = this_exe().ok_or("Couldn't find this program file")?;
    let dir = install_dir().ok_or("Couldn't find your programs folder")?;
    let exe = installed_exe().ok_or("Couldn't find your programs folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make the folder {}: {e}", dir.display()))?;
    if !same_file(&from, &exe) {
        copy_over(&from, &exe, NAME)?;
        // The Hi-MD writer is a separate program that goes alongside.
        let helper = crate::himd_write::HELPER_FILE;
        if let Some(h) = from.parent().map(|d| d.join(helper)).filter(|p| p.is_file()) {
            copy_over(&h, &dir.join(helper), "disc-harbor-himd")?;
        }
    }
    let mut links = vec![start_menu_link().ok_or("Couldn't find the Start menu")?];
    if desktop {
        links.extend(desktop_link());
    }
    for l in &links {
        make_shortcut(l, &exe)?;
    }
    register(&exe, &dir)?;
    Ok(exe)
}

/// Copy a program file into the install folder. An older copy that's open
/// can't be written over, but it can be moved aside; it's tidied away next time.
#[cfg(target_os = "windows")]
fn copy_over(from: &Path, to: &Path, stem: &str) -> Result<(), String> {
    let dir = to.parent().ok_or("Couldn't find the install folder")?;
    if to.exists() {
        let aside = dir.join(format!("{stem}.old-{}.exe", crate::library::now_secs()));
        std::fs::rename(to, &aside).map_err(|e| format!("Couldn't replace the installed copy: {e}"))?;
    }
    let part = dir.join(format!("{stem}.exe.part"));
    std::fs::copy(from, &part).map_err(|e| format!("Couldn't copy the program: {e}"))?;
    std::fs::rename(&part, to).map_err(|e| format!("Couldn't copy the program: {e}"))
}

/// Tidy what an update left: older copies moved aside while open, in the
/// installed folder and in this copy's own folder.
pub fn tidy_old_copies() {
    let mut dirs: Vec<PathBuf> = install_dir().into_iter().collect();
    dirs.extend(this_exe().and_then(|p| p.parent().map(Path::to_path_buf)));
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let ours = [NAME, "disc-harbor", "disc-harbor-himd"].iter().any(|s| n.starts_with(&format!("{s}.old-")));
            if ours && n.ends_with(".exe") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// Windows' list of apps: show this (updated) copy's version.
pub fn refresh_registration() {
    #[cfg(target_os = "windows")]
    if let (Some(exe), Some(dir)) = (installed_exe(), install_dir()) {
        let _ = register(&exe, &dir);
    }
}

/// A Windows shortcut at `link` to `exe` (made by Windows' own scripting
/// host, given the paths by name so nothing needs quoting).
#[cfg(target_os = "windows")]
fn make_shortcut(link: &Path, exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    if let Some(d) = link.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let script = "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:DH_LINK);\
                  $s.TargetPath=$env:DH_EXE;$s.WorkingDirectory=$env:DH_DIR;\
                  $s.IconLocation=$env:DH_EXE+',0';$s.Description='MiniDisc music manager';$s.Save()";
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("DH_LINK", link)
        .env("DH_EXE", exe)
        .env("DH_DIR", exe.parent().unwrap_or(exe))
        .creation_flags(0x0800_0000) // no console window
        .output()
        .map_err(|e| format!("Couldn't make the shortcut: {e}"))?;
    if !out.status.success() || !link.is_file() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Couldn't make the shortcut {}: {}", link.display(), err.lines().next().unwrap_or("").trim()));
    }
    Ok(())
}

/// What Windows Settings › Apps shows for it, and how it's uninstalled.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn uninstall_values(exe: &Path, dir: &Path) -> Vec<(&'static str, Value)> {
    let size_kb = std::fs::metadata(exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    vec![
        ("DisplayName", Value::Text(NAME.to_string())),
        ("DisplayVersion", Value::Text(env!("CARGO_PKG_VERSION").to_string())),
        ("Publisher", Value::Text(NAME.to_string())),
        ("Comments", Value::Text("MiniDisc music manager".to_string())),
        ("DisplayIcon", Value::Text(format!("{},0", exe.display()))),
        ("InstallLocation", Value::Text(dir.display().to_string())),
        ("UninstallString", Value::Text(format!("\"{}\" --uninstall", exe.display()))),
        ("NoModify", Value::Number(1)),
        ("NoRepair", Value::Number(1)),
        ("EstimatedSize", Value::Number(size_kb)),
    ]
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum Value {
    Text(String),
    Number(u32),
}

#[cfg(target_os = "windows")]
fn register(exe: &Path, dir: &Path) -> Result<(), String> {
    reg::write(UNINSTALL_KEY, &uninstall_values(exe, dir)).map_err(|e| format!("Couldn't add it to Windows' list of apps (error {e})"))
}

/// Uninstall, as asked from Windows Settings › Apps (or the app's own
/// Settings): asks first, then removes the shortcuts, the entry in the
/// list of apps and, once this copy has closed, its folder. Gives the
/// exit code.
#[cfg(target_os = "windows")]
pub fn uninstall_main() -> i32 {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    let ask = |text: &str| {
        MessageDialog::new().set_title(format!("Uninstall {NAME}")).set_description(text).set_buttons(MessageButtons::YesNo).set_level(MessageLevel::Info).show()
            == MessageDialogResult::Yes
    };
    if !ask(&format!("Remove {NAME} from this computer?\n\nYour music and its files are not touched.")) {
        return 1;
    }
    let forget = ask(
        "Also forget your settings and the saved list of your music?\n\nChoose No to keep them, so they're there if you install it again.",
    );
    for l in [start_menu_link(), desktop_link()].into_iter().flatten() {
        let _ = std::fs::remove_file(l);
    }
    let _ = reg::delete(UNINSTALL_KEY);
    if forget {
        for d in [dirs::config_dir(), dirs::data_local_dir()].into_iter().flatten() {
            let _ = std::fs::remove_dir_all(d.join("DiscHarbor"));
        }
    }
    MessageDialog::new().set_title(format!("Uninstall {NAME}")).set_description(format!("{NAME} has been removed.")).set_buttons(MessageButtons::Ok).show();
    // The folder goes once this copy has closed (a running program can't
    // delete itself), by a hidden command that waits a moment first.
    if let Some(dir) = install_dir().filter(|d| d.is_dir()) {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd")
            .raw_arg(format!("/d /c ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display()))
            .current_dir(std::env::temp_dir())
            .creation_flags(0x0800_0000)
            .spawn();
    }
    0
}

#[cfg(not(target_os = "windows"))]
pub fn install(_desktop: bool) -> Result<PathBuf, String> {
    Err("Installing is only needed on Windows".into())
}

/// Open a web page in the person's browser.
pub fn open_web(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// Start the installed copy.
pub fn open_installed() -> Result<(), String> {
    let exe = installed_exe().filter(|p| p.is_file()).ok_or("It isn't installed")?;
    std::process::Command::new(&exe).current_dir(exe.parent().unwrap_or(&exe)).spawn().map(|_| ()).map_err(|e| format!("Couldn't start it: {e}"))
}

/// Start the installed copy's uninstaller.
pub fn start_uninstall() -> Result<(), String> {
    let exe = installed_exe().filter(|p| p.is_file()).ok_or("It isn't installed")?;
    // From the temp folder, so the program's own folder isn't held open.
    std::process::Command::new(&exe).arg("--uninstall").current_dir(std::env::temp_dir()).spawn().map(|_| ()).map_err(|e| format!("Couldn't start the uninstaller: {e}"))
}

/// The few registry calls needed, under HKEY_CURRENT_USER.
#[cfg(target_os = "windows")]
mod reg {
    use super::Value;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Make `key` and set its values; the error is Windows' number.
    pub fn write(key: &str, values: &[(&str, Value)]) -> Result<(), u32> {
        let mut h: HKEY = std::ptr::null_mut();
        let k = wide(key);
        // SAFETY: valid null-terminated strings and out-pointers; the key is closed below.
        let r = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, k.as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, std::ptr::null(), &mut h, std::ptr::null_mut()) };
        if r != 0 {
            return Err(r);
        }
        let mut result = Ok(());
        for (name, v) in values {
            let n = wide(name);
            let r = match v {
                Value::Text(s) => {
                    let w = wide(s);
                    // SAFETY: the data pointer and its length in bytes (with the end mark).
                    unsafe { RegSetValueExW(h, n.as_ptr(), 0, REG_SZ, w.as_ptr() as *const u8, (w.len() * 2) as u32) }
                }
                Value::Number(x) => {
                    let b = x.to_le_bytes();
                    // SAFETY: four bytes for a DWORD.
                    unsafe { RegSetValueExW(h, n.as_ptr(), 0, REG_DWORD, b.as_ptr(), 4) }
                }
            };
            if r != 0 {
                result = Err(r);
                break;
            }
        }
        // SAFETY: opened above.
        unsafe { RegCloseKey(h) };
        result
    }

    /// Remove `key` and everything under it.
    pub fn delete(key: &str) -> Result<(), u32> {
        let k = wide(key);
        // SAFETY: a valid null-terminated string.
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
        if r == 0 { Ok(()) } else { Err(r) }
    }

    /// A text value of `key` (for the tests).
    #[cfg(test)]
    pub fn read_text(key: &str, name: &str) -> Option<String> {
        use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
        let (k, n) = (wide(key), wide(name));
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: the buffer and its size in bytes.
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut len) };
        (r == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn copies_being_built_are_told_apart() {
        assert!(is_build_copy(Path::new(r"D:\Minidisc Sonic Craft\app\target\debug\disc-harbor.exe")));
        assert!(is_build_copy(Path::new(r"D:\x\target\release\disc-harbor.exe")));
        assert!(!is_build_copy(Path::new(r"C:\Users\Someone\Downloads\Disc Harbor.exe")));
        assert!(!is_build_copy(Path::new(r"E:\target practice\Disc Harbor.exe")));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn the_list_of_apps_knows_how_to_uninstall_it() {
        let exe = Path::new(r"C:\Users\Someone\AppData\Local\Programs\Disc Harbor\Disc Harbor.exe");
        let v = uninstall_values(exe, exe.parent().unwrap());
        let text = |k: &str| v.iter().find(|(n, _)| *n == k).and_then(|(_, v)| if let Value::Text(s) = v { Some(s.clone()) } else { None });
        assert_eq!(text("DisplayName").as_deref(), Some("Disc Harbor"));
        assert_eq!(text("UninstallString").unwrap(), "\"C:\\Users\\Someone\\AppData\\Local\\Programs\\Disc Harbor\\Disc Harbor.exe\" --uninstall");
        assert!(install_dir().unwrap().ends_with(r"Programs\Disc Harbor"));
        assert!(installed_exe().unwrap().ends_with(r"Disc Harbor\Disc Harbor.exe"));
    }

    /// Writes a key of its own and removes it again.
    #[cfg(target_os = "windows")]
    #[test]
    fn registry_values_are_written_and_removed() {
        let key = r"Software\DiscHarbor-test-install";
        reg::write(key, &[("DisplayName", Value::Text("Disc Harbör".into())), ("NoModify", Value::Number(1))]).unwrap();
        assert_eq!(reg::read_text(key, "DisplayName").as_deref(), Some("Disc Harbör"));
        reg::delete(key).unwrap();
        assert_eq!(reg::read_text(key, "DisplayName"), None);
    }
}
