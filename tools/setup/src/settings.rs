//! The game's settings files, mw2sp.toml (Campaign) and mw2mp.toml (Multiplayer): what the window's Settings tab
//! offers, and reading and changing the files. gui.rs draws the tab.
//!
//! settings() mirrors the REXCVAR_DEFINEs of the port: the tests below check every key, default and limit against the
//! sources (`cargo test` in tools/setup). Only settings that do something in MW2 belong here: mw2mp_fps_limit and
//! mw2mp_internal_resolution do not (ApplySettingsGraphics has no caller).
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use toml_edit::{DocumentMut, Item, TableLike, Value};

/// The two programs, by index: file name and what the player calls it.
pub const GAMES: [(&str, &str); 2] = [("mw2sp", "Campaign"), ("mw2mp", "Multiplayer")];
const SP: usize = 0;
const MP: usize = 1;

/// A setting's value; its kind is the default's.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl V {
    /// As the game reads it: every value goes through text there (Python's str(), so 2.0 is "2.0").
    pub fn text(&self) -> String {
        match self {
            V::Bool(b) => b.to_string(),
            V::Int(i) => i.to_string(),
            V::Float(f) => format!("{f:?}"),
            V::Str(s) => s.clone(),
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            V::Int(i) => Some(*i as f64),
            V::Float(f) => Some(*f),
            _ => None,
        }
    }

    fn toml(&self) -> Value {
        match self {
            V::Bool(b) => (*b).into(),
            V::Int(i) => (*i).into(),
            V::Float(f) => (*f).into(),
            V::Str(s) => s.as_str().into(),
        }
    }
}

impl From<bool> for V {
    fn from(b: bool) -> V {
        V::Bool(b)
    }
}
impl From<i32> for V {
    fn from(i: i32) -> V {
        V::Int(i.into())
    }
}
impl From<f64> for V {
    fn from(f: f64) -> V {
        V::Float(f)
    }
}
impl From<&str> for V {
    fn from(s: &str) -> V {
        V::Str(s.into())
    }
}

pub struct Setting {
    pub key: &'static str,
    pub page: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    default: [V; 2],
    pub choices: Vec<(V, String)>,
    /// The lowest and highest the game accepts.
    pub limits: Option<(f64, f64)>,
    /// With it, a slider over the limits.
    pub step: f64,
    pub unit: &'static str,
    /// The game refuses anything but the choices.
    pub strict: bool,
    pub games: [bool; 2],
    /// Only does something while that setting has that value.
    pub needs: Option<(&'static str, V)>,
}

fn s(key: &'static str, page: &'static str, group: &'static str, title: &'static str, help: &'static str, default: impl Into<V>) -> Setting {
    let d = default.into();
    Setting {
        key,
        page,
        group,
        title,
        help,
        default: [d.clone(), d],
        choices: vec![],
        limits: None,
        step: 0.0,
        unit: "",
        strict: false,
        games: [true, true],
        needs: None,
    }
}

impl Setting {
    fn mp(mut self, default: impl Into<V>) -> Self {
        self.default[MP] = default.into();
        self
    }
    fn choices<T: Into<V> + Copy>(mut self, choices: &[(T, &str)]) -> Self {
        self.choices = choices.iter().map(|&(v, label)| (v.into(), label.to_string())).collect();
        self
    }
    fn same(mut self, values: &[&str]) -> Self {
        self.choices = values.iter().map(|&v| (V::from(v), v.to_string())).collect();
        self
    }
    fn limits(mut self, low: f64, high: f64) -> Self {
        self.limits = Some((low, high));
        self
    }
    fn slider(mut self, step: f64, unit: &'static str) -> Self {
        (self.step, self.unit) = (step, unit);
        self
    }
    fn strict(mut self) -> Self {
        self.strict = true;
        self
    }
    fn only(mut self, game: usize) -> Self {
        self.games = [game == SP, game == MP];
        self
    }
    fn needs(mut self, key: &'static str, value: impl Into<V>) -> Self {
        self.needs = Some((key, value.into()));
        self
    }

    pub fn default_for(&self, game: usize) -> &V {
        &self.default[game]
    }

    /// text as the game reads it (is_str: it was a string in the file), or None where the game refuses it and keeps
    /// its default.
    pub fn parse(&self, text: &str, is_str: bool, game: usize) -> Option<V> {
        let value = match self.default_for(game) {
            V::Bool(_) => match text {
                "true" | "1" => V::Bool(true),
                "false" | "0" => V::Bool(false),
                _ => return None,
            },
            V::Str(_) => V::Str(text.to_string()),
            V::Int(_) => {
                let f: f64 = text.trim().parse().ok()?;
                V::Int(f.is_finite().then_some(f.trunc() as i64)?)
            }
            V::Float(_) => V::Float(text.trim().parse().ok()?),
        };
        if matches!(value, V::Str(_)) && !is_str {
            return None;
        }
        if self.strict && !self.choices.iter().any(|(v, _)| *v == value) {
            return None;
        }
        if let (Some((low, high)), Some(x)) = (self.limits, value.num())
            && !(low <= x && x <= high)
        {
            return None;
        }
        Some(value)
    }
}

pub fn settings() -> &'static [Setting] {
    static ALL: OnceLock<Vec<Setting>> = OnceLock::new();
    ALL.get_or_init(|| {
        const SPEEDS: &[&str] = &["0.25", "0.50", "0.75", "1.00", "1.25", "1.50", "2.00", "2.50", "3.00", "4.00"];
        const CUSTOM: (&str, &str) = ("mw2mp_postprocess", "custom");
        vec![
            // Graphics
            s("mw2mp_preset", "Graphics", "Quality", "Preset",
              "Shadows, dynamic lights, screen effects, decals, debris and texture detail. Lower is faster.", "very_low")
                .choices(&[("very_low", "Very low"), ("low", "Low"), ("medium", "Medium"), ("high", "High")]).strict(),
            s("mw2mp_scene_scale", "Graphics", "Quality", "3D resolution",
              "Percent of the Xbox 360's 1024x600 on each axis. The HUD stays at 1280x720. Lower is faster and blurrier.", 75)
                .mp(70).limits(50.0, 100.0).slider(5.0, "%"),
            s("mw2mp_adaptive_shadows", "Graphics", "Quality", "Adaptive shadows",
              "Turns shadows and dynamic lights off while the game is overloaded, then back on.", true),
            s("mw2mp_draw_distance", "Graphics", "Distance", "Draw distance",
              "In game units, up to 100000. -1 keeps each level's own distance.", -1).limits(-1.0, 100000.0),
            s("mw2mp_model_detail", "Graphics", "Distance", "Simplify distant models",
              "How much sooner models switch to simpler versions. Higher is faster.", 0.0)
                .choices(&[(0.0, "Preset's choice"), (1.0, "1x (original)"), (1.25, "1.25x"), (1.5, "1.5x"), (2.0, "2x"),
                           (3.0, "3x"), (4.0, "4x")]).limits(0.0, 8.0),
            s("mw2mp_model_detail_animated", "Graphics", "Distance", "Simplify distant characters",
              "The same for characters, weapons and vehicles.", 0.0)
                .choices(&[(0.0, "Preset's choice"), (1.0, "1x (original)"), (1.25, "1.25x"), (1.5, "1.5x"), (2.0, "2x"),
                           (2.5, "2.5x"), (3.0, "3x"), (4.0, "4x")]).limits(0.0, 8.0).only(SP),
            s("mw2mp_model_cull_reach", "Graphics", "Distance", "Hide small distant props",
              "Hides far-away props up to this size. Only works with the Very low preset.", 128.0)
                .choices(&[(0.0, "Off"), (64.0, "Small (64)"), (128.0, "Medium (128)"), (256.0, "Large (256)"),
                           (512.0, "Very large (512)")]).limits(0.0, 1024.0).needs("mw2mp_preset", "very_low"),
            s("mw2mp_occlusion_cull", "Graphics", "Distance", "Skip hidden objects",
              "Does not draw what the last frame showed to be behind walls. Something stepping out from cover can \
               appear a frame late.", true).only(SP),
            s("mw2mp_frame_pacing", "Graphics", "Frame rate", "Steady 30 FPS in heavy scenes",
              "Locks to 30 FPS where the game cannot hold about 40.", "off")
                .choices(&[("off", "Off"), ("auto", "Automatic")]).strict(),
            s("mw2mp_show_fps", "Graphics", "Frame rate", "FPS counter", "Shows the frame rate at the top left.", false),

            // Image
            s("mw2mp_antialiasing", "Image", "Sharpness", "Anti-aliasing",
              "FXAA smooths jagged edges, for some GPU time and a slightly softer picture.", "fxaa")
                .mp("off").choices(&[("off", "Off"), ("fxaa", "FXAA")]).strict(),
            s("present_effect", "Image", "Sharpness", "Upscaling",
              "How the finished picture reaches the screen. FSR also upscales to 1080p when docked.", "fsr")
                .choices(&[("fsr", "FSR 1"), ("cas", "CAS (lighter)"), ("bilinear", "None")]).strict(),
            s("present_fsr_sharpness_reduction", "Image", "Sharpness", "FSR softness",
              "0 is the sharpest, 2 has almost no sharpening.", 0.2)
                .limits(0.0, 2.0).slider(0.1, "").needs("present_effect", "fsr"),
            s("mw2mp_postprocess", "Image", "Color", "Color filter", "Pick Custom to set the values below yourself.", "off")
                .choices(&[("off", "Off (original)"), ("cinema", "Cinema"), ("vivid", "Vivid"), ("warm", "Warm"),
                           ("cold", "Cold"), ("sepia", "Sepia"), ("noir", "Noir"), ("matrix", "Matrix"), ("crt", "CRT"),
                           ("custom", "Custom")]).strict(),
            s("mw2mp_postprocess_brightness", "Image", "Color", "Brightness", "", "0.00")
                .same(&["-0.20", "-0.15", "-0.10", "-0.05", "0.00", "+0.05", "+0.10", "+0.15", "+0.20"]).strict()
                .needs(CUSTOM.0, CUSTOM.1),
            s("mw2mp_postprocess_contrast", "Image", "Color", "Contrast", "", "1.00")
                .same(&["0.70", "0.80", "0.90", "1.00", "1.10", "1.20", "1.30", "1.40"]).strict().needs(CUSTOM.0, CUSTOM.1),
            s("mw2mp_postprocess_saturation", "Image", "Color", "Saturation", "0.00 is black and white.", "1.00")
                .same(&["0.00", "0.25", "0.50", "0.75", "1.00", "1.10", "1.20", "1.35", "1.50", "2.00"]).strict()
                .needs(CUSTOM.0, CUSTOM.1),
            s("mw2mp_postprocess_vibrance", "Image", "Color", "Vibrance", "Boosts the paler colors more.", "0.00")
                .same(&["-0.50", "-0.25", "0.00", "+0.15", "+0.25", "+0.50", "+0.75", "+1.00"]).strict()
                .needs(CUSTOM.0, CUSTOM.1),
            s("mw2mp_postprocess_temperature", "Image", "Color", "Temperature", "Plus is warmer, minus is colder.", "0.00")
                .same(&["-1.00", "-0.75", "-0.50", "-0.25", "0.00", "+0.25", "+0.50", "+0.75", "+1.00"]).strict()
                .needs(CUSTOM.0, CUSTOM.1),
            s("mw2mp_postprocess_gamma", "Image", "Color", "Gamma", "Above 1 brightens the midtones.", "1.00")
                .same(&["0.70", "0.80", "0.90", "1.00", "1.10", "1.20", "1.30"]).strict().needs(CUSTOM.0, CUSTOM.1),
            s("mw2mp_postprocess_vignette", "Image", "Color", "Vignette", "Darkens the edges.", "0.00")
                .same(&["0.00", "0.20", "0.30", "0.40", "0.55", "0.70", "1.00"]).strict().needs(CUSTOM.0, CUSTOM.1),
            s("mw2mp_postprocess_scanlines", "Image", "Color", "Scanlines", "", "0.00")
                .same(&["0.00", "0.25", "0.50", "0.75", "1.00"]).strict().needs(CUSTOM.0, CUSTOM.1),

            // Controls
            s("input_xbox_layout", "Controls", "Buttons", "Face buttons",
              "Match by the letter on the button, or by its place on an Xbox controller.", false)
                .choices(&[(false, "By letter"), (true, "By position (Xbox)")]),
            s("input_vibration", "Controls", "Buttons", "Vibration", "", false),
            s("input_gyro", "Controls", "Gyro aiming", "Gyro aiming",
              "Turn the controller, or the console in handheld, to aim. Works together with the right stick.", false),
            s("input_gyro_mode", "Controls", "Gyro aiming", "When it works", "", "always")
                .choices(&[("always", "Always"), ("aiming", "While aiming (ZL)")]).strict().needs("input_gyro", true),
            s("input_gyro_sensitivity_x", "Controls", "Gyro aiming", "Left-right speed", "", "1.00")
                .same(SPEEDS).strict().needs("input_gyro", true),
            s("input_gyro_sensitivity_y", "Controls", "Gyro aiming", "Up-down speed", "", "1.00")
                .same(SPEEDS).strict().needs("input_gyro", true),
            s("input_gyro_invert_x", "Controls", "Gyro aiming", "Invert left-right", "", false).needs("input_gyro", true),
            s("input_gyro_invert_y", "Controls", "Gyro aiming", "Invert up-down", "", false).needs("input_gyro", true),
            s("input_gyro_deadzone", "Controls", "Gyro aiming", "Dead zone",
              "Raise it if small turns do nothing, lower it if the camera drifts.", "0.20")
                .same(&["0.00", "0.10", "0.15", "0.20", "0.25", "0.30"]).strict().needs("input_gyro", true),

            // Console
            s("mw2mp_switch_gpu_mhz", "Console", "Performance", "Handheld GPU clock",
              "460 MHz is an official Switch profile: faster, but warmer and shorter battery life.", 0)
                .choices(&[(0, "System or sys-clk"), (384, "384 MHz"), (460, "460 MHz")]).strict(),
            s("mw2mp_switch_ram_1600", "Console", "Performance", "Allow 1600 MHz memory",
              "Accepts the faster GPU profile even if it also raises the memory clock.", false),
            s("mw2mp_cpu_cores", "Console", "Performance", "CPU cores", "The installed game can use all four.", 4)
                .choices(&[(4, "4"), (3, "3")]).limits(3.0, 4.0),
            s("mw2mp_job_wait_max_ms", "Console", "Performance", "Idle worker sleep", "Longer saves some CPU time and heat.", 4)
                .choices(&[(1, "1 ms (original)"), (2, "2 ms"), (4, "4 ms"), (8, "8 ms"), (16, "16 ms")]).only(SP),
            s("mw2mp_video_capture", "Console", "System", "Video capture",
              "Hold Capture to save the last 30 seconds. Uses 96 MB: turn it off if a level runs out of memory.", true),
            s("log_level", "Console", "System", "Log detail", "Use Info or Debug when reporting a bug.", "warn")
                .choices(&[("off", "Off"), ("critical", "Critical"), ("error", "Errors"), ("warn", "Warnings"),
                           ("info", "Info"), ("debug", "Debug"), ("trace", "Trace")]).strict(),

            // Player
            s("mw2mp_user_name", "Player", "Player", "Player name",
              "Up to 15 letters, digits and simple symbols. Leave empty to use the Switch user's name.", ""),
            s("mw2mp_mod", "Player", "Mods", "Script mod",
              "Folders in the game's mods folder. Bot Warfare adds bots to private matches.", "bot_warfare")
                .choices(&[("bot_warfare", "Bot Warfare"), ("", "None")]).only(MP),
        ]
    })
}

pub fn pages() -> Vec<&'static str> {
    let mut pages: Vec<&str> = vec![];
    for s in settings() {
        if !pages.contains(&s.page) {
            pages.push(s.page);
        }
    }
    pages
}

pub fn settings_for(game: usize) -> impl Iterator<Item = &'static Setting> {
    settings().iter().filter(move |s| s.games[game])
}

/// The name as the game keeps it (CleanUserName, mw2mp/src/mw2mp_app.h).
pub fn clean_name(text: &str) -> String {
    let kept: String = text.chars().filter(|&c| (' '..='~').contains(&c) && !"\";\\%^@".contains(c)).collect();
    kept.trim_matches(' ').chars().take(15).collect::<String>().trim_end_matches(' ').to_string()
}

/// The folder the settings files go in, from what the player picked: an SD card (or the setup's output), or the
/// game's own folder, installed or beside an NRO.
pub fn game_folder(picked: &Path) -> PathBuf {
    let installed = picked.join("atmosphere").join("contents").join(crate::APP_ID);
    if installed.is_dir() {
        return installed;
    }
    let own = picked.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(crate::APP_ID))
        || picked.join("game").exists()
        || GAMES.iter().any(|(g, _)| ["toml", "nro"].iter().any(|e| picked.join(format!("{g}.{e}")).exists()));
    if own { picked.to_path_buf() } else { installed }
}

/// A value in a file, for Setting::parse.
#[derive(Clone, Debug, PartialEq)]
enum Raw {
    Str(String),
    Text(String),
    Other,
}

fn raw(v: &Value) -> Raw {
    match v {
        Value::String(s) => Raw::Str(s.value().clone()),
        Value::Integer(i) => Raw::Text(i.value().to_string()),
        Value::Float(f) => Raw::Text(format!("{:?}", f.value())),
        Value::Boolean(b) => Raw::Text(b.value().to_string()),
        _ => Raw::Other,
    }
}

/// Keys as the game names them: [a] b = 1 is a_b.
fn flat(table: &dyn TableLike, prefix: &str, out: &mut HashMap<String, Raw>) {
    for (key, item) in table.iter() {
        let key = format!("{prefix}{key}");
        match item {
            Item::Table(t) => flat(t, &format!("{key}_"), out),
            Item::Value(Value::InlineTable(t)) => flat(t, &format!("{key}_"), out),
            Item::Value(v) => drop(out.insert(key, raw(v))),
            _ => drop(out.insert(key, Raw::Other)),
        }
    }
}

fn parse(text: &str, name: &str) -> Result<(DocumentMut, HashMap<String, Raw>), String> {
    let doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| format!("{name} is not valid TOML ({}). Fix or delete it; it has not been changed.", e.message()))?;
    let mut found = HashMap::new();
    flat(doc.as_table(), "", &mut found);
    Ok((doc, found))
}

/// text with each key set to its value, or removed for None. Every other line, comments included, stays as it is.
pub fn update_text(text: &str, changes: &[(&str, Option<V>)], name: &str) -> Result<String, String> {
    let refuse = || format!("{name} is laid out in a way this tool cannot change safely. Edit it by hand; it has not been changed.");
    let (mut doc, mut want) = parse(text, name)?;
    for (key, value) in changes {
        let root = doc.as_table_mut();
        // A key the game reads from inside a table ([mw2mp] preset) is left alone, not shadowed.
        if want.contains_key(*key) && !matches!(root.get(key), Some(Item::Value(_))) {
            return Err(refuse());
        }
        match value {
            None => {
                root.remove(key);
                want.remove(*key);
            }
            Some(v) => {
                let mut new = v.toml();
                want.insert(key.to_string(), raw(&new));
                match root.get_mut(key) {
                    Some(Item::Value(old)) => {
                        *new.decor_mut() = old.decor().clone(); // spacing and a comment after it
                        *old = new;
                    }
                    _ => drop(root.insert(key, Item::Value(new))),
                }
            }
        }
    }
    let mut result = doc.to_string();
    if text.contains("\r\n") {
        result = result.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if parse(&result, name)?.1 != want {
        return Err(refuse());
    }
    Ok(result)
}

/// One game's settings file: values holds what the window shows, save() writes what differs from the file.
pub struct GameConfig {
    pub game: usize,
    pub path: PathBuf,
    pub values: HashMap<&'static str, V>,
    saved: HashMap<&'static str, V>,
    /// Keys whose value in the file the game ignores.
    pub refused: Vec<&'static str>,
}

impl GameConfig {
    pub fn open(folder: &Path, game: usize) -> Result<GameConfig, String> {
        let path = folder.join(format!("{}.toml", GAMES[game].0));
        let mut c = GameConfig { game, path, values: HashMap::new(), saved: HashMap::new(), refused: vec![] };
        let (_, found) = parse(&c.read()?, &c.path.display().to_string())?;
        for s in settings_for(game) {
            let value = match found.get(s.key) {
                Some(Raw::Str(t)) => s.parse(t, true, game),
                Some(Raw::Text(t)) => s.parse(t, false, game),
                _ => None,
            };
            if value.is_none() && found.contains_key(s.key) {
                c.refused.push(s.key);
            }
            c.saved.insert(s.key, value.unwrap_or_else(|| s.default_for(game).clone()));
        }
        c.values = c.saved.clone();
        Ok(c)
    }

    fn read(&self) -> Result<String, String> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(format!("cannot read {}: {e}", self.path.display())),
        }
    }

    /// Settings at their default leave the file (None), so a later version's better default applies.
    pub fn changes(&self) -> Vec<(&'static str, Option<V>)> {
        settings_for(self.game)
            .filter(|s| self.values[s.key] != self.saved[s.key])
            .map(|s| (s.key, Some(self.values[s.key].clone()).filter(|v| v != s.default_for(self.game))))
            .collect()
    }

    pub fn undo(&mut self) {
        self.values = self.saved.clone();
    }

    pub fn save(&mut self) -> Result<(), String> {
        let changes = self.changes();
        if changes.is_empty() {
            return Ok(());
        }
        let name = self.path.display().to_string();
        let text = update_text(&self.read()?, &changes, &name)?; // the file as it is now, not as it was loaded
        let part = self.path.with_extension("toml.part");
        self.path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|_| fs::write(&part, text))
            .and_then(|_| fs::rename(&part, &self.path))
            .map_err(|e| format!("cannot write {name}: {e}"))?;
        self.saved = self.values.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// The REXCVAR_DEFINEs of the sources: key -> (kind, default, the rest up to the ';' ending its line).
    fn definitions() -> HashMap<String, (String, String, String)> {
        fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
            for e in fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, files);
                } else if p.extension().is_some_and(|x| x == "cpp" || x == "h") {
                    files.push(p);
                }
            }
        }
        let mut found = HashMap::new();
        for folder in ["mw2mp/src", "mw2sp/src", "sdk/src"] {
            let mut files = vec![];
            walk(&root().join(folder), &mut files);
            files.sort();
            for path in files {
                let bytes = fs::read(&path).unwrap();
                let text = String::from_utf8_lossy(&bytes);
                for (at, _) in text.match_indices("REXCVAR_DEFINE_") {
                    let t = &text[at + 15..];
                    let Some(open) = t.find('(') else { continue };
                    let kind = &t[..open];
                    let args = &t[open + 1..];
                    let Some(comma) = args.find(',') else { continue };
                    let key = args[..comma].trim();
                    if kind.is_empty() || !kind.chars().all(|c| c.is_alphanumeric() || c == '_') || !key.chars().all(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let rest = args[comma + 1..].trim_start();
                    let end = if rest.starts_with('"') { rest[1..].find('"').map(|i| i + 2) } else { rest.find(',') };
                    let Some(end) = end else { continue };
                    let default = rest[..end].trim().to_string();
                    let after = &rest[end..];
                    let Some(after) = after.trim_start().strip_prefix(',') else { continue };
                    // Up to the first ';' that ends a line.
                    let mut stop = None;
                    for (i, _) in after.match_indices(';') {
                        if after[i + 1..].split('\n').next().unwrap().trim().is_empty() {
                            stop = Some(i);
                            break;
                        }
                    }
                    let Some(stop) = stop else { continue };
                    found.entry(key.to_string()).or_insert((kind.to_string(), default, after[..stop].to_string()));
                }
            }
        }
        found
    }

    /// Defaults the definitions take from a macro or constant that the sources set per program or platform.
    fn named(name: &str) -> Option<[V; 2]> {
        let both = |sp: V, mp: V| Some([sp, mp]);
        match name {
            "MW2MP_SCENE_SCALE_DEFAULT" => both(75.into(), 70.into()),
            "MW2MP_ANTIALIASING_DEFAULT" => both("fxaa".into(), "off".into()),
            "MW2MP_FRAME_PACING_DEFAULT" => both("off".into(), "off".into()),
            "REX_PRESENT_EFFECT_DEFAULT" => both("fsr".into(), "fsr".into()),
            "rex::ui::Presenter::GuestOutputPaintConfig::kFsrSharpnessReductionDefault" => both(0.2.into(), 0.2.into()),
            _ => None,
        }
    }

    fn same(a: &V, b: &V) -> bool {
        a == b || a.num().is_some() && a.num() == b.num()
    }

    #[test]
    fn matches_the_sources() {
        let defs = definitions();
        for s in settings() {
            let (kind, default, rest) = defs.get(s.key).unwrap_or_else(|| panic!("{} is not defined in the sources", s.key));
            let default = named(default).unwrap_or_else(|| {
                let (doc, _) = parse(&format!("v = {default}"), "default").unwrap();
                let v = match doc.get("v").and_then(Item::as_value).unwrap() {
                    Value::String(t) => V::Str(t.value().clone()),
                    Value::Integer(i) => V::Int(*i.value()),
                    Value::Float(f) => V::Float(*f.value()),
                    Value::Boolean(b) => V::Bool(*b.value()),
                    other => panic!("{}: default {other}", s.key),
                };
                [v.clone(), v]
            });
            for g in [SP, MP] {
                assert!(same(s.default_for(g), &default[g]), "{}: default {:?}, sources {:?}", s.key, s.default_for(g), default[g]);
            }
            let kind_ok = match s.default_for(MP) {
                V::Bool(_) => kind == "BOOL",
                V::Str(_) => kind == "STRING",
                V::Float(_) => kind == "DOUBLE",
                V::Int(_) => !["BOOL", "STRING", "DOUBLE"].contains(&kind.as_str()),
            };
            assert!(kind_ok, "{}: {kind}", s.key);
            let allowed = rest.find(".allowed({").map(|i| &rest[i + 10..]).and_then(|a| a.find("})").map(|j| &a[..j]));
            assert_eq!(allowed.is_some(), s.strict, "{}: .allowed vs strict", s.key);
            if let Some(allowed) = allowed {
                let accepted: Vec<&str> = allowed.split('"').skip(1).step_by(2).collect();
                for (v, _) in &s.choices {
                    assert!(accepted.contains(&v.text().as_str()), "{}: {} not allowed", s.key, v.text());
                }
            }
            if let Some(i) = rest.find(".range(") {
                let args = &rest[i + 7..];
                let nums: Vec<Option<f64>> = args[..args.find(')').unwrap()].split(',').map(|x| x.trim().parse().ok()).collect();
                if let [Some(low), Some(high)] = nums[..] {
                    assert_eq!(s.limits, Some((low, high)), "{}", s.key);
                }
            }
        }
    }

    #[test]
    fn choices_are_accepted() {
        for s in settings() {
            for g in (0..2).filter(|&g| s.games[g]) {
                for v in std::iter::once(s.default_for(g)).chain(s.choices.iter().map(|(v, _)| v)) {
                    assert_eq!(s.parse(&v.text(), matches!(v, V::Str(_)), g).as_ref(), Some(v), "{}", s.key);
                }
            }
            if let Some((key, _)) = s.needs {
                assert!(settings().iter().any(|o| o.key == key), "{}", s.key);
            }
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mw2nx-settings-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn keeps_the_rest_of_the_file() {
        let dir = folder("rest");
        let path = dir.join("mw2mp.toml");
        fs::write(&path, b"# mine\r\nmw2mp_preset = \"low\" # fast\r\nunknown = 5\r\ninput_gyro=true\r\n\r\n[a]\r\nb = 1").unwrap();
        let mut c = GameConfig::open(&dir, MP).unwrap();
        assert_eq!(c.values["mw2mp_preset"], V::from("low"));
        c.values.insert("mw2mp_preset", "high".into());
        c.values.insert("input_gyro", false.into());
        c.values.insert("mw2mp_mod", "".into());
        c.values.insert("mw2mp_scene_scale", 85.into());
        c.save().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# mine\r\nmw2mp_preset = \"high\" # fast\r\nunknown = 5\r\nmw2mp_scene_scale = 85\r\nmw2mp_mod = \"\"\r\n\r\n[a]\r\nb = 1\r\n"
        );
        assert!(c.changes().is_empty());
    }

    #[test]
    fn no_file() {
        let dir = folder("none").join("new").join("folder");
        let mut c = GameConfig::open(&dir, SP).unwrap();
        c.save().unwrap();
        assert!(!dir.exists());
        c.values.insert("present_fsr_sharpness_reduction", 0.5.into());
        c.save().unwrap();
        assert_eq!(fs::read_to_string(dir.join("mw2sp.toml")).unwrap(), "present_fsr_sharpness_reduction = 0.5\n");
    }

    #[test]
    fn values_the_game_refuses() {
        let dir = folder("refused");
        fs::write(
            dir.join("mw2mp.toml"),
            "mw2mp_preset = \"ultra\"\nmw2mp_scene_scale = 20\nmw2mp_postprocess_gamma = 1.2\nmw2mp_model_detail = 2\n",
        )
        .unwrap();
        let c = GameConfig::open(&dir, MP).unwrap();
        let mut refused = c.refused.clone();
        refused.sort();
        assert_eq!(refused, ["mw2mp_postprocess_gamma", "mw2mp_preset", "mw2mp_scene_scale"]);
        assert_eq!((&c.values["mw2mp_preset"], &c.values["mw2mp_model_detail"]), (&V::from("very_low"), &V::Float(2.0)));
    }

    #[test]
    fn never_damages_a_file() {
        let dir = folder("damage");
        let path = dir.join("mw2mp.toml");
        for text in ["not toml at all", "[mw2mp]\npreset = \"low\"\n"] {
            fs::write(&path, text).unwrap();
            let result = GameConfig::open(&dir, MP).and_then(|mut c| {
                let new = if c.values["mw2mp_preset"] == V::from("low") { "high" } else { "low" };
                c.values.insert("mw2mp_preset", new.into());
                c.save()
            });
            assert!(result.is_err(), "{text}");
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        // A key that only looks like a setting, inside a string, is no setting.
        let text = "x = \"\"\"\nmw2mp_preset = \"low\"\n\"\"\"\n";
        fs::write(&path, text).unwrap();
        let mut c = GameConfig::open(&dir, MP).unwrap();
        assert_eq!(c.values["mw2mp_preset"], V::from("very_low"));
        c.values.insert("mw2mp_preset", "high".into());
        c.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{text}mw2mp_preset = \"high\"\n"));
    }

    #[test]
    fn game_folder_from_pick() {
        let dir = folder("pick");
        let installed = dir.join("atmosphere").join("contents").join(crate::APP_ID);
        assert_eq!(game_folder(&dir), installed);
        assert_eq!(game_folder(&installed), installed);
        fs::create_dir(dir.join("game")).unwrap();
        assert_eq!(game_folder(&dir), dir);
    }

    #[test]
    fn name() {
        assert_eq!(clean_name("  \"Söap\" MacTavish 141st "), "Sap MacTavish 1");
    }
}
