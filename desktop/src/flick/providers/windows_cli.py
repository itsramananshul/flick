"""Windows equivalents of the CLI provider's POSIX ownership checks, and how an
agent CLI is found and run on Windows."""

from __future__ import annotations

import json
from pathlib import Path

import win32api
import win32security as security


def trusted(path: Path) -> bool:
    """Fail closed on a missing DACL, unfamiliar grants, or untrusted writers."""
    try:
        sd = security.GetNamedSecurityInfo(
            str(path), security.SE_FILE_OBJECT, security.OWNER_SECURITY_INFORMATION | security.DACL_SECURITY_INFORMATION
        )
        token = security.OpenProcessToken(win32api.GetCurrentProcess(), 8)  # TOKEN_QUERY
        user = security.GetTokenInformation(token, security.TokenUser)[0]
        owners = {
            security.ConvertSidToStringSid(user),
            "S-1-5-18",  # LocalSystem
            "S-1-5-32-544",  # Administrators
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",  # TrustedInstaller
        }
        acl = sd.GetSecurityDescriptorDacl()
        if acl is None or security.ConvertSidToStringSid(sd.GetSecurityDescriptorOwner()) not in owners:
            return False
        # GENERIC_WRITE/ALL, WRITE_OWNER/DAC, DELETE, DELETE_CHILD, file writes.
        write = 0x500D0156
        for i in range(acl.GetAceCount()):
            header, mask, *fields = acl.GetAce(i)
            kind, flags = header
            if flags & 8 or kind == security.ACCESS_DENIED_ACE_TYPE:  # inherit-only or deny
                continue
            if kind != security.ACCESS_ALLOWED_ACE_TYPE:
                return False
            if mask & write and security.ConvertSidToStringSid(fields[0]) not in owners:
                return False
        return True
    except (OSError, win32api.error, ValueError, TypeError):
        return False


# ---------------------------------------------------------------- agent CLIs
# npm puts a `.cmd` launcher on PATH, never an .exe: the real program is a
# native .exe or a Node script inside the package. Flick never runs a launcher
# (it is a batch file anyone can rewrite, and some wrap the CLI in something
# else); it reads the package's own `bin` entry and runs that, as a trusted
# .exe or with a trusted node.exe.

# Agent CLI id -> (package, bin name) in a global node_modules folder.
PACKAGES = {
    "opencode": (("@opencode/cli", "opencode"), ("opencode-ai", "opencode")),
    "gemini-cli": (("@google/gemini-cli", "gemini"),),
    "qwen-code": (("@qwen-code/qwen-code", "qwen"),),
    "pi": (("@mariozechner/pi-coding-agent", "pi"),),
    "varlock": (("varlock", "varlock"),),
}
# OpenCode's npm package starts a native binary from a platform package.
OPENCODE_NATIVE = (
    "opencode-ai/node_modules/opencode-windows-x64/bin/opencode.exe",
    "opencode-windows-x64/bin/opencode.exe",
)


def _trusted_chain(path: Path, root: Path) -> bool:
    """`path` and every folder from it up to and including `root` are trusted."""
    try:
        rel = path.relative_to(root)
    except ValueError:
        return False
    if ".." in rel.parts:
        return False
    node = path
    while True:
        if not trusted(node):
            return False
        if node == root:
            return True
        node = node.parent


def node_roots(home: Path, env: dict[str, str]) -> list[Path]:
    """Global node_modules folders of npm, pnpm and Bun for this user."""
    appdata = Path(env.get("APPDATA") or home / "AppData/Roaming")
    local = Path(env.get("LOCALAPPDATA") or home / "AppData/Local")
    roots = [appdata / "npm/node_modules"]
    roots += sorted((local / "pnpm/global").glob("*/node_modules"), reverse=True)
    roots.append(home / ".bun/install/global/node_modules")
    return [r for r in roots if r.is_dir()]


def find_node(home: Path, env: dict[str, str]) -> str | None:
    from .chatgpt import _path_dirs, trusted_executable

    appdata = Path(env.get("APPDATA") or home / "AppData/Roaming")
    program_files = Path(env.get("ProgramFiles") or r"C:\Program Files")
    for folder in [appdata / "npm", program_files / "nodejs", *map(Path, _path_dirs(env))]:
        if trusted(folder) and (exe := trusted_executable(folder / "node.exe")):
            return exe
    return None


def _bin_target(package: Path, name: str) -> Path | None:
    try:
        meta = json.loads((package / "package.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    bins = meta.get("bin") if isinstance(meta, dict) else None
    if isinstance(bins, str):
        bins = {str(meta.get("name", "")).rsplit("/", 1)[-1]: bins}
    target = bins.get(name) if isinstance(bins, dict) else None
    if not isinstance(target, str) or not target:
        return None
    try:
        path = (package / target).resolve(strict=True)
        path.relative_to(package.resolve(strict=True))
    except (OSError, ValueError, RuntimeError):
        return None
    return path if path.is_file() else None


def npm_launcher(cli_id: str, home: Path, env: dict[str, str]) -> list[str] | None:
    """[program.exe] or [node.exe, script] for an npm-installed CLI, or None."""
    from .chatgpt import trusted_executable

    for root in node_roots(home, env):
        if not trusted(root.parent):
            continue
        if cli_id == "opencode":
            for rel in OPENCODE_NATIVE:
                exe = root / rel
                if exe.is_file() and _trusted_chain(exe.parent, root.parent) and trusted_executable(exe):
                    return [str(exe)]
        for package, name in PACKAGES.get(cli_id, ()):
            target = _bin_target(root / package, name)
            if target is None or not _trusted_chain(target, root.parent):
                continue
            if target.suffix.lower() == ".exe":
                if trusted_executable(target):
                    return [str(target)]
                continue
            node = find_node(home, env)
            if node:
                return [node, str(target)]
    return None


def cursor_launcher(home: Path, env: dict[str, str]) -> list[str] | None:
    """Cursor Agent's Windows install: versions\\<v>\\node.exe and index.js."""
    from .chatgpt import trusted_executable

    base = Path(env.get("LOCALAPPDATA") or home / "AppData/Local") / "cursor-agent"
    if not base.is_dir() or not trusted(base):
        return None
    versions = sorted((p for p in (base / "versions").glob("*") if p.is_dir()), key=lambda p: p.name, reverse=True)
    for folder in versions:
        node, script = folder / "node.exe", folder / "index.js"
        if script.is_file() and _trusted_chain(script, base) and trusted_executable(node):
            return [str(node), str(script)]
    return None


def alive(pid: int) -> bool:
    """Whether process `pid` is running. (os.kill(pid, 0) would send it Ctrl+C on Windows.)"""
    import pywintypes
    import win32process

    try:
        handle = win32api.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    except pywintypes.error as e:
        return e.winerror == 5  # access denied: it exists
    try:
        return win32process.GetExitCodeProcess(handle) == 259  # STILL_ACTIVE
    finally:
        win32api.CloseHandle(handle)


class Job:
    """A job object that kills every process in it when closed: a CLI and
    whatever it started (varlock's child, Node's workers) never outlive a turn."""

    def __init__(self) -> None:
        import pywintypes
        import win32job

        self.handle = None
        try:
            self.handle = win32job.CreateJobObject(None, "")
            info = win32job.QueryInformationJobObject(self.handle, win32job.JobObjectExtendedLimitInformation)
            info["BasicLimitInformation"]["LimitFlags"] |= win32job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            win32job.SetInformationJobObject(self.handle, win32job.JobObjectExtendedLimitInformation, info)
        except pywintypes.error as e:
            self.close()
            raise OSError(e.winerror, e.strerror) from None

    def adopt(self, pid: int) -> None:
        """Put process `pid` in the job; OSError (so the turn fails closed) if it cannot."""
        import pywintypes
        import win32job

        try:
            process = win32api.OpenProcess(0x0100 | 0x0001, False, pid)  # SET_QUOTA | TERMINATE
            try:
                win32job.AssignProcessToJobObject(self.handle, process)
            finally:
                win32api.CloseHandle(process)
        except pywintypes.error as e:
            raise OSError(e.winerror, e.strerror) from None

    def close(self) -> None:
        if self.handle:
            win32api.CloseHandle(self.handle)
            self.handle = None
