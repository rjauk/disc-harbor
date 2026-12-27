//! Music folders on a NAS or another computer, added by their network
//! address instead of through the folder picker.
//!
//! Windows opens "\\nas\music" itself (connecting with a user name and
//! password first if the share asks for them). On Linux the share is
//! connected the way the file manager does it (GVFS, with `gio mount`),
//! which also makes it an ordinary folder (under /run/user/<id>/gvfs/), so
//! Disc Harbor reads it like any other. Addresses may be typed as
//! smb://nas/music, \\nas\music or //nas/music; on Linux also nfs://,
//! sftp:// and the other kinds the file manager can open, or the folder a
//! share is already mounted on (/mnt/nas/music).

use std::path::PathBuf;

/// A network address, taken apart.
#[derive(Clone, Debug, PartialEq)]
pub enum Address {
    /// A folder on this computer (perhaps where a share is mounted).
    Local(PathBuf),
    /// A Windows / Samba share: host, share, folders inside it.
    Smb { host: String, share: String, rest: Vec<String> },
    /// Another kind of address the desktop can open (nfs://, sftp://...).
    Uri(String),
}

impl Address {
    /// How it is shown and remembered: \\nas\music\Albums on Windows,
    /// smb://nas/music/Albums elsewhere.
    pub fn tidy(&self) -> String {
        match self {
            Address::Local(p) => p.display().to_string(),
            Address::Smb { host, share, rest } => {
                if cfg!(windows) {
                    let mut s = format!("\\\\{host}\\{share}");
                    for r in rest {
                        s.push('\\');
                        s.push_str(r);
                    }
                    s
                } else {
                    let mut s = format!("smb://{host}/{share}");
                    for r in rest {
                        s.push('/');
                        s.push_str(r);
                    }
                    s
                }
            }
            Address::Uri(u) => u.clone(),
        }
    }
}

/// Read what was typed.
pub fn parse(text: &str) -> Result<Address, String> {
    let t = text.trim().trim_matches(['"', '\'']).trim();
    if t.is_empty() {
        return Err("Type the network folder's address, e.g. smb://nas/music or \\\\nas\\music".into());
    }
    let lower = t.to_lowercase();
    let smb_body = if lower.starts_with("smb://") || lower.starts_with("cifs://") {
        Some(&t[t.find("://").unwrap_or(0) + 3..])
    } else if t.starts_with("\\\\") || t.starts_with("//") {
        Some(&t[2..])
    } else {
        None
    };
    if let Some(body) = smb_body {
        let parts: Vec<String> = body.split(['/', '\\']).filter(|p| !p.is_empty()).map(|p| p.to_string()).collect();
        // A user name typed in front of the host ("rob@nas") is kept out of the host.
        let host = parts.first().map(|h| h.rsplit('@').next().unwrap_or(h).to_string()).unwrap_or_default();
        if host.is_empty() {
            return Err("The address needs the NAS's name or IP address, e.g. smb://nas/music".into());
        }
        let Some(share) = parts.get(1).cloned() else {
            return Err(format!("The address needs the shared folder's name too, e.g. smb://{host}/music"));
        };
        return Ok(Address::Smb { host, share, rest: parts[2..].to_vec() });
    }
    if let Some(i) = t.find("://") {
        let scheme = &lower[..i];
        if scheme == "file" {
            return Ok(Address::Local(PathBuf::from(&t[i + 3..])));
        }
        if ["nfs", "sftp", "ssh", "ftp", "ftps", "dav", "davs", "afp", "webdav", "webdavs"].contains(&scheme) {
            return Ok(Address::Uri(t.to_string()));
        }
        return Err(format!("Disc Harbor can't open {scheme}:// addresses; use smb://, nfs:// or a folder"));
    }
    let p = PathBuf::from(t);
    if p.is_absolute() {
        return Ok(Address::Local(p));
    }
    // "nas/music" or "nas\music": taken as a share.
    if t.contains(['/', '\\']) && !t.starts_with('.') {
        return parse(&format!("//{t}"));
    }
    Err("That doesn't look like a network address: try smb://nas/music or \\\\nas\\music".into())
}

/// Can the folder be opened?
fn readable(p: &std::path::Path) -> Result<(), std::io::Error> {
    std::fs::read_dir(p).map(|_| ())
}

/// Connect to `address` (with `user` and `password` if the share asks for
/// them; both may be empty) and give back the tidied address and the folder
/// it opens as. Takes a while: run it away from the window.
pub fn connect(address: &str, user: &str, password: &str) -> Result<(String, PathBuf), String> {
    let a = parse(address)?;
    let tidy = a.tidy();
    if let Address::Local(p) = &a {
        readable(p).map_err(|e| format!("Couldn't open {} ({e})", p.display()))?;
        return Ok((tidy, p.clone()));
    }
    crate::activity::info("Network folder", format!("Connecting to {tidy}{}", if user.trim().is_empty() { "" } else { " (with a user name and password)" }));
    let timer = crate::activity::Timer::start();
    match sys::connect(&a, user.trim(), password) {
        Ok(path) => {
            crate::activity::info("Network folder", format!("Connected to {tidy} as {} ({})", path.display(), timer.took()));
            Ok((tidy, path))
        }
        Err(e) => {
            crate::activity::warn("Network folder", format!("Couldn't connect to {tidy} ({}): {e}", timer.took()));
            Err(e)
        }
    }
}

/// Connect again the network folders that aren't there (after a restart),
/// so a rescan finds them. Ones that need a password nobody saved stay
/// unconnected (the rescan keeps their tracks and says so).
pub fn reconnect_all(list: &[crate::library::NetFolder]) {
    for n in list {
        if readable(&n.path).is_ok() {
            continue;
        }
        if let Ok(a) = parse(&n.address) {
            if !matches!(a, Address::Local(_)) {
                crate::activity::info("Network folder", format!("{} isn't there: connecting to {} again", n.path.display(), n.address));
                match sys::connect(&a, "", "") {
                    Ok(p) => crate::activity::info("Network folder", format!("Connected again as {}", p.display())),
                    Err(e) => crate::activity::warn("Network folder", format!("Couldn't connect again: {e}")),
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------

#[cfg(windows)]
mod sys {
    use super::*;

    pub fn connect(a: &Address, user: &str, password: &str) -> Result<PathBuf, String> {
        let Address::Smb { host, share, .. } = a else {
            return Err("Windows opens shared folders (\\\\nas\\music); for other kinds of address, connect them in File Explorer first".into());
        };
        let root = format!("\\\\{host}\\{share}");
        let path = PathBuf::from(a.tidy());
        if !user.is_empty() {
            add_connection(&root, user, password)?;
        }
        match readable(&path) {
            Ok(()) => Ok(path),
            // Access denied / wrong password / not logged on.
            Err(e) if matches!(e.raw_os_error(), Some(5) | Some(86) | Some(1244) | Some(1326)) => Err(if user.is_empty() {
                format!("{root} needs a user name and password: fill them in and press Connect again")
            } else {
                format!("{root} didn't accept that user name and password")
            }),
            Err(e) if matches!(e.raw_os_error(), Some(53) | Some(67)) => Err(format!("Couldn't find {host} or its shared folder \"{share}\" on the network (is it switched on, and is the name right?)")),
            Err(e) => Err(format!("Couldn't open {} ({e})", path.display())),
        }
    }

    /// Log on to the share for this session (like "net use").
    fn add_connection(root: &str, user: &str, password: &str) -> Result<(), String> {
        use windows_sys::Win32::NetworkManagement::WNet::{WNetAddConnection2W, NETRESOURCEW, RESOURCETYPE_DISK};
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
        let mut remote = wide(root);
        let (user_w, pass_w) = (wide(user), wide(password));
        let res = NETRESOURCEW {
            dwScope: 0,
            dwType: RESOURCETYPE_DISK,
            dwDisplayType: 0,
            dwUsage: 0,
            lpLocalName: std::ptr::null_mut(),
            lpRemoteName: remote.as_mut_ptr(),
            lpComment: std::ptr::null_mut(),
            lpProvider: std::ptr::null_mut(),
        };
        let r = unsafe { WNetAddConnection2W(&res, pass_w.as_ptr(), user_w.as_ptr(), 0) };
        match r {
            0 => Ok(()),
            // Already connected (perhaps as someone else): carry on.
            85 | 1219 => Ok(()),
            5 | 86 | 1326 => Err(format!("{root} didn't accept that user name and password")),
            53 | 67 => Err(format!("Couldn't find {root} on the network (is it switched on, and is the name right?)")),
            e => Err(format!("Couldn't connect to {root} ({})", std::io::Error::from_raw_os_error(e as i32))),
        }
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    /// The address as the desktop's file layer (GVFS) takes it.
    fn uri(a: &Address) -> String {
        match a {
            Address::Smb { host, share, rest } => {
                let mut s = format!("smb://{host}/{share}");
                for r in rest {
                    s.push('/');
                    s.push_str(r);
                }
                s
            }
            Address::Uri(u) => u.clone(),
            Address::Local(p) => format!("file://{}", p.display()),
        }
    }

    fn has_gio() -> bool {
        Command::new("gio").arg("version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    /// Where an address that is connected can be read as a folder.
    fn local_path(a: &Address, user: &str) -> Option<PathBuf> {
        let out = Command::new("gio").args(["info", &uri(a)]).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok();
        if let Some(o) = out.filter(|o| o.status.success()) {
            let text = String::from_utf8_lossy(&o.stdout);
            if let Some(p) = text.lines().find_map(|l| l.trim().strip_prefix("local path:")) {
                let p = PathBuf::from(p.trim());
                if readable(&p).is_ok() {
                    return Some(p);
                }
            }
        }
        // How GVFS names a connected share, if `gio info` didn't say.
        if let Address::Smb { host, share, rest } = a {
            let run = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })));
            let mut names = vec![format!("smb-share:server={},share={}", host.to_lowercase(), share.to_lowercase())];
            if !user.is_empty() {
                names.insert(0, format!("smb-share:server={},share={},user={}", host.to_lowercase(), share.to_lowercase(), user));
            }
            for n in names {
                let mut p = run.join("gvfs").join(n);
                for r in rest {
                    p.push(r);
                }
                if readable(&p).is_ok() {
                    return Some(p);
                }
            }
        }
        None
    }

    pub fn connect(a: &Address, user: &str, password: &str) -> Result<PathBuf, String> {
        if !has_gio() {
            return Err("This computer can't connect to network folders by itself (the \"gio\" tool isn't installed): mount the share in your file manager or in /etc/fstab, then type the folder it's mounted on".into());
        }
        if let Some(p) = local_path(a, user) {
            return Ok(p);
        }
        mount(a, user, password)?;
        local_path(a, user).ok_or_else(|| {
            "The share connected, but it can't be opened as a folder: check that the \"gvfs-fuse\" package is installed, or mount it in /etc/fstab and type the folder it's mounted on".to_string()
        })
    }

    /// `gio mount`, answering its questions (user, domain, password) from
    /// what was typed. Without a user name it tries as a guest.
    fn mount(a: &Address, user: &str, password: &str) -> Result<(), String> {
        let mut cmd = Command::new("gio");
        cmd.arg("mount");
        if user.is_empty() {
            cmd.arg("-a");
        }
        let mut child = cmd
            .arg(uri(a))
            .env("LC_ALL", "C")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start gio ({e})"))?;
        let mut stdin = child.stdin.take();
        let mut stdout = child.stdout.take().ok_or("gio gave no answer")?;
        let mut stderr = child.stderr.take();
        let err_text = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(e) = stderr.as_mut() {
                let _ = e.read_to_string(&mut s);
            }
            s
        });
        // A NAS that never answers: give up after a minute.
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let (done, pid) = (done.clone(), child.id() as libc::pid_t);
            std::thread::spawn(move || {
                for _ in 0..600 {
                    if done.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                unsafe { libc::kill(pid, libc::SIGKILL) };
            });
        }
        // Answer the questions as they come.
        let (domain, user_only) = match user.split_once(['\\', ';']) {
            Some((d, u)) => (d.to_string(), u.to_string()),
            None => (String::new(), user.to_string()),
        };
        let started = std::time::Instant::now();
        let mut seen = String::new();
        let mut passwords = 0;
        let mut asked_without_answer = false;
        let mut buf = [0u8; 256];
        loop {
            let n = match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
            // A question ends with ": " and waits.
            while let Some(i) = seen.find(": ") {
                let q = seen[..i].rsplit('\n').next().unwrap_or("").trim().to_lowercase();
                seen.drain(..i + 2);
                let answer = if q.starts_with("user") {
                    if user_only.is_empty() {
                        asked_without_answer = true;
                    }
                    Some(user_only.clone())
                } else if q.starts_with("domain") {
                    Some(domain.clone())
                } else if q.starts_with("password") {
                    passwords += 1;
                    if password.is_empty() {
                        asked_without_answer = true;
                    }
                    Some(password.to_string())
                } else {
                    None
                };
                // Asked again: the answers were wrong; don't loop forever.
                if asked_without_answer || passwords > 1 {
                    let _ = child.kill();
                    break;
                }
                if let (Some(ans), Some(w)) = (answer, stdin.as_mut()) {
                    let _ = writeln!(w, "{ans}");
                    let _ = w.flush();
                }
            }
            if started.elapsed().as_secs() > 60 {
                let _ = child.kill();
                break;
            }
        }
        drop(stdin);
        let status = child.wait().map_err(|e| e.to_string());
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        let status = status?;
        if started.elapsed().as_secs() >= 59 && !status.success() {
            return Err(format!("{} didn't answer within a minute (is it switched on, and is the name right?)", a.tidy()));
        }
        let err = err_text.join().unwrap_or_default();
        if status.success() {
            return Ok(());
        }
        let err_l = err.to_lowercase();
        if asked_without_answer || (user.is_empty() && (err_l.contains("password") || err_l.contains("denied") || err_l.contains("anonymous"))) {
            return Err("This share needs a user name and password: fill them in and press Connect again".into());
        }
        if passwords > 1 || err_l.contains("password") || err_l.contains("denied") || err_l.contains("logon") {
            return Err("The share didn't accept that user name and password".into());
        }
        if err_l.contains("already mounted") {
            return Ok(());
        }
        // The NAS isn't there, or the name is wrong.
        if ["invalid argument", "not found", "no such", "timed out", "host is down", "connection refused", "unreachable", "name or service"].iter().any(|w| err_l.contains(w)) {
            return Err(match a {
                Address::Smb { host, share, .. } => format!("Couldn't find {host} or its shared folder \"{share}\" on the network (is it switched on, and are the names right?)"),
                _ => format!("Couldn't reach {} (is it switched on, and is the address right?)", a.tidy()),
            });
        }
        let why = err.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("it didn't answer").trim_start_matches("gio: ").to_string();
        Err(format!("Couldn't connect to {} ({why})", a.tidy()))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    use super::*;

    pub fn connect(a: &Address, _user: &str, _password: &str) -> Result<PathBuf, String> {
        // A Mac mounts shares connected in Finder under /Volumes.
        if let Address::Smb { share, rest, .. } = a {
            let mut p = PathBuf::from("/Volumes").join(share);
            for r in rest {
                p.push(r);
            }
            if readable(&p).is_ok() {
                return Ok(p);
            }
        }
        Err("Connect to the share in Finder first (Go › Connect to Server), then press Connect again".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Connects to the share in DH_NET_ADDR (with DH_NET_USER and
    /// DH_NET_PASS if set) and lists the music found in it. Run by hand:
    /// DH_NET_ADDR=smb://nas/music cargo test connects_to_a_share -- --ignored --nocapture
    #[test]
    #[ignore]
    fn connects_to_a_share() {
        let addr = std::env::var("DH_NET_ADDR").unwrap_or_default();
        let user = std::env::var("DH_NET_USER").unwrap_or_default();
        let pass = std::env::var("DH_NET_PASS").unwrap_or_default();
        let started = std::time::Instant::now();
        let res = connect(&addr, &user, &pass);
        println!("{addr} as {user:?}: {res:?} in {:?}", started.elapsed());
        if let Ok((_, path)) = res {
            let (tx, rx) = std::sync::mpsc::channel();
            crate::library::scan(vec![path], Vec::new(), tx, eframe::egui::Context::default());
            for m in rx {
                match m {
                    crate::library::ScanMsg::Found(t) => println!("  found {:?} ({:.1} s)", t.path.unwrap_or_default(), t.secs),
                    crate::library::ScanMsg::Done(n, r) => {
                        println!("  done: {n} tracks, {r} unchanged");
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn reads_the_ways_an_address_is_typed() {
        let want = Address::Smb { host: "nas".into(), share: "music".into(), rest: vec!["Albums".into()] };
        for t in ["smb://nas/music/Albums", "\\\\nas\\music\\Albums", "//nas/music/Albums/", " \"smb://rob@nas/music/Albums\" ", "nas\\music\\Albums", "CIFS://nas/music/Albums"] {
            assert_eq!(parse(t), Ok(want.clone()), "{t}");
        }
        assert!(parse("smb://nas").is_err());
        assert!(parse("").is_err());
        assert_eq!(parse("nfs://nas/volume1/music"), Ok(Address::Uri("nfs://nas/volume1/music".into())));
        let tidy = want.tidy();
        assert!(tidy == "\\\\nas\\music\\Albums" || tidy == "smb://nas/music/Albums");
        #[cfg(unix)]
        assert_eq!(parse("/mnt/nas/music"), Ok(Address::Local("/mnt/nas/music".into())));
    }
}
