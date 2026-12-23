"""The setup window: an Install tab that runs mw2nx_setup.py's steps, and a Settings tab for the game's settings files
(mw2nx_config.py). Only Python's own tkinter; mw2nx_setup.py opens it."""
import os
import queue
import shutil
import struct
import subprocess
import sys
import threading
import tkinter as tk
import traceback
import zlib
from tkinter import filedialog, messagebox, ttk

import mw2nx_config as config

BG, PANEL, FIELD, LINE = "#14171a", "#1c2024", "#282d32", "#363c42"
TEXT, MUTED, FAINT = "#e9ecea", "#a3aba9", "#6d7674"
ACCENT, ACCENT_HOVER, ON_ACCENT = "#a4c639", "#b8d855", "#14171a"
ERROR = "#ff7b6b"
NEEDS_GB = 10


class Stopped(Exception):
    """The player pressed Stop."""


def open_window():
    """The empty main window. OSError where there is no display."""
    if os.name == "nt":
        import ctypes
        try:
            ctypes.windll.shcore.SetProcessDpiAwareness(1)  # sharp text on scaled screens
        except (AttributeError, OSError):
            pass
    try:
        return tk.Tk()
    except tk.TclError as e:
        raise OSError(str(e)) from e


def run(root, setup, out, jobs):
    App(root, setup, out, jobs)
    root.mainloop()


def switch_png(width, height, on, color, knob):
    """An on/off switch as a PNG with smooth edges, which Tk's own drawing has not."""
    def rgb(c):
        return [int(c[i:i + 2], 16) for i in (1, 3, 5)]
    r, rows = height / 2, []
    back, front = rgb(color), rgb(knob)
    knob_x = width - r if on else r
    for y in range(height):
        row = bytearray(b"\0")
        for x in range(width):
            px, py = x + .5, y + .5
            nearest = min(max(px, r), width - r)
            edge = min(max(r - ((px - nearest) ** 2 + (py - r) ** 2) ** .5 + .5, 0), 1)
            dot = min(max(r * .68 - ((px - knob_x) ** 2 + (py - r) ** 2) ** .5 + .5, 0), 1)
            row += bytes(round(b + (f - b) * dot) for b, f in zip(back, front)) + bytes([round(edge * 255)])
        rows.append(bytes(row))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(rows))) + chunk(b"IEND", b""))


class App:
    def __init__(self, root, setup, out, jobs):
        self.root = root
        self.scale = max(1.0, root.winfo_fpixels("1i") / 96)
        root.title("mw2nx setup")
        root.configure(bg=BG)
        root.minsize(self.px(780), self.px(520))
        width = min(self.px(980), root.winfo_screenwidth() - self.px(40))
        height = min(self.px(720), root.winfo_screenheight() - self.px(90))
        root.geometry(f"{width}x{height}")
        self.style()

        header = ttk.Frame(root, style="Bg.TFrame", padding=self.pad(24, 16, 24, 0))
        header.pack(fill="x")
        ttk.Label(header, text="Modern Warfare 2 NX", style="Title.TLabel").pack(side="left")
        bar = ttk.Frame(header, style="Bg.TFrame")
        bar.pack(side="right")
        ttk.Frame(root, style="Line.TFrame", height=1).pack(fill="x", pady=(self.px(12), 0))

        body = ttk.Frame(root, style="Bg.TFrame")
        body.pack(fill="both", expand=True)
        self.settings = SettingsTab(self, body, setup, out)
        self.install = InstallTab(self, body, setup, out, jobs)
        self.tab = tk.StringVar(value="install")
        for value, text in (("install", "Install"), ("settings", "Settings")):
            ttk.Radiobutton(bar, text=text, value=value, variable=self.tab, style="Tab.TRadiobutton",
                            command=self.show_tab).pack(side="left", padx=(self.px(6), 0))
        self.show_tab()
        root.protocol("WM_DELETE_WINDOW", self.close)

    def px(self, n):
        return round(n * self.scale)

    def pad(self, *n):
        return tuple(self.px(v) for v in n)

    def font(self, size, weight="normal"):
        return (self.family, -self.px(size), weight)

    def style(self):
        self.family = "Segoe UI" if os.name == "nt" else "TkDefaultFont"
        if os.name != "nt":
            from tkinter import font
            self.family = font.nametofont("TkDefaultFont").actual("family")
        s = ttk.Style(self.root)
        s.theme_use("clam")
        s.configure(".", background=PANEL, foreground=TEXT, font=self.font(14), bordercolor=LINE, lightcolor=PANEL,
                    darkcolor=PANEL, troughcolor=FIELD, focuscolor=ACCENT, insertcolor=TEXT,
                    selectbackground=ACCENT, selectforeground=ON_ACCENT)
        for name, color in (("TFrame", PANEL), ("Bg.TFrame", BG), ("Line.TFrame", LINE)):
            s.configure(name, background=color)
        for name, color, size, weight, bg in (
                ("TLabel", TEXT, 14, "normal", PANEL), ("Title.TLabel", TEXT, 20, "bold", BG),
                ("Head.TLabel", TEXT, 16, "bold", PANEL), ("Help.TLabel", MUTED, 12, "normal", PANEL),
                ("Off.TLabel", FAINT, 14, "normal", PANEL), ("OffHelp.TLabel", FAINT, 12, "normal", PANEL),
                ("Bg.TLabel", TEXT, 14, "normal", BG), ("BgHelp.TLabel", MUTED, 12, "normal", BG),
                ("BgError.TLabel", ERROR, 12, "normal", BG), ("Active.TLabel", ACCENT, 14, "bold", PANEL),
                ("Error.TLabel", ERROR, 14, "bold", PANEL)):
            s.configure(name, foreground=color, font=self.font(size, weight), background=bg)

        def button(name, bg, fg, hover, **more):
            s.configure(name, background=bg, foreground=fg, bordercolor=bg, lightcolor=bg, darkcolor=bg,
                        padding=self.pad(14, 7), relief="flat", anchor="center", **more)
            s.map(name, background=[("disabled", FIELD), ("active", hover)], foreground=[("disabled", FAINT)],
                  bordercolor=[("focus", TEXT), ("disabled", FIELD), ("active", hover)],
                  lightcolor=[("disabled", FIELD), ("active", hover)],
                  darkcolor=[("disabled", FIELD), ("active", hover)])
        button("TButton", FIELD, TEXT, LINE)
        button("Main.TButton", ACCENT, ON_ACCENT, ACCENT_HOVER, font=self.font(14, "bold"))

        # Radio buttons drawn as flat buttons: the tabs, the page list and the choices of a setting.
        layout = [("Button.border", {"sticky": "nswe", "border": "1", "children": [
            ("Radiobutton.padding", {"sticky": "nswe", "children": [("Radiobutton.label", {"sticky": "nswe"})]})]})]
        for name, bg, padding, anchor, chosen in (
                ("Tab.TRadiobutton", BG, (16, 7), "center", (ACCENT, ON_ACCENT)),
                ("Game.TRadiobutton", FIELD, (14, 6), "center", (ACCENT, ON_ACCENT)),
                ("Page.TRadiobutton", BG, (14, 9), "w", (FIELD, TEXT)),
                ("Choice.TRadiobutton", FIELD, (12, 5), "center", (ACCENT, ON_ACCENT))):
            s.layout(name, layout)
            s.configure(name, background=bg, foreground=MUTED, padding=self.pad(*padding), anchor=anchor,
                        relief="flat", bordercolor=bg, lightcolor=bg, darkcolor=bg, borderwidth=1)
            states = [("disabled", FIELD if bg != BG else BG), ("selected", chosen[0]), ("active", LINE)]
            s.map(name, background=states, lightcolor=states, darkcolor=states,
                  bordercolor=[("focus", TEXT), *states],
                  foreground=[("disabled", FAINT), ("selected", chosen[1]), ("active", TEXT)])

        size = self.px(40), self.px(22)
        self.switches = [tk.PhotoImage(master=self.root, data=switch_png(*size, on, color, knob), format="png")
                         for on, color, knob in ((False, LINE, MUTED), (True, ACCENT, ON_ACCENT),
                                                 (False, FIELD, LINE), (True, LINE, FIELD))]
        off, on, disabled, disabled_on = self.switches
        s.element_create("Switch.indicator", "image", off, ("disabled", "selected", disabled_on),
                         ("disabled", disabled), ("selected", on), width=size[0], sticky="w")
        s.layout("TCheckbutton", [("Checkbutton.focus", {"sticky": "nswe", "children": [
            ("Checkbutton.padding", {"sticky": "nswe", "children": [
                ("Switch.indicator", {"side": "left", "sticky": ""}),
                ("Checkbutton.label", {"side": "left", "sticky": "nswe"})]})]})])
        s.configure("TCheckbutton", padding=self.pad(3, 3))
        s.map("TCheckbutton", background=[("active", PANEL)], foreground=[("disabled", FAINT)])

        fields = dict(fieldbackground=FIELD, foreground=TEXT, bordercolor=FIELD, lightcolor=FIELD, darkcolor=FIELD,
                      padding=self.pad(8, 5))
        s.configure("TEntry", **fields)
        s.configure("TCombobox", background=FIELD, arrowcolor=MUTED, arrowsize=self.px(14), **fields)
        for name in ("TEntry", "TCombobox"):
            s.map(name, bordercolor=[("focus", ACCENT)], lightcolor=[("focus", ACCENT)], darkcolor=[("focus", ACCENT)],
                  fieldbackground=[("disabled", PANEL), ("readonly", FIELD)],
                  background=[("disabled", PANEL), ("active", LINE)],
                  foreground=[("disabled", FAINT)], arrowcolor=[("disabled", LINE)],
                  selectbackground=[("readonly", FIELD)], selectforeground=[("readonly", TEXT), ("disabled", FAINT)])
        for option, value in (("background", FIELD), ("foreground", TEXT), ("selectBackground", ACCENT),
                              ("selectForeground", ON_ACCENT), ("borderWidth", 0), ("font", self.font(14))):
            self.root.option_add("*TCombobox*Listbox." + option, value)
        s.configure("Horizontal.TScale", background=ACCENT, troughcolor=FIELD, bordercolor=FIELD, lightcolor=ACCENT,
                    darkcolor=ACCENT, gripcount=0, sliderlength=self.px(16), arrowsize=self.px(16))
        s.map("Horizontal.TScale", **{k: [("disabled", LINE), ("active", ACCENT_HOVER), ("focus", TEXT)]
                                      for k in ("background", "lightcolor", "darkcolor")})
        s.configure("Horizontal.TProgressbar", background=ACCENT, troughcolor=FIELD, bordercolor=FIELD,
                    lightcolor=ACCENT, darkcolor=ACCENT, thickness=self.px(8))
        s.configure("Vertical.TScrollbar", background=LINE, troughcolor=PANEL, bordercolor=PANEL, lightcolor=LINE,
                    darkcolor=LINE, gripcount=0, arrowcolor=MUTED, width=self.px(12), arrowsize=self.px(12))
        s.map("Vertical.TScrollbar", background=[("disabled", PANEL), ("active", FAINT)],
              lightcolor=[("disabled", PANEL)], darkcolor=[("disabled", PANEL)], arrowcolor=[("disabled", PANEL)])

    def show_tab(self):
        shown, hidden = self.install, self.settings
        if self.tab.get() == "settings":
            shown, hidden = hidden, shown
            self.settings.follow(self.install.out.get().strip())
        hidden.frame.pack_forget()
        shown.frame.pack(fill="both", expand=True)

    def close(self):
        if self.install.running and not messagebox.askyesno(
                "mw2nx setup", "The installation is still running. Stop it and close?\n\n"
                "Running it again carries on from the files already made.", parent=self.root):
            return
        if not self.settings.leave("closing"):
            return
        self.install.stop()
        self.root.destroy()


class InstallTab:
    """Runs setup.install in a thread. The thread only fills the queue; Tk belongs to the main one."""

    def __init__(self, app, parent, setup, out, jobs):
        self.app, self.setup = app, setup
        self.events, self.stopping, self.running = queue.Queue(), threading.Event(), False
        self.thread = None
        px, pad = app.px, app.pad
        self.frame = ttk.Frame(parent, style="Bg.TFrame", padding=pad(24, 20))
        self.frame.columnconfigure(0, weight=1)
        self.frame.rowconfigure(1, weight=1)

        form = ttk.Frame(self.frame, padding=pad(20, 16))
        form.grid(row=0, column=0, sticky="ew")
        form.columnconfigure(1, weight=1)
        self.iso, self.out = tk.StringVar(value=setup.find_iso() or ""), tk.StringVar(value=out)
        self.shaders, self.jobs = tk.BooleanVar(value=True), jobs
        self.inputs = []
        for row, (label, var, browse) in enumerate((("Disc image (.iso)", self.iso, self.pick_iso),
                                                    ("Output folder", self.out, self.pick_out))):
            ttk.Label(form, text=label).grid(row=row * 2, column=0, sticky="w", padx=(0, px(16)))
            entry = ttk.Entry(form, textvariable=var, font=app.font(14))
            button = ttk.Button(form, text="Browse", command=browse)
            entry.grid(row=row * 2, column=1, sticky="ew")
            button.grid(row=row * 2, column=2, padx=(px(8), 0))
            self.inputs += [entry, button]
        ttk.Label(form, style="Help.TLabel", text="Your own Xbox 360 disc, version 1.0.557 (USA/Europe).").grid(
            row=1, column=1, sticky="w", pady=(px(3), px(12)))
        self.space = ttk.Label(form, style="Help.TLabel")
        self.space.grid(row=3, column=1, sticky="w", pady=(px(3), px(12)))
        self.iso.trace_add("write", lambda *_: self.refresh())
        self.out.trace_add("write", lambda *_: self.refresh())
        check = ttk.Checkbutton(form, text="  Build the shader libraries (needed to play)", variable=self.shaders,
                                command=self.refresh)
        check.grid(row=4, column=1, sticky="w")
        self.inputs.append(check)

        work = ttk.Frame(self.frame, padding=pad(20, 16))
        work.grid(row=1, column=0, sticky="nsew", pady=(px(12), 0))
        work.columnconfigure(1, weight=1)
        work.rowconfigure(0, weight=1)
        steps = ttk.Frame(work)
        steps.grid(row=0, column=0, sticky="nw", padx=(0, px(24)))
        self.steps = {}
        for name, text in setup.STEPS.items():
            mark, label = ttk.Label(steps, width=2), ttk.Label(steps, text=text)
            row = len(self.steps)
            mark.grid(row=row, column=0, pady=px(4))
            label.grid(row=row, column=1, sticky="w")
            self.steps[name] = mark, label
        self.log = tk.Text(work, bg=BG, fg=MUTED, relief="flat", highlightthickness=0, wrap="word", height=4, width=20,
                           padx=px(12), pady=px(10), state="disabled", font=("TkFixedFont", -px(12)))
        self.log.tag_configure("error", foreground=ERROR)
        self.log.grid(row=0, column=1, sticky="nsew")
        bar = ttk.Scrollbar(work, command=self.log.yview)
        bar.grid(row=0, column=2, sticky="ns")
        self.log.configure(yscrollcommand=bar.set)

        foot = ttk.Frame(self.frame, style="Bg.TFrame")
        foot.grid(row=2, column=0, sticky="ew", pady=(px(16), 0))
        foot.columnconfigure(0, weight=1)
        self.bar = ttk.Progressbar(foot, maximum=1.0)
        self.bar.grid(row=0, column=0, sticky="ew", padx=(0, px(16)))
        self.status = ttk.Label(foot, style="BgHelp.TLabel")
        self.status.grid(row=1, column=0, sticky="w", pady=(px(4), 0))
        self.open = ttk.Button(foot, text="Open output folder", command=self.open_out)
        self.open.grid(row=0, column=1, rowspan=2, padx=(0, px(8)))
        self.button = ttk.Button(foot, style="Main.TButton", command=self.press, width=9)
        self.button.grid(row=0, column=2, rowspan=2)
        self.mark(None, "waiting")
        self.refresh()
        self.write("Pick your disc image and press Start. Nothing is downloaded until the disc checks out.\n\n"
                   "When it is done, copy the atmosphere folder to your SD card and install the NSP.")
        self.status["text"] = "Takes 10 to 40 minutes. Stop whenever you like; it carries on next time."

    def pick_iso(self):
        path = filedialog.askopenfilename(parent=self.app.root, title="Your Modern Warfare 2 disc image",
                                          filetypes=[("Disc images", "*.iso *.ISO"), ("All files", "*")])
        if path:
            self.iso.set(os.path.normpath(path))

    def pick_out(self):
        path = filedialog.askdirectory(parent=self.app.root, title="Where to make the SD card's folders")
        if path:
            self.out.set(os.path.normpath(path))

    def refresh(self):
        """What depends on the form: the free space, the steps that run, the buttons."""
        folder = os.path.abspath(self.out.get() or ".")
        while not os.path.isdir(folder) and os.path.dirname(folder) != folder:
            folder = os.path.dirname(folder)
        try:
            free = f"{shutil.disk_usage(folder).free / 2 ** 30:.0f} GB free, about {NEEDS_GB} GB needed."
        except OSError:
            free = "This folder cannot be reached."
        self.space["text"] = free
        self.open.state(["!disabled" if os.path.isdir(self.out.get()) else "disabled"])
        if self.running:
            self.button["text"] = "Stopping" if self.stopping.is_set() else "Stop"
            self.button.state(["disabled" if self.stopping.is_set() else "!disabled"])
        else:
            self.button["text"] = "Start"
            self.button.state(["!disabled" if self.iso.get().strip() and self.out.get().strip() else "disabled"])
            for name in ("mw2mp_shaders", "mw2sp_shaders"):
                self.steps[name][1]["style"] = "TLabel" if self.shaders.get() else "Off.TLabel"
        for widget in self.inputs:
            widget.state(["disabled" if self.running else "!disabled"])

    def mark(self, current, state):
        """The steps before current are done, current is in state, the later ones wait."""
        names = list(self.steps)
        at = names.index(current) if current else (len(names) if state == "done" else -1)
        for i, name in enumerate(names):
            mark, label = self.steps[name]
            skipped = not self.shaders.get() and name.endswith("_shaders")
            now = "skipped" if skipped else "done" if i < at else state if i == at else "waiting"
            mark["text"] = {"done": "\u2713", "running": "\u25b8", "failed": "\u2715"}.get(now, "\u00b7")
            mark["style"] = {"done": "Active.TLabel", "running": "Active.TLabel", "failed": "Error.TLabel"}.get(
                now, "Off.TLabel")
            label["style"] = {"running": "Active.TLabel", "failed": "Error.TLabel", "skipped": "Off.TLabel"}.get(
                now, "TLabel")

    def write(self, text, tag=""):
        self.log["state"] = "normal"
        self.log.insert("end", text + "\n", tag)
        self.log["state"] = "disabled"
        self.log.see("end")

    # The reporter setup.install calls, in the thread.
    def step(self, name):
        self.send("step", name)

    def say(self, text):
        self.send("say", text)

    def progress(self, text, done, total):
        self.send("progress", (text.strip(), done / total if total else 0))

    def send(self, kind, value):
        if self.stopping.is_set():
            raise Stopped
        self.events.put((kind, value))

    def press(self):
        if self.running:
            self.stopping.set()
            self.status["text"] = "Stopping after the current file"
            self.refresh()
            return
        self.running, self.current = True, "disc"
        self.stopping.clear()
        self.log["state"] = "normal"
        self.log.delete("1.0", "end")
        self.log["state"] = "disabled"
        self.status["text"] = ""
        self.refresh()
        self.setup.report = self
        args = self.iso.get().strip().strip('"'), self.out.get().strip(), self.jobs, self.shaders.get()
        self.thread = threading.Thread(target=self.work, args=args, daemon=True)
        self.thread.start()
        self.poll()

    def work(self, *args):
        try:
            self.setup.install(*args)
            end = "done", ""
        except Stopped:
            end = "stopped", ""
        except SystemExit as e:  # a problem with a message for the player
            end = "failed", str(e)
        except OSError as e:  # disk full, no permission, a file in use
            end = "failed", str(e)
        except Exception:
            end = "failed", traceback.format_exc()
        self.events.put(("end", end))

    def poll(self):
        shown = None
        while True:
            try:
                kind, value = self.events.get_nowait()
            except queue.Empty:
                break
            if kind == "progress":
                shown = value  # only the last one is worth drawing
            elif kind == "say":
                self.write(value)
            elif kind == "step":
                self.current, shown = value, ("", 0)
                self.mark(value, "running")
                self.refresh()  # the output folder exists by now
            else:
                self.finish(*value)
                return
        if shown and not self.stopping.is_set():
            self.status["text"], self.bar["value"] = shown
        self.app.root.after(100, self.poll)

    def finish(self, how, message):
        self.running = False
        self.refresh()
        if how == "done":
            self.mark(None, "done")
            self.bar["value"] = 1
            self.status["text"] = "Done. Copy the atmosphere folder to the root of your SD card."
            return
        self.mark(self.current, "failed" if how == "failed" else "waiting")
        self.bar["value"] = 0
        self.status["text"] = "Stopped. Start carries on from the files already made."
        if how == "failed":
            self.write(message, "error")
            self.status["text"] = "This step failed: see the message above."

    def stop(self):
        """For closing: gives the thread a moment to leave its files in order."""
        self.stopping.set()
        if self.thread:
            self.thread.join(5)

    def open_out(self):
        path = os.path.abspath(self.out.get())
        if os.name == "nt":
            os.startfile(path)
        else:
            subprocess.Popen(["open" if sys.platform == "darwin" else "xdg-open", path],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class SettingsTab:
    def __init__(self, app, parent, setup, out):
        self.app, self.kit = app, setup.HERE
        self.configs, self.rows = {}, {}
        self.folder, self.chosen = config.game_folder(out), False
        px, pad = app.px, app.pad
        self.frame = ttk.Frame(parent, style="Bg.TFrame", padding=pad(24, 20))
        self.frame.columnconfigure(1, weight=1)
        self.frame.rowconfigure(1, weight=1)

        top = ttk.Frame(self.frame, style="Bg.TFrame")
        top.grid(row=0, column=0, columnspan=2, sticky="ew", pady=(0, px(14)))
        self.game, self.page = tk.StringVar(value="mw2sp"), tk.StringVar(value=config.PAGES[0])
        for game, text in config.GAMES.items():
            ttk.Radiobutton(top, text=text, value=game, variable=self.game, style="Game.TRadiobutton",
                            command=self.build).pack(side="left", padx=(0, px(4)))
        ttk.Button(top, text="Change folder", command=self.pick).pack(side="right", padx=(px(12), 0))
        self.where = ttk.Label(top, style="BgHelp.TLabel", anchor="e")
        self.where.pack(side="right", fill="x", expand=True, padx=(px(16), 0))
        self.where.bind("<Configure>", lambda _: self.show_path())

        pages = ttk.Frame(self.frame, style="Bg.TFrame")
        pages.grid(row=1, column=0, sticky="n", padx=(0, px(14)))
        for page in config.PAGES:
            ttk.Radiobutton(pages, text=page, value=page, variable=self.page, style="Page.TRadiobutton", width=13,
                            command=self.build).pack(fill="x", pady=(0, px(2)))

        panel = ttk.Frame(self.frame)
        panel.grid(row=1, column=1, sticky="nsew")
        panel.rowconfigure(0, weight=1)
        panel.columnconfigure(0, weight=1)
        self.canvas = tk.Canvas(panel, bg=PANEL, highlightthickness=0, width=px(200), height=px(100),
                                yscrollincrement=px(20))
        self.canvas.grid(row=0, column=0, sticky="nsew")
        bar = ttk.Scrollbar(panel, command=self.canvas.yview)
        bar.grid(row=0, column=1, sticky="ns")
        self.canvas.configure(yscrollcommand=bar.set)
        self.list = None
        self.canvas.bind("<Configure>", self.fit)
        root = app.root
        root.bind_all("<MouseWheel>", lambda e: self.scroll(e, -1 if e.delta > 0 else 1))
        root.bind_all("<Button-4>", lambda e: self.scroll(e, -1))
        root.bind_all("<Button-5>", lambda e: self.scroll(e, 1))
        for event in ("<MouseWheel>", "<Button-4>", "<Button-5>"):  # scrolling past a list must not change it
            root.unbind_class("TCombobox", event)

        foot = ttk.Frame(self.frame, style="Bg.TFrame")
        foot.grid(row=3, column=0, columnspan=2, sticky="ew", pady=(px(8), 0))
        self.save_button = ttk.Button(foot, text="Save", style="Main.TButton", command=self.save)
        self.save_button.pack(side="right")
        self.undo_button = ttk.Button(foot, text="Undo changes", command=self.undo)
        self.undo_button.pack(side="right", padx=px(8))
        self.copy_button = ttk.Button(foot, command=self.copy)
        self.copy_button.pack(side="right")
        self.default_button = ttk.Button(foot, text="Reset page", command=self.defaults)
        self.default_button.pack(side="right", padx=px(8))
        self.status = ttk.Label(self.frame, style="BgHelp.TLabel")
        self.status.grid(row=2, column=0, columnspan=2, sticky="ew", pady=(px(10), 0))
        self.status.bind("<Configure>", lambda e: self.status.configure(wraplength=e.width))
        self.load()

    # The files

    def load(self):
        self.configs, problems, refused = {}, [], []
        for game in config.GAMES:
            try:
                self.configs[game] = config.GameConfig(self.folder, game)
                refused += self.configs[game].refused
            except config.ConfigError as e:
                problems.append(str(e))
        self.build()
        if problems:
            self.tell("\n".join(problems), True)
        elif refused:
            self.tell("The game ignores these values in the file: " + ", ".join(dict.fromkeys(refused)), True)
        else:
            self.tell("")

    def dirty(self):
        return any(c.changes() for c in self.configs.values())

    def leave(self, doing):
        """Asks about unsaved changes; False: stay."""
        if not self.dirty():
            return True
        answer = messagebox.askyesnocancel("mw2nx setup", f"Save the changed settings before {doing}?",
                                           parent=self.app.root)
        return False if answer is None else self.save() if answer else True

    def follow(self, out):
        """The files in the Install tab's folder, read afresh, unless the player picked a folder here or has edits."""
        if out and not self.chosen and not self.dirty():
            self.folder = config.game_folder(out)
            self.load()

    def pick(self):
        path = filedialog.askdirectory(parent=self.app.root, title="Your SD card, or the game's folder")
        if path and self.leave("changing the folder"):
            self.folder, self.chosen = config.game_folder(os.path.normpath(path)), True
            self.load()

    def save(self):
        self.app.root.focus_set()  # a field left with text the game refuses goes back to its value
        self.app.root.update_idletasks()
        try:
            for c in self.configs.values():
                c.save()
        except config.ConfigError as e:
            messagebox.showerror("mw2nx setup", str(e), parent=self.app.root)
            return False
        finally:
            self.refresh()
        self.tell("Saved. Restart the game to apply."
                  + ("" if self.chosen else " Copy the atmosphere folder to your SD card."))
        return True

    def undo(self):
        for c in self.configs.values():
            c.values = dict(c.saved)
        self.build()
        self.tell("")

    def defaults(self):
        c = self.configs[self.game.get()]
        for s in self.on_page():
            c.values[s.key] = s.default_for(c.game)
        self.build()
        self.tell("")

    def copy(self):
        """This page's settings to the other game."""
        c, other = self.configs[self.game.get()], self.configs[self.other()]
        for s in self.on_page():
            if other.game in s.games:
                other.values[s.key] = c.values[s.key]
        self.refresh()
        self.tell(f"This page now also applies to {config.GAMES[other.game]}. Save to keep it.")

    # The page

    def other(self):
        return next(g for g in config.GAMES if g != self.game.get())

    def on_page(self):
        return [s for s in config.settings_for(self.game.get()) if s.page == self.page.get()]

    def tell(self, text, error=False):
        self.status.configure(text=text, style="BgError.TLabel" if error else "BgHelp.TLabel")

    def show_path(self):
        """The file's path, its start cut to what fits."""
        path = os.path.join(self.folder, self.game.get() + ".toml")
        from tkinter import font
        measure = font.Font(root=self.app.root, font=self.app.font(12)).measure
        room, text = self.where.winfo_width() - self.app.px(4), path
        while len(text) > 12 and measure(text) > room:
            text = "\u2026" + text.lstrip("\u2026")[1:]
        self.where["text"] = text

    def scroll(self, event, by):
        inside = str(event.widget).startswith(str(self.canvas))
        if inside and self.list and self.list.winfo_height() > self.canvas.winfo_height():
            self.canvas.yview_scroll(by * 3, "units")

    def fit(self, _=None):
        if self.list:
            self.canvas.itemconfigure(self.item, width=self.canvas.winfo_width())
            self.canvas.configure(scrollregion=(0, 0, 0, max(self.list.winfo_reqheight(), self.canvas.winfo_height())))

    def build(self):
        """Draws the chosen page of the chosen game."""
        px, pad = self.app.px, self.app.pad
        if self.list:
            self.list.destroy()
            self.canvas.delete("all")
        self.rows = {}
        self.list = ttk.Frame(self.canvas, padding=pad(20, 4, 20, 20))
        self.list.columnconfigure(0, weight=1)
        self.item = self.canvas.create_window(0, 0, window=self.list, anchor="nw")
        self.list.bind("<Configure>", self.fit)
        self.canvas.yview_moveto(0)
        self.show_path()
        c = self.configs.get(self.game.get())
        if c is None:
            ttk.Label(self.list, text="This settings file cannot be read.").grid(pady=px(16), sticky="w")
            self.refresh()
            return
        group, row = None, 0
        for s in self.on_page():
            if s.group != group:
                group = s.group
                ttk.Label(self.list, text=group, style="Head.TLabel").grid(
                    row=row, column=0, columnspan=2, sticky="w", pady=(px(16), px(4)))
                row += 1
            words = ttk.Frame(self.list)
            words.grid(row=row, column=0, sticky="ew", pady=px(7))
            title = ttk.Label(words, text=s.title)
            title.pack(anchor="w")
            text = ttk.Label(words, text=s.help, style="Help.TLabel", justify="left")
            if s.help:
                text.pack(anchor="w", fill="x")
                words.bind("<Configure>", lambda e, label=text: label.configure(wraplength=e.width - px(8)))
            holder = ttk.Frame(self.list)
            holder.grid(row=row, column=1, sticky="e", padx=(px(20), 0))
            self.rows[s.key] = s, title, text, self.control(holder, s, c)
            row += 1
            if s.key == "input_xbox_layout":
                self.pad_view = tk.Canvas(self.list, bg=BG, highlightthickness=0, height=px(190))
                self.pad_view.grid(row=row, column=0, columnspan=2, sticky="ew", pady=px(8))
                self.pad_view.bind("<Configure>", lambda _: self.draw_pad())
                row += 1
        self.refresh()

    def control(self, parent, s, c):
        """The widgets that change s, by its kind."""
        app, px, value = self.app, self.app.px, c.values[s.key]

        def put(new):
            if c.values[s.key] != new:
                c.values[s.key] = new
                self.tell("")
                self.refresh()
        choices = list(s.choices)
        if s.key == "mw2mp_mod":
            choices = self.mods()
        if isinstance(value, bool) and not choices:
            var = tk.BooleanVar(value=value)
            w = ttk.Checkbutton(parent, variable=var, command=lambda: put(var.get()))
            w.var = var
            w.pack()
            return [w]
        if choices:
            if value not in [v for v, _ in choices]:
                choices.append((value, f"{value} (from the file)"))
            labels = [text for _, text in choices]
            index = [v for v, _ in choices].index(value)
            if len(choices) <= 4 and sum(map(len, labels)) <= 34:
                var, widgets = tk.IntVar(value=index), []
                for i, text in enumerate(labels):
                    w = ttk.Radiobutton(parent, text=text, value=i, variable=var, style="Choice.TRadiobutton",
                                        command=lambda: put(choices[var.get()][0]))
                    w.var = var
                    w.pack(side="left", padx=(px(2), 0))
                    widgets.append(w)
                return widgets
            w = ttk.Combobox(parent, values=labels, state="readonly", font=app.font(14),
                             width=max(12, max(map(len, labels))))
            w.current(index)

            def picked(_):
                w.selection_clear()
                put(choices[w.current()][0])
            w.bind("<<ComboboxSelected>>", picked)
            w.pack()
            return [w]
        kind = type(value)
        if s.step:
            shown = ttk.Label(parent, width=6, anchor="e")
            low, high = s.limits

            def show(v):
                shown["text"] = f"{v:.1f}{s.unit}" if kind is float else f"{v}{s.unit}"

            def moved(text):
                v = kind(round(round(float(text) / s.step) * s.step, 3))
                show(v)
                put(v)
            w = ttk.Scale(parent, from_=low, to=high, value=value, command=moved, length=px(190), takefocus=True)

            def nudge(by):
                v = min(max(c.values[s.key] + by * s.step, low), high)
                w.set(v)
                return "break"
            for key, by in (("<Left>", -1), ("<Right>", 1), ("<Down>", -1), ("<Up>", 1)):
                w.bind(key, lambda _, by=by: nudge(by))
            show(value)
            w.pack(side="left")
            shown.pack(side="left")
            return [w]
        var = tk.StringVar(value=str(value))
        w = ttk.Entry(parent, textvariable=var, font=app.font(14), width=18 if kind is str else 10)

        def typed(*_):
            text = var.get()
            new = config.clean_name(text) if kind is str else s.parse(text, c.game)
            wrong = new is None or kind is str and new != text.strip(" ")
            w.configure(foreground=ERROR if wrong else TEXT)
            if new is not None:
                put(new)

        def left(_):  # what counts is what is kept
            var.set(str(c.values[s.key]))
        var.trace_add("write", typed)
        w.bind("<FocusOut>", left)
        w.var = var
        w.pack()
        return [w]

    def mods(self):
        """The mods the game and this kit have."""
        names = dict(next(s for s in config.SETTINGS if s.key == "mw2mp_mod").choices)
        for folder in (os.path.join(self.folder, "mods"), os.path.join(self.kit, "mods")):
            if os.path.isdir(folder):
                for name in sorted(os.listdir(folder)):
                    if os.path.isdir(os.path.join(folder, name)):
                        names.setdefault(name, name)
        return list(names.items())

    def refresh(self):
        """What depends on the values: settings that do nothing now, the buttons, the controller."""
        c = self.configs.get(self.game.get())
        for s, title, text, widgets in self.rows.values():
            on = not s.needs or c.values[s.needs[0]] == s.needs[1]
            title["style"] = "TLabel" if on else "Off.TLabel"
            text["style"] = "Help.TLabel" if on else "OffHelp.TLabel"
            for w in widgets:
                w.state(["!disabled" if on else "disabled"])
        dirty = self.dirty()
        for button in (self.save_button, self.undo_button):
            button.state(["!disabled" if dirty else "disabled"])
        self.default_button.state(["!disabled" if c and any(
            c.values[s.key] != s.default_for(c.game) for s in self.on_page()) else "disabled"])
        other = self.configs.get(self.other())
        self.copy_button["text"] = f"Copy page to {config.GAMES[self.other()]}"
        self.copy_button.state(["!disabled" if c and other and any(
            c.values[s.key] != other.values[s.key] for s in self.on_page() if other.game in s.games) else "disabled"])
        if "input_xbox_layout" in self.rows:
            self.draw_pad()

    def draw_pad(self):
        """What each button does in the game with the chosen layout and MW2's Default buttons."""
        v, px = self.pad_view, self.app.px
        v.delete("all")
        by_position = self.configs[self.game.get()].values["input_xbox_layout"]
        does = {"A": "Jump", "B": "Crouch / prone", "X": "Reload / use", "Y": "Switch weapon"}
        acts_as = dict(zip("BAYX", "ABXY")) if by_position else {b: b for b in "ABXY"}  # kFaceButtonsBy...
        cx, cy, d, r = v.winfo_width() * .27, px(88), px(40), px(18)
        for button, x, y, anchor, tx, ty in (("X", 0, -1, "s", 0, -1), ("A", 1, 0, "w", 1, 0),
                                             ("B", 0, 1, "n", 0, 1), ("Y", -1, 0, "e", -1, 0)):
            bx, by = cx + x * d, cy + y * d
            v.create_oval(bx - r, by - r, bx + r, by + r, fill=FIELD, outline=ACCENT, width=px(2))
            v.create_text(bx, by, text=button, fill=TEXT, font=self.app.font(15, "bold"))
            gap = r + px(8)
            v.create_text(bx + tx * gap, by + ty * gap, text=does[acts_as[button]], fill=TEXT, anchor=anchor,
                          font=self.app.font(13))
        rows = (("ZL / ZR", "Aim / fire"), ("L / R", "Special / lethal grenade"), ("Left stick press", "Sprint"),
                ("Right stick press", "Melee"), ("+ / \u2212", "Pause / scoreboard"))
        x, y = v.winfo_width() * .56, px(28)
        for name, what in rows:
            v.create_text(x, y, text=name, fill=MUTED, anchor="w", font=self.app.font(12))
            v.create_text(x + px(115), y, text=what, fill=TEXT, anchor="w", font=self.app.font(12))
            y += px(23)
        v.create_text(x, y + px(8), anchor="nw", fill=MUTED, font=self.app.font(12), width=v.winfo_width() - x - px(10),
                      text="With the game's Default buttons. Its own Options menu has the other button and stick "
                           "layouts.")
