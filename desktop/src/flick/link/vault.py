"""Where Link keeps its secrets: tokens, the TLS key's password, an open invitation.

macOS: the login Keychain (generic passwords, service dev.flick.link).
Windows: DPAPI blobs for the current user under ~/.flick/link/secrets.
Elsewhere: 0600 files under ~/.flick/link/secrets. Tests use MemoryVault.
Secret values are never logged or put in a command line.
"""

from __future__ import annotations

import ctypes
import os
import re
import sys
from pathlib import Path

SERVICE = "dev.flick.link"
_NAME = re.compile(r"[a-z0-9][a-z0-9:\-]{0,80}")


def _check(name: str) -> str:
    if not _NAME.fullmatch(name):
        raise ValueError("invalid secret name")
    return name


class MemoryVault:
    def __init__(self):
        self.items: dict[str, str] = {}

    def get(self, name: str) -> str | None:
        return self.items.get(_check(name))

    def set(self, name: str, value: str) -> None:
        self.items[_check(name)] = value

    def delete(self, name: str) -> None:
        self.items.pop(_check(name), None)


class FileVault:
    """0600 files in a 0700 folder. Windows wraps each with DPAPI (protect/unprotect)."""

    def __init__(self, folder: Path, protect=None, unprotect=None):
        self.folder = Path(folder)
        self.protect = protect or (lambda b: b)
        self.unprotect = unprotect or (lambda b: b)

    def _path(self, name: str) -> Path:
        return self.folder / (_check(name).replace(":", "_") + ".secret")

    def get(self, name: str) -> str | None:
        try:
            return self.unprotect(self._path(name).read_bytes()).decode()
        except FileNotFoundError:
            return None

    def set(self, name: str, value: str) -> None:
        self.folder.mkdir(mode=0o700, parents=True, exist_ok=True)
        path = self._path(name)
        tmp = path.with_suffix(".tmp")
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(fd, "wb") as fh:
            fh.write(self.protect(value.encode()))
        os.replace(tmp, path)

    def delete(self, name: str) -> None:
        self._path(name).unlink(missing_ok=True)


# ----------------------------------------------------------------- macOS


class KeychainVault:
    """Generic passwords in the login Keychain through Security.framework (ctypes)."""

    def __init__(self, service: str = SERVICE):
        self.service = service
        cf = ctypes.cdll.LoadLibrary("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
        sec = ctypes.cdll.LoadLibrary("/System/Library/Frameworks/Security.framework/Security")
        self.cf, self.sec = cf, sec
        vp = ctypes.c_void_p
        cf.CFStringCreateWithCString.restype = vp
        cf.CFStringCreateWithCString.argtypes = [vp, ctypes.c_char_p, ctypes.c_uint32]
        cf.CFDataCreate.restype = vp
        cf.CFDataCreate.argtypes = [vp, ctypes.c_char_p, ctypes.c_long]
        cf.CFDataGetLength.restype = ctypes.c_long
        cf.CFDataGetLength.argtypes = [vp]
        cf.CFDataGetBytePtr.restype = vp
        cf.CFDataGetBytePtr.argtypes = [vp]
        cf.CFDictionaryCreate.restype = vp
        cf.CFDictionaryCreate.argtypes = [vp, ctypes.POINTER(vp), ctypes.POINTER(vp), ctypes.c_long, vp, vp]
        cf.CFRelease.argtypes = [vp]
        for fn in ("SecItemAdd", "SecItemCopyMatching"):
            getattr(sec, fn).restype = ctypes.c_int32
            getattr(sec, fn).argtypes = [vp, ctypes.POINTER(vp)]
        sec.SecItemUpdate.restype = ctypes.c_int32
        sec.SecItemUpdate.argtypes = [vp, vp]
        sec.SecItemDelete.restype = ctypes.c_int32
        sec.SecItemDelete.argtypes = [vp]

        def const(lib, name):
            return vp.in_dll(lib, name).value

        self.k = {
            n: const(sec, n)
            for n in (
                "kSecClass",
                "kSecClassGenericPassword",
                "kSecAttrService",
                "kSecAttrAccount",
                "kSecValueData",
                "kSecReturnData",
                "kSecMatchLimit",
                "kSecMatchLimitOne",
                "kSecAttrAccessible",
                "kSecAttrAccessibleWhenUnlockedThisDeviceOnly",
            )
        }
        self.k["true"] = const(cf, "kCFBooleanTrue")
        self.key_callbacks = ctypes.addressof(ctypes.c_char.in_dll(cf, "kCFTypeDictionaryKeyCallBacks"))
        self.value_callbacks = ctypes.addressof(ctypes.c_char.in_dll(cf, "kCFTypeDictionaryValueCallBacks"))

    def _str(self, text: str):
        return self.cf.CFStringCreateWithCString(None, text.encode(), 0x08000100)

    def _dict(self, pairs):
        n = len(pairs)
        keys = (ctypes.c_void_p * n)(*[k for k, _ in pairs])
        values = (ctypes.c_void_p * n)(*[v for _, v in pairs])
        return self.cf.CFDictionaryCreate(None, keys, values, n, self.key_callbacks, self.value_callbacks)

    def _query(self, name, *extra):
        owned = [self._str(self.service), self._str(_check(name))]
        k = self.k
        pairs = [
            (k["kSecClass"], k["kSecClassGenericPassword"]),
            (k["kSecAttrService"], owned[0]),
            (k["kSecAttrAccount"], owned[1]),
            *extra,
        ]
        return self._dict(pairs), owned

    def _release(self, *refs):
        for r in refs:
            if r:
                self.cf.CFRelease(r)

    def get(self, name: str) -> str | None:
        k = self.k
        query, owned = self._query(name, (k["kSecReturnData"], k["true"]), (k["kSecMatchLimit"], k["kSecMatchLimitOne"]))
        out = ctypes.c_void_p()
        try:
            status = self.sec.SecItemCopyMatching(query, ctypes.byref(out))
            if status == -25300:  # errSecItemNotFound
                return None
            if status != 0:
                raise OSError(f"Keychain read failed ({status})")
            size = self.cf.CFDataGetLength(out)
            return ctypes.string_at(self.cf.CFDataGetBytePtr(out), size).decode()
        finally:
            self._release(query, out.value, *owned)

    def set(self, name: str, value: str) -> None:
        k = self.k
        raw = value.encode()
        data = self.cf.CFDataCreate(None, raw, len(raw))
        query, owned = self._query(name)
        attrs = self._dict([(k["kSecValueData"], data)])
        add = None
        try:
            status = self.sec.SecItemUpdate(query, attrs)
            if status == -25300:
                add, owned2 = self._query(
                    name,
                    (k["kSecValueData"], data),
                    (k["kSecAttrAccessible"], k["kSecAttrAccessibleWhenUnlockedThisDeviceOnly"]),
                )
                owned += owned2
                status = self.sec.SecItemAdd(add, None)
            if status != 0:
                raise OSError(f"Keychain write failed ({status})")
        finally:
            self._release(query, attrs, add, data, *owned)

    def delete(self, name: str) -> None:
        query, owned = self._query(name)
        try:
            status = self.sec.SecItemDelete(query)
            if status not in (0, -25300):
                raise OSError(f"Keychain delete failed ({status})")
        finally:
            self._release(query, *owned)


# ----------------------------------------------------------------- Windows


def _dpapi():
    from ctypes import wintypes

    class Blob(ctypes.Structure):
        _fields_ = [("cbData", wintypes.DWORD), ("pbData", ctypes.POINTER(ctypes.c_char))]

    crypt32 = ctypes.WinDLL("crypt32", use_last_error=True)  # type: ignore[attr-defined]
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)  # type: ignore[attr-defined]
    entropy_raw = b"flick-link"

    def call(fn, data: bytes) -> bytes:
        src = Blob(len(data), ctypes.cast(ctypes.create_string_buffer(data, len(data)), ctypes.POINTER(ctypes.c_char)))
        ent = Blob(len(entropy_raw), ctypes.cast(ctypes.create_string_buffer(entropy_raw), ctypes.POINTER(ctypes.c_char)))
        out = Blob()
        # CRYPTPROTECT_UI_FORBIDDEN: never show a prompt.
        if not fn(ctypes.byref(src), None, ctypes.byref(ent), None, None, 0x1, ctypes.byref(out)):
            raise OSError("DPAPI failed")
        try:
            return ctypes.string_at(out.pbData, out.cbData)
        finally:
            kernel32.LocalFree(out.pbData)

    def protect(data: bytes) -> bytes:
        return call(crypt32.CryptProtectData, data)

    def unprotect(data: bytes) -> bytes:
        return call(crypt32.CryptUnprotectData, data)

    return protect, unprotect


def default_vault(folder: Path):
    if sys.platform == "darwin":
        return KeychainVault()
    if sys.platform == "win32":
        protect, unprotect = _dpapi()
        return FileVault(folder / "secrets", protect, unprotect)
    return FileVault(folder / "secrets")
