#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Disc Harbor: a modern music manager for MiniDisc (Net MD) recorders.

mod app;
mod asf;
mod audio;
mod cd;
mod cleanup;
mod covers;
mod device;
mod encoder;
mod flacfile;
mod himd;
#[cfg(feature = "himd-write")]
mod himd_crypto;
#[cfg(feature = "himd-write")]
mod himd_scsi;
#[cfg(feature = "himd-write")]
mod himd_write;
// Without the feature (the downloads): Hi-MD writing answers "not in this build".
#[cfg(not(feature = "himd-write"))]
#[path = "himd_off.rs"]
mod himd_write;
mod icon;
mod install;
mod lineup;
mod library;
mod lookup;
mod player;
mod rip;
mod split;
mod record;
mod appsound;
mod identify;
mod usbdriver;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();

    // Elevated helper: attach Windows' built-in WinUSB driver to a recorder, then exit.
    #[cfg(target_os = "windows")]
    if let Some(i) = args.iter().position(|a| a == "--install-winusb") {
        let id = args.get(i + 1).cloned().unwrap_or_default();
        let out = args.get(i + 2).cloned().unwrap_or_default();
        std::process::exit(usbdriver::helper_main(&id, &out));
    }
    // From Windows Settings › Apps: take the installed copy off the computer.
    #[cfg(target_os = "windows")]
    if args.iter().any(|a| a == "--uninstall") {
        std::process::exit(install::uninstall_main());
    }
    if install::running_installed() {
        install::tidy_old_copies();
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
    // Elevated helper: write a batch of prepared tracks to a Hi-MD disc, then exit.
    if let Some(i) = args.iter().position(|a| a == "--himd-write") {
        let job = args.get(i + 1).cloned().unwrap_or_default();
        let out = args.get(i + 2).cloned().unwrap_or_default();
        std::process::exit(himd_write::helper_main(&job, &out));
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
