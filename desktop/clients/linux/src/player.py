"""Address one MPRIS owner and check its playback state after the request."""
import sys
import time
from gi.repository import Gio, GLib

BUS = "org.freedesktop.DBus"
PLAYER = "org.mpris.MediaPlayer2.Player"
PATH = "/org/mpris/MediaPlayer2"
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
deadline = time.monotonic() + 2


def call(owner, interface, method, args=None):
    path = "/org/freedesktop/DBus" if interface == BUS else PATH
    left = int(1000 * (deadline - time.monotonic()))
    if left <= 0:
        sys.exit(4)
    return bus.call_sync(owner, path, interface, method, args, None,
                         Gio.DBusCallFlags.NO_AUTO_START, min(400, left), None).unpack()


def props(owner):
    return call(owner, BUS + ".Properties", "GetAll", GLib.Variant("(s)", (PLAYER,)))[0]


def main(action, scope, front):
    players = {}
    for name in call(BUS, BUS, "ListNames")[0]:
        if not name.startswith("org.mpris.MediaPlayer2."):
            continue
        try:
            owner = call(BUS, BUS, "GetNameOwner", GLib.Variant("(s)", (name,)))[0]
            pid = call(BUS, BUS, "GetConnectionUnixProcessID", GLib.Variant("(s)", (owner,)))[0]
            state = props(owner)
            if state.get("PlaybackStatus") in ("Playing", "Paused", "Stopped"):
                players[owner] = (str(pid), state)
        except GLib.Error:
            continue
    candidates = [o for o, (pid, _) in players.items() if pid == front]
    if not candidates and action == "pause":
        candidates = [o for o, (_, s) in players.items() if s["PlaybackStatus"] == "Playing"]
    if not candidates and scope == "any":
        candidates = list(players)
    if len(candidates) != 1:
        return 3
    owner = candidates[0]
    state = players[owner][1]
    play = action == "play"
    if (state["PlaybackStatus"] == "Playing") == play:
        return 0
    method = "Play" if play else "Pause"
    if not state.get("Can" + method):
        if play:
            return 4
        method = "Stop"
    call(owner, PLAYER, method)
    for _ in range(10):
        status = props(owner).get("PlaybackStatus")
        if status in (("Playing",) if play else ("Paused", "Stopped")):
            return 0
        time.sleep(.04)
    return 4


try:
    sys.exit(main(*sys.argv[1:]))
except GLib.Error:
    sys.exit(4)
