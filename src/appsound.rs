//! Recording the sound of one app (as listed in Windows' Volume Mixer) or
//! of everything this computer plays. Windows hands over a copy of the
//! sound on its way to the speakers ("loopback"); for one app it needs
//! Windows 10 (version 2004) or Windows 11.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// An app that has played sound (it has a row in the Volume Mixer).
#[derive(Clone, Debug, PartialEq)]
pub struct AppSound {
    pub pid: u32,
    /// "spotify.exe" (lower case): how it is remembered between runs.
    pub exe: String,
    /// "Spotify", from the program's own description.
    pub name: String,
    /// Playing sound right now.
    pub active: bool,
}

/// What to record that isn't an input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    App(u32),
    Everything,
}

/// The sample rate app sound is recorded at (Windows converts to it).
pub const RATE: u32 = 48000;

#[cfg(windows)]
mod win {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::Ordering::Relaxed;
    use std::time::{Duration, Instant};
    use wasapi::*;

    /// The apps in the Volume Mixer of every output, playing ones first.
    pub fn playing_apps() -> Vec<AppSound> {
        // Windows' sound objects want a thread of their own kind.
        std::thread::spawn(|| {
            let _ = initialize_mta();
            let mut out: Vec<AppSound> = Vec::new();
            let Ok(en) = DeviceEnumerator::new() else { return out };
            let Ok(devices) = en.get_device_collection(Direction::Render) else { return out };
            for dev in &devices {
                let Ok(dev) = dev else { continue };
                let Ok(sessions) = dev.get_iaudiosessionmanager().and_then(|m| m.get_audiosessionenumerator()) else { continue };
                for c in &sessions {
                    let Ok(c) = c else { continue };
                    let (Ok(pid), Ok(state)) = (c.get_process_id(), c.get_state()) else { continue };
                    // 0 is Windows' own system sounds.
                    if pid == 0 || pid == std::process::id() || state == SessionState::Expired {
                        continue;
                    }
                    // Not Disc Harbor itself (another copy of it running).
                    if exe_path(pid).is_some_and(|p| p.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase().starts_with("disc-harbor")) {
                        continue;
                    }
                    let active = state == SessionState::Active;
                    if let Some(e) = out.iter_mut().find(|a| a.pid == pid) {
                        e.active |= active;
                        continue;
                    }
                    let Some(path) = exe_path(pid) else { continue };
                    let exe = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_lowercase();
                    let shown = c.get_display_name().ok().filter(|n| !n.is_empty() && !n.starts_with('@'));
                    let name = shown.or_else(|| description(&path)).unwrap_or_else(|| exe.trim_end_matches(".exe").to_string());
                    out.push(AppSound { pid, exe, name, active });
                }
            }
            // One row per program (a browser has many processes): a playing one.
            out.sort_by(|a, b| b.active.cmp(&a.active).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            let mut seen = std::collections::HashSet::new();
            out.retain(|a| seen.insert(a.exe.clone()));
            out
        })
        .join()
        .unwrap_or_default()
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The program file a process runs.
    fn exe_path(pid: u32) -> Option<String> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(h);
            (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    /// A program's own description of itself ("Spotify", "Google Chrome").
    fn description(path: &str) -> Option<String> {
        use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
        unsafe {
            let p = wide(path);
            let size = GetFileVersionInfoSizeW(p.as_ptr(), std::ptr::null_mut());
            if size == 0 {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            if GetFileVersionInfoW(p.as_ptr(), 0, size, data.as_mut_ptr() as *mut _) == 0 {
                return None;
            }
            let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut len = 0u32;
            let mut langs = vec![(0x0409u16, 0x04b0u16), (0x0409, 0x04e4)];
            if VerQueryValueW(data.as_ptr() as *const _, wide("\\VarFileInfo\\Translation").as_ptr(), &mut ptr, &mut len) != 0 && len >= 4 {
                let t = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
                langs.insert(0, (t[0], t[1]));
            }
            for (lang, cp) in langs {
                let key = wide(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"));
                if VerQueryValueW(data.as_ptr() as *const _, key.as_ptr(), &mut ptr, &mut len) != 0 && len > 1 {
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize - 1));
                    let s = s.trim().to_string();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
            None
        }
    }

    /// Start recording `target`: `send` gets 16-bit stereo at `RATE`, in
    /// time with the clock (an app that goes quiet gives silence, so the
    /// gaps between songs are kept). Runs until `stop` is set.
    pub fn start(target: Target, send: Box<dyn Fn(Vec<i16>) + Send>, stop: Arc<AtomicBool>) -> Result<std::thread::JoinHandle<()>, String> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let handle = std::thread::Builder::new()
            .name("app-sound".into())
            .spawn(move || {
                let _ = initialize_mta();
                let fmt = WaveFormat::new(32, 32, SampleType::Float, RATE as usize, 2, None);
                let setup = (|| -> Result<(AudioClient, AudioCaptureClient, Option<Handle>), String> {
                    let mut client = match target {
                        Target::App(pid) => AudioClient::new_application_loopback_client(pid, true)
                            .map_err(|e| format!("Windows wouldn't share that app's sound ({e}). This needs Windows 10 (version 2004) or Windows 11"))?,
                        Target::Everything => DeviceEnumerator::new()
                            .and_then(|en| en.get_default_device(Direction::Render))
                            .and_then(|d| d.get_iaudioclient())
                            .map_err(|e| format!("Couldn't reach the sound output ({e})"))?,
                    };
                    // One app's sound comes with events; the whole output is
                    // read every 10 ms (its events don't come while it's quiet).
                    let events = matches!(target, Target::App(_));
                    let mode = if events { StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 } } else { StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: 2_000_000 } };
                    client.initialize_client(&fmt, Direction::Capture, mode, None).map_err(|e| format!("Couldn't start recording the sound ({e})"))?;
                    let h = if events { Some(client.set_get_eventhandle().map_err(|e| e.to_string())?) } else { None };
                    let cap = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
                    client.start_stream().map_err(|e| format!("Couldn't start recording the sound ({e})"))?;
                    Ok((client, cap, h))
                })();
                let (client, cap, h) = match setup {
                    Ok(x) => {
                        let _ = ready_tx.send(Ok(()));
                        x
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let started = Instant::now();
                let mut sent: u64 = 0;
                let mut q: VecDeque<u8> = VecDeque::new();
                while !stop.load(Relaxed) {
                    match &h {
                        Some(h) => {
                            let _ = h.wait_for_event(100);
                        }
                        None => std::thread::sleep(Duration::from_millis(10)),
                    }
                    while let Ok(Some(n)) = cap.get_next_packet_size() {
                        if n == 0 || cap.read_from_device_to_deque(&mut q).is_err() {
                            break;
                        }
                    }
                    let frames = q.len() / 8;
                    if frames > 0 {
                        let bytes: Vec<u8> = q.drain(..frames * 8).collect();
                        let pcm: Vec<i16> = bytes.chunks_exact(4).map(|b| (f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * 32767.0).round().clamp(-32768.0, 32767.0) as i16).collect();
                        sent += frames as u64;
                        send(pcm);
                    }
                    // Nothing comes while there's nothing to hear: fill in
                    // the silence so the recording keeps real time.
                    let due = (started.elapsed().as_secs_f64() * RATE as f64) as u64;
                    let behind = due.saturating_sub(sent);
                    if behind > RATE as u64 / 4 {
                        let fill = behind - RATE as u64 / 20;
                        sent += fill;
                        send(vec![0i16; fill as usize * 2]);
                    }
                }
                let _ = client.stop_stream();
            })
            .map_err(|e| format!("Couldn't start recording ({e})"))?;
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(handle),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("Windows didn't start sharing the sound".into()),
        }
    }
}

#[cfg(windows)]
pub use win::{playing_apps, start};

#[cfg(not(windows))]
pub fn playing_apps() -> Vec<AppSound> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn start(_: Target, _: Box<dyn Fn(Vec<i16>) + Send>, _: Arc<AtomicBool>) -> Result<std::thread::JoinHandle<()>, String> {
    Err("Recording an app's sound needs Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists the apps in the Volume Mixer, then records one second of
    /// everything this computer plays. Run by hand:
    /// cargo test apps_and_their_sound -- --ignored --nocapture
    #[test]
    #[ignore]
    fn apps_and_their_sound() {
        for a in playing_apps() {
            println!("{a:?}");
        }
        let got = Arc::new(std::sync::Mutex::new(0usize));
        let g = got.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let h = start(Target::Everything, Box::new(move |v| *g.lock().unwrap() += v.len() / 2), stop.clone()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        h.join().unwrap();
        let n = *got.lock().unwrap();
        println!("everything: {n} frames in 1 s");
        assert!(n as u32 > RATE * 7 / 10 && (n as u32) < RATE * 13 / 10, "{n}");
        // One app playing now, if there is one: how loud its second was.
        if let Some(a) = playing_apps().into_iter().find(|a| a.active) {
            let got = Arc::new(std::sync::Mutex::new((0usize, 0u16)));
            let g = got.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let h = start(
                Target::App(a.pid),
                Box::new(move |v| {
                    let mut g = g.lock().unwrap();
                    g.0 += v.len() / 2;
                    g.1 = g.1.max(v.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0));
                }),
                stop.clone(),
            )
            .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1000));
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            h.join().unwrap();
            let (n, peak) = *got.lock().unwrap();
            println!("{}: {n} frames in 1 s, loudest sample {peak}", a.name);
            assert!(n as u32 > RATE * 7 / 10 && (n as u32) < RATE * 13 / 10, "{n}");
        }
    }
}
