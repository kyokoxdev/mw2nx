//! The setup's window. Install: choose the disc image and the output folder, then follow the steps (main.rs STEPS) as
//! the setup runs on its own thread and reports through main.rs Event. Settings: the game's settings files
//! (settings.rs).
use crate::settings::{self, GAMES, GameConfig, Setting, V};
use crate::{Event, STEPS};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, RichText, Stroke, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const BG: Color32 = Color32::from_rgb(0x14, 0x16, 0x1b);
const CARD: Color32 = Color32::from_rgb(0x1d, 0x20, 0x27);
const EDGE: Color32 = Color32::from_rgb(0x2b, 0x2f, 0x39);
const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe8, 0xee);
const DIM: Color32 = Color32::from_rgb(0x8b, 0x91, 0x9e);
const ACCENT: Color32 = Color32::from_rgb(0x4f, 0x8c, 0xff);
const GREEN: Color32 = Color32::from_rgb(0x4c, 0xc3, 0x7a);
const RED: Color32 = Color32::from_rgb(0xef, 0x5b, 0x5b);
const AMBER: Color32 = Color32::from_rgb(0xf2, 0xb3, 0x4c);
const FIELD: Color32 = Color32::from_rgb(0x2a, 0x2e, 0x38);

enum Screen {
    Choose,
    Running,
    Done,
    Failed(String),
}

struct App {
    here: PathBuf,
    jobs: usize,
    iso: Option<PathBuf>,
    out: PathBuf,
    screen: Screen,
    events: mpsc::Receiver<Event>,
    step: usize,
    progress: Option<(String, f32)>,
    log: Vec<String>,
    started: Instant,
    took: Duration,
    confirm_close: bool,
    hint: Option<&'static str>,
    settings_tab: bool,
    settings: SettingsTab,
    /// The player answered about unsaved settings: closing may go on.
    closing: bool,
}

pub fn run(here: PathBuf, jobs: usize) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("mw2nx Setup Tool")
            .with_inner_size([860.0, 660.0])
            .with_min_inner_size([720.0, 560.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "mw2nx-setup",
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            let (tx, events) = mpsc::channel();
            let _ = crate::WINDOW.set((tx, cc.egui_ctx.clone()));
            let app = App {
                iso: crate::found_iso(&here),
                out: here.join("sd"),
                settings_tab: false,
                settings: SettingsTab::new(&here, &here.join("sd")),
                closing: false,
                here,
                jobs,
                screen: Screen::Choose,
                events,
                step: 0,
                progress: None,
                log: vec![],
                started: Instant::now(),
                took: Duration::ZERO,
                confirm_close: false,
                hint: None,
            };
            Ok(Box::new(app))
        }),
    )
}

fn style(ctx: &egui::Context) {
    use egui::{FontFamily::*, FontId, TextStyle};
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Heading, FontId::new(26.0, Proportional)),
            (TextStyle::Body, FontId::new(15.0, Proportional)),
            (TextStyle::Button, FontId::new(15.0, Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, Monospace)),
            (TextStyle::Small, FontId::new(12.5, Proportional)),
        ]
        .into();
        s.spacing.item_spacing = vec2(10.0, 10.0);
        s.spacing.button_padding = vec2(14.0, 7.0);
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT;
        v.hyperlink_color = ACCENT;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x2a, 0x2e, 0x38);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x34, 0x39, 0x45);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(0x3d, 0x43, 0x50);
    });
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, EDGE))
        .corner_radius(10)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A large button; padding, not a minimum size, so the text stays centred in any layout.
fn big(ui: &mut egui::Ui, text: &str, fill: Option<Color32>, enabled: bool) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(30.0, 10.0);
        let color = if fill.is_some() && enabled { Color32::WHITE } else { TEXT };
        let mut button = egui::Button::new(RichText::new(text).size(16.0).strong().color(color)).corner_radius(8);
        if let Some(fill) = fill {
            button = button.fill(if enabled { fill } else { EDGE });
        }
        ui.add_enabled(enabled, button).clicked()
    })
    .inner
}

fn primary(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    big(ui, text, Some(ACCENT), enabled)
}

/// A round mark: done (a tick), current (a spinner), to do (a ring), or failed (a cross); size is the diameter.
fn mark(ui: &mut egui::Ui, state: Mark, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let (c, r, p) = (rect.center(), size / 2.0, ui.painter());
    let line = |pts: Vec<egui::Pos2>, w: f32| p.add(egui::Shape::line(pts, Stroke::new(w, BG)));
    match state {
        Mark::Done => {
            p.circle_filled(c, r, GREEN);
            let k = r / 8.0;
            line(vec![pos2(c.x - 3.6 * k, c.y + 0.2 * k), pos2(c.x - 1.0 * k, c.y + 2.8 * k), pos2(c.x + 3.8 * k, c.y - 2.6 * k)], 2.2 * k.max(0.8));
        }
        Mark::Failed => {
            p.circle_filled(c, r, RED);
            let d = r * 0.38;
            line(vec![pos2(c.x - d, c.y - d), pos2(c.x + d, c.y + d)], r / 4.0);
            line(vec![pos2(c.x + d, c.y - d), pos2(c.x - d, c.y + d)], r / 4.0);
        }
        Mark::Current => {
            egui::Spinner::new().size(size).color(ACCENT).paint_at(ui, rect);
        }
        Mark::Todo => {
            p.circle_stroke(c, r - 1.0, Stroke::new(1.5, EDGE));
        }
    }
}

enum Mark {
    Done,
    Current,
    Todo,
    Failed,
}

fn mmss(d: Duration) -> String {
    format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60)
}

/// The system's file chooser: Windows' own; on Linux zenity or kdialog when installed (None if cancelled or none).
fn choose(folder: bool) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let d = rfd::FileDialog::new();
        if folder { d.pick_folder() } else { d.add_filter("Disc image", &["iso"]).pick_file() }
    }
    #[cfg(not(windows))]
    {
        let tries: [&[&str]; 2] = if folder {
            [&["zenity", "--file-selection", "--directory"], &["kdialog", "--getexistingdirectory", "."]]
        } else {
            [&["zenity", "--file-selection", "--file-filter=Disc image | *.iso *.ISO"], &["kdialog", "--getopenfilename", ".", "*.iso"]]
        };
        for t in tries {
            if let Ok(o) = std::process::Command::new(t[0]).args(&t[1..]).output() {
                let path = String::from_utf8_lossy(&o.stdout).trim().to_string();
                return (o.status.success() && !path.is_empty()).then(|| PathBuf::from(path));
            }
        }
        None
    }
}

fn open_folder(path: &Path) {
    #[cfg(windows)]
    let opener = "explorer";
    #[cfg(not(windows))]
    let opener = "xdg-open";
    let _ = std::process::Command::new(opener).arg(path).spawn();
}

impl App {
    fn start(&mut self) {
        let (here, out, jobs) = (self.here.clone(), self.out.clone(), self.jobs);
        let Some(iso) = self.iso.clone() else { return };
        (self.screen, self.step, self.progress, self.started) = (Screen::Running, 0, None, Instant::now());
        self.log.clear();
        std::thread::spawn(move || crate::setup(&here, &iso, &out, jobs, false));
    }

    fn header(&self, ui: &mut egui::Ui, subtitle: &str) {
        ui.label(RichText::new("MW2NX").size(13.0).strong().color(ACCENT));
        ui.add_space(-6.0);
        ui.heading(RichText::new("Setup").strong());
        ui.label(RichText::new(subtitle).color(DIM));
        ui.add_space(8.0);
    }

    fn choose_screen(&mut self, ui: &mut egui::Ui) {
        self.header(ui, "Makes the game files and the shader libraries from your own Modern Warfare 2 disc.");
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 130.0);
                    ui.label(RichText::new("Disc image").small().color(DIM));
                    match &self.iso {
                        Some(iso) => {
                            let name = iso.file_name().unwrap_or_default().to_string_lossy();
                            ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                            let folder = iso.parent().map(|p| p.display().to_string()).unwrap_or_default();
                            ui.add(egui::Label::new(RichText::new(folder).small().color(DIM)).truncate());
                        }
                        None => {
                            ui.label(RichText::new("No disc image chosen").strong().color(DIM));
                            ui.label(RichText::new("Drop your .iso on this window, or choose it.").small().color(DIM));
                        }
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Choose…").clicked() {
                        match choose(false) {
                            Some(p) => (self.iso, self.hint) = (Some(p), None),
                            None if cfg!(not(windows)) => self.hint = Some("No file chooser here: drop the .iso on this window."),
                            None => {}
                        }
                    }
                });
            });
            if let Some(hint) = self.hint {
                ui.label(RichText::new(hint).small().color(AMBER));
            }
        });
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 130.0);
                    ui.label(RichText::new("Output folder").small().color(DIM));
                    ui.add(egui::Label::new(RichText::new(self.out.display().to_string()).strong()).truncate());
                    ui.label(RichText::new("Needs about 10 GB of free space.").small().color(DIM));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Change…").clicked()
                        && let Some(p) = choose(true)
                    {
                        self.out = p;
                    }
                });
            });
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new("What happens").small().color(DIM));
            for line in [
                "Your disc is checked first; nothing is downloaded before that.",
                "Title Update 6 and Microsoft's shader compiler are downloaded.",
                "The disc is extracted and both shader libraries are built: 10 to 30 minutes.",
            ] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("•").color(ACCENT));
                    ui.label(line);
                });
            }
        });
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
            if primary(ui, "Start", self.iso.is_some()) {
                self.start();
            }
        });
    }

    fn steps(&self, ui: &mut egui::Ui, failed: bool) {
        card(ui, |ui| {
            for (i, label) in STEPS.iter().enumerate() {
                ui.horizontal(|ui| {
                    let state = match i.cmp(&self.step) {
                        std::cmp::Ordering::Less => Mark::Done,
                        std::cmp::Ordering::Equal if failed => Mark::Failed,
                        std::cmp::Ordering::Equal => Mark::Current,
                        std::cmp::Ordering::Greater => Mark::Todo,
                    };
                    let color = if i > self.step { DIM } else { TEXT };
                    let current = i == self.step;
                    mark(ui, state, 18.0);
                    let text = RichText::new(*label).color(color);
                    ui.label(if current { text.strong() } else { text });
                });
            }
        });
    }

    fn details(&self, ui: &mut egui::Ui, open: bool) {
        egui::CollapsingHeader::new(RichText::new("Details").color(DIM)).default_open(open).show(ui, |ui| {
            egui::Frame::new().fill(Color32::from_rgb(0x10, 0x12, 0x16)).corner_radius(8).inner_margin(10).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(ui.available_height().max(80.0)).stick_to_bottom(true).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for line in &self.log {
                        ui.label(RichText::new(line).monospace().color(DIM));
                    }
                });
            });
        });
    }

    fn running_screen(&mut self, ui: &mut egui::Ui) {
        self.header(ui, "Keep this window open. If it stops, start it again to carry on.");
        self.steps(ui, false);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(STEPS[self.step]).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(mmss(self.started.elapsed())).monospace().color(DIM));
                });
            });
            let (text, fraction) = self.progress.clone().unwrap_or_default();
            ui.add(egui::ProgressBar::new(fraction).desired_height(8.0).fill(ACCENT).corner_radius(4).animate(fraction == 0.0));
            ui.label(RichText::new(text.trim()).small().color(DIM));
        });
        self.details(ui, false);
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }

    fn done_screen(&mut self, ui: &mut egui::Ui) {
        let atmosphere = self.out.join("atmosphere");
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            mark(ui, Mark::Done, 64.0);
            ui.add_space(8.0);
            ui.heading(RichText::new("Your files are ready").strong());
            ui.label(RichText::new(format!("Finished in {}", mmss(self.took))).color(DIM));
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            ui.label(RichText::new("Next").small().color(DIM));
            ui.label("1.  Copy this folder to the root of your SD card (merge it with the one there):");
            ui.add(egui::Label::new(RichText::new(atmosphere.display().to_string()).monospace().color(ACCENT)).selectable(true));
            ui.label("2.  Install the NSP on the console.");
            ui.label("3.  Start Call of Duty: Modern Warfare 2 from the HOME menu.");
        });
        ui.label(RichText::new("These files come from your disc: never share them.").color(AMBER));
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
            ui.horizontal(|ui| {
                if primary(ui, "Open folder", true) {
                    open_folder(&self.out);
                }
                if big(ui, "Close", None, true) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }

    fn failed_screen(&mut self, ui: &mut egui::Ui, error: String) {
        self.header(ui, "The setup stopped.");
        self.steps(ui, true);
        egui::Frame::new()
            .fill(Color32::from_rgb(0x2a, 0x17, 0x1a))
            .stroke(Stroke::new(1.0, Color32::from_rgb(0x5c, 0x2a, 0x2f)))
            .corner_radius(10)
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(error).color(Color32::from_rgb(0xff, 0xb4, 0xb4))).selectable(true));
            });
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
            ui.horizontal(|ui| {
                if primary(ui, "Back", true) {
                    self.screen = Screen::Choose;
                }
                if big(ui, "Close", None, true) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            self.details(ui, false);
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Step(i) => (self.step, self.progress) = (i, None),
                Event::Line(line) => self.log.push(line),
                Event::Progress(text, fraction) => self.progress = Some((text, fraction)),
                Event::Failed(error) => {
                    self.log.push(error.clone());
                    self.screen = Screen::Failed(error);
                }
                Event::Done => (self.screen, self.took) = (Screen::Done, self.started.elapsed()),
            }
        }
        if matches!(self.screen, Screen::Choose)
            && !self.settings_tab
            && let Some(path) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()))
        {
            (self.iso, self.hint) = (Some(path), None);
        }
        let running = matches!(self.screen, Screen::Running);
        if ctx.input(|i| i.viewport().close_requested()) {
            if !self.closing && self.settings.dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.settings.asking = Some(Leave::Close);
            } else if running && !self.confirm_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm_close = true;
            }
        }

        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(28)).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (settings_tab, name) in [(false, "Install"), (true, "Settings")] {
                    let text = RichText::new(name).size(16.0).strong();
                    if ui.selectable_label(self.settings_tab == settings_tab, text).clicked() && self.settings_tab != settings_tab {
                        self.settings_tab = settings_tab;
                        if settings_tab {
                            self.settings.follow(&self.out);
                        }
                    }
                }
            });
            ui.separator();
            if self.settings_tab {
                self.settings.show(ui);
                return;
            }
            match &self.screen {
                Screen::Choose => self.choose_screen(ui),
                Screen::Running => self.running_screen(ui),
                Screen::Done => self.done_screen(ui),
                Screen::Failed(error) => {
                    let error = error.clone();
                    self.failed_screen(ui, error)
                }
            }
        });

        if self.settings.ask(&ctx) {
            self.closing = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if self.confirm_close && running {
            let modal = egui::Modal::new(egui::Id::unique("stop")).show(&ctx, |ui| {
                ui.set_width(340.0);
                ui.heading(RichText::new("Stop the setup?").size(20.0).strong());
                ui.label(RichText::new("What is done is kept: start it again later to carry on.").color(DIM));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Stop").color(Color32::WHITE)).fill(RED)).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button("Keep going").clicked() {
                        (self.confirm_close, self.closing) = (false, false);
                    }
                });
            });
            if modal.should_close() {
                (self.confirm_close, self.closing) = (false, false);
            }
        }
    }
}

/// What waits for an answer about unsaved settings.
enum Leave {
    Close,
    Folder(PathBuf),
}

/// The Settings tab: one page of one game's settings at a time, saved to mw2sp.toml and mw2mp.toml.
struct SettingsTab {
    kit: PathBuf,
    folder: PathBuf,
    /// The player picked the folder here: it no longer follows the Install tab's output folder.
    chosen: bool,
    configs: [Option<GameConfig>; 2],
    game: usize,
    page: &'static str,
    status: (String, bool),
    /// Text being typed into a field, by key, while it has focus.
    typing: HashMap<&'static str, String>,
    asking: Option<Leave>,
}

impl SettingsTab {
    fn new(kit: &Path, out: &Path) -> SettingsTab {
        let mut tab = SettingsTab {
            kit: kit.to_path_buf(),
            folder: settings::game_folder(out),
            chosen: false,
            configs: [None, None],
            game: 0,
            page: settings::pages()[0],
            status: (String::new(), false),
            typing: HashMap::new(),
            asking: None,
        };
        tab.load();
        tab
    }

    fn load(&mut self) {
        let (mut problems, mut refused) = (vec![], vec![]);
        for game in 0..2 {
            self.configs[game] = GameConfig::open(&self.folder, game)
                .inspect(|c| refused.extend(c.refused.iter().filter(|k| !refused.contains(*k)).copied().collect::<Vec<_>>()))
                .map_err(|e| problems.push(e))
                .ok();
        }
        self.typing.clear();
        self.status = if !problems.is_empty() {
            (problems.join("\n"), true)
        } else if !refused.is_empty() {
            (format!("The game ignores these values in the file: {}", refused.join(", ")), true)
        } else {
            (String::new(), false)
        };
    }

    fn dirty(&self) -> bool {
        self.configs.iter().flatten().any(|c| !c.changes().is_empty())
    }

    /// The files in the Install tab's folder, read afresh, unless the player picked a folder here or has edits.
    fn follow(&mut self, out: &Path) {
        if !self.chosen && !self.dirty() {
            self.folder = settings::game_folder(out);
            self.load();
        }
    }

    fn set_folder(&mut self, picked: &Path) {
        (self.folder, self.chosen) = (settings::game_folder(picked), true);
        self.load();
    }

    fn save(&mut self) -> bool {
        for c in self.configs.iter_mut().flatten() {
            if let Err(e) = c.save() {
                self.status = (e, true);
                return false;
            }
        }
        let copy = if self.chosen { "" } else { " Copy the atmosphere folder to your SD card." };
        self.status = (format!("Saved. Restart the game to apply.{copy}"), false);
        true
    }

    fn on_page(&self) -> Vec<&'static Setting> {
        settings::settings_for(self.game).filter(|s| s.page == self.page).collect()
    }

    /// The mods the game and this kit have.
    fn mods(&self) -> Vec<(V, String)> {
        let mut mods = settings::settings().iter().find(|s| s.key == "mw2mp_mod").unwrap().choices.clone();
        for folder in [self.folder.join("mods"), self.kit.join("mods")] {
            let mut names: Vec<String> = std::fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            for name in names {
                if !mods.iter().any(|(v, _)| *v == V::Str(name.clone())) {
                    mods.push((V::Str(name.clone()), name));
                }
            }
        }
        mods
    }

    /// Asks about unsaved changes before closing or changing the folder; true: close now.
    fn ask(&mut self, ctx: &egui::Context) -> bool {
        let Some(leave) = self.asking.take() else { return false };
        let doing = if matches!(leave, Leave::Close) { "closing" } else { "changing the folder" };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("unsaved settings")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading(RichText::new("Unsaved settings").size(20.0).strong());
            ui.label(RichText::new(format!("Save the changed settings before {doing}?")).color(DIM));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("Save").color(Color32::WHITE)).fill(ACCENT)).clicked() {
                    answer = Some(true);
                }
                if ui.button("Don't save").clicked() {
                    answer = Some(false);
                }
                if ui.button("Cancel").clicked() {
                    answer = None;
                    ui.close();
                }
            });
        });
        let go = match answer {
            Some(save) => !save || self.save(),
            None if !modal.should_close() => {
                self.asking = Some(leave);
                return false;
            }
            None => false,
        };
        match leave {
            Leave::Folder(path) if go => self.set_folder(&path),
            Leave::Close if go => return true,
            _ => {}
        }
        false
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (game, (_, name)) in GAMES.iter().enumerate() {
                if ui.selectable_label(self.game == game, *name).clicked() {
                    self.game = game;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Change folder…").on_hover_text("Your SD card, or the game's folder").clicked() {
                    match choose(true) {
                        Some(path) if self.dirty() => self.asking = Some(Leave::Folder(path)),
                        Some(path) => self.set_folder(&path),
                        None if cfg!(not(windows)) => self.status = ("No folder chooser here (zenity or kdialog).".into(), true),
                        None => {}
                    }
                }
                let path = self.folder.join(format!("{}.toml", GAMES[self.game].0));
                ui.add(egui::Label::new(RichText::new(path.display().to_string()).small().color(DIM)).truncate());
            });
        });
        ui.add_space(4.0);

        let height = (ui.available_height() - 90.0).max(120.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(120.0);
                for page in settings::pages() {
                    let text = RichText::new(page).size(15.0);
                    if ui.add_sized([120.0, 30.0], egui::Button::selectable(self.page == page, text)).clicked() {
                        self.page = page;
                    }
                }
            });
            card(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt((self.game, self.page))
                    .max_height(height - 34.0)
                    .min_scrolled_height(height - 34.0)
                    .auto_shrink(false)
                    .show(ui, |ui| self.page_list(ui));
            });
        });

        let (text, error) = &self.status;
        ui.add(egui::Label::new(RichText::new(text).small().color(if *error { RED } else { DIM })).wrap());
        let c = self.configs[self.game].as_ref();
        let other = 1 - self.game;
        let on_page = self.on_page();
        let dirty = self.dirty();
        let can_reset = c.is_some_and(|c| on_page.iter().any(|s| c.values[s.key] != *s.default_for(self.game)));
        let can_copy = c.zip(self.configs[other].as_ref()).is_some_and(|(c, o)| {
            on_page.iter().any(|s| s.games[other] && c.values[s.key] != o.values[s.key])
        });
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary(ui, "Save", dirty) {
                        self.save();
                    }
                    if ui.add_enabled(dirty, egui::Button::new("Undo changes")).clicked() {
                        self.configs.iter_mut().flatten().for_each(GameConfig::undo);
                        self.typing.clear();
                        self.status = (String::new(), false);
                    }
                    if ui.add_enabled(can_copy, egui::Button::new(format!("Copy page to {}", GAMES[other].1))).clicked() {
                        let values = self.configs[self.game].as_ref().unwrap().values.clone();
                        let o = self.configs[other].as_mut().unwrap();
                        for s in on_page.iter().filter(|s| s.games[other]) {
                            o.values.insert(s.key, values[s.key].clone());
                        }
                        self.status = (format!("This page now also applies to {}. Save to keep it.", GAMES[other].1), false);
                    }
                    if ui.add_enabled(can_reset, egui::Button::new("Reset page")).clicked() {
                        let c = self.configs[self.game].as_mut().unwrap();
                        for s in &on_page {
                            c.values.insert(s.key, s.default_for(self.game).clone());
                        }
                        self.typing.clear();
                        self.status = (String::new(), false);
                    }
                });
            });
        });
    }

    /// The chosen page of the chosen game.
    fn page_list(&mut self, ui: &mut egui::Ui) {
        let mods = self.mods();
        let on_page = self.on_page();
        let Some(c) = self.configs[self.game].as_mut() else {
            ui.label("This settings file cannot be read.");
            return;
        };
        let mut group = "";
        for s in on_page {
            if s.group != group {
                if !group.is_empty() {
                    ui.add_space(10.0);
                }
                group = s.group;
                ui.label(RichText::new(group).size(13.0).strong().color(ACCENT));
            }
            let on = s.needs.as_ref().is_none_or(|(key, value)| c.values[key] == *value);
            let color = if on { TEXT } else { DIM };
            ui.horizontal(|ui| {
                let right = 300.0_f32.min(ui.available_width() * 0.5);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - right - 10.0);
                    ui.label(RichText::new(s.title).color(color));
                    if !s.help.is_empty() {
                        ui.add(egui::Label::new(RichText::new(s.help).small().color(if on { DIM } else { EDGE })).wrap());
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(on, |ui| {
                        if control(ui, s, c, &mut self.typing, &mods) {
                            self.status = (String::new(), false);
                        }
                    });
                });
            });
            if s.key == "input_xbox_layout" {
                draw_pad(ui, c.values[s.key] == V::Bool(true));
            }
            ui.add_space(2.0);
        }
    }
}

/// The widget that changes s, by its kind; true when it did.
fn control(ui: &mut egui::Ui, s: &Setting, c: &mut GameConfig, typing: &mut HashMap<&'static str, String>, mods: &[(V, String)]) -> bool {
    let value = c.values[s.key].clone();
    let mut choices = if s.key == "mw2mp_mod" { mods.to_vec() } else { s.choices.clone() };
    let mut new = None;
    if let (&V::Bool(mut on), true) = (&value, choices.is_empty()) {
        if ui.checkbox(&mut on, "").changed() {
            new = Some(V::Bool(on));
        }
    } else if !choices.is_empty() {
        if !choices.iter().any(|(v, _)| *v == value) {
            choices.push((value.clone(), format!("{} (from the file)", value.text())));
        }
        let short = choices.len() <= 4 && choices.iter().map(|(_, l)| l.chars().count()).sum::<usize>() <= 34;
        if short {
            for (v, label) in choices.iter().rev() {
                if ui.selectable_label(*v == value, label).clicked() {
                    new = Some(v.clone());
                }
            }
        } else {
            let shown = choices.iter().find(|(v, _)| *v == value).map_or(String::new(), |(_, l)| l.clone());
            egui::ComboBox::from_id_salt(s.key).selected_text(shown).width(200.0).show_ui(ui, |ui| {
                for (v, label) in &choices {
                    if ui.selectable_label(*v == value, label).clicked() {
                        new = Some(v.clone());
                    }
                }
            });
        }
    } else if s.step > 0.0
        && let (Some((low, high)), Some(mut x)) = (s.limits, value.num())
    {
        let float = matches!(value, V::Float(_));
        let unit = s.unit;
        let slider = egui::Slider::new(&mut x, low..=high)
            .step_by(s.step)
            .custom_formatter(move |v, _| if float { format!("{v:.1}{unit}") } else { format!("{}{unit}", v.round()) });
        if ui.add(slider).changed() {
            let x = ((x / s.step).round() * s.step * 1000.0).round() / 1000.0;
            new = Some(if float { V::Float(x) } else { V::Int(x as i64) });
        }
    } else {
        let name = matches!(value, V::Str(_));
        let text = typing.entry(s.key).or_insert_with(|| value.text());
        let parsed = if name { Some(V::Str(settings::clean_name(text))) } else { s.parse(text, true, c.game) };
        let wrong = match &parsed {
            None => true,
            Some(V::Str(clean)) => clean != text.trim_matches(' '),
            _ => false,
        };
        let edit = egui::TextEdit::singleline(text).desired_width(if name { 180.0 } else { 100.0 }).text_color(if wrong { RED } else { TEXT });
        let response = ui.add(edit);
        if response.changed() {
            new = if name { Some(V::Str(settings::clean_name(text))) } else { s.parse(text, true, c.game) };
        }
        if !response.has_focus() {
            typing.remove(s.key); // what counts is what is kept
        }
    }
    match new {
        Some(v) if v != value => {
            c.values.insert(s.key, v);
            true
        }
        _ => false,
    }
}

/// What each button does in the game with the chosen layout and MW2's Default buttons.
fn draw_pad(ui: &mut egui::Ui, by_position: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 190.0), egui::Sense::hover());
    let p = ui.painter();
    let does = |b| match b {
        'A' => "Jump",
        'B' => "Crouch / prone",
        'X' => "Reload / use",
        _ => "Switch weapon",
    };
    // kFaceButtonsBy...: by position, B acts as A, A as B, Y as X and X as Y.
    let acts_as = |b| if !by_position { b } else { match b { 'B' => 'A', 'A' => 'B', 'Y' => 'X', _ => 'Y' } };
    let (cx, cy, d, r) = (rect.left() + rect.width() * 0.27, rect.top() + 88.0, 40.0, 18.0);
    for (b, x, y, align) in [
        ('X', 0.0, -1.0, Align2::CENTER_BOTTOM),
        ('A', 1.0, 0.0, Align2::LEFT_CENTER),
        ('B', 0.0, 1.0, Align2::CENTER_TOP),
        ('Y', -1.0, 0.0, Align2::RIGHT_CENTER),
    ] {
        let at = pos2(cx + x * d, cy + y * d);
        p.circle(at, r, FIELD, Stroke::new(2.0, ACCENT));
        p.text(at, Align2::CENTER_CENTER, b, FontId::proportional(15.0), TEXT);
        let gap = r + 8.0;
        p.text(at + vec2(x * gap, y * gap), align, does(acts_as(b)), FontId::proportional(13.0), TEXT);
    }
    let (x, mut y) = (rect.left() + rect.width() * 0.56, rect.top() + 28.0);
    for (name, what) in [
        ("ZL / ZR", "Aim / fire"),
        ("L / R", "Special / lethal grenade"),
        ("Left stick press", "Sprint"),
        ("Right stick press", "Melee"),
        ("+ / \u{2212}", "Pause / scoreboard"),
    ] {
        p.text(pos2(x, y), Align2::LEFT_CENTER, name, FontId::proportional(12.0), DIM);
        p.text(pos2(x + 115.0, y), Align2::LEFT_CENTER, what, FontId::proportional(12.0), TEXT);
        y += 23.0;
    }
    let note = "With the game's Default buttons. Its own Options menu has the other button and stick layouts.";
    let galley = p.layout(note.into(), FontId::proportional(12.0), DIM, (rect.right() - x - 10.0).max(50.0));
    p.galley(pos2(x, y - 4.0), galley, DIM);
}
