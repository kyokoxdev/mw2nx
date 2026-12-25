# Settings

mw2nx has no in-game settings pages of its own. The setup tool's **Settings** tab (`mw2nx_setup.py`) changes the ones
players need, and keeps everything else in the files. By hand, the options are settings in a TOML file next to the NRO:
`sdmc:/switch/mw2mp/mw2mp.toml` for Multiplayer and `sdmc:/switch/mw2sp/mw2sp.toml` for the Campaign. Installed from the NSP, both files live in the game's folder, `sdmc:/atmosphere/contents/01F2D6C0A9E40000/`; run as NROs
they sit next to each NRO. Both files are optional; a missing file means every default below. Keys are written as `name = value`, strings in quotes. The same
keys work as command-line options.

```toml
mw2mp_preset = "low"
mw2mp_show_fps = true
```

## Graphics

| Key | Default | What it does |
|---|---|---|
| `mw2mp_preset` | `"very_low"` | `high`, `medium`, `low` or `very_low`. Sets the game's own quality settings (shadow maps, dynamic lights, depth of field, distortion, clouds, decals, brass, corpses, physics objects), a draw distance, the detail of distant models and the texture detail. Held every frame below `high` |
| `mw2mp_draw_distance` | `-1` | Draw distance in game units. `-1` uses the preset's, `0` the level's own |
| `mw2mp_model_detail` | `0` | Multiplier for the distance at which models drop to a simpler version. `0` uses the preset's (1, 1.25, 1.5 and 2 from `high` to `very_low`) |
| `mw2mp_model_detail_animated` | `0` | Campaign: the same for characters, weapons and vehicles. `0` uses the preset's (1, 1.25, 2 and 2.5 from `high` to `very_low`) |
| `mw2mp_scene_scale` | Campaign `75`, Multiplayer `70` | The 3D scene's resolution in percent of the game's own 1024x600, per axis (75 = 768x448, 70 = 720x424); the HUD and output stay 1280x720. Needs a restart |
| `mw2mp_occlusion_cull` | `true` | Campaign: static models and world surfaces hidden behind the last finished frame's depth are not drawn (main view only, off in split screen). Something stepping out from behind cover can appear a frame or two late; `false` turns it off |
| `mw2mp_model_cull_reach` | `128` | `very_low` hides static props smaller than this many units once they pass their simplest version's distance. `0` is off |
| `mw2mp_antialiasing` | Campaign: FXAA, Multiplayer: off | Post-process anti-aliasing; the renderer has no MSAA |
| `mw2mp_internal_resolution` | `"auto"` | The resolution the scene is drawn at before it is scaled to the screen |
| `present_effect` | `"fsr"` | How the finished 1280x720 frame (HUD included) reaches the screen. `fsr` is AMD FSR 1: handheld it sharpens (RCAS), docked it upscales to 1080p (EASU) and then sharpens. `cas` is AMD's lighter sharpening, `bilinear` the plain stretch. Needs a restart |
| `present_fsr_sharpness_reduction` | `0.2` | Less FSR sharpening, in stops: `0` is the sharpest, `2` almost none. Needs a restart |
| `mw2mp_fps_limit` | `"60"` | Frame rate cap |
| `mw2mp_frame_pacing` | `"off"` | `auto` locks to 30 where most frames miss 60 but fit 30 and unlocks where 60 fits again. Off by default: a 30 lock felt sluggish and never held in testing |
| `mw2mp_adaptive_shadows` | `true` | Lowers shadow cost when frames run long |
| `mw2mp_postprocess` and `mw2mp_postprocess_*` | `"off"` | Brightness, contrast, saturation, vibrance, temperature, gamma, vignette and scanlines |
| `mw2mp_show_fps` | `false` | FPS counter |

## Switch

| Key | Default | What it does |
|---|---|---|
| `mw2mp_cpu_cores` | `4` | Cores to use. The installed game has four; an NRO has the fourth only when started from a forwarder with four cores enabled, otherwise three |
| `mw2mp_switch_gpu_mhz` | `0` | GPU clock when the console is handheld; `0` asks for nothing: the system's clock, or sys-clk's. `384` and `460` are the official profiles |
| `mw2mp_switch_ram_1600` | `false` | Raises the memory clock |
| `mw2mp_video_capture` | `true` | Installed game: hold the Capture button to save the last 30 seconds as a video. Recording takes 96 MB of the game's memory from the start; `false` gives it back to the game (try it if a level runs out of memory). Needs a restart |
| `mw2mp_job_wait_max_ms` | `4` | Campaign: how long a job worker with nothing to do sleeps between checks (1 to 16 ms; `1` is the game's own 1 ms poll). Longer saves CPU time and heat |

## Controls

| Key | Default | What it does |
|---|---|---|
| `input_xbox_layout` | `false` | `false`: the face buttons go by letter, A is the Xbox's A. `true`: by position, the bottom button (B) is the Xbox's A |
| `input_vibration` | `false` | Vibration |
| `input_gyro` | `false` | Gyro aiming, added to the right stick |
| `input_gyro_mode` | `"always"` | `always`, or `aiming` for only while ZL is held |
| `input_gyro_sensitivity_x`, `input_gyro_sensitivity_y` | `"1.00"` | Left-right and up-down speed, `"0.25"` to `"4.00"` |
| `input_gyro_invert_x`, `input_gyro_invert_y` | `false` | Swap the directions |
| `input_gyro_deadzone` | `"0.20"` | Where on the stick small turns start, `"0.00"` to `"0.30"` |

Stick and button layouts beyond this are in the game's own Options menu.

## Multiplayer

| Key | Default | What it does |
|---|---|---|
| `mw2mp_mod` | `"bot_warfare"` | The script mod to load; `""` for none. See [script-mods.md](script-mods.md) |
| `mw2mp_user_name` | `""` | The player's name. Empty uses the Switch user's name |

## Measuring

| Key | What it does |
|---|---|
| `mw2mp_benchmark` | Runs a timed window in a private match and writes the frame statistics |
| `mw2mp_preset_test_s` | Steps through the presets every N seconds, for an A/B in one run |
| `mw2mp_native_per_draw_stats_s` | Draw statistics every N seconds |

Logs go to `logs/` in the game's folder (next to the NRO when run as one): warnings and errors only, unless the toml
sets `log_level = "info"`. Anything under `mw2mp_native_*` is a renderer switch for development and is
documented in the source beside its definition.
