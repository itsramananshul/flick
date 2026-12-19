//! The Start menu entry and the desktop shortcut on disk (`crate::shortcut`
//! has the rules). Shell links through COM; the desktop is the real one
//! (`FOLDERID_Desktop`), which may be redirected to OneDrive.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify,
    SHGetKnownFolderPath, ShellLink,
};
use windows::core::{GUID, HSTRING, Interface};

use crate::shortcut::{self, Desktop, Found, NAME};

const DESCRIPTION: &str = "Flick: tell your computer what to do";

fn known(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the shell allocates the string; it is copied, then freed.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as *const _));
        path
    }
}

fn link() -> windows::core::Result<IShellLinkW> {
    // SAFETY: an in-process COM object on this (initialised) thread.
    unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
}

/// Where the shortcut at `lnk` points, if it is a readable link.
pub fn target(lnk: &Path) -> Option<PathBuf> {
    let l = link().ok()?;
    let mut buf = [0u16; 1024];
    // SAFETY: reads a link file into our own object; the buffer outlives the call.
    unsafe {
        l.cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(lnk), STGM_READ)
            .ok()?;
        l.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (n > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

fn found(lnk: &Path, exe: &Path) -> Found {
    if !lnk.exists() {
        return Found::Missing;
    }
    match target(lnk) {
        Some(t) if shortcut::same(&t, exe) => Found::Right,
        Some(t) if t.exists() => Found::Other,
        _ => Found::Broken,
    }
}

// A negative index selects the executable's resource ID. Using a new
// location avoids the shell's cached square flick.ico after a 0.3.0 update.
fn save(l: &IShellLinkW, lnk: &Path, icon: &Path, index: i32) -> windows::core::Result<()> {
    let path = HSTRING::from(lnk);
    // SAFETY: the path stays alive until the shell has copied it.
    unsafe {
        l.SetIconLocation(&HSTRING::from(icon), index)?;
        l.cast::<IPersistFile>()?.Save(&path, true)?;
        SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(path.as_ptr().cast()), None);
    }
    Ok(())
}

/// Called only for links targeting the installed app. Preserve user-chosen
/// icons and every other field (arguments, shortcut key, working directory).
fn refresh(lnk: &Path, exe: &Path, legacy: &Path) -> windows::core::Result<bool> {
    let l = link()?;
    let mut buf = [0u16; 1024];
    let mut index = 0;
    // SAFETY: the COM object and both writable outputs live through the call.
    unsafe {
        l.cast::<IPersistFile>()?.Load(&HSTRING::from(lnk), STGM_READ)?;
        l.GetIconLocation(&mut buf, &mut index)?;
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    if index != 0 || !shortcut::same(Path::new(&String::from_utf16_lossy(&buf[..n])), legacy) {
        return Ok(false);
    }
    save(&l, lnk, exe, -1)?;
    Ok(true)
}

fn write(lnk: &Path, exe: &Path, icon: &Path) -> Result<(), String> {
    let l = link().map_err(|e| e.to_string())?;
    // SAFETY: sets fields of our own link object, then saves it to `lnk`.
    unsafe {
        l.SetPath(&HSTRING::from(exe)).map_err(|e| e.to_string())?;
        // Outside the `app` folder, which an update renames.
        if let Some(dir) = exe.ancestors().nth(3) {
            l.SetWorkingDirectory(&HSTRING::from(dir)).map_err(|e| e.to_string())?;
        }
        l.SetDescription(&HSTRING::from(DESCRIPTION))
            .map_err(|e| e.to_string())?;
    }
    let (source, index) = if cfg!(target_env = "msvc") { (exe, -1) } else { (icon, 0) };
    save(&l, lnk, source, index).map_err(|e| format!("could not save {}: {e}", lnk.display()))
}

/// Change only the hotkey on our existing installed Start menu link.
pub fn start_key(old: u16, new: u16) -> Result<(), String> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("No local app data folder.")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if shortcut::installed(&exe, &local).is_none() {
        return Err("Start Flick needs the installed copy and its Start menu entry.".into());
    }
    let path = known(&FOLDERID_Programs).ok_or("No Start menu folder.")?.join(NAME);
    if found(&path, &exe) != Found::Right {
        return Err("Flick's Start menu entry is missing.".into());
    }
    set_key(&path, old, new)
}

fn set_key(path: &Path, old: u16, new: u16) -> Result<(), String> {
    let l = link().map_err(|e| e.to_string())?;
    let file = l.cast::<IPersistFile>().map_err(|e| e.to_string())?;
    let path = HSTRING::from(path);
    // SAFETY: the shell link and path remain live until the shell copies the event.
    unsafe {
        file.Load(&path, STGM_READ).map_err(|e| e.to_string())?;
        if l.GetHotkey().map_err(|e| e.to_string())? != old {
            return Err("Windows has a different shortcut on this Start menu entry.".into());
        }
        l.SetHotkey(new).map_err(|e| e.to_string())?;
        file.Save(&path, true).map_err(|e| e.to_string())?;
        SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(path.as_ptr().cast()), None);
    }
    Ok(())
}

/// Make or repair the shortcuts when this is the installed app. Returns
/// what it did, for the log.
pub fn ensure() -> Result<String, String> {
    let lad = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("LOCALAPPDATA is missing")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let Some((exe, icon)) = shortcut::installed(&exe, &lad) else {
        return Ok("not the installed copy; shortcuts left alone".into());
    };
    // SAFETY: COM for this thread only, undone below.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let done = (|| {
        let start = known(&FOLDERID_Programs).ok_or("no Start menu folder")?.join(NAME);
        let desktop = known(&FOLDERID_Desktop).ok_or("no desktop folder")?.join(NAME);
        let memory_file = lad.join("Flick").join(shortcut::MEMORY);
        let memory = Desktop::parse(&std::fs::read_to_string(&memory_file).unwrap_or_default());
        let (s, d) = (found(&start, &exe), found(&desktop, &exe));
        let plan = shortcut::plan(s, d, memory);
        let mut notes = vec![format!("start {s:?}, desktop {d:?}, remembered {}", memory.as_str())];
        if cfg!(target_env = "msvc") {
            for (path, status) in [(&start, s), (&desktop, d)] {
                if status == Found::Right {
                    match refresh(path, &exe, &icon) {
                        Ok(true) => notes.push(format!("refreshed {}", path.display())),
                        Ok(false) => (),
                        Err(e) => notes.push(format!("could not refresh {}: {e}", path.display())),
                    }
                }
            }
        }
        if plan.write_start {
            write(&start, &exe, &icon)?;
            notes.push(format!("wrote {}", start.display()));
        }
        if plan.write_desktop {
            write(&desktop, &exe, &icon)?;
            notes.push("wrote the desktop shortcut".into());
        }
        if plan.desktop != memory {
            std::fs::write(&memory_file, plan.desktop.as_str()).map_err(|e| e.to_string())?;
            notes.push(format!("remembered {}", plan.desktop.as_str()));
        }
        Ok(notes.join("; "))
    })();
    if com {
        // SAFETY: pairs the CoInitializeEx above on this thread.
        unsafe { CoUninitialize() };
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_link_reads_back_and_is_judged_by_its_target() {
        // SAFETY: COM for this test thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let dir = std::env::temp_dir().join(format!("flick-shortcut-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lnk = dir.join(NAME);
        let exe = std::env::current_exe().unwrap();
        let gone = dir.join("gone.exe");
        let other = dir.join("other.exe");
        std::fs::write(&other, b"").unwrap();
        assert_eq!(found(&lnk, &exe), Found::Missing);
        write(&lnk, &exe, &exe).unwrap();
        assert!(shortcut::same(&target(&lnk).unwrap(), &exe));
        assert_eq!(found(&lnk, &exe), Found::Right);
        set_key(&lnk, 0, 0x064b).unwrap();
        assert!(set_key(&lnk, 0, 0x064c).is_err());
        set_key(&lnk, 0x064b, 0).unwrap();
        let legacy = dir.join("flick.ico");
        let l = link().unwrap();
        // SAFETY: only the temporary link created above.
        unsafe {
            l.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(lnk.as_path()), STGM_READ).unwrap();
            l.SetArguments(&HSTRING::from("--settings")).unwrap();
        }
        save(&l, &lnk, &other, 0).unwrap();
        assert!(!refresh(&lnk, &exe, &legacy).unwrap(), "custom icon");
        save(&l, &lnk, &legacy, 0).unwrap();
        assert!(refresh(&lnk, &exe, &legacy).unwrap());
        assert!(!refresh(&lnk, &exe, &legacy).unwrap(), "only once");
        let mut args = [0u16; 32];
        let mut location = [0u16; 1024];
        let mut index = 0;
        unsafe {
            l.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(lnk.as_path()), STGM_READ).unwrap();
            l.GetArguments(&mut args).unwrap();
            l.GetIconLocation(&mut location, &mut index).unwrap();
        }
        assert_eq!(String::from_utf16_lossy(&args).trim_end_matches('\0'), "--settings");
        assert_eq!(index, -1);
        assert!(shortcut::same(Path::new(String::from_utf16_lossy(&location).trim_end_matches('\0')), &exe));
        drop(l);
        write(&lnk, &other, &exe).unwrap();
        assert_eq!(found(&lnk, &exe), Found::Other);
        write(&lnk, &gone, &exe).unwrap();
        assert_eq!(found(&lnk, &exe), Found::Broken);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
