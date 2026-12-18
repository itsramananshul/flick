"""Copy the runtime closure from a clean Ubuntu 22.04 build root.

Read ELF metadata, never execute binaries in the supplied tree. Keep glibc
and its loader paired on the target. No GTK, Python or audio tools required
from the host. GI also loads libraries lazily, so seed those explicitly.
"""
from pathlib import Path
import re
import shutil
import subprocess
import sys

root, app = map(Path, sys.argv[1:])
arch = root / "usr/lib/x86_64-linux-gnu"
dest = app / "usr/lib"
dest.mkdir(exist_ok=True)
bin_dir = app / "usr/bin"
search = (arch, arch/"pulseaudio", arch/"pipewire-0.3", root/"lib/x86_64-linux-gnu")
needed = ["libstdc++.so.6", "libgcc_s.so.1", "libgtk-3.so.0", "libgtk-layer-shell.so.0", "libsecret-1.so.0",
          "libgirepository-1.0.so.1","libcairo-gobject.so.2", "libpipewire-0.3.so.0",
          "libgmodule-2.0.so.0","libpangocairo-1.0.so.0", "libX11.so.6"]
glibc = re.compile(r"^(?:ld-linux.*|lib(?:c|m|dl|pthread|rt|resolv|util|nss_\w+)\.so\.\d+)$")


def deps(path):
    text = subprocess.check_output(["readelf","-d",path], text=True)
    needed.extend(re.findall(r"\(NEEDED\).*?\[(.*?)\]",text))


for tool in ("parec","pactl"):
    path = root / "usr/bin" / tool
    shutil.copy2(path,bin_dir/tool)
    deps(path)
for name in ("girepository-1.0","spa-0.2","pipewire-0.3"):
    src = arch/name
    shutil.copytree(src,dest/name,dirs_exist_ok=True)
    for file in src.rglob("*.so"):
        if name=="spa-0.2" and file.parent.name not in ("support","videoconvert","audioconvert"):
            (dest/name/file.relative_to(src)).unlink()
        else:
            deps(file)
for glob in ("gi/_gi*.so","cairo/_cairo*.so"):
    for file in app.glob("python/lib/python*/site-packages/"+glob):
        deps(file)
copied = set()
while needed:
    name = needed.pop()
    if glibc.match(name) or name in copied:
        continue
    copied.add(name)
    source = next((p/name for p in search if (p/name).is_file()),None)
    if not source or not source.resolve().is_relative_to(root.resolve()):
        raise SystemExit(f"Missing runtime dependency {name} in {root}")
    shutil.copy2(source,dest/name)
    deps(source)
for name in ("glib-2.0/schemas","fonts/truetype/dejavu","pipewire"):
    if (root/"usr/share"/name).exists():
        shutil.copytree(root/"usr/share"/name,app/"usr/share"/name,dirs_exist_ok=True)
# Include redistributable notices for the system libraries and fonts.
for notice in (root/"usr/share/doc").glob("*/copyright"):
    if notice.is_file() and notice.resolve().is_relative_to(root.resolve()):
        folder=app/"usr/share/doc"/notice.parent.name
        folder.mkdir(parents=True,exist_ok=True)
        shutil.copyfile(notice,folder/"copyright")
# GTK comboboxes and entry actions on systems without an icon theme.
icons = root/"usr/share/icons/Adwaita"
if icons.exists():
    out = app/"usr/share/icons/Adwaita"
    out.mkdir(parents=True,exist_ok=True)
    shutil.copy2(icons/"index.theme",out)
    for name in ("pan-down-symbolic", "go-next-symbolic", "edit-clear-symbolic"):
        for path in icons.glob(f"*/*/{name}.symbolic.png"):
            target = out/path.relative_to(icons)
            target.parent.mkdir(parents=True,exist_ok=True)
            shutil.copy2(path,target)

# Pixbuf identifies PNG icons through shared-mime-info, even when the
# loader is built into the library. Minimal systems have no MIME database.
mime = app/"usr/share/mime"
mime.mkdir(parents=True,exist_ok=True)
shutil.copy2(root/"usr/share/mime/mime.cache",mime)
