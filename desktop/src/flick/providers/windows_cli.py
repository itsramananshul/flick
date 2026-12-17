"""Windows equivalents of the CLI provider's POSIX ownership checks."""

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
