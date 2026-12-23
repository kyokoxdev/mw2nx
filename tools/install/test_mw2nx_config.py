"""Checks mw2nx_config.py: its settings against the REXCVAR_DEFINEs in the sources, and its edits of a settings file.

usage: python3 tools/install/test_mw2nx_config.py
"""
import os
import pathlib
import re
import tempfile
import tomllib
import unittest

import mw2nx_config as config

ROOT = pathlib.Path(__file__).resolve().parents[2]
# Defaults the definitions take from a macro or constant that the sources set per program or platform.
NAMED = {"MW2MP_SCENE_SCALE_DEFAULT": {"mw2sp": 75, "mw2mp": 70},
         "MW2MP_ANTIALIASING_DEFAULT": {"mw2sp": "fxaa", "mw2mp": "off"}, "MW2MP_FRAME_PACING_DEFAULT": "off",
         "REX_PRESENT_EFFECT_DEFAULT": "fsr",
         "rex::ui::Presenter::GuestOutputPaintConfig::kFsrSharpnessReductionDefault": 0.2}


def definitions():
    found = {}
    for folder in ("mw2mp/src", "mw2sp/src", "sdk/src"):
        for path in sorted((ROOT / folder).rglob("*")):
            if path.suffix in (".cpp", ".h"):
                text = path.read_text(encoding="utf-8", errors="replace")
                for m in re.finditer(r"REXCVAR_DEFINE_(\w+)\(\s*(\w+),\s*(\"[^\"]*\"|[^,]+),(.*?);\s*$", text, re.S | re.M):
                    found.setdefault(m[2], (m[1], m[3].strip(), m[4]))
    return found


class Catalogue(unittest.TestCase):
    def test_matches_the_sources(self):
        defs = definitions()
        for s in config.SETTINGS:
            with self.subTest(s.key):
                self.assertIn(s.key, defs)
                kind, default, rest = defs[s.key]
                default = NAMED[default] if default in NAMED else tomllib.loads("v = " + default)["v"]
                self.assertEqual(s.default, default)
                self.assertIs(type(s.default_for("mw2mp")), {"BOOL": bool, "STRING": str, "DOUBLE": float}.get(kind, int))
                allowed = re.search(r"\.allowed\(\{(.*?)\}\)", rest, re.S)
                self.assertEqual(bool(allowed), s.strict)
                if allowed:
                    accepted = set(re.findall(r'"([^"]*)"', allowed[1]))
                    self.assertLessEqual({str(v) for v, _ in s.choices}, accepted)
                limits = re.search(r"\.range\((-?[\d.]+), (-?[\d.]+)\)", rest)
                if limits:
                    self.assertEqual(s.limits, (float(limits[1]), float(limits[2])))

    def test_choices_are_accepted(self):
        for s in config.SETTINGS:
            for game in s.games:
                for value in (s.default_for(game), *(v for v, _ in s.choices)):
                    self.assertEqual(s.parse(value, game), value, s.key)
            if s.needs:
                self.assertIn(s.needs[0], [o.key for o in config.SETTINGS])


class Files(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.path = pathlib.Path(self.folder.name, "mw2mp.toml")

    def test_keeps_the_rest_of_the_file(self):
        self.path.write_bytes(b'# mine\r\nmw2mp_preset = "low" # fast\r\nunknown = 5\r\ninput_gyro=true\r\n\r\n[a]\r\nb = 1')
        c = config.GameConfig(self.folder.name, "mw2mp")
        self.assertEqual(c.values["mw2mp_preset"], "low")
        c.values.update(mw2mp_preset="high", input_gyro=False, mw2mp_mod="", mw2mp_scene_scale=85)
        c.save()
        self.assertEqual(self.path.read_bytes(), b'# mine\r\nmw2mp_preset = "high" # fast\r\nunknown = 5\r\n'
                         b'mw2mp_scene_scale = 85\r\nmw2mp_mod = ""\r\n\r\n[a]\r\nb = 1')
        self.assertEqual(c.changes(), {})

    def test_no_file(self):
        folder = os.path.join(self.folder.name, "new", "folder")
        c = config.GameConfig(folder, "mw2sp")
        c.save()
        self.assertFalse(os.path.exists(folder))
        c.values["present_fsr_sharpness_reduction"] = 0.5
        c.save()
        self.assertEqual(pathlib.Path(folder, "mw2sp.toml").read_text(), "present_fsr_sharpness_reduction = 0.5\n")

    def test_values_the_game_refuses(self):
        self.path.write_text('mw2mp_preset = "ultra"\nmw2mp_scene_scale = 20\nmw2mp_postprocess_gamma = 1.2\n'
                             'mw2mp_model_detail = 2\n')
        c = config.GameConfig(self.folder.name, "mw2mp")
        self.assertEqual(sorted(c.refused), ["mw2mp_postprocess_gamma", "mw2mp_preset", "mw2mp_scene_scale"])
        self.assertEqual((c.values["mw2mp_preset"], c.values["mw2mp_model_detail"]), ("very_low", 2.0))

    def test_never_damages_a_file(self):
        for text in ("not toml at all", '[mw2mp]\npreset = "low"\n', 'x = """\nmw2mp_preset = "low"\n"""\n'):
            with self.subTest(text):
                self.path.write_text(text)
                with self.assertRaises(config.ConfigError):
                    c = config.GameConfig(self.folder.name, "mw2mp")
                    c.values["mw2mp_preset"] = "high" if c.values["mw2mp_preset"] == "low" else "low"
                    c.save()
                self.assertEqual(self.path.read_text(), text)

    def test_folder(self):
        root = self.folder.name
        installed = os.path.join(root, "atmosphere", "contents", config.APP_ID)
        self.assertEqual(config.game_folder(root), installed)
        self.assertEqual(config.game_folder(installed), installed)
        os.mkdir(os.path.join(root, "game"))
        self.assertEqual(config.game_folder(root), root)

    def test_name(self):
        self.assertEqual(config.clean_name('  "Söap" MacTavish 141st '), "Sap MacTavish 1")


if __name__ == "__main__":
    unittest.main()
