//! The Help window: short help in tabs (getting started, what Disc Harbor
//! does, Hi-MD discs, problems and support), each linking out to the
//! matching page of the full user guide on the GitHub wiki.

use super::*;

/// The user guide (the project's GitHub wiki).
const WIKI_URL: &str = "https://github.com/rjauk/disc-harbor/wiki";

/// A page of the user guide.
fn wiki(page: &str) -> String {
    if page.is_empty() { WIKI_URL.to_string() } else { format!("{WIKI_URL}/{page}") }
}

/// The Help window's tabs.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum HelpTab {
    #[default]
    Start,
    Features,
    Himd,
    Support,
}

impl HelpTab {
    const ALL: [HelpTab; 4] = [HelpTab::Start, HelpTab::Features, HelpTab::Himd, HelpTab::Support];

    fn name(self) -> &'static str {
        match self {
            HelpTab::Start => "Getting started",
            HelpTab::Features => "What it can do",
            HelpTab::Himd => "Hi-MD discs",
            HelpTab::Support => "Problems and support",
        }
    }

    fn about(self) -> &'static str {
        match self {
            HelpTab::Start => "Connecting a recorder, and handy tips",
            HelpTab::Features => "Everything Disc Harbor does, with a guide page for each",
            HelpTab::Himd => "Hi-MD recorders and discs, and how they're kept safe",
            HelpTab::Support => "Reporting a bug or asking for a feature, and where the logs are",
        }
    }

    /// For screenshots: the tab named by DISC_HARBOR_PREVIEW_HELP.
    pub(super) fn from_preview(v: &str) -> HelpTab {
        match v {
            "features" => HelpTab::Features,
            "himd" => HelpTab::Himd,
            "support" => HelpTab::Support,
            _ => HelpTab::Start,
        }
    }
}

/// What Disc Harbor does: the name, what it is, and its guide page.
const FEATURES: &[(&str, &str, &str)] = &[
    ("See the disc", "Title, tracks, groups, times and free space.", "Managing-the-disc"),
    (
        "Send music to the disc",
        "From MP3, FLAC, WAV, OGG or M4A, in SP, or in LP2 / LP4 with the built-in open-source encoder (atracdenc). Files that are already ATRAC are sent as they are.",
        "Sending-music-to-a-MiniDisc",
    ),
    (
        "Gapless albums",
        "Tracks that follow on in an album play straight through, with no gap or click (the \"Gapless albums\" switch under the record mode).",
        "Sending-music-to-a-MiniDisc",
    ),
    ("Manage the disc", "Rename the disc and tracks, delete, move, group and erase. Play, pause, stop, skip and eject.", "Managing-the-disc"),
    ("Name a disc from its album", "Type the album and Disc Harbor finds the track names on MusicBrainz.", "Name-from-album"),
    (
        "Copy tracks back to the computer",
        "From any Hi-MD disc, and from a Net MD disc on the Sony MZ-RH1 (other recorders block this in Net MD mode).",
        "Managing-the-disc",
    ),
    (
        "Hi-MD discs",
        "Send, rename, move, group, delete and erase on a Hi-MD Walkman in Hi-MD mode, with the same buttons as Net MD.",
        "Hi-MD-discs",
    ),
    ("My Music", "Browse by artist, album, cover art or as one list, and listen before you send.", "My-Music"),
    ("Network folders", "Music on a NAS, added by its address (Windows and Linux).", "My-Music"),
    (
        "Rip CDs",
        "Into My Music as FLAC or WAV, named from MusicBrainz with covers, while you use the rest of the app. \"Rip and send\" records them onto the disc straight after.",
        "Ripping-CDs",
    ),
    (
        "Record records and tapes",
        "From a line-in or USB deck, or everything the computer plays (on Windows also one app's sound), cut into tracks and saved into My Music.",
        "Recording-records-and-tapes",
    ),
    (
        "Label maker",
        "Print a J-card for the case and stick-on labels for the disc, from the disc or from any album in My Music (right-click it). Several share a page.",
        "Label-maker",
    ),
    (
        "Clean up library",
        "Fix names, find albums and covers, sort folders. What's taken out goes to Disc Harbor's Recycle Bin until you empty it.",
        "Clean-up-library",
    ),
    ("Edit tags", "One track or a whole album.", "Editing-tags"),
    ("Update now", "Install a new version from inside the app (Windows, Linux, and Mac from 0.1.13).", "Installing-and-updating"),
];

impl App {
    pub(super) fn help_window(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let mut open = true;
        let room = (ctx.content_rect().height() - 210.0).max(200.0);
        let body_h = room.min(420.0);
        egui::Window::new("Help")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(600.0)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.set_width(600.0);
                // The full guide, from every tab.
                egui::Frame::new().fill(PANEL2).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("The user guide").strong().size(14.5));
                            ui.label(RichText::new("Step-by-step help for every part of Disc Harbor, with pictures, on the web.").size(11.5).color(DIM));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("Open the user guide ↗").color(BG).strong()).fill(ACCENT)).on_hover_text(WIKI_URL).clicked() {
                                crate::install::open_web(WIKI_URL);
                            }
                        });
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for t in HelpTab::ALL {
                        let sel = self.help_tab == t;
                        let text = RichText::new(t.name()).size(14.5).strong();
                        if ui.selectable_label(sel, if sel { text.color(Color32::WHITE) } else { text }).on_hover_text(t.about()).clicked() {
                            self.help_tab = t;
                        }
                    }
                });
                ui.label(RichText::new(self.help_tab.about()).size(11.5).color(DIM));
                ui.separator();
                egui::ScrollArea::vertical().id_salt(("help", self.help_tab as u8)).max_height(body_h).min_scrolled_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_min_height(body_h);
                    match self.help_tab {
                        HelpTab::Start => self.help_start(ui),
                        HelpTab::Features => help_features(ui),
                        HelpTab::Himd => help_himd(ui),
                        HelpTab::Support => self.help_support(ui),
                    }
                });
            });
        self.show_help = open;
    }

    fn help_start(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Connecting a recorder", true);
        let steps = [
            "Plug the recorder in with its USB cable, switch it on and insert a disc.",
            "Windows: the recorder needs the generic \"WinUSB\" driver once. When you plug it in for the first time, Disc Harbor offers a \"Set up USB driver\" button: it attaches the WinUSB driver that comes with Windows (choose Yes when Windows asks). No extra tools, old Sony software or Sony drivers are needed.",
            "macOS: works without drivers.  Linux: run install.sh from the download once; it adds the permission rule that lets the app use MiniDisc recorders.",
            "Press Connect. If nothing is found, press \"USB devices\" on the main screen: it lists everything Windows sees, and has a \"Set up driver\" button next to any device without a driver (the recorder shows as \"Unknown device\", problem code 28).",
        ];
        for (i, s) in steps.iter().enumerate() {
            numbered(ui, &format!("{}.", i + 1), s);
        }
        guide_link(ui, "Connecting a recorder", "Connecting-a-recorder");

        heading(ui, "Tips", false);
        for s in [
            "Shift-click and Ctrl-click select several tracks. Ctrl+A selects all music.",
            "Double-click a disc track or press F2 to rename it; Del deletes.",
            "Right-click a disc track to play from there; right-click an album in My Music for more, such as its label.",
            "Drag music from My Music onto the disc to send it.",
            "The log at the bottom can be folded to one line for more room (Hide); new errors still show on it in red.",
        ] {
            numbered(ui, "•", s);
        }
        guide_link(ui, "the start page", "");
    }

    fn help_support(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Report a bug or ask for a feature", true);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "Disc Harbor {} is beta software, free to use and offered without support. Found a problem or have an idea? Tell us on GitHub (a free GitHub account is needed); say which recorder you used and what happened, and paste the log.",
                    env!("CARGO_PKG_VERSION")
                ))
                .color(DIM),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(RichText::new("Report a bug or ask for a feature").color(BG).strong()).fill(ACCENT)).on_hover_text(ISSUES_URL).clicked() {
                crate::install::open_web(ISSUES_URL);
            }
            if ui.button("Copy the log").on_hover_text("Copy the log at the bottom of the window, to paste into the report").clicked() {
                let text: String = self.log.iter().map(|l| l.line() + "\n").collect();
                ui.ctx().copy_text(text);
            }
        });

        heading(ui, "Where to look when something goes wrong", false);
        for s in [
            "The log at the bottom of the window: recorders connecting, and errors (in red).",
            "The activity log: a file recording each step Disc Harbor takes (reading music, converting, writing to discs), kept even after the app is closed. When something hangs or fails, attach it to your report. For the most detail, set it to \"Everything\" in Settings › App and updates, then try again.",
            "crash.log: if Disc Harbor ever crashes, it writes what happened to crash.log in its settings folder.",
            "Clean up library › Open the clean-up logs: what each clean-up changed.",
        ] {
            numbered(ui, "•", s);
        }
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            if let Some(dir) = crate::activity::dir() {
                if ui.button("Open the activity log").clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    crate::himd::open_in_file_browser(&dir);
                }
            }
            if let Some(dir) = crate::himd_write::safety_dir() {
                if ui.button("Open the Hi-MD log and backups").clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    crate::himd::open_in_file_browser(&dir);
                }
            }
        });
        guide_link(ui, "Troubleshooting and reporting bugs", "Troubleshooting-and-reporting-bugs");

        heading(ui, "Support Disc Harbor", false);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Disc Harbor is free. If you'd like to support it:").color(DIM));
            if ui.button("Buy me a coffee").on_hover_text(COFFEE_URL).clicked() {
                crate::install::open_web(COFFEE_URL);
            }
        });
    }
}

fn help_features(ui: &mut egui::Ui) {
    heading(ui, "What works", true);
    for (name, about, page) in FEATURES {
        ui.horizontal_top(|ui| {
            ui.add_sized([14.0, 16.0], egui::Label::new(RichText::new("•").color(ACCENT)));
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 70.0);
                ui.add(egui::Label::new(RichText::new(*name).strong().color(TEXT)).wrap());
                ui.add(egui::Label::new(RichText::new(*about).size(12.0).color(DIM)).wrap());
            });
            let url = wiki(page);
            if ui.link(RichText::new("Guide ↗").size(12.0)).on_hover_text(&url).clicked() {
                crate::install::open_web(&url);
            }
        });
        ui.add_space(3.0);
    }

    heading(ui, "Not supported", false);
    for s in [
        "Copying back Hi-MD tracks that the original software put on the disc with its own protection.",
        "Old protected music libraries (OpenMG) from the original software.",
    ] {
        numbered(ui, "•", s);
    }
}

fn help_himd(ui: &mut egui::Ui) {
    heading(ui, "Hi-MD discs", true);
    para(ui, "A Hi-MD recorder with a Hi-MD disc (or a disc formatted as Hi-MD) shows up on the computer as a drive, and gets its own tab here. Disc Harbor writes PCM, ATRAC3plus, LP2 and LP4 tracks straight onto it, and MP3 files exactly as they are (\"MP3 as is\": nothing is converted or lost, and Windows doesn't ask for an administrator).");
    para(ui, "The tracks on a Hi-MD disc can be renamed, moved, grouped and deleted with the same buttons as on a Net MD disc, and Save to PC copies them back to the computer (PCM as WAV, LP2/LP4 as ATRAC3 WAV, Hi-SP/Hi-LP as OMA, MP3 as it was). These edits only change the disc's track list, so Windows doesn't ask for permission.");
    para(ui, "Only newer Hi-MD recorders (from about 2005, such as the MZ-RH10, MZ-NH1 and MZ-RH1) play MP3; older ones like the MZ-NH700 list MP3 tracks but can't play them.");
    heading(ui, "How it talks to the recorder", false);
    para(ui, "Web MiniDisc Pro talks about \"restricted\" and \"unrestricted\" Hi-MD modes. Disc Harbor uses neither: it uses full Hi-MD access without exploits, the same approach as ElectronWMD. The recorder stays a normal Windows drive, and Sony's sign-in for the disc goes through Windows' own disc commands. Writing is not limited the way restricted mode is, and there is no firmware trick to load, no Zadig and no special \"HiMD\" USB device (VID 5341).");
    para(ui, "Windows asks once for permission (admin) when a batch is written; Linux asks for your password when it has opened the disc read-only.");
    para(ui, "On a Mac, Hi-MD discs take \"MP3 as is\" only, plus viewing, renaming, editing the track list and Save to PC. macOS has no way to send a mounted USB disc the recorder's sign-in commands, and taking the recorder over directly doesn't work on macOS 26: macOS refuses the connection even for the administrator. Write PCM and the ATRAC formats from Windows or Linux.");
    para(ui, "To try it on a newer macOS, turn on the Direct USB experiment in Settings > Sending to disc. Then the writer (after asking for an administrator's password) unmounts the disc for a few seconds, tries to talk to the recorder directly, and gives it back to macOS, which mounts it again. Every step goes into the Hi-MD log.");
    heading(ui, "Safety", false);
    para(ui, "Before each change, a copy of the disc's track list is kept on this computer. If the recorder can't be asked to sign the change, the disc is put back the way it was. Every Hi-MD write and erase is noted in a log, which helps work out any problem.");
    if let Some(dir) = crate::himd_write::safety_dir() {
        if ui.button("Open the Hi-MD log and backups").clicked() {
            let _ = std::fs::create_dir_all(&dir);
            crate::himd::open_in_file_browser(&dir);
        }
    }
    guide_link(ui, "Hi-MD discs", "Hi-MD-discs");
}

/// A heading inside a tab, with room above it after the first.
fn heading(ui: &mut egui::Ui, text: &str, first: bool) {
    if !first {
        ui.add_space(12.0);
    }
    ui.label(RichText::new(text).strong().size(15.0).color(TEXT));
    ui.add_space(2.0);
}

fn para(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(TEXT)).wrap());
    ui.add_space(4.0);
}

/// A step or a point: its number (or bullet) in a column, the text beside it.
fn numbered(ui: &mut egui::Ui, mark: &str, text: &str) {
    ui.horizontal_top(|ui| {
        ui.add_sized([14.0, 16.0], egui::Label::new(RichText::new(mark).color(ACCENT)));
        ui.add(egui::Label::new(RichText::new(text).color(TEXT)).wrap());
    });
    ui.add_space(2.0);
}

/// "More in the user guide: <page> ↗".
fn guide_link(ui: &mut egui::Ui, name: &str, page: &str) {
    ui.add_space(4.0);
    let url = wiki(page);
    ui.horizontal(|ui| {
        ui.label(RichText::new("More in the user guide:").size(12.0).color(DIM));
        if ui.link(RichText::new(format!("{name} ↗")).size(12.0)).on_hover_text(&url).clicked() {
            crate::install::open_web(&url);
        }
    });
}
