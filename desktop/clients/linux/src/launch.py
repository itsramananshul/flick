"""Resolve installed desktop entries through GIO. Never interpret Exec ourselves."""
import sys
from gi.repository import Gio

kind, value = sys.argv[1:]
if kind == "link":
    if not value.lower().startswith(("https://", "http://")):
        sys.exit(2)
    sys.exit(0 if Gio.AppInfo.launch_default_for_uri(value, None) else 2)

wanted = value.strip().casefold()
if not wanted or "/" in wanted or wanted.startswith("-"):
    sys.exit(3)
matches = {}
for app in Gio.AppInfo.get_all():
    if not app.should_show() or not isinstance(app, Gio.DesktopAppInfo):
        continue
    names = [app.get_name(), app.get_display_name(), app.get_generic_name(),
             app.get_id().removesuffix(".desktop").split(".")[-1]]
    if wanted in {n.casefold() for n in names if n}:
        matches[app.get_id()] = app
if len(matches) != 1:
    sys.exit(3)
app = next(iter(matches.values()))
if not app.launch([], None):
    sys.exit(2)
