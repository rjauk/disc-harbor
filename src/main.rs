#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Disc Harbor: a modern music manager for MiniDisc (Net MD) recorders.

mod activity;
mod app;
mod asf;
mod audio;
mod cd;
mod cleanup;
mod covers;
mod device;
mod eject;
mod encoder;
mod flacfile;
mod himd;
// Hi-MD writing runs in a separate program (himd-writer/); this talks to it.
mod himd_write;
mod icon;
mod install;
mod jcard;
mod lineup;
mod library;
mod lookup;
mod player;
mod rip;
mod selfupdate;
mod split;
mod record;
mod appsound;
#[cfg(target_os = "linux")]
mod pulse;
mod netfolder;
mod identify;
mod usbdriver;
mod update;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    log_crashes();

    // Elevated helper: attach Windows' built-in WinUSB driver to a recorder, then exit.
    #[cfg(target_os = "windows")]
    if let Some(i) = args.iter().position(|a| a == "--install-winusb") {
        let id = args.get(i + 1).cloned().unwrap_or_default();
        let out = args.get(i + 2).cloned().unwrap_or_default();
        std::process::exit(usbdriver::helper_main(&id, &out));
    }
    // Elevated helper: give a Hi-MD Walkman its USB storage driver back.
    #[cfg(target_os = "windows")]
    if let Some(i) = args.iter().position(|a| a == "--restore-driver") {
        let id = args.get(i + 1).cloned().unwrap_or_default();
        let out = args.get(i + 2).cloned().unwrap_or_default();
        std::process::exit(usbdriver::restore_main(&id, &out));
    }
    // From Windows Settings › Apps: take the installed copy off the computer.
    #[cfg(target_os = "windows")]
    if args.iter().any(|a| a == "--uninstall") {
        std::process::exit(install::uninstall_main());
    }
    // What "Update now" does, without the window (for testing and support):
    // put version <v> in place of this copy, then exit.
    if let Some(v) = args.iter().position(|a| a == "--update-to").and_then(|i| args.get(i + 1)) {
        let report = |s: selfupdate::Step| match s {
            selfupdate::Step::Downloading(got, total) if got == total => println!("downloaded {got} bytes"),
            selfupdate::Step::Downloading(..) => {}
            selfupdate::Step::Checking => println!("checking"),
            selfupdate::Step::Unpacking => println!("unpacking"),
            selfupdate::Step::Installing => println!("installing"),
        };
        std::process::exit(match selfupdate::update_to(v, &report) {
            Ok(exe) => {
                println!("updated: {}", exe.display());
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        });
    }
    // After an update: the copy moved aside can go once it has closed, and
    // Windows' list of apps shows the new version.
    let updated = args.iter().any(|a| a == "--updated-from");
    if updated {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    if install::running_installed() || updated {
        install::tidy_old_copies();
    }
    if updated && install::running_installed() {
        install::refresh_registration();
    }
    // For packaging: write the app's icon as PNG pictures into a folder
    // (a macOS ".iconset" set, and disc-harbor.png for Linux), then exit.
    if let Some(i) = args.iter().position(|a| a == "--export-icon") {
        let dir = std::path::PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| ".".into()));
        std::process::exit(match export_icon_pngs(&dir) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("Couldn't write the icon: {e}");
                1
            }
        });
    }
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(|p| app::ScreenshotPlan::new(std::path::PathBuf::from(p)));

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Disc Harbor - MiniDisc music manager")
        // Linux: matches the menu entry (disc-harbor.desktop), so the window gets its icon.
        .with_app_id("disc-harbor")
        .with_inner_size([1280.0, 780.0])
        .with_min_inner_size([980.0, 560.0])
        .with_icon(std::sync::Arc::new(egui::IconData { rgba: icon::minidisc_rgba(256), width: 256, height: 256 }));

    let mut options = eframe::NativeOptions::default();
    if shot.is_some() {
        // Open quietly: no focus, and on Windows behind other windows.
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
        #[cfg(target_os = "macos")]
        {
            options.event_loop_builder = Some(Box::new(|builder| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    options.viewport = viewport;

    eframe::run_native(
        "Disc Harbor",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, shot)))),
    )
}

/// The app's icon as PNG pictures: a macOS icon set
/// (`DiscHarbor.iconset/icon_16x16.png` ... `icon_512x512@2x.png`, made
/// into an .icns by `iconutil`) and `disc-harbor.png` (256 px, for Linux).
fn export_icon_pngs(dir: &std::path::Path) -> Result<(), String> {
    let set = dir.join("DiscHarbor.iconset");
    std::fs::create_dir_all(&set).map_err(|e| e.to_string())?;
    let save = |path: std::path::PathBuf, size: u32| {
        image::save_buffer(&path, &icon::minidisc_rgba(size), size, size, image::ExtendedColorType::Rgba8).map_err(|e| format!("{}: {e}", path.display()))
    };
    for base in [16u32, 32, 128, 256, 512] {
        save(set.join(format!("icon_{base}x{base}.png")), base)?;
        save(set.join(format!("icon_{base}x{base}@2x.png")), base * 2)?;
    }
    save(dir.join("disc-harbor.png"), 256)
}

/// If the program ever crashes, write what went wrong (and where) to
/// crash.log in the settings folder, so it can be sent with a bug report.
/// The normal message still goes to the terminal too.
fn log_crashes() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(path) = dirs::config_dir().map(|d| d.join("DiscHarbor").join("crash.log")) {
            let trace = std::backtrace::Backtrace::force_capture();
            let text = format!(
                "Disc Harbor {} on {} crashed at {}\n{info}\n\n{trace}\n\n",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            );
            activity::crash(format!("Disc Harbor hit a problem it couldn't handle: {info} (details in crash.log)"));
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                let _ = f.write_all(text.as_bytes());
            }
        }
        default(info);
    }));
}

#[cfg(test)]
mod tests {
    /// Opens the real folder picker, the way "Add folder" does. Run it by
    /// hand (it waits for a choice): on Linux this crashed straight away when
    /// the picker was built for a Tokio runtime the app doesn't start.
    #[test]
    #[ignore]
    fn folder_picker_opens() {
        let _ = rfd::FileDialog::new().set_title("Choose a music folder").pick_folder();
    }
}
