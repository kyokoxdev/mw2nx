//! The setup's window: choose the disc image and the output folder, then follow the steps (main.rs STEPS) as the
//! setup runs on its own thread and reports through main.rs Event.
use crate::{Event, STEPS};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2, pos2, vec2};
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
}

pub fn run(here: PathBuf, jobs: usize) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("mw2nx setup")
            .with_inner_size([620.0, 600.0])
            .with_min_inner_size([540.0, 540.0]),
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
            && let Some(path) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()))
        {
            (self.iso, self.hint) = (Some(path), None);
        }
        let running = matches!(self.screen, Screen::Running);
        if running && ctx.input(|i| i.viewport().close_requested()) && !self.confirm_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
        }

        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(28)).show(ui, |ui| {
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
                        self.confirm_close = false;
                    }
                });
            });
            if modal.should_close() {
                self.confirm_close = false;
            }
        }
    }
}
