"""A minimal MPRIS service for the private test bus used by e2e.sh."""
from gi.repository import Gio, GLib

PLAYER = "org.mpris.MediaPlayer2.Player"
XML = f"""<node><interface name="{PLAYER}">
<method name="Play"/><method name="Pause"/>
<property type="s" name="PlaybackStatus" access="read"/>
<property type="b" name="CanPlay" access="read"/>
<property type="b" name="CanPause" access="read"/>
</interface></node>"""
state = "Stopped"


def invoke(_bus, _sender, _path, _interface, method, _args, reply):
    global state
    state = {"Play": "Playing", "Pause": "Paused"}[method]
    print(state, flush=True)
    reply.return_value(None)


def read(_bus, _sender, _path, _interface, prop):
    if prop == "PlaybackStatus":
        return GLib.Variant("s", state)
    return GLib.Variant("b", True)


bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
bus.register_object("/org/mpris/MediaPlayer2", Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], invoke, read, None)
Gio.bus_own_name_on_connection(bus, "org.mpris.MediaPlayer2.Fixture", Gio.BusNameOwnerFlags.NONE,
                               lambda *_: print("ready", flush=True), None)
GLib.MainLoop().run()
