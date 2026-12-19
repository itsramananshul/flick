"""GTK 3.24 strip. The Rust parent owns the session and verifies consent."""
import json
import math
import sys
import threading
import time

import cairo
import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk, Pango

CSS = b"""
window { background: transparent; }
#strip { background-image: linear-gradient(rgba(42,42,45,.96),rgba(11,11,12,.97));
 border: 1px solid rgba(255,255,255,.14); border-radius: 0 0 20px 20px; padding: 4px 10px 4px 14px; }
#capsule { background:rgba(11,11,12,.95); border:1px solid rgba(255,255,255,.14); border-radius:22px; padding:4px 10px; }
#idle { background: black; padding: 0 13px; border-radius: 0 0 12px 12px; }
* { font: 500 13px Sans; color: #f5f5f7; text-shadow:none; box-shadow:none; }
button, entry { background: rgba(255,255,255,.09); border:1px solid rgba(255,255,255,.14);
 border-radius:18px; padding:0 10px; min-height:24px; min-width:0; }
button:hover { background:rgba(255,255,255,.19); }
button:disabled, #muted { color:#a1a1a6; }
button label { font:bold 12px Sans; }
#primary, #primary label { background:#f5f5f7; color:#0b0b0c; }
#primary label { background:transparent; }
entry { background:rgba(0,0,0,.28); min-height:32px; font:14px Sans; caret-color:white; }
entry placeholder {color:#a1a1a6;}
entry:focus { border-color:#4c82f7; }
"""
style = Gtk.CssProvider()
CSS += b"""
#answer { background:rgba(32,32,34,.97); border-radius:18px; padding:17px 22px; }
#answer label { font:16px Sans; color:#f5f5f7; }
#answer scrollbar { background:transparent; border:none; }

#prefs, #prefs viewport, #prefs #card {background:#0b0b0c;}
#sidebar { background:linear-gradient(#242426,#0b0b0c); padding:28px 16px; }
#card { padding:26px; border-radius:20px; }
#card button {min-height:34px;}
#paper #card, #paper viewport { background:white; }
#paper #card { border:1px solid #e7e7e9; }
#paper * { color:#0b0b0c; }
#paper button, #paper entry { background:#f2f2f3; border-color:#dadadd; caret-color:black; }
#paper #primary, #paper #primary label { background:#0b0b0c; color:white; }
#title {font:bold 22px Sans;}
#brand {font:bold 19px Sans;}
#paper #title {font:bold 28px Sans;}
#hint {color:#a1a1a6;}
#paper #hint {color:#525252;}
#notice, #paper #notice {color:#db4545;}
#paper #primary:disabled, #paper #primary:disabled label {background:#dedee2; color:#67676c;}
menu, menuitem {background:#242426;}
#paper menu, #paper menu * {color:#f5f5f7;}
menuitem:hover {background:#505052;}
check {background:#aaa; border:1px solid #777;}
check:checked {background:#4c82f7; -gtk-icon-source:none;}
"""
screen = Gdk.Screen.get_default()
# GTK handles integral scaling. Respect the remaining Xft/DPI scale for
# fractional desktops, including the line height and pointer hotspot.
dpi = screen.get_resolution()
zoom = min(2, max(1, dpi / 96)) if dpi > 0 else 1
def px(value):
    return round(zoom * value)

style.load_from_data(re.sub(rb"(\d+)px", lambda m: str(px(int(m[1]))).encode()+b"px", CSS))
prefs = preferences()

display = screen.get_display()
wayland = "Wayland" in display.__class__.__name__
layer = None
if wayland:
    try:
        gi.require_version("GtkLayerShell","0.1")
        from gi.repository import GtkLayerShell
        if GtkLayerShell.is_supported():
            layer = GtkLayerShell
    except (ImportError,ValueError):
        pass
monitor = display.get_primary_monitor() or display.get_monitor(0)
area = monitor.get_workarea()
scale = monitor.get_scale_factor()


def send(*args):
    print(json.dumps(args), flush=True)


def popup(sprite=False):
    w = Gtk.Window(type=Gtk.WindowType.TOPLEVEL if wayland else Gtk.WindowType.POPUP)
    if layer:
        layer.init_for_window(w)
        layer.set_layer(w,layer.Layer.OVERLAY)
        layer.set_monitor(w,monitor)
        layer.set_anchor(w, layer.Edge.TOP,True)
        if sprite:
            layer.set_anchor(w,layer.Edge.LEFT,True)
    if wayland:
        w.set_decorated(False)
    w.set_visual(screen.get_rgba_visual() or screen.get_system_visual())
    w.set_keep_above(True)
    w.set_title("Flick")
    w.set_resizable(False)
    return w


def mark(cr, size, cursor=False):
    cr.save()
    cr.scale(size / 100, size / 100)
    cr.move_to(24, 14)
    cr.curve_to(50, 26, 70, 40, 82, 56)
    cr.curve_to(70, 56, 62, 58, 56, 62)
    cr.curve_to(52, 70, 48, 78, 44, 88)
    cr.curve_to(36, 64, 30, 40, 24, 14)
    cr.set_line_join(cairo.LINE_JOIN_ROUND)
    cr.set_source_rgb(.96, .96, .97)
    cr.set_line_width(12 if cursor else 6)
    cr.stroke_preserve()
    if cursor:
        cr.set_source_rgb(.043, .043, .047)
        cr.set_line_width(6)
        cr.stroke_preserve()
    cr.fill()
    cr.restore()


class Cursor:
    def __init__(self):
        self.win = popup(True)
        self.win.set_accept_focus(False)
        self.win.set_size_request(52, 52)
        self.win.connect("draw", self.draw)
        self.win.realize()
        self.win.get_window().set_pass_through(True)
        self.home = (area.x + area.width / 2 - px(188), area.y + px(22))
        self.pos = self.dest = self.home
        self.timer = None
        if not screen.is_composited():
            # X Shape clips the sprite on desktops without an alpha compositor.
            mask = cairo.ImageSurface(cairo.FORMAT_A1, 52, 52)
            cr = cairo.Context(mask)
            cr.translate(18, 20)
            mark(cr, 26, True)
            self.win.shape_combine_region(Gdk.cairo_region_create_from_surface(mask))

    def draw(self, _, cr):
        cr.set_operator(cairo.OPERATOR_CLEAR)
        cr.paint()
        cr.set_operator(cairo.OPERATOR_OVER)
        cr.translate(24, 24)
        if self.u >= 1:
            cr.set_source_rgba(.30, .51, .97, .9 * (1 - self.ring))
            cr.set_line_width(2 - self.ring)
            cr.arc(0, 0, 6 + 15 * self.ring, 0, math.tau)
            cr.stroke()
        size = 26 * (1 + .1 * math.sin(math.pi * self.u))
        cr.translate(-.24 * size, -.14 * size)
        mark(cr, size, True)

    def fly(self, dest):
        self.dest = dest
        if self.timer:
            GLib.source_remove(self.timer)
        x, y = self.pos
        dx, dy = dest[0] - x, dest[1] - y
        distance = math.hypot(dx, dy)
        bend = min(.14, 70 / max(distance, 1)) * (1 if dx >= 0 else -1)
        duration = min(1.1, max(.45, distance / 900))
        start = time.monotonic()

        def tick():
            elapsed = time.monotonic() - start
            t = min(1, elapsed / duration)
            self.u = u = 4*t**3 if t < .5 else 1 - 4*(1-t)**3
            v = 2 * u * (1-u) * bend
            self.ring = min(1, max(0, (elapsed - duration) / .6))
            self.pos = (x + dx*u + dy*v, y + dy*u - dx*v)
            if self.ring == 1 and dest != self.home:
                self.pos = (dest[0] + 16, dest[1] + 18)
            if layer:
                layer.set_margin(self.win,layer.Edge.LEFT,round(self.pos[0]-24))
                layer.set_margin(self.win,layer.Edge.TOP,round(self.pos[1]-24))
            else:
                self.win.move(*(round(n - 24) for n in self.pos))
            self.win.show()
            self.win.queue_draw()
            if u == 1 and dest == self.home:
                self.win.hide()
            elif self.ring < 1:
                return True
            self.timer = None
            return False

        self.timer = GLib.timeout_add(16, tick)


class Strip:
    def __init__(self):
        self.win = popup()
        if not wayland:
            # The strip only borrows the keyboard. Leave X input focus on the app.
            self.win.set_accept_focus(False)
            send("shortcut", prefs.get("hotkey", "space"))
        self.win.connect("key-press-event", self.key)
        self.win.connect("destroy", lambda *_: Gtk.main_quit())
        self.win.connect("button-press-event", self.click)
        self.win.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
        self.cursor = Cursor()
        self.capsule = None
        self.full = prefs.get("full", False)
        self.generation = 0
        self.mic = False
        self.show("idle")
        screen.connect("size-changed", self.reposition)
        screen.connect("monitors-changed", self.reposition)
        if wayland:
            self.show("error", "Use Stop. Moving the mouse won’t pause Flick." if layer
                      else "Drag the arrow to move Flick. Alt+Tab to return.")
        if prefs.get("always"):
            GLib.idle_add(self.toggle_mic)
        if os.environ.get("APPIMAGE"):
            GLib.timeout_add(3000, lambda: self.check_update() or False)

    def show_answer(self, text):
        """Show the answer in its own panel below the strip; the strip stays small."""
        if getattr(self, "answer", None):
            self.answer.destroy()
        win = self.answer = popup()
        win.set_accept_focus(False)
        width = max(px(100), min(px(560), area.width - px(32)))
        label = Gtk.Label(label=text)
        label.set_xalign(0)
        label.set_line_wrap(True)
        label.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
        label.set_selectable(True)
        label.set_can_focus(False)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_propagate_natural_height(True)
        scroll.add(label)
        box = Gtk.Box()
        box.set_name("answer")
        box.pack_start(scroll, True, True, 0)
        box.set_size_request(width, -1)
        win.add(box)
        top = px(44) + px(14)
        if layer:
            layer.set_margin(win, layer.Edge.TOP, area.y + top)
            layer.set_keyboard_mode(win, layer.KeyboardMode.NONE)
        elif not wayland:
            win.move(area.x + (area.width - width) // 2, area.y + top)
        # A wrapped label asks for one line until its width is known.
        box.show_all()  # what is hidden measures as nothing
        _, tall = label.get_preferred_height_for_width(max(1, width - px(44)))
        line = max(1, label.create_pango_layout("Ay").get_pixel_size()[1])
        most = max(3, int(area.height * .6) // line) * line
        if tall > most:  # more than fits: whole lines only, and a bar that says so
            scroll.set_overlay_scrolling(False)
        scroll.set_max_content_height(most)
        scroll.set_min_content_height(min(tall, most))
        win.show_all()

    def check_update(self, manual=False):
        if self.state not in ("idle", "update") and not manual:
            return
        def worker():
            try:
                offer = available(sys.argv[1])
            except Exception:
                if manual:
                    GLib.idle_add(self.show, "update", "failed", "", "Couldn’t check for updates")
                return
            self.offer = offer
            if offer:
                GLib.idle_add(self.offer_update)
            elif manual:
                GLib.idle_add(self.show, "idle")
        threading.Thread(target=worker, daemon=True).start()

    def offer_update(self):
        if self.state in ("idle", "error", "done"):
            self.show("update", "offer", self.offer[0], "Flick " + self.offer[0] + " is available")

    def install_update(self):
        offer = getattr(self, "offer", None)
        if not offer:
            return self.check_update(True)
        self.show("update", "busy", offer[0], "Updating to " + offer[0] + "…")
        def worker():
            try:
                replace_image(os.environ.get("APPIMAGE", ""), offer[1], offer[2])
            except ValueError as e:
                GLib.idle_add(self.show, "update", "failed", offer[0], str(e))
                return
            except Exception:
                GLib.idle_add(self.show, "update", "failed", offer[0], "Couldn’t download the update")
                return
            self.offer = None
            GLib.idle_add(self.show, "done", "Updated. Quit and reopen Flick.")
        threading.Thread(target=worker, daemon=True).start()

    def reposition(self, *_):
        global monitor, area, scale
        current = display.get_primary_monitor() or display.get_monitor(0)
        if not current:
            return
        monitor = current
        area = monitor.get_workarea()
        scale = monitor.get_scale_factor()
        if layer:
            layer.set_monitor(self.win, monitor)
            layer.set_monitor(self.cursor.win, monitor)
        elif not wayland:
            self.win.move(area.x + (area.width-self.win.get_size()[0])//2, area.y)
        home = (area.x + area.width / 2 - px(188), area.y + px(22))
        if self.cursor.dest == self.cursor.home:
            self.cursor.pos = self.cursor.dest = home
        self.cursor.home = home

    def toggle_mic(self):
        if self.mic:
            self.mic=False
            send("stop")
            return
        if self.state not in ("idle","done","error","ask"):
            return
        self.restore()
        if not speech_ready():
            self.show("error","Download Parakeet in Voice settings first.")
            return
        try:
            send("ask","",self.full,dict(options(),listen=True))
            self.show("working","Starting microphone…")
        except ValueError as e:
            self.show("error",str(e))

    def click(self, _, event):
        if event.button == 3:
            Gtk.main_quit()
        elif self.state in ("idle", "done", "error"):
            self.show("ask")

    def key(self, _, event):
        if event.keyval == Gdk.keyval_from_name(prefs.get("entry_key", "d")) and event.state & Gdk.ModifierType.CONTROL_MASK:
            self.toggle_mic()
            return True
        if event.keyval == Gdk.KEY_Escape and self.state in ("ask", "paused"):
            self.restore()
            if self.state == "paused":
                send("stop")
            else:
                self.show("idle")

    def restore(self):
        if not wayland:
            display.get_default_seat().ungrab()
            display.sync()

    def submit(self, entry):
        text = entry.get_text().strip()
        resume = self.state == "paused"
        if not text or (resume and text.casefold() != "go on"):
            return
        self.restore()
        self.show("working", text)
        if resume:
            send("resume")
        else:
            try:
                send("ask", text, self.full, options())
            except ValueError as err:
                self.show("error", str(err))

    def button(self, text, action, primary=False):
        b = Gtk.Button(label=text)
        b.set_valign(Gtk.Align.CENTER)
        b.set_can_focus(False)
        if primary:
            b.set_name("primary")
        b.connect("clicked", lambda _: action())
        self.row.pack_start(b, False, False, 0)
        return b

    def settings(self):
        self.restore()
        if self.mic:
            self.mic=False
            send("stop")
        self.win.hide()
        def reopen():
            self.full = prefs.get("full", False)
            self.show("idle")
            if prefs.get("always"):
                GLib.idle_add(self.toggle_mic)
        window = Preferences(False, reopen)
        window.connect("destroy", lambda *_: reopen())

    def toggle(self):
        if self.mic:
            self.toggle_mic()
        self.full = not self.full
        self.access.set_label("Full access" if self.full else "Auto")
        self.access.set_name("primary" if self.full else "auto")

    def show(self, state, *data):
        if state=="toggle":
            return self.toggle_mic()
        if state=="mic":
            self.mic=data[0]
            state="idle"
        elif state=="error":
            self.mic=False
            if data[0]=="Stopped" and not self.win.get_visible():
                return
        elif state=="shortcut-unavailable":
            self.show("error","Microphone shortcut unavailable. Click the microphone.")
            return
        if state == "point":
            if wayland and (not layer or display.get_n_monitors()!=1):
                if hasattr(self,"progress"):
                    self.progress.set_text("Target at %d, %d · no overlay" % tuple(data))
                return
            self.logo.set_opacity(.28)
            self.cursor.fly(tuple(n / scale for n in data))
            return
        if self.capsule:
            self.capsule.destroy()
            self.capsule = None
        if getattr(self, "answer", None) and state != "done":
            self.answer.destroy()
            self.answer = None
        self.generation += 1
        gen = self.generation
        self.state_before = getattr(self, "state", None)
        self.state = state
        idle = state == "idle"
        if state in ("error", "done") and self.state_before == "paused":
            self.restore()
        if self.win.get_child():
            self.win.remove(self.win.get_child())
        row = self.row = Gtk.Box(spacing=8)
        row.set_name("idle" if idle else "strip")
        self.win.add(row)
        logo = Gtk.DrawingArea()
        logo.set_size_request(px(15), px(15))
        logo.set_valign(Gtk.Align.CENTER)
        logo.connect("draw", lambda _, cr: mark(cr, px(15)))
        if wayland and not layer:
            # The compositor owns placement of ordinary GNOME windows.
            logo.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
            def move(_, event):
                if event.button == 1:
                    self.win.begin_move_drag(1, int(event.x_root), int(event.y_root), event.time)
                    return True
            logo.connect("button-press-event", move)
        row.pack_start(logo, False, False, 0)

        def line(text):
            label = Gtk.Label(label=" ".join(text.split()))
            label.set_xalign(0)
            label.set_max_width_chars(1)
            label.set_ellipsize(Pango.EllipsizeMode.END)
            if state == "confirm" and len(text) > 20:
                label.set_tooltip_text(text)
            self.row.pack_start(label, True, True, 0)
            return label

        def stop():
            b = self.button("", lambda: (self.restore(), send("stop")))
            b.get_child().set_markup('<span foreground="#E5484D">▪</span>  Stop')

        if self.mic:
            dot=Gtk.Label()
            dot.set_markup('<span foreground="#34C46A">●</span>')
            row.pack_start(dot,False,False,0)
        if idle:
            line("Full access" if self.full else "Flick").set_name("muted")
        elif state in ("ask", "paused"):
            entry = Gtk.Entry()
            entry.set_width_chars(6)
            if state == "paused" and not wayland:
                def focus(*_):
                    entry.grab_focus()
                    screen.get_display().get_default_seat().grab(
                        self.win.get_window(), Gdk.SeatCapabilities.KEYBOARD, False,
                        None, None, None, None)
                entry.connect("button-press-event", focus)
            entry.set_placeholder_text("Ask Flick" if state == "ask" else "Paused. Type go on to continue")
            entry.connect("activate", self.submit)
            entry.connect("changed", lambda e: e.set_icon_from_icon_name(
                Gtk.EntryIconPosition.SECONDARY, "go-next-symbolic" if e.get_text() else None))
            entry.connect("icon-release", lambda e, *_: self.submit(e))
            row.pack_start(entry, True, True, 0)
            if state == "ask":
                mic=self.button("", self.toggle_mic)
                glyph = Gtk.DrawingArea()
                glyph.set_size_request(px(15),px(18))
                def draw_mic(widget, cr):
                    cr.translate(widget.get_allocated_width()/2, widget.get_allocated_height()/2)
                    cr.scale(zoom,zoom)
                    cr.set_source_rgb(.96,.96,.97)
                    cr.set_line_cap(cairo.LINE_CAP_ROUND)
                    cr.set_line_width(5)
                    cr.move_to(0,-5)
                    cr.line_to(0,0)
                    cr.stroke()
                    cr.set_line_width(1.5)
                    cr.arc(0,0,5,0,math.pi)
                    cr.move_to(0,5)
                    cr.line_to(0,7)
                    cr.stroke()
                glyph.connect("draw",draw_mic)
                mic.remove(mic.get_child())
                mic.add(glyph)
                mic.set_tooltip_text("Microphone · Ctrl+" + prefs.get("entry_key", "d").upper())
                self.access = self.button("Full access" if self.full else "Auto", self.toggle, self.full)
                self.button("⚙", self.settings)
                self.access.set_tooltip_text("Full access skips risk confirmations. Both modes keep safety rules.")
            else:
                stop()
        elif state == "listening":
            words, levels = data
            wave = Gtk.DrawingArea()
            wave.set_size_request(56, 20)
            wave.set_valign(Gtk.Align.CENTER)
            def waveform(_, cr):
                cr.set_source_rgb(.96, .96, .97)
                for i, level in enumerate(([0]*14 + levels)[-14:]):
                    height = 3 + 15 * min(1, max(0, level))
                    cr.rectangle(4*i, 10-height/2, 2, height)
                cr.fill()
            wave.connect("draw", waveform)
            row.pack_start(wave, False, False, 0)
            line(words or "Listening").set_ellipsize(Pango.EllipsizeMode.START)
            stop()
        elif state == "working":
            dot = Gtk.Label(label="●")
            row.pack_start(dot, False, False, 0)
            def breathe():
                dot.set_opacity(.725 + .275 * math.sin(4*time.monotonic()))
                return gen == self.generation
            GLib.timeout_add(50, breathe)
            self.progress = line(data[0])
            if self.full:
                row.pack_start(Gtk.Label(label="Full access"), False, False, 0)
            stop()
        elif state == "confirm":
            ident, raw, seconds = data
            question = confirm_question(raw)
            until = time.monotonic() + seconds
            ring = Gtk.DrawingArea()
            ring.set_size_request(22, 22)
            ring.set_valign(Gtk.Align.CENTER)
            def draw(_, cr):
                left = max(0, until - time.monotonic())
                cr.set_source_rgb(.30, .51, .97)
                cr.arc(11, 11, 9, -math.pi/2, math.tau*left/max(seconds,.01)-math.pi/2)
                cr.stroke()
                cr.set_source_rgb(1, 1, 1)
                cr.set_font_size(9)
                cr.move_to(5 if left > 9 else 8, 14)
                cr.show_text(str(math.ceil(left)))
            ring.connect("draw", draw)
            row.pack_start(ring, False, False, 0)
            line(question)
            self.button("Cancel", lambda: send("answer", ident, 0), True)
            if not wayland and self.cursor.dest != self.cursor.home:
                self.capsule = popup()
                self.row = Gtk.Box(spacing=8)
                self.row.set_name("capsule")
                self.capsule.add(self.row)
                x, y = self.cursor.dest
                width = min(px(510), area.width)
                left = x + 32 if x + 32 + width <= area.x + area.width else x - width - 10
                top = min(area.y + area.height - 44, max(area.y + 48, y + 8))
                self.capsule.move(round(max(area.x, left)), round(top))
                self.row.set_size_request(width, px(44))
                line(question)
                self.button("Cancel", lambda: send("answer", ident, 0), True)
            yes = self.button("Do it", lambda: None)
            if self.capsule:
                self.capsule.show_all()
                self.row = row
            yes.set_sensitive(False)
            def refresh():
                if gen != self.generation:
                    return False
                ring.queue_draw()
                yes.set_sensitive(0 < until - time.monotonic() < seconds - .5)
                return True
            def approve(_, event):
                if event.button == 1 and not event.send_event:
                    send("answer", ident, event.time)
                return True
            yes.connect("button-press-event", approve)
            GLib.timeout_add(50, refresh)
        elif state == "update":
            kind, version, note = data
            status = Gtk.Label()
            status.set_markup('<span foreground="#4C82F7">↑</span>')
            row.pack_start(status, False, False, 0)
            line(note)
            if kind == "offer":
                self.button("Later", lambda: self.show("idle"))
                self.button("Update now", lambda: self.install_update(), True)
            elif kind == "failed":
                self.button("Later", lambda: self.show("idle"))
                self.button("Try again", lambda: self.check_update(True), True)
            def collapse():
                if gen == self.generation:
                    self.show("idle")
                return False
            GLib.timeout_add(20000, collapse)
        else:
            ok = state == "done"
            status = Gtk.Label()
            status.set_markup('<span foreground="#34C46A">✓</span>' if ok else '<span foreground="#E5484D">!</span>')
            row.pack_start(status, False, False, 0)
            text = data[0].strip()[:8000] if ok else ""
            if ok and text:
                self.show_answer(text)
            elif getattr(self, "answer", None):
                self.answer.destroy()
                self.answer = None
            line(("Done" if text else "Done: " + data[0]) if ok else plain_error(data[0]))
            def close():
                if gen == self.generation:
                    self.show("idle")
                return False
            GLib.timeout_add(max(60000, 60 * len(text)) if text else 2500 if ok else 5000, close)
        if state in ("done", "error", "paused") and self.cursor.dest != self.cursor.home:
            def home():
                if gen == self.generation or self.state == "ask":
                    self.cursor.fly(self.cursor.home)
                    GLib.timeout_add(1100, lambda: self.logo.set_opacity(1))
                return False
            GLib.timeout_add(800, home)
        width = min(area.width, px(((132 if self.full else 90) + 20*self.mic) if idle else (520 if state in ("confirm","update") else 420)))
        row.set_size_request(width, px(34 if idle else 44))
        if layer:
            layer.set_keyboard_mode(self.win,layer.KeyboardMode.EXCLUSIVE if state in ("ask","paused") else layer.KeyboardMode.NONE)
        elif not wayland:
            self.win.move(area.x + (area.width-width)//2, area.y)
        self.win.show_all()
        logo.set_opacity(.28 if self.cursor.win.get_visible() else 1)
        self.logo = logo
        if state == "ask":
            entry.grab_focus()
            if wayland:
                return
            seat = screen.get_display().get_default_seat()
            if seat.grab(self.win.get_window(), Gdk.SeatCapabilities.KEYBOARD, False,
                         None, None, None, None) != Gdk.GrabStatus.SUCCESS:
                self.show("error", "Could not focus Ask Flick")


def read():
    for msg in sys.stdin:
        GLib.idle_add(strip.show, *json.loads(msg))
    GLib.idle_add(Gtk.main_quit)


def start_strip():
    global strip
    strip = Strip()
    threading.Thread(target=read, daemon=True).start()


Gtk.StyleContext.add_provider_for_screen(screen, style, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
if wayland:
    try:
        register_appimage()
    except (ValueError, OSError, GLib.Error):
        dialog = Gtk.MessageDialog(message_type=Gtk.MessageType.WARNING, buttons=Gtk.ButtonsType.OK,
            text="Flick couldn’t register a stop shortcut. Use Guide or sign in to X11.")
        dialog.run()
        dialog.destroy()
if CONFIG.exists() and prefs.get("provider"):
    start_strip()
else:
    setup = Preferences(True, start_strip)
Gtk.main()
