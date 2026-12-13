//! Native per-user registration and a narrowly scoped executable helper; no scripts/shells.
use super::*;
use winreg::{enums::*, RegKey};
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ProTube";
fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}
fn registration_paths(layout: &Layout) -> Result<(String, String)> {
    if layout.executable == Layout::for_user()?.executable {
        return Ok((UNINSTALL_KEY.into(), "Environment".into()));
    }
    // Injected library layouts are confined to a distinct registry fixture scope.
    // The application CLI always constructs Layout::for_user and cannot set these paths.
    let hash = Sha256::digest(layout.control.to_string_lossy().as_bytes());
    let id = hash
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let base = format!(r"Software\ProTubeLifecycleTests\{id}");
    Ok((format!(r"{base}\Uninstall"), format!(r"{base}\Environment")))
}
pub(super) struct RegistrationSnapshot {
    // enum_values yields owned RegValue<'static> buffers, independent of the key.
    values: Option<Vec<(String, winreg::RegValue<'static>)>>,
    path_had_bin: bool,
    shortcut: Option<super::windows_shortcut::ShortcutBackup>,
}
pub(super) fn snapshot(layout: &Layout, start_menu: bool) -> Result<RegistrationSnapshot> {
    let (registration, environment) = registration_paths(layout)?;
    let values = match hkcu().open_subkey(&registration) {
        Ok(key) => {
            if key.enum_keys().next().is_some() {
                bail!("Unexpected subkeys in application registration")
            };
            Some(
                key.enum_values()
                    .take(64)
                    .collect::<std::io::Result<Vec<_>>>()?,
            )
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let path = hkcu()
        .open_subkey(environment)
        .and_then(|k| k.get_value::<String, _>("Path"))
        .unwrap_or_default();
    let bin = display(layout.executable.parent().context("Missing bin")?);
    Ok(RegistrationSnapshot {
        values,
        path_had_bin: path.split(';').any(|p| equivalent(p, &bin)),
        shortcut: if start_menu {
            Some(super::windows_shortcut::snapshot(layout)?)
        } else {
            None
        },
    })
}
pub(super) fn restore_registration(layout: &Layout, before: RegistrationSnapshot) -> Result<()> {
    let (registration, environment) = registration_paths(layout)?;
    if let Some(shortcut) = before.shortcut {
        super::windows_shortcut::restore(layout, shortcut)?;
    }
    match before.values {
        None => {
            if let Ok(key) = hkcu().open_subkey(&registration) {
                let uninstall: String = key.get_value("UninstallString").unwrap_or_default();
                if uninstall == format!("\"{}\" --uninstall", display(&layout.executable)) {
                    hkcu().delete_subkey(&registration)?;
                }
            }
        }
        Some(values) => {
            let (key, _) = hkcu().create_subkey(&registration)?;
            let existing = key.enum_values().collect::<std::io::Result<Vec<_>>>()?;
            for (name, _) in existing {
                if !values.iter().any(|(n, _)| n == &name) {
                    key.delete_value(name)?;
                }
            }
            for (name, value) in values {
                key.set_raw_value(name, &value)?;
            }
        }
    }
    if !before.path_had_bin {
        if let Ok(env) = hkcu().open_subkey_with_flags(environment, KEY_READ | KEY_WRITE) {
            let current: String = env.get_value("Path").unwrap_or_default();
            let bin = display(layout.executable.parent().context("Missing bin")?);
            env.set_value("Path", &remove_path(&current, &bin))?;
        }
    }
    Ok(())
}
pub(super) fn register(layout: &Layout, m: &InstallManifest) -> Result<()> {
    layout.validate_manifest(m)?;
    let (registration, environment) = registration_paths(layout)?;
    let (key, _) = hkcu().create_subkey(&registration)?;
    if let Ok(old) = key.get_value::<String, _>("InstallLocation") {
        if old != display(layout.executable.parent().context("No bin directory")?) {
            bail!("A different ProTube Windows registration exists; inspect it before migration")
        }
    }
    for (name, value) in [
        ("DisplayName", "ProTube".to_string()),
        ("DisplayVersion", m.version.clone()),
        ("Publisher", "chandan0000001".into()),
        (
            "DisplayIcon",
            format!("\"{}\",0", display(&layout.executable)),
        ),
        (
            "InstallLocation",
            display(layout.executable.parent().context("No bin directory")?),
        ),
        (
            "UninstallString",
            format!("\"{}\" --uninstall", display(&layout.executable)),
        ),
        (
            "URLInfoAbout",
            format!("https://github.com/{}", crate::updater::REPO_SLUG),
        ),
        ("HelpLink", "https://t.me/coder_chandan".into()),
    ] {
        key.set_value(name, &value)?;
    }
    key.set_value("NoModify", &1u32)?;
    key.set_value("NoRepair", &1u32)?;
    key.set_value(
        "EstimatedSize",
        &u32::try_from(fs::metadata(&layout.executable)?.len() / 1024).unwrap_or(u32::MAX),
    )?;
    let (env, _) = hkcu().create_subkey(&environment)?;
    let path: String = env.get_value("Path").unwrap_or_default();
    let bin = display(layout.executable.parent().context("Missing bin")?);
    let updated = add_path(&path, &bin);
    if updated != path {
        env.set_value("Path", &updated)?;
    }
    Ok(())
}
pub(super) fn unregister(layout: &Layout, m: Option<&InstallManifest>) -> Result<()> {
    if m.is_some_and(|m| m.integrations.iter().any(|i| i == "start_menu")) {
        super::windows_shortcut::remove(layout)?;
    }
    let (registration, environment) = registration_paths(layout)?;
    if let Ok(key) = hkcu().open_subkey(&registration) {
        let value: String = key.get_value("UninstallString")?;
        if value != format!("\"{}\" --uninstall", display(&layout.executable)) {
            bail!("Windows uninstall entry belongs to another location")
        };
        hkcu().delete_subkey(&registration)?;
    }
    if m.is_some_and(|m| m.integrations.iter().any(|s| s == "dedicated_path")) {
        let (env, _) = hkcu().create_subkey(&environment)?;
        let old: String = env.get_value("Path").unwrap_or_default();
        let bin = display(layout.executable.parent().context("Missing bin")?);
        env.set_value("Path", &remove_path(&old, &bin))?;
    }
    Ok(())
}
fn equivalent(a: &str, b: &str) -> bool {
    a.trim()
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(b.trim().trim_end_matches('\\'))
}
fn add_path(path: &str, bin: &str) -> String {
    if path.split(';').any(|p| equivalent(p, bin)) {
        path.to_owned()
    } else {
        format!("{};{bin}", path.trim_end_matches(';'))
            .trim_start_matches(';')
            .into()
    }
}
fn remove_path(path: &str, bin: &str) -> String {
    path.split(';')
        .filter(|p| !equivalent(p, bin))
        .collect::<Vec<_>>()
        .join(";")
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemovalPlan {
    token: String,
    parent: u32,
    executable_hash: String,
    purge: Vec<PathBuf>,
}
pub(super) fn schedule_uninstall(layout: &Layout, purge: Vec<PathBuf>) -> Result<LifecycleOutcome> {
    let token = nonce();
    let helper = layout.control.join(format!("uninstall-{token}.exe"));
    let plan_path = layout.control.join(format!("uninstall-{token}.json"));
    copy_new(&layout.executable, &helper)?;
    let plan = RemovalPlan {
        token: token.clone(),
        parent: std::process::id(),
        executable_hash: hash_file(&layout.executable)?,
        purge,
    };
    write_json(&plan_path, &plan)?;
    match std::process::Command::new(&helper)
        .args(["--lifecycle-helper", &token])
        .spawn()
    {
        Ok(_) => Ok(LifecycleOutcome::RemovalPending { helper }),
        Err(e) => {
            let _ = remove_plain_file(&helper);
            let _ = remove_plain_file(&plan_path);
            Err(e.into())
        }
    }
}
pub(super) async fn run_helper(token: &str) -> Result<()> {
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("Invalid uninstall helper token")
    }
    let layout = Layout::for_user()?;
    let helper = layout.control.join(format!("uninstall-{token}.exe"));
    if std::env::current_exe()? != helper {
        bail!("Helper must run from its private application directory")
    }
    let plan_path = layout.control.join(format!("uninstall-{token}.json"));
    let plan: RemovalPlan = read_json(&plan_path)?;
    if plan.token != token || hash_file(&helper)? != plan.executable_hash {
        bail!("Uninstall helper identity mismatch")
    }
    let allowed = if plan.purge.is_empty() {
        vec![]
    } else {
        layout.purge_files()?
    };
    if plan.purge != allowed {
        bail!("Untrusted purge targets in helper plan")
    }
    wait_parent(plan.parent)?;
    let _operation = layout.lock("operation.lock", false)?;
    let _runtime = layout.lock("runtime.lock", false)?;
    reject_legacy_instances(&layout)?;
    if hash_file(&layout.executable)? != plan.executable_hash {
        bail!("Executable changed since confirmation; uninstall cancelled")
    }
    let manifest = layout.read_manifest()?;
    layout.remove_owned(&plan.purge, manifest.as_ref())?;
    remove_plain_file(&plan_path)?;
    println!(
        "ProTube executable and registration removed. Shared dependencies and media preserved."
    );
    // A running image can remain locked. Never invoke cmd.exe or broaden the deletion scope.
    if delete_helper_image(&helper).is_err() {
        record_deferred_artifact(&layout, &helper, &plan.executable_hash)?;
        println!(
            "Helper cleanup deferred: {}. Delete this one file after this process exits.",
            display(&helper)
        );
    }
    Ok(())
}
fn delete_helper_image(path: &Path) -> Result<()> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfoEx, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE,
    };
    ensure_plain_path(path)?;
    let file = OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as _,
            FileDispositionInfoEx,
            &info as *const _ as _,
            std::mem::size_of_val(&info) as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    drop(file);
    if path.exists() {
        bail!("Helper deletion remains pending")
    };
    Ok(())
}
fn wait_parent(pid: u32) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    if pid == std::process::id() {
        bail!("Helper cannot wait for itself")
    }
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(87) {
            return Ok(());
        }
        return Err(error).context("Cannot verify parent process exit; executable preserved");
    }
    let result = unsafe { WaitForSingleObject(handle, 30_000) };
    unsafe { CloseHandle(handle) };
    if result != WAIT_OBJECT_0 {
        bail!("ProTube did not exit within 30 seconds; executable preserved")
    };
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dedicated_path_is_idempotent_and_preserves_shared_entries() {
        let p = r"C:\Windows;C:\Users\A\ProTube\bin";
        assert_eq!(add_path(p, r"c:\users\a\protube\bin\"), p);
        assert_eq!(remove_path(p, r"C:\Users\A\ProTube\bin"), r"C:\Windows");
    }
    #[test]
    fn helper_token_cannot_name_a_path() {
        assert!(!"../other".bytes().all(|b| b.is_ascii_hexdigit()));
    }
}

pub(super) fn restrict_directory(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        },
        Security::{
            GetTokenInformation, SetFileSecurityW, TokenUser, DACL_SECURITY_INFORMATION,
            PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut needed = 0;
    unsafe {
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 || needed > 65536 {
        unsafe { CloseHandle(token) };
        bail!("Invalid owner token size")
    }
    let mut storage = vec![0usize; (needed as usize).div_ceil(std::mem::size_of::<usize>())];
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            storage.as_mut_ptr() as _,
            needed,
            &mut needed,
        )
    };
    unsafe { CloseHandle(token) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let user = unsafe { &*(storage.as_ptr() as *const TOKEN_USER) };
    let mut text = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut length = 0;
    while length < 256 && unsafe { *text.add(length) } != 0 {
        length += 1
    }
    let sid = String::from_utf16(unsafe { std::slice::from_raw_parts(text, length) });
    unsafe { LocalFree(text as _) };
    let sid = sid?;
    let descriptor = format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{sid})")
        .encode_utf16()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let mut security = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            descriptor.as_ptr(),
            1,
            &mut security,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let file = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let result = unsafe {
        SetFileSecurityW(
            file.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            security,
        )
    };
    unsafe { LocalFree(security as _) };
    if result == 0 {
        return Err(std::io::Error::last_os_error().into());
    };
    Ok(())
}
