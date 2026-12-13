//! Optional per-user Start Menu integration via native COM, never generated scripts.
use super::*;
use ::windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED, STGM_READ,
        },
        UI::Shell::{
            FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT,
            SLGP_RAWPATH,
        },
    },
};
use std::os::windows::ffi::OsStrExt;
struct ComApartment;
impl ComApartment {
    fn new() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn shortcut_path(layout: &Layout) -> Result<PathBuf> {
    if layout.executable != Layout::for_user()?.executable {
        return Ok(layout.home.join("StartMenu/Programs/ProTube.lnk"));
    }
    let pointer = unsafe { SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)? };
    let text = unsafe { pointer.to_string()? };
    unsafe {
        ::windows::Win32::System::Com::CoTaskMemFree(Some(pointer.0 as _));
    }
    let result = PathBuf::from(text).join("ProTube.lnk");
    if !result.starts_with(&layout.home) {
        bail!("Start Menu location is outside the user profile; create a shortcut manually")
    }
    ensure_plain_path(&result)?;
    Ok(result)
}
fn assert_target(layout: &Layout, path: &Path) -> Result<()> {
    let _com = ComApartment::new()?;
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let persist: IPersistFile = link.cast()?;
    let file = wide(path);
    unsafe {
        persist.Load(PCWSTR(file.as_ptr()), STGM_READ)?;
    }
    let mut target = vec![0u16; 32768];
    unsafe {
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let end = target.iter().position(|c| *c == 0).unwrap_or(target.len());
    let path = String::from_utf16(&target[..end])?;
    // Windows Shell normalizes '/' to '\\' when saving a link. Compare equivalent
    // Windows spelling only; do not resolve a different executable or ignore '..'.
    let actual = protube_core::paths::display_path(&path).replace('/', "\\");
    let expected = display(&layout.executable).replace('/', "\\");
    if !actual.eq_ignore_ascii_case(&expected) {
        bail!("Existing ProTube shortcut points to an unrelated target; preserved (expected {expected}, found {actual})")
    };
    Ok(())
}
pub(super) struct ShortcutBackup {
    bytes: Option<Vec<u8>>,
}
pub(super) fn snapshot(layout: &Layout) -> Result<ShortcutBackup> {
    let path = shortcut_path(layout)?;
    ensure_plain_path(&path)?;
    let bytes = if path.exists() {
        assert_target(layout, &path)?;
        let f = File::open(path)?;
        if f.metadata()?.len() > MAX_METADATA {
            bail!("Shortcut exceeds size bound")
        };
        Some(fs::read(shortcut_path(layout)?)?)
    } else {
        None
    };
    Ok(ShortcutBackup { bytes })
}
pub(super) fn restore(layout: &Layout, before: ShortcutBackup) -> Result<()> {
    let path = shortcut_path(layout)?;
    ensure_plain_path(&path)?;
    match before.bytes {
        Some(bytes) => {
            fs::write(path, bytes)?;
        }
        None => {
            if path.exists() {
                assert_target(layout, &path)?;
                remove_plain_file(&path)?;
            }
        }
    }
    Ok(())
}
pub(super) fn create(layout: &Layout) -> Result<()> {
    let path = shortcut_path(layout)?;
    ensure_plain_path(&path)?;
    if path.exists() {
        assert_target(layout, &path)?;
    }
    let parent = path.parent().context("No Start Menu directory")?;
    fs::create_dir_all(parent)?;
    ensure_plain_path(parent)?;
    let _com = ComApartment::new()?;
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let exe = wide(&layout.executable);
    let dir = wide(layout.executable.parent().context("No binary directory")?);
    unsafe {
        link.SetPath(PCWSTR(exe.as_ptr()))?;
        link.SetWorkingDirectory(PCWSTR(dir.as_ptr()))?;
        link.SetIconLocation(PCWSTR(exe.as_ptr()), 0)?;
    }
    let persist: IPersistFile = link.cast()?;
    let target = wide(&path);
    unsafe {
        persist.Save(PCWSTR(target.as_ptr()), true)?;
    }
    Ok(())
}
pub(super) fn remove(layout: &Layout) -> Result<()> {
    let path = shortcut_path(layout)?;
    if path.exists() {
        ensure_plain_path(&path)?;
        assert_target(layout, &path)?;
        remove_plain_file(&path)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owned_shortcut_round_trip_is_confined_to_fixture() {
        let t = tempfile::tempdir().unwrap();
        let h = t.path().to_path_buf();
        let l = Layout {
            home: h.clone(),
            executable: h.join("bin/protube.exe"),
            control: h.join("data/lifecycle"),
            data: h.join("data"),
            config: h.join("config"),
            cache: h.join("cache"),
        };
        fs::create_dir_all(l.executable.parent().unwrap()).unwrap();
        fs::write(&l.executable, "fixture").unwrap();
        let before = snapshot(&l).unwrap();
        create(&l).unwrap();
        assert_target(&l, &shortcut_path(&l).unwrap()).unwrap();
        let other = Layout {
            executable: h.join("bin/unrelated.exe"),
            ..l.clone()
        };
        assert!(assert_target(&other, &shortcut_path(&l).unwrap()).is_err());
        assert!(shortcut_path(&l).unwrap().exists());
        restore(&l, before).unwrap();
        assert!(!shortcut_path(&l).unwrap().exists());
    }
}
