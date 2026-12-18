"""Resolve installed desktop entries through GIO. Never interpret Exec ourselves."""
import os
import sys
from gi.repository import Gio

# Native apps must load their own libraries and desktop resources.
if os.getenv("FLICK_APPDIR"):
    for key in ("LD_LIBRARY_PATH", "GIO_MODULE_DIR", "GTK_PATH", "FONTCONFIG_FILE", "GI_TYPELIB_PATH",
                "GSETTINGS_SCHEMA_DIR", "PIPEWIRE_CONFIG_DIR", "PIPEWIRE_MODULE_DIR", "SPA_PLUGIN_DIR"):
        os.environ.pop(key, None)
    for key in ("PATH", "XDG_DATA_DIRS"):
        os.environ[key] = os.pathsep.join(p for p in os.environ[key].split(os.pathsep)
                                         if not p.startswith(os.environ["FLICK_APPDIR"] + "/"))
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
