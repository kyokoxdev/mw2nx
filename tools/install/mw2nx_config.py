"""The game's settings files, mw2sp.toml (Campaign) and mw2mp.toml (Multiplayer): what the setup window offers, and
reading and changing the files. No window here; mw2nx_gui.py draws it.

SETTINGS mirrors the REXCVAR_DEFINEs of the port: test_mw2nx_config.py checks every key, default and limit against the
sources. Only settings that do something in MW2 belong here. Left out: mw2mp_sky_glow and mw2mp_visual_treatment (they
act on two shaders of another game, matched by hash), mw2mp_fps_limit and mw2mp_internal_resolution
(ApplySettingsGraphics has no caller).
"""
import dataclasses
import json
import os
import re
import tomllib

APP_ID = "01F2D6C0A9E40000"
GAMES = {"mw2sp": "Campaign", "mw2mp": "Multiplayer"}


class ConfigError(Exception):
    pass


@dataclasses.dataclass(frozen=True)
class Setting:
    key: str
    page: str
    group: str
    title: str
    help: str
    default: object  # its type is the setting's; a dict holds one per game
    choices: tuple = ()  # (value, label)
    limits: tuple = ()  # (lowest, highest) the game accepts
    step: float = 0  # with it, a slider over the limits
    unit: str = ""
    strict: bool = False  # the game refuses anything but the choices
    games: tuple = ("mw2sp", "mw2mp")
    needs: tuple = ()  # (key, value): only does something while that setting has that value

    def default_for(self, game):
        return self.default[game] if isinstance(self.default, dict) else self.default

    def parse(self, raw, game):
        """A TOML value as the game reads it (every value goes through text there), or None where the game refuses
        it and keeps its default."""
        kind = type(self.default_for(game))
        text = str(raw).lower() if isinstance(raw, bool) else str(raw)
        if kind is bool:
            return {"true": True, "1": True, "false": False, "0": False}.get(text)
        if kind is str:
            value = text if isinstance(raw, str) else None
        else:
            try:
                value = kind(float(text))
            except (ValueError, OverflowError):
                return None
        if value is None or self.strict and value not in [v for v, _ in self.choices]:
            return None
        if self.limits and not self.limits[0] <= value <= self.limits[1]:
            return None
        return value


def _same(*values):
    return tuple((v, v) for v in values)


_SPEEDS = _same("0.25", "0.50", "0.75", "1.00", "1.25", "1.50", "2.00", "2.50", "3.00", "4.00")
_CUSTOM = ("mw2mp_postprocess", "custom")
_GYRO = ("input_gyro", True)

SETTINGS = (
    # Graphics
    Setting("mw2mp_preset", "Graphics", "Quality", "Preset",
            "Shadows, dynamic lights, screen effects, decals, debris and texture detail. Lower is faster.",
            "very_low", (("very_low", "Very low"), ("low", "Low"), ("medium", "Medium"), ("high", "High")), strict=True),
    Setting("mw2mp_scene_scale", "Graphics", "Quality", "3D resolution",
            "Percent of the Xbox 360's 1024x600 on each axis. The HUD stays at 1280x720. Lower is faster and blurrier.",
            {"mw2sp": 75, "mw2mp": 70}, limits=(50, 100), step=5, unit="%"),
    Setting("mw2mp_adaptive_shadows", "Graphics", "Quality", "Adaptive shadows",
            "Turns shadows and dynamic lights off while the game is overloaded, then back on.", True),
    Setting("mw2mp_draw_distance", "Graphics", "Distance", "Draw distance",
            "In game units, up to 100000. -1 keeps each level's own distance.", -1, limits=(-1, 100000)),
    Setting("mw2mp_model_detail", "Graphics", "Distance", "Simplify distant models",
            "How much sooner models switch to simpler versions. Higher is faster.", 0.0,
            ((0.0, "Preset's choice"), (1.0, "1x (original)"), (1.25, "1.25x"), (1.5, "1.5x"), (2.0, "2x"),
             (3.0, "3x"), (4.0, "4x")), limits=(0, 8)),
    Setting("mw2mp_model_detail_animated", "Graphics", "Distance", "Simplify distant characters",
            "The same for characters, weapons and vehicles.", 0.0,
            ((0.0, "Preset's choice"), (1.0, "1x (original)"), (1.25, "1.25x"), (1.5, "1.5x"), (2.0, "2x"),
             (2.5, "2.5x"), (3.0, "3x"), (4.0, "4x")), limits=(0, 8), games=("mw2sp",)),
    Setting("mw2mp_model_cull_reach", "Graphics", "Distance", "Hide small distant props",
            "Hides far-away props up to this size. Only works with the Very low preset.", 128.0,
            ((0.0, "Off"), (64.0, "Small (64)"), (128.0, "Medium (128)"), (256.0, "Large (256)"),
             (512.0, "Very large (512)")), limits=(0, 1024), needs=("mw2mp_preset", "very_low")),
    Setting("mw2mp_frame_pacing", "Graphics", "Frame rate", "Steady 30 FPS in heavy scenes",
            "Locks to 30 FPS where the game cannot hold about 40.", "off", (("off", "Off"), ("auto", "Automatic")),
            strict=True),
    Setting("mw2mp_show_fps", "Graphics", "Frame rate", "FPS counter",
            "Shows the frame rate at the top left.", False),

    # Image
    Setting("mw2mp_antialiasing", "Image", "Sharpness", "Anti-aliasing",
            "FXAA smooths jagged edges, for some GPU time and a slightly softer picture.",
            {"mw2sp": "fxaa", "mw2mp": "off"}, (("off", "Off"), ("fxaa", "FXAA")), strict=True),
    Setting("present_effect", "Image", "Sharpness", "Upscaling",
            "How the finished picture reaches the screen. FSR also upscales to 1080p when docked.", "fsr",
            (("fsr", "FSR 1"), ("cas", "CAS (lighter)"), ("bilinear", "None")), strict=True),
    Setting("present_fsr_sharpness_reduction", "Image", "Sharpness", "FSR softness",
            "0 is the sharpest, 2 has almost no sharpening.", 0.2, limits=(0, 2), step=0.1,
            needs=("present_effect", "fsr")),
    Setting("mw2mp_postprocess", "Image", "Color", "Color filter",
            "Pick Custom to set the values below yourself.", "off",
            (("off", "Off (original)"), ("cinema", "Cinema"), ("vivid", "Vivid"), ("warm", "Warm"), ("cold", "Cold"),
             ("sepia", "Sepia"), ("noir", "Noir"), ("matrix", "Matrix"), ("crt", "CRT"), ("custom", "Custom")),
            strict=True),
    Setting("mw2mp_postprocess_brightness", "Image", "Color", "Brightness", "", "0.00",
            _same("-0.20", "-0.15", "-0.10", "-0.05", "0.00", "+0.05", "+0.10", "+0.15", "+0.20"), strict=True,
            needs=_CUSTOM),
    Setting("mw2mp_postprocess_contrast", "Image", "Color", "Contrast", "", "1.00",
            _same("0.70", "0.80", "0.90", "1.00", "1.10", "1.20", "1.30", "1.40"), strict=True, needs=_CUSTOM),
    Setting("mw2mp_postprocess_saturation", "Image", "Color", "Saturation", "0.00 is black and white.", "1.00",
            _same("0.00", "0.25", "0.50", "0.75", "1.00", "1.10", "1.20", "1.35", "1.50", "2.00"), strict=True,
            needs=_CUSTOM),
    Setting("mw2mp_postprocess_vibrance", "Image", "Color", "Vibrance", "Boosts the paler colors more.", "0.00",
            _same("-0.50", "-0.25", "0.00", "+0.15", "+0.25", "+0.50", "+0.75", "+1.00"), strict=True, needs=_CUSTOM),
    Setting("mw2mp_postprocess_temperature", "Image", "Color", "Temperature", "Plus is warmer, minus is colder.",
            "0.00", _same("-1.00", "-0.75", "-0.50", "-0.25", "0.00", "+0.25", "+0.50", "+0.75", "+1.00"), strict=True,
            needs=_CUSTOM),
    Setting("mw2mp_postprocess_gamma", "Image", "Color", "Gamma", "Above 1 brightens the midtones.", "1.00",
            _same("0.70", "0.80", "0.90", "1.00", "1.10", "1.20", "1.30"), strict=True, needs=_CUSTOM),
    Setting("mw2mp_postprocess_vignette", "Image", "Color", "Vignette", "Darkens the edges.", "0.00",
            _same("0.00", "0.20", "0.30", "0.40", "0.55", "0.70", "1.00"), strict=True, needs=_CUSTOM),
    Setting("mw2mp_postprocess_scanlines", "Image", "Color", "Scanlines", "", "0.00",
            _same("0.00", "0.25", "0.50", "0.75", "1.00"), strict=True, needs=_CUSTOM),

    # Controls
    Setting("input_xbox_layout", "Controls", "Buttons", "Face buttons",
            "Match by the letter on the button, or by its place on an Xbox controller.", False,
            ((False, "By letter"), (True, "By position (Xbox)"))),
    Setting("input_vibration", "Controls", "Buttons", "Vibration", "", False),
    Setting("input_gyro", "Controls", "Gyro aiming", "Gyro aiming",
            "Turn the controller, or the console in handheld, to aim. Works together with the right stick.", False),
    Setting("input_gyro_mode", "Controls", "Gyro aiming", "When it works", "", "always",
            (("always", "Always"), ("aiming", "While aiming (ZL)")), strict=True, needs=_GYRO),
    Setting("input_gyro_sensitivity_x", "Controls", "Gyro aiming", "Left-right speed", "", "1.00", _SPEEDS,
            strict=True, needs=_GYRO),
    Setting("input_gyro_sensitivity_y", "Controls", "Gyro aiming", "Up-down speed", "", "1.00", _SPEEDS,
            strict=True, needs=_GYRO),
    Setting("input_gyro_invert_x", "Controls", "Gyro aiming", "Invert left-right", "", False, needs=_GYRO),
    Setting("input_gyro_invert_y", "Controls", "Gyro aiming", "Invert up-down", "", False, needs=_GYRO),
    Setting("input_gyro_deadzone", "Controls", "Gyro aiming", "Dead zone",
            "Raise it if small turns do nothing, lower it if the camera drifts.", "0.20",
            _same("0.00", "0.10", "0.15", "0.20", "0.25", "0.30"), strict=True, needs=_GYRO),

    # Console
    Setting("mw2mp_switch_gpu_mhz", "Console", "Performance", "Handheld GPU clock",
            "460 MHz is an official Switch profile: faster, but warmer and shorter battery life.", 0,
            ((0, "System or sys-clk"), (384, "384 MHz"), (460, "460 MHz")), strict=True),
    Setting("mw2mp_switch_ram_1600", "Console", "Performance", "Allow 1600 MHz memory",
            "Accepts the faster GPU profile even if it also raises the memory clock.", False),
    Setting("mw2mp_cpu_cores", "Console", "Performance", "CPU cores", "The installed game can use all four.", 4,
            ((4, "4"), (3, "3")), limits=(3, 4)),
    Setting("mw2mp_job_wait_max_ms", "Console", "Performance", "Idle worker sleep",
            "Longer saves some CPU time and heat.", 4,
            ((1, "1 ms (original)"), (2, "2 ms"), (4, "4 ms"), (8, "8 ms"), (16, "16 ms")), games=("mw2sp",)),
    Setting("mw2mp_video_capture", "Console", "System", "Video capture",
            "Hold Capture to save the last 30 seconds. Uses 96 MB: turn it off if a level runs out of memory.", True),
    Setting("log_level", "Console", "System", "Log detail", "Use Info or Debug when reporting a bug.", "warn",
            (("off", "Off"), ("critical", "Critical"), ("error", "Errors"), ("warn", "Warnings"), ("info", "Info"),
             ("debug", "Debug"), ("trace", "Trace")), strict=True),

    # Player
    Setting("mw2mp_user_name", "Player", "Player", "Player name",
            "Up to 15 letters, digits and simple symbols. Leave empty to use the Switch user's name.", ""),
    Setting("mw2mp_mod", "Player", "Mods", "Script mod",
            "Folders in the game's mods folder. Bot Warfare adds bots to private matches.", "bot_warfare",
            (("bot_warfare", "Bot Warfare"), ("", "None")), games=("mw2mp",)),
)
PAGES = tuple(dict.fromkeys(s.page for s in SETTINGS))


def settings_for(game):
    return [s for s in SETTINGS if game in s.games]


def clean_name(text):
    """The name as the game keeps it (CleanUserName, mw2mp/src/mw2mp_app.h)."""
    return "".join(c for c in text if " " <= c <= "~" and c not in "\";\\%^@").strip(" ")[:15].rstrip(" ")


def game_folder(picked):
    """The folder the settings files go in, from what the player picked: an SD card (or the setup's output), or the
    game's own folder, installed or beside an NRO."""
    installed = os.path.join(picked, "atmosphere", "contents", APP_ID)
    if os.path.isdir(installed):
        return installed
    if os.path.basename(os.path.normpath(picked)).upper() == APP_ID or any(
            os.path.exists(os.path.join(picked, f)) for f in ("game", *(g + e for g in GAMES for e in (".toml", ".nro")))):
        return picked
    return installed


def _flat(table, prefix=""):
    """Keys as the game names them: [a] b = 1 is a_b."""
    flat = {}
    for key, value in table.items():
        flat.update(_flat(value, prefix + key + "_") if isinstance(value, dict) else {prefix + key: value})
    return flat


def _parse(text, name):
    try:
        return _flat(tomllib.loads(text))
    except tomllib.TOMLDecodeError as e:
        raise ConfigError(f"{name} is not valid TOML ({e}). Fix or delete it; it has not been changed.") from e


def _toml(value):
    if isinstance(value, bool):
        return "true" if value else "false"
    return json.dumps(value, ensure_ascii=False) if isinstance(value, str) else repr(value)


def update_text(text, changes, name="the settings file"):
    """text with each key of changes set to its value, or its line removed for None. Every other line, comments
    included, stays as it is."""
    want = _parse(text, name)
    lines = text.splitlines(keepends=True)
    newline = "\r\n" if "\r\n" in text else "\n"
    top = next((i for i, line in enumerate(lines) if line.lstrip().startswith("[")), len(lines))  # the first table
    head, tail = lines[:top], lines[top:]
    for key, value in changes.items():
        line_re = re.compile(rf"""([ \t]*(["']?){re.escape(key)}\2[ \t]*=[ \t]*)"""
                             r"""("(?:[^"\\]|\\.)*"|'[^']*'|[^#\r\n]*?)([ \t]*(?:#[^\r\n]*)?)(\r?\n|$)""")
        at = next((i for i, line in enumerate(head) if line_re.fullmatch(line)), None)
        if value is None:
            want.pop(key, None)
            if at is not None:
                del head[at]
            continue
        want[key] = value
        if at is not None:
            m = line_re.fullmatch(head[at])
            head[at] = m[1] + _toml(value) + m[4] + m[5]
        else:
            if head and not head[-1].endswith("\n"):
                head[-1] += newline
            blank = len(head)  # before the blank lines that set the first table apart
            while tail and blank and not head[blank - 1].strip():
                blank -= 1
            head.insert(blank, f"{key} = {_toml(value)}{newline}")
    result = "".join(head + tail)
    # A layout this does not understand (the key inside a table, a multi-line string) must not be damaged.
    if _parse(result, name) != want:
        raise ConfigError(f"{name} is laid out in a way this tool cannot change safely. Edit it by hand; it has not "
                          "been changed.")
    return result


class GameConfig:
    """One game's settings file: values holds what the window shows, save() writes what differs from the file."""

    def __init__(self, folder, game):
        self.game = game
        self.path = os.path.join(folder, game + ".toml")
        self.settings = settings_for(game)
        self.reload()

    def _read(self):
        try:
            with open(self.path, encoding="utf-8-sig", newline="") as f:
                return f.read()
        except FileNotFoundError:
            return ""
        except (OSError, UnicodeDecodeError) as e:
            raise ConfigError(f"cannot read {self.path}: {e}") from e

    def reload(self):
        found = _parse(self._read(), self.path)
        self.saved, self.refused = {}, []
        for s in self.settings:
            value = s.parse(found[s.key], self.game) if s.key in found else None
            if value is None:
                if s.key in found:
                    self.refused.append(s.key)
                value = s.default_for(self.game)
            self.saved[s.key] = value
        self.values = dict(self.saved)

    def changes(self):
        defaults = {s.key: s.default_for(self.game) for s in self.settings}
        return {k: None if v == defaults[k] else v for k, v in self.values.items() if v != self.saved[k]}

    def save(self):
        """Settings at their default leave the file, so a later version's better default applies."""
        changes = self.changes()
        if not changes:
            return
        text = update_text(self._read(), changes, self.path)  # the file as it is now, not as it was loaded
        try:
            os.makedirs(os.path.dirname(self.path), exist_ok=True)
            with open(self.path + ".part", "w", encoding="utf-8", newline="") as f:
                f.write(text)
            os.replace(self.path + ".part", self.path)
        except OSError as e:
            raise ConfigError(f"cannot write {self.path}: {e}") from e
        self.saved = dict(self.values)
