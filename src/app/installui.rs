//! "Install on this computer": the offer in the top bar, its window, and
//! the part of Settings about this computer.

use super::*;
use crate::install;

#[derive(Default)]
pub(super) struct InstallUi {
    pub(super) open: bool,
    desktop: bool,
    /// Done: the installed program file.
    done: Option<PathBuf>,
    note: Option<(Color32, String)>,
    /// For screenshots: offer as on another computer.
    pub(super) preview: bool,
}

impl App {
    /// The top bar's offer: a copy run from a download or a stick, on a
    /// computer it isn't installed on (or an older one is).
    pub(super) fn install_offer(&mut self, ui: &mut egui::Ui) {
        if !(install::worth_offering() || self.install.preview) || self.settings.install_dismissed || self.install.done.is_some() {
            return;
        }
        let label = if install::is_installed() { "Update the installed copy" } else { "Install on this computer" };
        if ui
            .add(egui::Button::new(RichText::new(label).color(TEXT)).fill(ACCENT_DIM))
            .on_hover_text("Add Disc Harbor to the Start menu, so it can be opened like any other app")
            .clicked()
        {
            self.install.open = true;
        }
    }

    pub(super) fn install_window(&mut self, ctx: &egui::Context) {
        if !self.install.open {
            return;
        }
        let mut open = true;
        let mut close = false;
        let shown = egui::Window::new("Install Disc Harbor").open(&mut open).collapsible(false).resizable(false).default_width(470.0).anchor(egui::Align2::CENTER_CENTER, [0.0, -60.0]).show(ctx, |ui| {
            if let Some(exe) = self.install.done.clone() {
                ui.label(RichText::new("Disc Harbor is installed.").strong().color(GREEN));
                ui.label(RichText::new(format!(
                    "Open it from the Start menu from now on. The copy you downloaded isn't needed any more and can be deleted.\n\nInstalled in {}",
                    exe.parent().unwrap_or(&exe).display()
                )).size(12.0).color(DIM));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Open the installed copy").strong()).fill(ACCENT_DIM)).on_hover_text("Closes this one").clicked() {
                        match install::open_installed() {
                            Ok(()) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                            Err(e) => self.install.note = Some((RED, e)),
                        }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            } else {
                self.install_choices(ui, &mut close);
            }
            if let Some((c, n)) = &self.install.note {
                ui.label(RichText::new(n).size(12.0).color(*c));
            }
        });
        glass::title_icon(ctx, &shown, Icon::Download, ACCENT);
        if !open || close {
            self.install.open = false;
        }
    }

    fn install_choices(&mut self, ui: &mut egui::Ui, close: &mut bool) {
        ui.label(RichText::new(
            "This copies Disc Harbor into your own programs folder and adds it to the Start menu and to Windows Settings › Apps, \
             where it can be uninstalled. It's installed just for you, so Windows won't ask for an administrator.",
        ).size(12.0).color(TEXT));
        if install::is_installed() {
            ui.label(RichText::new("A copy is installed already: this one takes its place.").size(12.0).color(DIM));
        }
        ui.checkbox(&mut self.install.desktop, "Also put a shortcut on the desktop");
        ui.add_space(4.0);
        self.runtime_note(ui);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(RichText::new("Install").strong()).fill(ACCENT_DIM)).clicked() {
                match install::install(self.install.desktop) {
                    Ok(exe) => {
                        self.info(format!("Installed Disc Harbor in {}", exe.parent().unwrap_or(&exe).display()));
                        self.install.note = None;
                        self.install.done = Some(exe);
                    }
                    Err(e) => {
                        self.error(format!("Couldn't install: {e}"));
                        self.install.note = Some((RED, e));
                    }
                }
            }
            if ui.button("Not now").clicked() {
                *close = true;
            }
            if ui.button("Don't ask again").on_hover_text("It can still be installed from Settings").clicked() {
                self.settings.install_dismissed = true;
                self.settings.save();
                *close = true;
            }
        });
    }

    /// LP2/LP4 needs Microsoft's Visual C++ runtime: say so where it's missing.
    pub(super) fn runtime_note(&mut self, ui: &mut egui::Ui) {
        if !install::encoder_runtime_missing() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("For LP2 and LP4, this computer also needs Microsoft's free \"Visual C++ Redistributable\" (x86).")
                    .size(12.0)
                    .color(AMBER),
            );
            if ui.small_button("Get it from Microsoft").on_hover_text(install::RUNTIME_URL).clicked() {
                install::open_web(install::RUNTIME_URL);
            }
        });
    }

    /// Settings › This computer.
    pub(super) fn install_settings(&mut self, ui: &mut egui::Ui) {
        if !cfg!(target_os = "windows") {
            return;
        }
        if install::running_installed() {
            let dir = install::install_dir().map(|d| d.display().to_string()).unwrap_or_default();
            ui.label(RichText::new(format!("Installed in {dir}. Version {}.", env!("CARGO_PKG_VERSION"))).size(12.0).color(DIM));
            ui.horizontal(|ui| {
                if ui.button("Uninstall...").on_hover_text("Asks first. Your music is never touched").clicked() {
                    match install::start_uninstall() {
                        // It can't remove its folder while this copy is open.
                        Ok(()) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                        Err(e) => self.error(format!("Couldn't uninstall: {e}")),
                    }
                }
                ui.label(RichText::new("(or from Windows Settings › Apps)").size(11.0).color(DIM));
            });
        } else {
            let here = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            ui.label(RichText::new(format!("Running from {here}, not installed.")).size(12.0).color(DIM));
            let label = if install::is_installed() { "Update the installed copy..." } else { "Install on this computer..." };
            if ui.add(ibtn(Icon::Download, label).small()).clicked() {
                self.install.open = true;
            }
        }
        self.runtime_note(ui);
    }
}
