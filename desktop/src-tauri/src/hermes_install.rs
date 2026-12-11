//! Explicit Windows install/open actions. Detection does not launch processes
//! or write anything. Model configuration belongs to a separate action.

use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Installation {
    pub(super) cli: Option<PathBuf>,
    pub(super) desktop: bool,
}

pub(super) fn detect() -> Result<Installation, &'static str> {
    platform::detect()
}

pub(super) fn config_cli(installation: &Installation) -> Result<Option<PathBuf>, &'static str> {
    platform::config_cli(installation)
}

/// Call on a blocking worker; the upstream dependency install and build can
/// take a long time. Never opens Desktop and writes no onboarding settings.
/// `fresh` is true only when this call bootstrapped a default-root CLI that
/// was absent before it started; a successful non-fresh result is `false`.
/// `Err` never authorizes first-run onboarding changes. `shortcut_failed` is
/// a nonblocking warning: the new source Desktop install succeeded but the current
/// user's Desktop shortcut could not be created (or already exists and must
/// not be overwritten). Progress is a fixed set of safe phase names; no raw
/// logs or secrets are streamed.
pub(super) fn install(progress: impl Fn(&'static str)) -> Result<InstallOutcome, &'static str> {
    platform::install(progress)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct InstallOutcome {
    pub(super) fresh: bool,
    pub(super) shortcut_failed: bool,
}

/// Recheck local installation evidence; never use a caller-supplied executable.
pub(super) fn open(installation: &Installation) -> Result<(), &'static str> {
    if !installation.desktop {
        return Err("hermes_desktop_missing");
    }
    platform::open()
}

#[cfg(any(windows, test))]
enum Desktop {
    Packaged,
    Source(PathBuf),
}

#[cfg(any(windows, test))]
struct InstallState {
    cli: Option<PathBuf>,
    desktop: Option<Desktop>,
}

#[cfg(any(windows, test))]
fn install_with(
    mut detect: impl FnMut() -> Result<InstallState, &'static str>,
    bootstrap: impl FnOnce(&dyn Fn(&'static str)) -> Result<(), &'static str>,
    build: impl FnOnce(&Path) -> Result<(), &'static str>,
    shortcut: impl FnOnce(&Path) -> std::io::Result<()>,
    progress: impl Fn(&'static str),
) -> Result<InstallOutcome, &'static str> {
    progress("preparing");
    let mut found = detect()?;
    let mut outcome = InstallOutcome {
        fresh: false,
        shortcut_failed: false,
    };
    if found.desktop.is_some() {
        return Ok(outcome);
    }
    if found.cli.is_none() {
        bootstrap(&progress)?;
        found = detect()?;
        // A successful bootstrap on a machine that had no CLI is a fresh
        // install even if the installer already supplied the Desktop.
        outcome.fresh = found.cli.is_some();
    }
    let needs_build = found.desktop.is_none();
    if needs_build {
        let cli = found.cli.as_deref().ok_or("hermes_cli_missing")?;
        progress("building_desktop");
        build(cli)?;
    }
    progress("verifying_desktop");
    if needs_build {
        found = detect()?;
    }
    match found.desktop.ok_or("hermes_desktop_missing")? {
        Desktop::Source(exe) => outcome.shortcut_failed = shortcut(&exe).is_err(),
        Desktop::Packaged => (),
    }
    Ok(outcome)
}

#[cfg(not(windows))]
mod platform {
    use super::{InstallOutcome, Installation};

    pub(super) fn detect() -> Result<Installation, &'static str> {
        Err("hermes_unsupported")
    }
    pub(super) fn config_cli(_: &Installation) -> Result<Option<std::path::PathBuf>, &'static str> {
        Err("hermes_unsupported")
    }
    pub(super) fn install(_: impl Fn(&'static str)) -> Result<InstallOutcome, &'static str> {
        Err("hermes_unsupported")
    }
    pub(super) fn open() -> Result<(), &'static str> {
        Err("hermes_unsupported")
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use reqwest::{StatusCode, blocking::Client, redirect};
    use sha2::{Digest, Sha256};
    use std::{
        env, fs,
        io::{self, Read, Write},
        os::windows::{ffi::OsStringExt, fs::MetadataExt, process::CommandExt},
        process::{Command, Stdio},
        ptr::{null, null_mut},
        sync::Mutex,
        time::Duration,
    };
    use windows::Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistFile,
        },
        UI::Shell::{IShellLinkW, ShellLink},
    };
    use windows::core::{HSTRING, Interface};
    use windows_sys::Win32::UI::{
        Shell::{
            FOLDERID_Desktop, FOLDERID_LocalAppData, IsUserAnAdmin, KF_FLAG_DONT_VERIFY,
            SHGetKnownFolderPath, ShellExecuteW,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    };

    const DETECT_FAILED: &str = "hermes_detect_failed";
    const INSTALL_FAILED: &str = "hermes_cli_install_failed";
    const DOWNLOAD_FAILED: &str = "hermes_installer_download_failed";
    const VERIFY_FAILED: &str = "hermes_installer_verify_failed";
    const BUILD_FAILED: &str = "hermes_desktop_build_failed";
    const OPEN_FAILED: &str = "hermes_open_failed";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const REPARSE_POINT: u32 = 0x400;
    const MAX_SCRIPT: u64 = 256 * 1024;
    // Byte-identical to the reviewed official /install.ps1. Use an immutable
    // upstream URL so a subsequent website deploy does not break this client.
    const INSTALLER_URL: &str = "https://raw.githubusercontent.com/NousResearch/hermes-agent/ad81e5da2111f3b0f888ca484659c56cccd84a47/scripts/install.ps1";
    const INSTALLER_SHA256: &str =
        "22b86db2382109b13bfd2de63e5c7c36c8e87a94dde6444f623ebd6570556ecc";
    static INSTALL_LOCK: Mutex<()> = Mutex::new(());

    // Each successful initialization must be balanced on the same thread.
    struct ShortcutApartment(std::marker::PhantomData<*mut ()>);

    impl ShortcutApartment {
        fn enter() -> windows::core::Result<Self> {
            // S_OK and S_FALSE both require a matching CoUninitialize.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
            Ok(Self(std::marker::PhantomData))
        }

        fn shell_link(&self) -> windows::core::Result<IShellLinkW> {
            // No outer aggregate; create a new, in-process Shell Link object.
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        }
    }

    impl Drop for ShortcutApartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    fn stage_shortcut(desktop: &Path, exe: &Path) -> io::Result<tempfile::NamedTempFile> {
        let workdir = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let staged = tempfile::Builder::new()
            .prefix(".Hermes-")
            .suffix(".lnk.tmp")
            .tempfile_in(desktop)?;
        let apartment = ShortcutApartment::enter().map_err(io::Error::other)?;
        let link = apartment.shell_link().map_err(io::Error::other)?;
        // HSTRING preserves native UTF-16 paths. The COM interfaces are
        // released before their apartment is uninitialized.
        let serialize = || unsafe {
            link.SetPath(&HSTRING::from(exe))?;
            link.SetWorkingDirectory(&HSTRING::from(workdir))?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(staged.path()), false)
        };
        serialize().map_err(io::Error::other)?;
        staged.as_file().sync_all()?;
        Ok(staged)
    }

    fn publish_shortcut(staged: tempfile::NamedTempFile, destination: &Path) -> io::Result<()> {
        staged
            .persist_noclobber(destination)
            .map(|_| ())
            .map_err(|error| error.error)
    }

    fn create_shortcut(desktop: &Path, exe: &Path) -> io::Result<()> {
        // The shell's current-user Desktop can be redirected (including to
        // another volume or a network share). Never create it or fall back.
        if !desktop.is_absolute() || !fs::metadata(desktop)?.is_dir() || !exe.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let destination = desktop.join("Hermes.lnk");
        match fs::symlink_metadata(&destination) {
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        // This also protects against a destination created after the probe.
        publish_shortcut(stage_shortcut(desktop, exe)?, &destination)
    }

    fn install_shortcut(exe: &Path) -> io::Result<()> {
        // The artifact was verified by source(); recheck before publishing.
        if !ordinary(exe, false).unwrap_or(false) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let desktop = known_folder(&FOLDERID_Desktop).ok_or(io::ErrorKind::NotFound)?;
        create_shortcut(&desktop, exe)
    }

    // Exact stable families: the Store identity differs from the stable
    // App Installer identity. Application IDs come from product-identity.cjs.
    const PACKAGES: [(&str, &str); 2] = [
        ("NousResearchInc.HermesAgent_sznbd6dv1j3v4", "HermesBundled"),
        ("NousResearch.HermesBundled_e60prshbsznhj", "HermesBundled"),
    ];

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetPackagesByPackageFamily(
            family: *const u16,
            count: *mut u32,
            full_names: *mut *mut u16,
            buffer_len: *mut u32,
            buffer: *mut u16,
        ) -> i32;
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(ptr: *const std::ffi::c_void);
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn registered_package() -> Result<Option<(&'static str, &'static str)>, &'static str> {
        for (family, app) in PACKAGES {
            let family_wide = wide(family);
            let (mut count, mut units) = (0, 0);
            // The sizing call accepts null output arrays and reports package
            // registrations for this user without walking WindowsApps or PATH.
            let result = unsafe {
                GetPackagesByPackageFamily(
                    family_wide.as_ptr(),
                    &mut count,
                    null_mut(),
                    &mut units,
                    null_mut(),
                )
            };
            match (result, count) {
                (0, 0) => (),
                (0 | 122, 1..) => return Ok(Some((family, app))),
                _ => return Err(DETECT_FAILED),
            }
        }
        Ok(None)
    }

    fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
        let mut pointer = null_mut();
        // Use the current user's location (including redirection) and never
        // request folder creation. The shell owns the allocation until return.
        let result = unsafe {
            SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut pointer)
        };
        let path = if result >= 0 && !pointer.is_null() {
            let end = (0..).find(|i| unsafe { *pointer.add(*i) == 0 }).unwrap();
            let data = unsafe { std::slice::from_raw_parts(pointer, end) };
            Some(PathBuf::from(std::ffi::OsString::from_wide(data)))
        } else {
            None
        };
        unsafe { CoTaskMemFree(pointer.cast()) };
        path
    }

    fn local_app_data() -> Result<PathBuf, &'static str> {
        let path = known_folder(&FOLDERID_LocalAppData)
            .filter(|path| local_path(path))
            .ok_or(DETECT_FAILED)?;
        if !ordinary(&path, true)? {
            return Err(DETECT_FAILED);
        }
        Ok(path)
    }

    fn local_path(path: &Path) -> bool {
        use std::path::{Component, Prefix};
        matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && path.is_absolute()
            && !path.components().any(|c| matches!(c, Component::ParentDir))
    }

    // Check the whole path without following junctions, links, or app aliases.
    // This is a location check, not a signature for user-owned source installs.
    fn ordinary(path: &Path, directory: bool) -> Result<bool, &'static str> {
        let mut ancestors: Vec<_> = path.ancestors().filter(|entry| entry.has_root()).collect();
        while let Some(entry) = ancestors.pop() {
            let meta = match fs::symlink_metadata(entry) {
                Ok(meta) => meta,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(_) => return Err(DETECT_FAILED),
            };
            if meta.file_attributes() & REPARSE_POINT != 0
                || !(if entry == path && !directory {
                    meta.is_file() && meta.len() > 0
                } else {
                    meta.is_dir()
                })
            {
                return Err(DETECT_FAILED);
            }
        }
        Ok(true)
    }

    struct Source {
        cli: Option<PathBuf>,
        desktop: Option<PathBuf>,
    }

    fn first_file(
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> Result<Option<PathBuf>, &'static str> {
        for path in paths {
            if ordinary(&path, false)? {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    fn source(home: &Path) -> Result<Source, &'static str> {
        let repo = home.join("hermes-agent");
        // install.ps1::Publish-UserCommand publishes into <home>\bin.
        // _launchers.py::mint_launcher uses a distlib .exe or .cmd fallback.
        // The previous installer convention used the checkout's .venv\Scripts.
        let cli = first_file([
            home.join(r"bin\hermes.exe"),
            home.join(r"bin\hermes.cmd"),
            repo.join(r".venv\Scripts\hermes.exe"),
        ])?;
        let release = repo.join(r"apps\desktop\release");
        let desktop = first_file(
            ["win-unpacked", "win-arm64-unpacked", "win-ia32-unpacked"]
                .map(|dir| release.join(dir).join("Hermes.exe")),
        )?;
        if (cli.is_some() || desktop.is_some())
            && (!ordinary(&repo.join(r"hermes_cli\main.py"), false)?
                || !ordinary(&repo.join(r"apps\desktop\package.json"), false)?)
        {
            return Err(DETECT_FAILED);
        }
        Ok(Source { cli, desktop })
    }

    fn source_config_cli(home: &Path) -> Result<Option<PathBuf>, &'static str> {
        first_file([
            home.join(r"bin\hermes.exe"),
            home.join(r"hermes-agent\.venv\Scripts\hermes.exe"),
        ])
    }

    pub(super) fn config_cli(installation: &Installation) -> Result<Option<PathBuf>, &'static str> {
        if installation.cli.is_none() || !installation.desktop {
            return Ok(None);
        }
        let local = local_app_data()?;
        if uses_custom_home(&local) {
            return Ok(None);
        }
        source_config_cli(&local.join("hermes"))
    }

    pub(super) fn detect() -> Result<Installation, &'static str> {
        let found = detect_install_state()?;
        Ok(Installation {
            cli: found.cli,
            desktop: found.desktop.is_some(),
        })
    }

    fn detect_install_state() -> Result<InstallState, &'static str> {
        if registered_package()?.is_some() {
            // Alias ownership/enabled status is not inferred from the package
            // or filename. Do not substitute a source CLI for this Desktop.
            return Ok(InstallState {
                cli: None,
                desktop: Some(Desktop::Packaged),
            });
        }
        let local = local_app_data()?;
        let found = source(&local.join("hermes"))?;
        Ok(InstallState {
            // Routed config commands inherit these variables; don't offer
            // the default-root CLI when the process selects a custom store.
            cli: if uses_custom_home(&local) {
                None
            } else {
                found.cli
            },
            desktop: found.desktop.map(Desktop::Source),
        })
    }

    pub(super) fn install(progress: impl Fn(&'static str)) -> Result<InstallOutcome, &'static str> {
        let _lock = INSTALL_LOCK.try_lock().map_err(|_| "hermes_install_busy")?;
        install_with(
            detect_install_state,
            bootstrap,
            build,
            install_shortcut,
            progress,
        )
    }

    fn require_unelevated() -> Result<(), &'static str> {
        // In a UAC-filtered token the Administrators SID is disabled. Refuse
        // execution if already elevated; never request the runas verb.
        if unsafe { IsUserAnAdmin() } != 0 {
            return Err("hermes_elevated");
        }
        Ok(())
    }

    fn system_dir(error: &'static str) -> Result<PathBuf, &'static str> {
        let mut data = [0u16; 1024];
        // Get the real system directory, not a directory named by PATH/env.
        let len = unsafe { GetSystemDirectoryW(data.as_mut_ptr(), data.len() as u32) } as usize;
        if len == 0 || len >= data.len() {
            return Err(error);
        }
        Ok(PathBuf::from(std::ffi::OsString::from_wide(&data[..len])))
    }

    fn stage_command(
        exe: &Path,
        cwd: &Path,
        system: &Path,
        error: &'static str,
    ) -> Result<Command, &'static str> {
        let mut command = Command::new(exe);
        let ps = system.join(r"WindowsPowerShell\v1.0");
        let windows = system.parent().ok_or(error)?;
        let path = env::join_paths([
            system.to_path_buf(),
            windows.to_path_buf(),
            system.join("Wbem"),
            ps.clone(),
        ])
        .map_err(|_| error)?;
        command
            .current_dir(cwd)
            .env("PATH", path)
            .env("ComSpec", system.join("cmd.exe"))
            .env("SystemRoot", windows)
            .env("WINDIR", windows)
            .env("PSModulePath", ps.join("Modules"))
            .env_remove("ELECTRON_RUN_AS_NODE")
            .env_remove("NODE_OPTIONS")
            .env_remove("PYTHONPATH")
            .env_remove("PYTHONHOME")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        Ok(command)
    }

    fn stage_status(mut command: Command, error: &'static str) -> Result<(), &'static str> {
        match command.status() {
            Ok(status) if status.success() => Ok(()),
            _ => Err(error),
        }
    }

    fn download_script() -> Result<Vec<u8>, &'static str> {
        let client = Client::builder()
            .https_only(true)
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| DOWNLOAD_FAILED)?;
        let response = client
            .get(INSTALLER_URL)
            .timeout(Duration::from_secs(60))
            .send()
            .map_err(|_| DOWNLOAD_FAILED)?;
        if response.status() != StatusCode::OK {
            return Err(DOWNLOAD_FAILED);
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_SCRIPT)
        {
            return Err(VERIFY_FAILED);
        }
        let mut script = Vec::new();
        response
            .take(MAX_SCRIPT + 1)
            .read_to_end(&mut script)
            .map_err(|_| DOWNLOAD_FAILED)?;
        if script.len() as u64 > MAX_SCRIPT
            || format!("{:x}", Sha256::digest(&script)) != INSTALLER_SHA256
        {
            return Err(VERIFY_FAILED);
        }
        Ok(script)
    }

    fn custom_home(local: &Path, var: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
        [
            "HERMES_HOME",
            "HERMES_RUNTIME_DIR",
            "HERMES_DATA_DIR_SUFFIX",
            "HERMES_DESKTOP_HERMES_ROOT",
        ]
        .iter()
        .any(|name| var(name).is_some_and(|value| !value.is_empty()))
            || !var("LOCALAPPDATA").is_some_and(|value| {
                Path::new(&value) == local
                    || Path::new(&value)
                        .as_os_str()
                        .eq_ignore_ascii_case(local.as_os_str())
            })
    }

    fn uses_custom_home(local: &Path) -> bool {
        custom_home(local, |name| env::var_os(name))
    }

    fn implicit_restricted_policy(output: &[u8]) -> bool {
        std::str::from_utf8(output).is_ok_and(|policy| {
            policy
                .lines()
                .eq(std::iter::once("Restricted").chain(["Undefined"; 5]))
        })
    }

    fn bootstrap(progress: &dyn Fn(&'static str)) -> Result<(), &'static str> {
        require_unelevated()?;
        let local = local_app_data()?;
        let home = local.join("hermes");
        // No unattended repair or migration over an older/custom/partial
        // install. Leave it for the user's official Hermes tools.
        if uses_custom_home(&local)
            || (ordinary(&home, true)?
                && fs::read_dir(&home)
                    .map_err(|_| DETECT_FAILED)?
                    .next()
                    .is_some())
        {
            return Err("hermes_install_existing_data");
        }
        let system = system_dir(INSTALL_FAILED)?;
        progress("downloading_installer");
        let data = download_script()?;
        let scratch = tempfile::Builder::new()
            .prefix("ez-ai-llm-hermes-")
            .tempdir_in(&local)
            .map_err(|_| INSTALL_FAILED)?;
        let script = scratch.path().join("install.ps1");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&script)
            .map_err(|_| INSTALL_FAILED)?;
        file.write_all(&data)
            .and_then(|_| file.sync_all())
            .map_err(|_| INSTALL_FAILED)?;
        drop(file);
        // A raw HTTP client does not apply Mark of the Web. Preserve it so
        // PowerShell enforces the user's/machine's actual script policy.
        fs::write(
            scratch.path().join("install.ps1:Zone.Identifier"),
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .map_err(|_| INSTALL_FAILED)?;
        let exe = system.join(r"WindowsPowerShell\v1.0\powershell.exe");
        let policy = stage_command(&exe, scratch.path(), &system, INSTALL_FAILED)?
            .args([
                "-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
                "Get-ExecutionPolicy; Get-ExecutionPolicy -List | ForEach-Object { $_.ExecutionPolicy.ToString() }",
            ])
            .stdout(Stdio::piped())
            .output();
        let mut command = stage_command(&exe, scratch.path(), &system, INSTALL_FAILED)?;
        command.args(["-NoLogo", "-NoProfile", "-NonInteractive"]);
        // Permit this verified installer in its own process only when no
        // execution policy has been configured. Preserve the zone marker and
        // do not change account or machine settings.
        if policy.is_ok_and(|output| {
            output.status.success() && implicit_restricted_policy(&output.stdout)
        }) {
            command.args(["-ExecutionPolicy", "Bypass"]);
        }
        command
            .arg("-File")
            .arg(script)
            .args(["-NonInteractive", "-NoGatewayService"])
            .env("LOCALAPPDATA", &local)
            .env("TEMP", scratch.path())
            .env("TMP", scratch.path())
            .env_remove("TMPDIR")
            .env_remove("HERMES_HOME")
            .env_remove("HERMES_RUNTIME_DIR")
            .env_remove("HERMES_INSTALL_CHANNEL")
            .env_remove("HERMES_REPO_URL");
        progress("installing_cli");
        stage_status(command, INSTALL_FAILED)
    }

    fn build(cli: &Path) -> Result<(), &'static str> {
        require_unelevated()?;
        let local = local_app_data()?;
        let home = local.join("hermes");
        if uses_custom_home(&local) {
            return Err("hermes_install_existing_data");
        }
        let found = source(&home)?;
        let cwd = cli.parent().ok_or(BUILD_FAILED)?;
        if found.cli.as_deref() != Some(cli)
            || found.desktop.is_some()
            || registered_package()?.is_some()
        {
            return Err(BUILD_FAILED);
        }
        let system = system_dir(BUILD_FAILED)?;
        let mut command = if cli.extension().is_some_and(|ext| ext == "cmd") {
            let mut cmd = stage_command(&system.join("cmd.exe"), cwd, &system, BUILD_FAILED)?;
            // Fixed command line and argv; .\ makes this relative only to the
            // checked bin above, not PATH. Do not pass config JSON/user args.
            cmd.raw_arg(r"/d /v:off /c .\hermes.cmd desktop --build-only");
            cmd
        } else {
            let mut cli = stage_command(cli, cwd, &system, BUILD_FAILED)?;
            cli.args(["desktop", "--build-only"]);
            cli
        };
        command.env("LOCALAPPDATA", local).env("HERMES_HOME", &home);
        stage_status(command, BUILD_FAILED)?;
        // An MSIX installed concurrently is not proof that our source build
        // made an artifact. Do not launch it from the install flow.
        if source(&home)?.desktop.is_none() {
            return Err("hermes_desktop_missing");
        }
        Ok(())
    }

    pub(super) fn open() -> Result<(), &'static str> {
        require_unelevated()?;
        if let Some((family, app)) = registered_package()? {
            let target = wide(&format!(r"shell:AppsFolder\{family}!{app}"));
            // Open the exact registered AppUserModelID, not a claimed URI
            // handler, app execution alias, Start menu label, or package path.
            let result = unsafe {
                ShellExecuteW(
                    null_mut(),
                    windows_sys::w!("open"),
                    target.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                )
            };
            return if result as isize > 32 {
                Ok(())
            } else {
                Err(OPEN_FAILED)
            };
        }
        open_source()
    }

    fn open_source() -> Result<(), &'static str> {
        require_unelevated()?;
        let local = local_app_data()?;
        let exe = source(&local.join("hermes"))?
            .desktop
            .ok_or("hermes_desktop_missing")?;
        // Open the packaged artifact directly; no CLI session/profile flags,
        // shell, default model changes, or implicit rebuild.
        Command::new(&exe)
            .current_dir(exe.parent().ok_or(OPEN_FAILED)?)
            .env_remove("ELECTRON_RUN_AS_NODE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|_| OPEN_FAILED)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn refuses_to_route_to_an_overridden_data_location() {
            let local = Path::new(r"C:\Users\QA\AppData\Local");
            for variable in [
                "HERMES_HOME",
                "HERMES_RUNTIME_DIR",
                "HERMES_DATA_DIR_SUFFIX",
                "HERMES_DESKTOP_HERMES_ROOT",
            ] {
                assert!(custom_home(local, |name| (name == variable)
                    .then(|| "test-override".into())));
            }
            assert!(custom_home(local, |name| (name == "LOCALAPPDATA")
                .then(|| r"C:\Other".into())));
            assert!(!custom_home(local, |name| (name == "LOCALAPPDATA")
                .then(|| local.as_os_str().to_owned())));
        }

        #[test]
        fn permits_process_policy_only_for_an_unconfigured_client() {
            assert!(implicit_restricted_policy(
                b"Restricted\r\nUndefined\r\nUndefined\r\nUndefined\r\nUndefined\r\nUndefined\r\n"
            ));
            for output in [
                &b"Restricted\nRestricted\nUndefined\nUndefined\nUndefined\nUndefined\n"[..],
                &b"Restricted\nUndefined\nUndefined\nUndefined\nUndefined\n"[..],
                &b"RemoteSigned\nUndefined\nUndefined\nUndefined\nUndefined\nUndefined\n"[..],
                &b""[..],
            ] {
                assert!(!implicit_restricted_policy(output));
            }
        }

        #[test]
        fn routes_dynamic_json_only_through_a_native_executable() {
            let scratch = tempfile::tempdir().unwrap();
            let home = scratch.path();
            fixture(home, r"bin\hermes.cmd");
            assert_eq!(source_config_cli(home).unwrap(), None);
            let safe = fixture(home, r"hermes-agent\.venv\Scripts\hermes.exe");
            assert_eq!(source_config_cli(home).unwrap(), Some(safe));
            let shim = fixture(home, r"bin\hermes.exe");
            assert_eq!(source_config_cli(home).unwrap(), Some(shim));
        }

        fn fixture(root: &Path, file: &str) -> PathBuf {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"inert fixture").unwrap();
            path
        }

        #[test]
        fn shortcut_round_trips_target_working_directory_and_empty_arguments() {
            use windows::Win32::{System::Com::STGM_READ, UI::Shell::SLGP_RAWPATH};

            let scratch = tempfile::tempdir().unwrap();
            let desktop = scratch.path().join("Redirected 桌面");
            fs::create_dir(&desktop).unwrap();
            let exe = fixture(scratch.path(), r"Source 發行\Hermes.exe");
            create_shortcut(&desktop, &exe).unwrap();

            let apartment = ShortcutApartment::enter().unwrap();
            let link = apartment.shell_link().unwrap();
            let saved = link.cast::<IPersistFile>().unwrap();
            let target_path = desktop.join("Hermes.lnk");
            let mut target = [0; 1024];
            let mut cwd = [0; 1024];
            let mut args = [1; 1024];
            // Load and read only. Do not resolve or open the shortcut.
            unsafe {
                saved
                    .Load(&HSTRING::from(target_path.as_path()), STGM_READ)
                    .unwrap();
                link.GetPath(&mut target, null_mut(), SLGP_RAWPATH.0 as u32)
                    .unwrap();
                link.GetWorkingDirectory(&mut cwd).unwrap();
                link.GetArguments(&mut args).unwrap();
            }
            let from_buffer = |buf: &[u16]| {
                PathBuf::from(std::ffi::OsString::from_wide(
                    buf.split(|&c| c == 0).next().unwrap(),
                ))
            };
            // Temp roots may be reported as 8.3 short names; the shell may
            // expand them. Compare canonicalized forms, not raw spellings.
            assert_eq!(
                fs::canonicalize(from_buffer(&target)).unwrap(),
                fs::canonicalize(&exe).unwrap()
            );
            assert_eq!(
                fs::canonicalize(from_buffer(&cwd)).unwrap(),
                fs::canonicalize(exe.parent().unwrap()).unwrap()
            );
            assert_eq!(args[0], 0);
            assert_eq!(fs::read_dir(&desktop).unwrap().count(), 1);
        }

        #[test]
        fn shortcut_never_overwrites_an_existing_file() {
            let scratch = tempfile::tempdir().unwrap();
            let desktop = scratch.path().join("Desktop fixture");
            fs::create_dir(&desktop).unwrap();
            let exe = fixture(scratch.path(), r"Source\Hermes.exe");
            let target = desktop.join("Hermes.lnk");
            fs::write(&target, b"user file").unwrap();
            assert!(create_shortcut(&desktop, &exe).is_err());
            assert_eq!(fs::read(&target).unwrap(), b"user file");
            assert_eq!(fs::read_dir(&desktop).unwrap().count(), 1);
        }

        #[test]
        fn racing_shortcut_creation_preserves_the_winning_user_file() {
            let scratch = tempfile::tempdir().unwrap();
            let desktop = scratch.path().join("Desktop race");
            fs::create_dir(&desktop).unwrap();
            let exe = fixture(scratch.path(), r"Source\Hermes.exe");
            let target = desktop.join("Hermes.lnk");
            // Stage a valid link, then simulate another actor publishing the
            // final name before this worker's no-replace rename.
            let staged = stage_shortcut(&desktop, &exe).unwrap();
            fs::write(&target, b"winning user file").unwrap();
            assert!(publish_shortcut(staged, &target).is_err());
            assert_eq!(fs::read(&target).unwrap(), b"winning user file");
            assert_eq!(fs::read_dir(&desktop).unwrap().count(), 1);
        }

        #[test]
        fn shortcut_does_not_create_missing_desktop_directory() {
            let scratch = tempfile::tempdir().unwrap();
            let desktop = scratch.path().join("Missing Desktop");
            let exe = fixture(scratch.path(), r"Source\Hermes.exe");
            assert!(create_shortcut(&desktop, &exe).is_err());
            assert!(!desktop.exists());
        }

        #[test]
        fn recognizes_source_layout_and_cmd_fallback_without_executing() {
            let scratch = tempfile::tempdir().unwrap();
            let home = scratch.path();
            let empty = source(home).unwrap();
            assert!(empty.cli.is_none() && empty.desktop.is_none());
            let cmd = fixture(home, r"bin\hermes.cmd");
            assert!(matches!(source(home), Err(DETECT_FAILED)));
            fixture(home, r"hermes-agent\hermes_cli\main.py");
            fixture(home, r"hermes-agent\apps\desktop\package.json");
            let cli_only = source(home).unwrap();
            assert_eq!(cli_only.cli, Some(cmd));
            assert!(cli_only.desktop.is_none());
            let exe = fixture(home, r"bin\hermes.exe");
            let desktop = fixture(
                home,
                r"hermes-agent\apps\desktop\release\win-arm64-unpacked\Hermes.exe",
            );
            let installed = source(home).unwrap();
            assert_eq!(installed.cli, Some(exe));
            assert_eq!(installed.desktop, Some(desktop));
        }

        #[test]
        fn nested_probe_does_not_treat_a_file_as_a_directory() {
            let scratch = tempfile::tempdir().unwrap();
            fixture(scratch.path(), "bin");
            assert!(matches!(source(scratch.path()), Err(DETECT_FAILED)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque};

    fn decision(
        states: impl IntoIterator<Item = Result<InstallState, &'static str>>,
        bootstrap: Result<(), &'static str>,
        build: Result<(), &'static str>,
    ) -> (Result<bool, &'static str>, Vec<&'static str>) {
        let mut states: VecDeque<_> = states.into_iter().collect();
        let calls = RefCell::new(Vec::new());
        let result = install_with(
            || states.pop_front().expect("unexpected detection"),
            |progress| {
                calls.borrow_mut().push("bootstrap");
                progress("downloading_installer");
                progress("installing_cli");
                bootstrap
            },
            |cli| {
                assert_eq!(cli, Path::new("fixture-cli"));
                calls.borrow_mut().push("build");
                build
            },
            |exe| {
                assert_eq!(exe, Path::new("fixture/Hermes.exe"));
                calls.borrow_mut().push("shortcut");
                Ok(())
            },
            |stage| calls.borrow_mut().push(stage),
        );
        assert!(states.is_empty());
        let result = result.map(|outcome| {
            assert!(!outcome.shortcut_failed);
            outcome.fresh
        });
        (result, calls.into_inner())
    }

    fn state(cli: bool, desktop: bool) -> Result<InstallState, &'static str> {
        Ok(InstallState {
            cli: cli.then(|| PathBuf::from("fixture-cli")),
            desktop: desktop.then(|| Desktop::Source(PathBuf::from("fixture/Hermes.exe"))),
        })
    }

    #[test]
    fn existing_desktop_does_not_install_or_open() {
        for cli in [false, true] {
            assert_eq!(
                decision([state(cli, true)], Ok(()), Ok(())),
                (Ok(false), vec!["preparing"])
            );
        }
    }

    #[test]
    fn cli_only_builds_and_verifies_without_opening() {
        assert_eq!(
            decision([state(true, false), state(true, true)], Ok(()), Ok(())),
            (
                Ok(false),
                vec![
                    "preparing",
                    "building_desktop",
                    "build",
                    "verifying_desktop",
                    "shortcut"
                ]
            )
        );
    }

    #[test]
    fn clean_machine_bootstraps_fresh_cli_and_builds_desktop() {
        assert_eq!(
            decision(
                [state(false, false), state(true, false), state(true, true)],
                Ok(()),
                Ok(())
            ),
            (
                Ok(true),
                vec![
                    "preparing",
                    "bootstrap",
                    "downloading_installer",
                    "installing_cli",
                    "building_desktop",
                    "build",
                    "verifying_desktop",
                    "shortcut"
                ]
            )
        );
    }

    #[test]
    fn bootstrap_supplied_desktop_is_fresh_without_build() {
        assert_eq!(
            decision([state(false, false), state(true, true)], Ok(()), Ok(())),
            (
                Ok(true),
                vec![
                    "preparing",
                    "bootstrap",
                    "downloading_installer",
                    "installing_cli",
                    "verifying_desktop",
                    "shortcut"
                ]
            )
        );
    }

    #[test]
    fn bootstrap_that_supplies_no_cli_is_not_fresh() {
        assert_eq!(
            decision([state(false, false), state(false, true)], Ok(()), Ok(())).0,
            Ok(false)
        );
    }

    #[test]
    fn newly_detected_package_does_not_supply_a_shortcut_target() {
        let packaged = Ok(InstallState {
            cli: None,
            desktop: Some(Desktop::Packaged),
        });
        let (outcome, calls) = decision([state(false, false), packaged], Ok(()), Ok(()));
        assert_eq!(outcome, Ok(false));
        assert_eq!(calls.last(), Some(&"verifying_desktop"));
        assert!(!calls.contains(&"shortcut"));
    }

    #[test]
    fn shortcut_failure_does_not_fail_install_or_clear_fresh_marker() {
        let mut states = [state(false, false), state(true, true)].into_iter();
        let outcome = install_with(
            || states.next().unwrap(),
            |_| Ok(()),
            |_| panic!("bootstrap already supplied Desktop"),
            |_| Err(std::io::ErrorKind::PermissionDenied.into()),
            |_| (),
        );
        assert_eq!(
            outcome,
            Ok(InstallOutcome {
                fresh: true,
                shortcut_failed: true
            })
        );
    }

    #[test]
    fn success_without_an_artifact_does_not_continue() {
        assert_eq!(
            decision([state(false, false), state(false, false)], Ok(()), Ok(())),
            (
                Err("hermes_cli_missing"),
                vec![
                    "preparing",
                    "bootstrap",
                    "downloading_installer",
                    "installing_cli"
                ]
            )
        );
        assert_eq!(
            decision([state(true, false), state(true, false)], Ok(()), Ok(())),
            (
                Err("hermes_desktop_missing"),
                vec![
                    "preparing",
                    "building_desktop",
                    "build",
                    "verifying_desktop"
                ]
            )
        );
    }

    #[test]
    fn failure_does_not_continue_even_if_an_artifact_could_exist() {
        assert_eq!(
            decision([state(false, false)], Err("failed"), Ok(())),
            (
                Err("failed"),
                vec![
                    "preparing",
                    "bootstrap",
                    "downloading_installer",
                    "installing_cli"
                ]
            )
        );
        assert_eq!(
            decision([state(true, false)], Ok(()), Err("failed")),
            (
                Err("failed"),
                vec!["preparing", "building_desktop", "build"]
            )
        );
        assert_eq!(
            decision([Err("detection_failed")], Ok(()), Ok(())),
            (Err("detection_failed"), vec!["preparing"])
        );
    }
}
