"""Local desktop preferences. Only Secret Service owns endpoint keys."""
import os
if os.getenv("FLICK_APPDIR"):
    # No system fonts on minimal installations. Register the directory
    # explicitly since the AppImage mount changes on each invocation.
    import ctypes
    fc = ctypes.CDLL("libfontconfig.so.1")
    fc.FcConfigAppFontAddDir(None, os.fsencode(os.environ["FLICK_APPDIR"] + "/usr/share/fonts"))
import gi
gi.require_version("Gtk","3.0")
gi.require_version("Gdk","3.0")
from gi.repository import GLib
# GTK uses argv[0] ("-c" for the embedded strip) in the app switcher.
GLib.set_prgname("dev.flick.Flick")
GLib.set_application_name("Flick")
from gi.repository import Gtk
import concurrent.futures
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from urllib.parse import urlsplit

from gi.repository import Gio

os.environ["PATH"] = os.pathsep.join([os.environ.get("PATH",""), *(str(Path.home()/d) for d in
    (".local/bin",".bun/bin",".cargo/bin",".opencode/bin",".npm-global/bin",".local/share/pnpm"))])
CONFIG = Path(GLib.get_user_config_dir()) / "flick" / "desktop.json"
STARTUP = CONFIG.parent.parent / "autostart" / "flick.desktop"


def set_startup(enabled):
    if not enabled:
        STARTUP.unlink(missing_ok=True)
        return
    write_launcher(STARTUP)


def write_launcher(destination):
    path = os.environ["APPIMAGE"]
    if not os.path.isabs(path) or any(c in path for c in "\r\n"):
        raise ValueError("Move Flick to your Applications folder and reopen it.")
    # Exec uses desktop-entry quoting followed by field-code expansion.
    escaped = re.sub(r'([\\`"$])', lambda m: chr(92) + m[1], path).replace("%", "%%")
    entry = GLib.KeyFile()
    for key, value in (("Type", "Application"), ("Name", "Flick"), ("Exec", '"' + escaped + '"')):
        entry.set_string("Desktop Entry", key, value)
    entry.set_string("Desktop Entry", "Icon", "flick")
    destination.parent.mkdir(parents=True, exist_ok=True)
    entry.save_to_file(str(destination))


def register_appimage():
    # The portal Registry looks up this ID in the user's applications.
    if not os.getenv("APPIMAGE") or not os.getenv("FLICK_APPDIR"):
        return
    data = Path(GLib.get_user_data_dir())
    icon = data / "icons/hicolor/scalable/apps/flick.svg"
    icon.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(Path(os.environ["FLICK_APPDIR"]) / "flick.svg", icon)
    write_launcher(data / "applications/dev.flick.Flick.desktop")


AGENTS = {
    "chatgpt": ("ChatGPT", "OpenAI", "codex", ["login", "status"]),
    "claude-code": ("Claude Code", "Anthropic", "claude", ["auth", "status"]),
    "gemini-cli": ("Gemini CLI", "Google", "gemini", []),
    "opencode": ("OpenCode", "your OpenCode provider", "opencode", ["auth","list","--standalone","--format","json"]),
    "cursor-agent": ("Cursor Agent", "Cursor", "cursor-agent", ["status"]),
    "qwen-code": ("Qwen Code", "your Qwen provider", "qwen", []),
    "pi": ("Pi", "your Pi provider", "pi", []),
}
OTHERS = ("aider", "agy", "copilot", "goose", "amp", "crush")
CUSTOM = "openai-compatible"


def clean_env():
    env = os.environ.copy()
    for k in ("LD_LIBRARY_PATH", "GIO_MODULE_DIR", "GI_TYPELIB_PATH", "GSETTINGS_SCHEMA_DIR", "GDK_PIXBUF_MODULE_FILE",
              "FONTCONFIG_FILE", "GTK_PATH", "FLICK_OWNER_TOKEN", "PYTHONHOME"):
        env.pop(k, None)
    return env


def inspect_cli(item):
    vendor, (label, _, binary, args) = item
    path = shutil.which(binary)
    if not path:
        return vendor, "Not installed"
    env = {k: os.environ[k] for k in ("HOME", "PATH", "LANG", "XDG_CONFIG_HOME") if k in os.environ}
    def run(argv):
        with tempfile.TemporaryDirectory() as tmp:
            return subprocess.run([path, *argv], cwd=tmp, env=env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  timeout=4, text=True, errors="replace")
    status = "Installed"
    try:
        match = re.search(r"\b\d+\.\d+(?:\.\d+)?\b", run(["--version"]).stdout)
        if match:
            status += " · " + match[0]
        if args:
            result = run(args)
            out = result.stdout.lower()
            if vendor == "chatgpt":
                # Match the brain's plan check. A successful CLI exit alone
                # doesn't tell us which account type is active.
                if result.returncode or "not logged in" in out:
                    state = "Not signed in"
                elif "chatgpt" in out:
                    state = "Signed in"
                elif "api key" in out:
                    state = "API key only"
                else:
                    state = "Sign-in unknown"
            elif vendor == "claude-code":
                signed = json.loads(result.stdout).get("loggedIn")
                state = {True: "Signed in", False: "Not signed in"}.get(signed, "Sign-in unknown")
            elif vendor == "opencode":
                state = "Configured" if json.loads(out) else "Not configured"
            elif "not logged in" in out or "not authenticated" in out:
                state = "Not signed in"
            elif result.returncode == 0 and "api key" in out:
                state = "API key only"
            elif result.returncode == 0 and ("logged in" in out or "authenticated" in out):
                state = "Signed in"
            else:
                state = "Sign-in unknown"
            status += " · " + state
    except (OSError, ValueError, subprocess.TimeoutExpired, AttributeError):
        status += " · No status"
    return vendor, status


def endpoint_key(url, new=None):
    try:
        gi.require_version("Secret", "1")
        from gi.repository import Secret
        schema = Secret.Schema.new("org.flick.Endpoint", Secret.SchemaFlags.NONE,
                                   {"endpoint": Secret.SchemaAttributeType.STRING})
        attrs = {"endpoint": url}
        if new is None:
            return Secret.password_lookup_sync(schema, attrs, None) or ""
        if Secret.password_store_sync(schema, attrs, Secret.COLLECTION_DEFAULT, "Flick endpoint", new, None):
            return new
    except (ImportError, ValueError, GLib.Error):
        pass
    raise ValueError("Secret Service is unavailable. Flick can’t store or retrieve a key safely.")


def preferences():
    try:
        values = json.loads(CONFIG.read_text())
        if not isinstance(values, dict):
            values = {}
    except (OSError, ValueError):
        values = {}
    if os.getenv("FLICK_PROVIDER"):
        values["provider"] = os.environ["FLICK_PROVIDER"]
    return values


def save(values):
    CONFIG.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    with tempfile.NamedTemporaryFile("w", dir=CONFIG.parent, delete=False) as f:
        json.dump(values, f)
    os.replace(f.name, CONFIG)


def recipient(spec, endpoint):
    vendor = spec.partition(":")[0]
    if vendor == CUSTOM:
        return urlsplit(endpoint).hostname or "your endpoint"
    if vendor in AGENTS:
        return AGENTS[vendor][1]
    return {"openai":"OpenAI", "anthropic":"Anthropic", "google":"Google", "gemini":"Google",
            "openrouter":"OpenRouter", "ollama":"your local model"}.get(vendor, "your selected provider")


def label(text, name="", width=48):
    w = Gtk.Label(label=text, xalign=0, wrap=True, max_width_chars=width)
    w.set_name(name)
    return w


def action(text, callback, primary=False):
    b = Gtk.Button(label=text)
    b.set_name("primary" if primary else "secondary")
    b.connect("clicked", lambda _: callback())
    return b


def pack(box, *children):
    for child in children:
        box.pack_start(child, False, False, 0)


def column(spacing=12):
    return Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=spacing)


def field(hint, value=""):
    e = Gtk.Entry(placeholder_text=hint, text=value)
    e.set_width_chars(12)
    return e


class Preferences(Gtk.Window):
    def __init__(self, initial, done):
        super().__init__(title="Flick")
        self.initial, self.done = initial, done
        self.set_position(Gtk.WindowPosition.CENTER)
        self.set_name("paper" if initial else "prefs")
        self.set_default_size(min(760, area.width), min(620, area.height))
        self.set_decorated(False)
        self.connect("delete-event", lambda *_: self.cancel())
        self.connect("key-press-event", lambda _, ev: self.cancel() if ev.keyval == Gdk.KEY_Escape else False)
        self.pages = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE)
        self.pages.set_hhomogeneous(False)
        self.pages.set_vhomogeneous(False)
        self.body = Gtk.Box()
        if initial:
            overlay = Gtk.Overlay()
            background = Gtk.DrawingArea()
            background.connect("draw", self.waves)
            overlay.add(background)
            overlay.add_overlay(self.body)
            self.add(overlay)
            self.body.set_border_width(32)
            GLib.timeout_add(55, lambda: self.get_visible() and (background.queue_draw() or True))
        else:
            self.add(self.body)
            sidebar = column()
            sidebar.set_size_request(188,-1)
            sidebar.set_name("sidebar")
            pack(sidebar, label("Flick", "title"))
            self.sidebar = sidebar
            pack(self.body, sidebar)
        card = column(14)
        card.set_name("card")
        self.body.pack_start(card, True, True, 0)
        if initial:
            header = Gtk.Box(spacing=8)
            logo = Gtk.DrawingArea()
            logo.set_size_request(20,20)
            def ink(_, cr):
                cr.push_group()
                mark(cr,20)
                shape=cr.pop_group()
                cr.set_source_rgb(.04,.04,.05)
                cr.mask(shape)
            logo.connect("draw", ink)
            self.step=label("", "hint")
            pack(header,logo,label("Flick","brand"))
            header.pack_end(self.step,False,False,0)
            pack(card,header)
        self.heading = label("", "title")
        pack(card, self.heading)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.add(self.pages)
        card.pack_start(scroll, True, True, 0)
        self.note = label("", "notice", 63)
        pack(card, self.note)
        footer = Gtk.Box(spacing=10)
        pack(card, footer)
        pack(footer, action("Cancel", self.cancel))
        self.next = action("Continue" if initial else "Save", self.advance, True)
        footer.pack_end(self.next, False, False, 0)
        self.back = action("Back", lambda: self.page("Agent"))
        if initial:
            footer.pack_end(self.back, False, False, 0)
        self.agent = Gtk.ComboBoxText()
        self.spec = prefs.get("provider", "")
        vendor, _, model = self.spec.partition(":")
        self.statuses = {}
        self.scan_id = 0
        self.agent.append("choose", "Choose an agent…")
        for key, (title, company, *_) in AGENTS.items():
            self.agent.append(key, f"{title}  ·  {company}")
        self.agent.append(CUSTOM, "Your own endpoint")
        if vendor and vendor not in AGENTS and vendor != CUSTOM:
            self.agent.append(vendor, recipient(self.spec, ""))
        self.agent.set_active_id(vendor or "choose")
        self.model = field("Default model", model)
        self.endpoint = field("https://…/v1", prefs.get("endpoint",""))
        self.key = field("API key · leave blank to keep saved key")
        self.key.set_visibility(False)
        self.custom = column(6)
        pack(self.custom, self.endpoint, self.key, label("Keys are saved only in Secret Service.", "hint"))
        self.agent.connect("changed", lambda *_: self.model.set_text(""))
        self.agent.connect("changed", self.change)
        self.endpoint.connect("changed", self.change)
        agents = self.add_page("Agent")
        self.disclosure = label("", "hint", 62)
        self.help = label("", "hint", 62)
        self.help.set_selectable(True)
        self.docs = action("How to install Codex", self.open_docs)
        pack(agents, self.agent, self.help, self.docs, self.model, self.custom, self.disclosure)
        self.found = column(6)
        pack(agents, self.found, action("Scan again", self.scan))
        self.scan()
        safety = self.add_page("Safety")
        self.autostart = Gtk.CheckButton(label="Start Flick when I sign in")
        self.autostart.set_active(STARTUP.exists())
        self.autostart.set_sensitive(bool(os.environ.get("APPIMAGE")))
        self.mode = Gtk.ComboBoxText()
        self.mode.append("drive", "Drive · click and type")
        self.mode.append("guide", "Guide · point only")
        self.mode.set_active_id(prefs.get("mode", "guide" if wayland else "drive"))
        self.full = Gtk.CheckButton(label="Full access · skip confirmation questions")
        self.full.set_active(prefs.get("full", False))
        pack(safety, label("Flick can see your screen and use your keyboard and mouse.", width=62),
             self.mode, self.full, self.autostart, label("Auto asks before risky steps. Both modes keep the safety rules. "
             + ("On GNOME and KDE Wayland, moving the mouse or typing won’t pause Flick. Use Stop or your shortcut. "
                "Choose the primary screen. " + ("" if layer else "This desktop uses a regular window without a cursor overlay.")
                if wayland else "Move the mouse or type to pause. Press Esc twice to stop."), "hint", 62))
        self.controls = Gtk.CheckButton(label="Include accessible controls from the active app")
        self.controls.set_active(prefs.get("controls", True))
        if wayland:
            self.controls.set_active(False)
            self.controls.set_sensitive(False)
            self.controls.set_label("Active window controls are unavailable on Wayland")
        privacy = safety if initial else self.add_page("Privacy")
        pack(privacy, self.controls, label("Screen images go to your chosen provider during tasks. "
             "Flick masks password fields that the desktop identifies. Keep other secrets off screen.", "hint", 62))
        self.voice = self.add_page("Voice")
        self.mic = Gtk.ComboBoxText()
        self.mic.append("", "System default microphone")
        self.mic.set_active(0)
        self.always = Gtk.CheckButton(label="Always listen on this computer")
        self.always.set_active(prefs.get("always", False))
        self.voice_note = label("Parakeet v3 runs on this computer. Download once (670 MB).", "hint")
        pack(self.voice, self.mic, self.always,
             label("While the microphone is on, Flick treats everything said nearby as a request "
                   "and sends the text to the AI service you chose. Turn the microphone off when you talk to others.",
                   width=62),
             self.voice_note, action("Download speech model", self.install))
        if not initial:
            shortcuts = self.add_page("Shortcuts")
            if wayland:
                pack(shortcuts, label("Wayland controls global shortcuts. Flick can’t change them here. "
                                      "Use the microphone button. The desktop may ask you to bind Stop."))
            else:
                self.hotkey = Gtk.ComboBoxText()
                self.hotkey.append("space", "Ctrl+Alt+Space")
                for key in "abcdefghijklmnopqrstuvwxyz":
                    self.hotkey.append(key, "Ctrl+Alt+" + key.upper())
                self.hotkey.append("off", "Off")
                self.hotkey.set_active_id(prefs.get("hotkey", "space"))
                pack(shortcuts, label("Turn the microphone on or off"), self.hotkey,
                     label("Quit and reopen Flick to change the global shortcut.", "hint"),
                     label("Esc twice    Stop everything"))
            self.entry_key = Gtk.ComboBoxText()
            for key in "dmrk":
                self.entry_key.append(key, "Ctrl+" + key.upper())
            self.entry_key.set_active_id(prefs.get("entry_key", "d"))
            pack(shortcuts, label("Microphone while typing"), self.entry_key,
                 label("Only a click can confirm a risky action.", "hint"))
            self.updates = self.add_page("Updates")
            self.update_button=action("Check for updates", self.update)
            pack(self.updates, label("Flick " + sys.argv[1]), self.update_button)
            pack(self.add_page("About"), label("Flick " + sys.argv[1]), label("Right-click the strip to quit."),
                 action("Quit Flick", Gtk.main_quit))
        self.show_all()
        self.change()
        self.page("Agent" if initial else "Safety")
        self.sources()

    def add_page(self, title):
        page = column()
        self.pages.add_named(page, title)
        if not self.initial:
            pack(self.sidebar, action(title, lambda: self.page(title)))
        return page

    def page(self, title):
        self.pages.set_visible_child_name(title)
        self.note.set_text("")
        if self.initial:
            self.step.set_text("Step %d of 3   ·   %s" % (["Agent","Safety","Voice"].index(title)+1,title))
            self.back.set_visible(title != "Agent")
            self.next.set_label("Allow and start" if title == "Voice" else "Continue")
            self.heading.set_text({"Agent":"Choose your AI", "Safety":"What Flick can do", "Voice":"Use your voice"}[title])
        else:
            self.heading.set_text(title)

    def open_docs(self):
        try:
            subprocess.Popen(["xdg-open", "https://developers.openai.com/codex/cli/"],
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL, env=clean_env())
        except OSError:
            self.note.set_text("Visit developers.openai.com/codex/cli/ in your browser.")

    def instructions(self, key):
        if key == "choose":
            return "Select an installed agent or your own endpoint. For ChatGPT, install Codex, run codex login in Terminal, then scan again."
        if key not in AGENTS:
            return ""
        name, _, tool, _ = AGENTS[key]
        state = self.statuses.get(key)
        if not state:
            return "Checking " + name + "…"
        missing = state == "Not installed"
        if key == "chatgpt" and not missing and "Signed in" not in state:
            return "Run codex login in Terminal, sign in with ChatGPT and scan again."
        if not missing and not any(issue in state for issue in ("Not signed in", "API key only", "Not configured")):
            return ""
        if key == "chatgpt":
            return ("Install Codex, then run " if missing else "Run ") + "codex login in Terminal, sign in with ChatGPT and scan again."
        return ("Install " + name + ". " if missing else "") + "Run " + tool + " in Terminal, sign in and scan again."

    def change(self, *_):
        key = self.agent.get_active_id()
        message = self.instructions(key)
        self.help.set_text(message)
        self.help.set_visible(bool(message))
        self.docs.set_visible(bool(message) and key in ("choose","chatgpt"))
        self.model.set_visible(not message)
        self.disclosure.set_visible(not message)
        self.next.set_sensitive(not message)
        self.custom.set_visible(key == CUSTOM)
        try:
            name = recipient(key, self.endpoint.get_text())
        except ValueError:
            name = "your endpoint"
        self.disclosure.set_text(f"During tasks, Flick sends requests, screen images and controls to {name}.")

    def scan(self):
        self.scan_id += 1
        scan_id = self.scan_id
        self.statuses = {}
        self.change()
        for w in self.found.get_children():
            w.destroy()
        self.found.add(label("Looking for installed agents…", "hint"))
        self.found.show_all()
        def worker():
            with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
                results = dict(pool.map(inspect_cli, AGENTS.items()))
            GLib.idle_add(self.scanned, results, scan_id)
        threading.Thread(target=worker, daemon=True).start()

    def scanned(self, results, scan_id):
        if not self.get_visible() or scan_id != self.scan_id:
            return
        for w in self.found.get_children():
            w.destroy()
        self.statuses = results
        if self.agent.get_active_id() == "choose":
            ready = [k for k in results if not self.instructions(k)]
            if len(ready) == 1:
                self.agent.set_active_id(ready[0])
        self.change()
        for key, status in results.items():
            title = AGENTS[key][0]
            if status == "Not installed":
                continue
            pack(self.found, action(title+"  ·  "+status, lambda k=key: self.agent.set_active_id(k)))
        others = [b for b in OTHERS if shutil.which(b)]
        if others:
            pack(self.found, label("Detected, unsupported here: " + ", ".join(others), "hint"))

        self.found.show_all()

    def cancel(self):
        self.destroy()
        if self.initial:
            Gtk.main_quit()
        return True

    def advance(self):
        vendor, model = self.agent.get_active_id(), self.model.get_text().strip()
        endpoint = self.endpoint.get_text().strip()
        try:
            if message := self.instructions(vendor):
                raise ValueError(message)
            if model and not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._:/#-]*", model):
                raise ValueError("Check the model name.")
            if vendor == CUSTOM:
                u = urlsplit(endpoint)
                if (not u.hostname or not model or u.username is not None or u.query or u.fragment or
                    any(c.isspace() or c == chr(92) for c in endpoint) or
                    not (u.scheme == "https" or (u.scheme == "http" and u.hostname in ("localhost","127.0.0.1","::1")))):
                    raise ValueError("Enter a model and an HTTPS or local URL without credentials or query parameters.")
            elif vendor in AGENTS and not shutil.which(AGENTS[vendor][2]):
                raise ValueError("Install " + AGENTS[vendor][0] + " or choose another provider.")
            if self.initial and self.pages.get_visible_child_name() != "Voice":
                self.page("Safety" if self.pages.get_visible_child_name() == "Agent" else "Voice")
                return
            if self.always.get_active() and not speech_ready():
                self.note.set_text("Download the speech model before turning on the microphone.")
                return
            if vendor == CUSTOM and self.key.get_text():
                endpoint_key(endpoint, self.key.get_text())
            values = dict(provider=vendor+":"+model, endpoint=endpoint if vendor == CUSTOM else "",
                          keyed=vendor == CUSTOM and bool(self.key.get_text() or
                          (endpoint == prefs.get("endpoint") and prefs.get("keyed"))),
                          controls=self.controls.get_active(), full=self.full.get_active(),
                          mode=self.mode.get_active_id(), always=self.always.get_active(), mic=self.mic.get_active_id())
            if not self.initial:
                values["entry_key"] = self.entry_key.get_active_id() or "d"
                if not wayland:
                    values["hotkey"] = self.hotkey.get_active_id() or "space"
            if self.autostart.get_sensitive():
                set_startup(self.autostart.get_active())
            save(values)
        except (ValueError, OSError, GLib.Error) as e:
            if self.initial: self.page("Agent")
            self.note.set_text(str(e))
            return
        prefs.update(values)
        self.destroy()
        if self.initial:
            self.done()

    def waves(self, _, cr):
        t = time.monotonic() * .14 if Gtk.Settings.get_default().get_property("gtk-enable-animations") else 0
        cr.set_source_rgb(.97,.97,.98)
        cr.paint()
        cr.set_source_rgba(.04,.04,.05,.54)
        for x in range(0,self.get_allocated_width(),9):
            for y in range(0,self.get_allocated_height(),9):
                if 37 < x < self.get_allocated_width()-37 and 37 < y < self.get_allocated_height()-37:
                    continue
                radius = 4*abs(math.sin(x/103 + t + 1.4*math.cos(y/87-t)))**2
                cr.new_sub_path()
                cr.arc(x,y,radius,0,math.tau)
        cr.fill()

    def sources(self):
        try:
            out = subprocess.check_output(["pactl","list","short","sources"], timeout=2,
                                          stderr=subprocess.DEVNULL, text=True)
            for row in out.splitlines():
                fields = row.split()
                if len(fields)>1 and not fields[1].endswith(".monitor"):
                    self.mic.append(fields[1],fields[1][:48])
            if prefs.get("mic"):
                self.mic.set_active_id(prefs["mic"])
        except (OSError,subprocess.SubprocessError):
            self.voice_note.set_text("No PulseAudio or PipeWire Pulse server. Check your sound settings.")
            return
        if speech_ready():
            self.voice_note.set_text("Parakeet v3 is installed. Say “Flick” before commands while other audio plays.")

    def install(self):
        self.voice_note.set_text("Preparing the download…")
        def worker():
            try:
                with subprocess.Popen([brain_python(), "-I","-m","flick.cli","speech-model","install"],
                        stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True,env=clean_env()) as proc:
                    for line in proc.stdout:
                        if line.startswith("progress "):
                            GLib.idle_add(self.voice_note.set_text, f"Downloading · {float(line.split()[1]):.0%}")
                    if proc.wait()==0:
                        GLib.idle_add(self.voice_note.set_text,"Ready · Parakeet v3 runs locally.")
                        return
            except (OSError,ValueError):
                pass
            GLib.idle_add(self.voice_note.set_text,"Download failed. Check your connection and disk space.")
        threading.Thread(target=worker,daemon=True).start()

    def update(self):
        self.note.set_text("Checking GitHub Releases…")
        def worker():
            try:
                if getattr(self,"offer",None):
                    _,url,digest=self.offer
                    replace_image(os.environ.get("APPIMAGE",""),url,digest)
                    self.offer=None
                    result="Installed. Quit and reopen Flick to use the update."
                else:
                    self.offer=available(sys.argv[1])
                    result="You’re up to date."
                    if self.offer:
                        result=f"Version {self.offer[0]} is available."
                        GLib.idle_add(self.update_button.set_label,"Download and install")
            except ValueError as e:
                result=str(e)
            except Exception:
                result="Couldn’t check or download the update. Try again later."
            GLib.idle_add(self.note.set_text,result)
            GLib.idle_add(self.update_button.set_sensitive,True)
        self.update_button.set_sensitive(False)
        threading.Thread(target=worker,daemon=True).start()


def options():
    values = prefs.copy()
    if values.get("keyed"):
        values["key"] = endpoint_key(values["endpoint"])
        if not values["key"]:
            raise ValueError("No saved key. Enter it in Settings.")
    return values


def confirm_question(raw):
    text = " ".join(raw.split())
    lower = text.lower()
    named = re.search(r'(?:button|menuitem|link) "([^"]{1,100})"', text, re.I)
    if named:
        return f'Choose “{named[1]}”?'
    if lower.startswith(("press return", "press enter")):
        return "Press Enter? It may submit."
    if lower.startswith("press space"):
        return "Press Space? This could activate a control."
    if lower.startswith("type "):
        return "Type here? Check which field is selected."
    if lower.startswith(("click ", "double ")):
        return "Click the selected control? Check the target first."
    if lower.startswith("press "):
        return "Use the " + text[6:].split(" (")[0] + " shortcut?"
    return text.rstrip("?.") + "?"


def plain_error(message):
    if "at-spi:" in message.lower():
        return "Can’t check password fields. Reopen the app and retry."
    if message == "Cancelled":
        return "Cancelled. Ask again to try another way."
    if "command failed or denied" in message.lower():
        return "Check the last step, then try again."
    if message in ("stopped", "failed", "unverified"):
        return "Check the result before trying again."
    return message

def brain_python():
    return os.getenv("FLICK_PYTHON","python3")


def speech_ready():
    try:
        return subprocess.run([brain_python(), "-I","-c",
            "from flick.audio.local_speech import installed;raise SystemExit(not installed('parakeet:v3'))"],
            env=clean_env(), timeout=4, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL).returncode==0
    except (OSError,subprocess.TimeoutExpired):
        return False
