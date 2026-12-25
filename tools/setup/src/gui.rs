//! The setup's window. Install: choose the disc image and the output folder, then follow the steps (main.rs STEPS) as
//! the setup runs on its own thread and reports through main.rs Event. Settings: the game's settings files
//! (settings.rs).
use crate::settings::{self, GAMES, GameConfig, Setting, V};
use crate::{Event, STEPS};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontFamily, FontId, RichText, Stroke, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const BG: Color32 = Color32::from_rgb(0x18, 0x19, 0x14);
const RAIL: Color32 = Color32::from_rgb(0x10, 0x11, 0x0d);
const RAISED: Color32 = Color32::from_rgb(0x28, 0x2a, 0x21);
/// A box in the page.
const BOX: Color32 = Color32::from_rgb(0x1f, 0x21, 0x1a);
const LINE: Color32 = Color32::from_rgb(0x30, 0x32, 0x28);
const TEXT: Color32 = Color32::from_rgb(0xec, 0xeb, 0xe2);
const DIM: Color32 = Color32::from_rgb(0xa8, 0xa8, 0x99);
/// The lime of the logo's outline: the main button, what is chosen, progress.
const ACCENT: Color32 = Color32::from_rgb(0x9b, 0xcf, 0x46);
/// Behind something chosen, and the text on ACCENT.
const CHOSEN: Color32 = Color32::from_rgb(0x32, 0x3d, 0x1d);
const INK: Color32 = Color32::from_rgb(0x14, 0x1a, 0x08);
const RED: Color32 = Color32::from_rgb(0xf0, 0x7a, 0x68);
const AMBER: Color32 = Color32::from_rgb(0xe3, 0xb0, 0x5e);

enum Screen {
    Choose,
    Running,
    Done,
    Failed(String),
}

struct App {
    art: egui::TextureHandle,
    wordmark: egui::TextureHandle,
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
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("mw2nx Setup Tool")
            .with_icon(icon)
            .with_inner_size([960.0, 680.0])
            .with_min_inner_size([880.0, 580.0]),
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
            let texture = |name: &str, png: &[u8]| -> Result<egui::TextureHandle, Box<dyn std::error::Error + Send + Sync>> {
                let i = eframe::icon_data::from_png_bytes(png)?;
                let image = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
                let smooth = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
                Ok(cc.egui_ctx.load_texture(name, image, smooth))
            };
            let app = App {
                art: texture("rail", include_bytes!("../assets/rail.png"))?,
                wordmark: texture("wordmark", include_bytes!("../assets/wordmark.png"))?,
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

fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, semibold()))
}

fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).size(14.0).color(DIM)
}

fn style(ctx: &egui::Context) {
    use egui::{FontFamily::*, TextStyle};
    // Barlow first; egui's own fonts stay behind it for the characters it lacks.
    let mut fonts = egui::FontDefinitions::default();
    for (name, data) in [
        ("Barlow", &include_bytes!("../assets/Barlow-Regular.ttf")[..]),
        ("Barlow SemiBold", &include_bytes!("../assets/Barlow-SemiBold.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_static(data)));
    }
    let regular = fonts.families.get_mut(&Proportional).unwrap();
    let mut heavy = regular.clone();
    regular.insert(0, "Barlow".into());
    heavy.insert(0, "Barlow SemiBold".into());
    fonts.families.insert(semibold(), heavy);
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Heading, FontId::new(28.0, semibold())),
            (TextStyle::Body, FontId::new(16.0, Proportional)),
            (TextStyle::Button, FontId::new(15.0, Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, Monospace)),
            (TextStyle::Small, FontId::new(14.0, Proportional)),
        ]
        .into();
        s.spacing.item_spacing = vec2(10.0, 8.0);
        s.spacing.button_padding = vec2(14.0, 7.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.slider_width = 170.0;
        s.spacing.slider_rail_height = 4.0;
        s.spacing.scroll.bar_width = 8.0;
        let v = &mut s.visuals;
        (v.panel_fill, v.window_fill, v.extreme_bg_color) = (BG, BG, RAIL);
        v.text_edit_bg_color = Some(RAISED);
        v.window_stroke = Stroke::new(1.0, LINE);
        (v.window_corner_radius, v.menu_corner_radius) = (CornerRadius::same(8), CornerRadius::same(6));
        (v.selection.bg_fill, v.selection.stroke) = (CHOSEN, Stroke::new(1.0, ACCENT));
        v.slider_trailing_fill = true;
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        for (w, fill) in [
            (&mut v.widgets.inactive, RAISED),
            (&mut v.widgets.hovered, Color32::from_rgb(0x36, 0x39, 0x2d)),
            (&mut v.widgets.active, Color32::from_rgb(0x40, 0x44, 0x35)),
            (&mut v.widgets.open, Color32::from_rgb(0x36, 0x39, 0x2d)),
        ] {
            (w.bg_fill, w.weak_bg_fill, w.fg_stroke) = (fill, fill, Stroke::new(1.5, TEXT));
            (w.bg_stroke, w.corner_radius, w.expansion) = (Stroke::NONE, CornerRadius::same(5), 0.0);
        }
        v.widgets.active.bg_stroke = Stroke::new(1.5, ACCENT); // also what has the keyboard focus
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Danger,
    Plain,
    /// Text only.
    Quiet,
}

fn button(ui: &mut egui::Ui, text: impl Into<String>, kind: Kind, enabled: bool) -> egui::Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        let filled = match kind {
            Kind::Primary if enabled => Some((ACCENT, Color32::from_rgb(0xae, 0xe0, 0x5c))),
            Kind::Danger => Some((RED, Color32::from_rgb(0xff, 0x94, 0x83))),
            _ => None,
        };
        if let Some((fill, hovered)) = filled {
            (w.inactive.weak_bg_fill, w.hovered.weak_bg_fill, w.active.weak_bg_fill) = (fill, hovered, hovered);
            w.active.bg_stroke.color = TEXT;
            for w in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                w.fg_stroke.color = INK;
            }
        }
        if kind == Kind::Quiet {
            for w in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                w.weak_bg_fill = Color32::TRANSPARENT;
            }
            w.inactive.fg_stroke.color = DIM;
            ui.spacing_mut().button_padding.x = 0.0;
        }
        let text = if matches!(kind, Kind::Primary | Kind::Danger) {
            ui.spacing_mut().button_padding = vec2(22.0, 8.0);
            bold(text, 16.0)
        } else {
            RichText::new(text)
        };
        ui.add_enabled(enabled, egui::Button::new(text))
    })
    .inner
}

/// Buttons side by side, one of them chosen: the index of the one clicked.
fn segmented(ui: &mut egui::Ui, labels: &[&str], chosen: Option<usize>) -> Option<usize> {
    let font = FontId::proportional(15.0);
    let galleys: Vec<_> = labels.iter().map(|l| ui.painter().layout_no_wrap(l.to_string(), font.clone(), Color32::PLACEHOLDER)).collect();
    let (pad, height) = (12.0, 30.0);
    let width = galleys.iter().map(|g| g.size().x + 2.0 * pad).sum::<f32>();
    let (rect, all) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    ui.painter().rect_filled(rect, 5, RAISED);
    let (mut x, mut clicked) = (rect.left(), None);
    for (i, g) in galleys.into_iter().enumerate() {
        let cell = egui::Rect::from_min_size(pos2(x, rect.top()), vec2(g.size().x + 2.0 * pad, height));
        x = cell.right();
        let r = ui.interact(cell, all.id.with(i), egui::Sense::click());
        if r.clicked() {
            clicked = Some(i);
        }
        let color = if chosen == Some(i) {
            ui.painter().rect_filled(cell, 5, CHOSEN);
            ACCENT
        } else if r.hovered() {
            TEXT
        } else {
            DIM
        };
        let color = if ui.is_enabled() { color } else { DIM };
        focus_ring(ui, &r);
        ui.painter().galley(cell.center() - g.size() / 2.0, g, color);
    }
    clicked
}

fn focus_ring(ui: &egui::Ui, r: &egui::Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect, 5, Stroke::new(1.5, ACCENT), egui::StrokeKind::Inside);
    }
}

fn toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(42.0, 24.0), egui::Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time_and_easing(r.id, *on, 0.15, egui::emath::easing::cubic_out);
    let off = if r.hovered() { Color32::from_rgb(0x4a, 0x4e, 0x3e) } else { Color32::from_rgb(0x3c, 0x3f, 0x32) };
    let p = ui.painter();
    p.rect_filled(rect, 12, off.lerp_to_gamma(ACCENT, t));
    p.circle_filled(pos2(egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t), rect.center().y), 8.0, TEXT.lerp_to_gamma(INK, t));
    if r.has_focus() {
        p.rect_stroke(rect.expand(3.0), 15, Stroke::new(1.5, ACCENT), egui::StrokeKind::Inside);
    }
    r
}

/// An entry of the rail, with a mark at its right end.
fn nav(ui: &mut egui::Ui, text: &str, chosen: bool, page: bool, state: Option<Mark>) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), if page { 30.0 } else { 36.0 }), egui::Sense::click());
    if chosen {
        ui.painter().rect_filled(rect, 5, CHOSEN);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 5, RAISED);
    }
    focus_ring(ui, &r);
    let color = if chosen {
        ACCENT
    } else if r.hovered() || !page {
        TEXT
    } else {
        DIM
    };
    let font = if page { FontId::proportional(15.0) } else { FontId::new(17.0, semibold()) };
    ui.painter().text(rect.left_center() + vec2(if page { 28.0 } else { 14.0 }, 0.0), Align2::LEFT_CENTER, text, font, color);
    if let Some(state) = state {
        mark(ui, egui::Rect::from_center_size(rect.right_center() - vec2(20.0, 0.0), Vec2::splat(14.0)), state);
    }
    r.clicked()
}

fn modal(id: &str) -> egui::Modal {
    let frame = egui::Frame::new().fill(BG).stroke(Stroke::new(1.0, LINE)).corner_radius(8).inner_margin(24);
    egui::Modal::new(egui::Id::unique(id)).frame(frame)
}

/// The bar at the bottom of a screen: its buttons, from the right. Goes before the screen's own content.
fn footer(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let margin = egui::Margin::symmetric(32, 14);
    egui::Panel::bottom("footer").resizable(false).frame(egui::Frame::new().fill(BG).inner_margin(margin)).show(ui, add);
}

fn buttons(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(ui.available_width(), 38.0);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), add);
}

/// What is left of the window after the rail and the footer.
fn body(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let margin = egui::Margin { left: 32, right: 32, top: 28, bottom: 16 };
    egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(margin)).show(ui, add);
}

fn title(ui: &mut egui::Ui, text: &str, subtitle: &str) {
    ui.heading(text);
    ui.add_space(-4.0);
    ui.label(RichText::new(subtitle).color(DIM));
    ui.add_space(16.0);
}

/// Lines cut off with an ellipsis, and a button at the right of them, in a box of the given height.
fn with_button<R>(ui: &mut egui::Ui, rect: egui::Rect, lines: &[RichText], add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
    let r = add(&mut row);
    let left = row.available_rect_before_wrap();
    let height = lines.iter().map(|l| if l.text().is_empty() { 0.0 } else { 20.0 }).sum::<f32>();
    let area = egui::Rect::from_center_size(left.center(), vec2(left.width(), height));
    let mut text = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)));
    text.spacing_mut().item_spacing.y = 2.0;
    for l in lines {
        text.add(egui::Label::new(l.clone()).truncate());
    }
    r
}

/// The disc, drawn: chosen or not.
fn draw_disc(p: &egui::Painter, c: egui::Pos2, color: Color32) {
    let s = Stroke::new(2.0, color);
    p.circle_stroke(c, 27.0, s);
    p.circle_stroke(c, 9.0, s);
    p.circle_filled(c, 2.5, color);
    for start in [-0.35_f32, std::f32::consts::PI - 0.35] {
        let arc = (0..=8).map(|i| c + 18.0 * Vec2::angled(start - i as f32 * 0.11)).collect();
        p.add(egui::Shape::line(arc, s));
    }
}

/// A round mark: done (a tick), current (a spinner), to do (a ring), or failed (a cross).
fn mark(ui: &egui::Ui, rect: egui::Rect, state: Mark) {
    let (c, r, p) = (rect.center(), rect.width() / 2.0, ui.painter());
    let line = |pts: Vec<egui::Pos2>, w: f32| p.add(egui::Shape::line(pts, Stroke::new(w, INK)));
    match state {
        Mark::Done => {
            p.circle_filled(c, r, ACCENT);
            let k = r / 8.0;
            line(vec![pos2(c.x - 3.6 * k, c.y + 0.2 * k), pos2(c.x - 1.0 * k, c.y + 2.8 * k), pos2(c.x + 3.8 * k, c.y - 2.6 * k)], 2.0 * k.max(0.8));
        }
        Mark::Failed => {
            p.circle_filled(c, r, RED);
            let d = r * 0.38;
            line(vec![pos2(c.x - d, c.y - d), pos2(c.x + d, c.y + d)], r / 4.0);
            line(vec![pos2(c.x + d, c.y - d), pos2(c.x - d, c.y + d)], r / 4.0);
        }
        Mark::Current => {
            egui::Spinner::new().size(rect.width()).color(ACCENT).paint_at(ui, rect);
        }
        Mark::Todo => {
            p.circle_stroke(c, r - 1.0, Stroke::new(1.5, Color32::from_rgb(0x4a, 0x4e, 0x3e)));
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

    fn choose_iso(&mut self) {
        match choose(false) {
            Some(p) => (self.iso, self.hint) = (Some(p), None),
            None if cfg!(not(windows)) => self.hint = Some("No file chooser here: drop the .iso on this window."),
            None => {}
        }
    }

    fn choose_screen(&mut self, ui: &mut egui::Ui) {
        footer(ui, |ui| {
            buttons(ui, |ui| {
                if button(ui, "Start", Kind::Primary, self.iso.is_some()).clicked() {
                    self.start();
                }
                if let Some(hint) = self.hint {
                    ui.label(dim(hint).color(AMBER));
                } else if self.iso.is_none() {
                    ui.label(dim("Choose your disc image first."));
                }
            })
        });
        body(ui, |ui| {
            title(ui, "Install", "Makes the game files and the shader libraries from your own Modern Warfare 2 disc.");

            // The whole box takes a click; the button is for the keyboard, and says so.
            let (rect, zone) = ui.allocate_exact_size(vec2(ui.available_width(), 116.0), egui::Sense::CLICK);
            let dropping = ui.input(|i| !i.raw.hovered_files.is_empty());
            let edge = if dropping { ACCENT } else { Color32::from_rgb(0x5a, 0x5e, 0x4b) };
            let fill = if dropping || zone.hovered() { RAISED } else { BOX };
            ui.painter().rect_filled(rect, 8, fill);
            if self.iso.is_some() && !dropping {
                ui.painter().rect_stroke(rect, 8, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
            } else {
                let r = rect.shrink(1.0);
                let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                ui.painter().extend(egui::Shape::dashed_line(&corners, Stroke::new(1.5, edge), 7.0, 5.0));
            }
            let on = self.iso.is_some() || dropping;
            draw_disc(ui.painter(), rect.left_center() + vec2(54.0, 0.0), if on { ACCENT } else { DIM });
            let (lines, action) = match &self.iso {
                Some(iso) if !dropping => {
                    let folder = iso.parent().map(|p| p.display().to_string()).unwrap_or_default();
                    ([bold(iso.file_name().unwrap_or_default().to_string_lossy(), 17.0), dim(folder)], "Change…")
                }
                _ => ([bold("Drop your disc image here", 17.0), dim("The .iso of your Xbox 360 disc")], "Choose…"),
            };
            let inner = egui::Rect::from_min_max(rect.min + vec2(102.0, 0.0), rect.max - vec2(20.0, 0.0));
            if with_button(ui, inner, &lines, |ui| button(ui, action, Kind::Plain, true).clicked()) || zone.clicked() {
                self.choose_iso();
            }

            ui.add_space(20.0);
            ui.label(bold("Output folder", 16.0));
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 68.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 8, BOX);
            ui.painter().rect_stroke(rect, 8, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
            let lines = [RichText::new(self.out.display().to_string()), dim("Needs about 10 GB of free space.")];
            if with_button(ui, rect.shrink2(vec2(20.0, 0.0)), &lines, |ui| button(ui, "Change…", Kind::Plain, true).clicked())
                && let Some(p) = choose(true)
            {
                self.out = p;
            }

            ui.add_space(20.0);
            ui.label(bold("What happens", 16.0));
            ui.spacing_mut().interact_size.y = 20.0;
            for line in [
                "Your disc is checked first; nothing is downloaded before that.",
                "Title Update 6 and Microsoft's shader compiler are downloaded.",
                "The disc is extracted and both shader libraries are built: 10 to 30 minutes.",
            ] {
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(8.0, 20.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 2.5, DIM);
                    ui.label(RichText::new(line).color(DIM));
                });
            }
        });
    }

    /// The steps down a line; under the current one its progress, or why it failed.
    fn steps(&self, ui: &mut egui::Ui, error: Option<&str>) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut last: Option<egui::Rect> = None;
        for (i, label) in STEPS.iter().enumerate() {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), egui::Sense::hover());
            let at = egui::Rect::from_center_size(row.left_center() + vec2(10.0, 0.0), Vec2::splat(18.0));
            if let Some(last) = last {
                let color = if i <= self.step { ACCENT.gamma_multiply(0.55) } else { LINE };
                ui.painter().vline(at.center().x, last.bottom() + 3.0..=at.top() - 3.0, Stroke::new(1.5, color));
            }
            last = Some(at);
            let (state, font, color) = match i.cmp(&self.step) {
                std::cmp::Ordering::Less => (Mark::Done, FontId::proportional(16.0), TEXT),
                std::cmp::Ordering::Equal if error.is_some() => (Mark::Failed, FontId::new(16.0, semibold()), TEXT),
                std::cmp::Ordering::Equal => (Mark::Current, FontId::new(16.0, semibold()), TEXT),
                std::cmp::Ordering::Greater => (Mark::Todo, FontId::proportional(16.0), DIM),
            };
            mark(ui, at, state);
            ui.painter().text(row.left_center() + vec2(34.0, 0.0), Align2::LEFT_CENTER, *label, font, color);
            if i != self.step {
                continue;
            }
            egui::Frame::new().inner_margin(egui::Margin { left: 34, right: 0, top: 2, bottom: 10 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if let Some(error) = error {
                    ui.add(egui::Label::new(RichText::new(error).size(15.0).color(RED)).wrap().selectable(true));
                    return;
                }
                let (text, fraction) = self.progress.clone().unwrap_or_default();
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
                ui.painter().rect_filled(bar, 3, RAISED);
                ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * fraction.clamp(0.0, 1.0)), 3, ACCENT);
                let text = if text.trim().is_empty() { "Working…" } else { text.trim() };
                ui.add(egui::Label::new(dim(text)).truncate());
            });
        }
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.y = 8.0;
    }

    fn details(&self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(dim("Details")).show_unindented(ui, |ui| {
            egui::Frame::new().fill(RAIL).corner_radius(5).inner_margin(10).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(ui.available_height().max(90.0)).stick_to_bottom(true).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for line in &self.log {
                        ui.label(RichText::new(line).monospace().color(DIM));
                    }
                });
            });
        });
    }

    fn running_screen(&mut self, ui: &mut egui::Ui) {
        body(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let top = ui.cursor().right_top() + vec2(0.0, 18.0);
                ui.painter().text(top, Align2::RIGHT_CENTER, mmss(self.started.elapsed()), FontId::proportional(20.0), DIM);
                title(ui, "Making your game files", "Keep this window open. If it stops, start it again to carry on.");
                self.steps(ui, None);
                self.details(ui);
            });
        });
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }

    fn done_screen(&mut self, ui: &mut egui::Ui) {
        footer(ui, |ui| {
            buttons(ui, |ui| {
                if button(ui, "Open folder", Kind::Primary, true).clicked() {
                    open_folder(&self.out);
                }
                if button(ui, "Close", Kind::Plain, true).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(dim("These files come from your disc: never share them.").color(AMBER));
                });
            })
        });
        body(ui, |ui| {
            let (at, _) = ui.allocate_exact_size(Vec2::splat(52.0), egui::Sense::hover());
            mark(ui, at, Mark::Done);
            ui.add_space(8.0);
            title(ui, "Your files are ready", &format!("Finished in {}", mmss(self.took)));
            let path = self.out.join("atmosphere").display().to_string();
            for (i, line) in [
                "Copy this folder to the root of your SD card (merge it with the one there):",
                "Install the NSP on the console.",
                "Start Call of Duty: Modern Warfare 2 from the HOME menu.",
            ]
            .iter()
            .enumerate()
            {
                ui.horizontal(|ui| {
                    ui.add_sized([18.0, 24.0], egui::Label::new(bold((i + 1).to_string(), 16.0).color(ACCENT)));
                    ui.label(*line);
                });
                if i == 0 {
                    egui::Frame::new().outer_margin(egui::Margin { left: 28, ..Default::default() }).fill(RAIL).corner_radius(5).show(ui, |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), egui::Sense::hover());
                        let lines = [RichText::new(&path)];
                        if with_button(ui, rect.shrink2(vec2(14.0, 0.0)), &lines, |ui| button(ui, "Copy path", Kind::Quiet, true).clicked()) {
                            ui.ctx().copy_text(path.clone());
                        }
                    });
                }
                ui.add_space(8.0);
            }
        });
    }

    fn failed_screen(&mut self, ui: &mut egui::Ui, error: String) {
        footer(ui, |ui| {
            buttons(ui, |ui| {
                if button(ui, "Try again", Kind::Primary, true).clicked() {
                    self.start();
                }
                if button(ui, "Back", Kind::Plain, true).clicked() {
                    self.screen = Screen::Choose;
                }
            })
        });
        body(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                title(ui, "The setup stopped", "What is done is kept: try again to carry on.");
                self.steps(ui, Some(&error));
                self.details(ui);
            });
        });
    }

    /// The left side: where you are, over the game's art.
    fn rail(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let size = vec2(rect.width(), rect.width() * self.art.aspect_ratio().recip());
        let quiet = ui.ctx().animate_bool_with_time(egui::Id::unique("rail art"), self.settings_tab, 0.2);
        let art = egui::Rect::from_min_size(rect.left_bottom() - vec2(0.0, size.y), size);
        let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(self.art.id(), art, uv, Color32::WHITE.gamma_multiply(1.0 - 0.7 * quiet));

        egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 14, top: 20, bottom: 0 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            // Drawn larger than shown, to stay sharp; its lines fade out around it, so that the M is over the entries' text.
            let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), 67.0), egui::Sense::hover());
            let at = egui::Rect::from_min_size(space.min + vec2(8.0, 0.0), self.wordmark.resolution_vec2() / 2.6);
            ui.painter().image(self.wordmark.id(), at, uv, Color32::WHITE);
            ui.add_space(16.0);
            let state = match self.screen {
                Screen::Choose => None,
                Screen::Running => Some(Mark::Current),
                Screen::Done => Some(Mark::Done),
                Screen::Failed(_) => Some(Mark::Failed),
            };
            if nav(ui, "Install", !self.settings_tab, false, state) {
                self.settings_tab = false;
            }
            if nav(ui, "Settings", false, false, None) && !self.settings_tab {
                self.settings_tab = true;
                self.settings.follow(&self.out);
            }
            if self.settings_tab {
                for page in settings::pages() {
                    if nav(ui, page, self.settings.page == page, true, None) {
                        self.settings.page = page;
                    }
                }
            }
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

        egui::Panel::left("rail")
            .resizable(false)
            .exact_size(224.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(RAIL))
            .show(ui, |ui| self.rail(ui));
        if self.settings_tab {
            self.settings.show(ui);
        } else {
            match &self.screen {
                Screen::Choose => self.choose_screen(ui),
                Screen::Running => self.running_screen(ui),
                Screen::Done => self.done_screen(ui),
                Screen::Failed(error) => {
                    let error = error.clone();
                    self.failed_screen(ui, error)
                }
            }
        }

        if self.settings.ask(&ctx) {
            self.closing = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if self.confirm_close && running {
            let modal = modal("stop").show(&ctx, |ui| {
                ui.set_width(380.0);
                ui.label(bold("Stop the setup?", 20.0));
                ui.label(RichText::new("What is done is kept: start it again later to carry on.").color(DIM));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, "Stop", Kind::Danger, true).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if button(ui, "Keep going", Kind::Plain, true).clicked() {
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
        let modal = modal("unsaved settings").show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(bold("Unsaved settings", 20.0));
            ui.label(RichText::new(format!("Save the changed settings before {doing}?")).color(DIM));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if button(ui, "Save", Kind::Primary, true).clicked() {
                    answer = Some(true);
                }
                if button(ui, "Don't save", Kind::Plain, true).clicked() {
                    answer = Some(false);
                }
                if button(ui, "Cancel", Kind::Plain, true).clicked() {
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
        footer(ui, |ui| self.bar(ui));
        body(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(self.page);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(game) = segmented(ui, &GAMES.map(|(_, name)| name), Some(self.game)) {
                        self.game = game;
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let change = button(ui, "Change folder…", Kind::Quiet, true).on_hover_text("Your SD card, or the game's folder");
                    if change.clicked() {
                        match choose(true) {
                            Some(path) if self.dirty() => self.asking = Some(Leave::Folder(path)),
                            Some(path) => self.set_folder(&path),
                            None if cfg!(not(windows)) => self.status = ("No folder chooser here (zenity or kdialog).".into(), true),
                            None => {}
                        }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let path = self.folder.join(format!("{}.toml", GAMES[self.game].0)).display().to_string();
                        ui.add(egui::Label::new(dim(&path)).truncate()).on_hover_text(path);
                    });
                });
            });
            ui.add_space(4.0);
            // The scroll bar goes in the page's margin.
            let rect = ui.available_rect_before_wrap();
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.with_max_x(rect.right() + 16.0)));
            egui::ScrollArea::vertical().id_salt((self.game, self.page)).auto_shrink(false).show(&mut ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { right: 16, ..Default::default() }).show(ui, |ui| self.page_list(ui));
            });
        });
    }

    fn bar(&mut self, ui: &mut egui::Ui) {
        let (text, error) = &self.status;
        if !text.is_empty() {
            ui.add(egui::Label::new(dim(text).color(if *error { RED } else { ACCENT })).wrap());
        }
        let c = self.configs[self.game].as_ref();
        let other = 1 - self.game;
        let on_page = self.on_page();
        let dirty = self.dirty();
        let can_reset = c.is_some_and(|c| on_page.iter().any(|s| c.values[s.key] != *s.default_for(self.game)));
        let can_copy = c.zip(self.configs[other].as_ref()).is_some_and(|(c, o)| {
            on_page.iter().any(|s| s.games[other] && c.values[s.key] != o.values[s.key])
        });
        buttons(ui, |ui| {
            if button(ui, "Save", Kind::Primary, dirty).clicked() {
                self.save();
            }
            if button(ui, "Undo changes", Kind::Plain, dirty).clicked() {
                self.configs.iter_mut().flatten().for_each(GameConfig::undo);
                self.typing.clear();
                self.status = (String::new(), false);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                if button(ui, "Reset page", Kind::Quiet, can_reset).clicked() {
                    let c = self.configs[self.game].as_mut().unwrap();
                    for s in &on_page {
                        c.values.insert(s.key, s.default_for(self.game).clone());
                    }
                    self.typing.clear();
                    self.status = (String::new(), false);
                }
                if button(ui, format!("Copy page to {}", GAMES[other].1), Kind::Quiet, can_copy).clicked() {
                    let values = self.configs[self.game].as_ref().unwrap().values.clone();
                    let o = self.configs[other].as_mut().unwrap();
                    for s in on_page.iter().filter(|s| s.games[other]) {
                        o.values.insert(s.key, values[s.key].clone());
                    }
                    self.status = (format!("This page now also applies to {}. Save to keep it.", GAMES[other].1), false);
                }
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
                    ui.add_space(18.0);
                }
                group = s.group;
                if group != self.page {
                    ui.label(bold(group, 18.0));
                }
                ui.add(egui::Separator::default().spacing(6.0));
            }
            let on = s.needs.as_ref().is_none_or(|(key, value)| c.values[key] == *value);
            ui.horizontal(|ui| {
                let right = 300.0_f32.min(ui.available_width() * 0.5);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - right - 16.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if !on {
                        ui.disable();
                    }
                    if s.help.is_empty() {
                        ui.add_space(6.0); // level with its control
                    }
                    ui.label(s.title);
                    if !s.help.is_empty() {
                        ui.add(egui::Label::new(dim(s.help)).wrap());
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
            ui.add_space(8.0);
        }
    }
}

/// The widget that changes s, by its kind; true when it did.
fn control(ui: &mut egui::Ui, s: &Setting, c: &mut GameConfig, typing: &mut HashMap<&'static str, String>, mods: &[(V, String)]) -> bool {
    let value = c.values[s.key].clone();
    let mut choices = if s.key == "mw2mp_mod" { mods.to_vec() } else { s.choices.clone() };
    let mut new = None;
    if let (&V::Bool(mut on), true) = (&value, choices.is_empty()) {
        if toggle(ui, &mut on).changed() {
            new = Some(V::Bool(on));
        }
    } else if !choices.is_empty() {
        if !choices.iter().any(|(v, _)| *v == value) {
            choices.push((value.clone(), format!("{} (from the file)", value.text())));
        }
        let short = choices.len() <= 4 && choices.iter().map(|(_, l)| l.chars().count()).sum::<usize>() <= 34;
        if short {
            let labels: Vec<&str> = choices.iter().map(|(_, l)| l.as_str()).collect();
            if let Some(i) = segmented(ui, &labels, choices.iter().position(|(v, _)| *v == value)) {
                new = Some(choices[i].0.clone());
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
        ui.visuals_mut().selection.bg_fill = ACCENT;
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
        let edit = egui::TextEdit::singleline(text).desired_width(if name { 180.0 } else { 100.0 }).margin(vec2(10.0, 6.0)).text_color(if wrong { RED } else { TEXT });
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
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 212.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 8, BOX);
    let does = |b| match b {
        'A' => "Jump",
        'B' => "Crouch / prone",
        'X' => "Reload / use",
        _ => "Switch weapon",
    };
    // kFaceButtonsBy...: by position, B acts as A, A as B, Y as X and X as Y.
    let acts_as = |b| if !by_position { b } else { match b { 'B' => 'A', 'A' => 'B', 'Y' => 'X', _ => 'Y' } };
    let (cx, cy, d, r) = (rect.left() + (rect.width() * 0.27).max(170.0), rect.top() + 106.0, 40.0, 18.0);
    for (b, x, y, align) in [
        ('X', 0.0, -1.0, Align2::CENTER_BOTTOM),
        ('A', 1.0, 0.0, Align2::LEFT_CENTER),
        ('B', 0.0, 1.0, Align2::CENTER_TOP),
        ('Y', -1.0, 0.0, Align2::RIGHT_CENTER),
    ] {
        let at = pos2(cx + x * d, cy + y * d);
        p.circle(at, r, RAISED, Stroke::new(1.5, DIM));
        p.text(at, Align2::CENTER_CENTER, b, FontId::new(16.0, semibold()), TEXT);
        let gap = r + 8.0;
        p.text(at + vec2(x * gap, y * gap), align, does(acts_as(b)), FontId::proportional(14.0), TEXT);
    }
    let (x, mut y) = (rect.left() + rect.width() * 0.56, rect.top() + 32.0);
    for (name, what) in [
        ("ZL / ZR", "Aim / fire"),
        ("L / R", "Special / lethal grenade"),
        ("Left stick press", "Sprint"),
        ("Right stick press", "Melee"),
        ("+ / \u{2212}", "Pause / scoreboard"),
    ] {
        p.text(pos2(x, y), Align2::LEFT_CENTER, name, FontId::proportional(13.5), DIM);
        p.text(pos2(x + 110.0, y), Align2::LEFT_CENTER, what, FontId::proportional(13.5), TEXT);
        y += 23.0;
    }
    let note = "With the game's Default buttons. Its own Options menu has the other button and stick layouts.";
    let galley = p.layout(note.into(), FontId::proportional(13.5), DIM, (rect.right() - x - 10.0).max(50.0));
    p.galley(pos2(x, y - 4.0), galley, DIM);
}
