use super::{Choice, Selection, api_key_store, plain_path};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

const FILE: &str = "login-model.json";
const FLAG: &str = "--login-start";
const MAX_BYTES: u64 = 4096;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub model: String,
    pub variant: String,
    pub vram_gb: Option<u32>,
    pub backend: Choice,
    pub context: u32,
    pub key_required: bool,
}

impl Profile {
    pub(super) fn into_selection(self, root: &Path) -> io::Result<Selection> {
        let value = api_key_store::load(root)?;
        if self.key_required && value.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let api_key = (!value.is_empty()).then_some(value);
        Ok(Selection {
            model: self.model,
            variant: self.variant,
            vram_gb: self.vram_gb,
            backend: self.backend,
            context: self.context,
            api_key,
            login_start: false,
        })
    }
}

pub(super) fn requested() -> bool {
    let mut args = env::args_os().skip(1);
    args.next().is_some_and(|arg| arg == FLAG) && args.next().is_none()
}

pub(super) fn enabled() -> io::Result<bool> {
    registration::enabled()
}

pub(super) fn disable() -> io::Result<()> {
    registration::disable()
}

pub(super) fn enable(root: &Path, profile: &Profile) -> io::Result<()> {
    // Publish before registering. If registration fails on first use, the
    // profile is inert: restoring always requires the matching registry entry.
    let registered = registration::enabled()?;
    save(root, profile)?;
    if !registered {
        registration::enable()?;
    }
    Ok(())
}

pub(super) fn load(root: &Path) -> io::Result<Option<Profile>> {
    let path = root.join(FILE);
    match plain_path(&path, false) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut data = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    serde_json::from_slice(&data)
        .map(Some)
        .map_err(io::Error::other)
}

fn save(root: &Path, profile: &Profile) -> io::Result<()> {
    let path = root.join(FILE);
    match plain_path(&path, false) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let data = serde_json::to_vec(profile).map_err(io::Error::other)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(&data)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(windows)]
mod registration {
    use super::*;
    use sha2::{Digest, Sha256};
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
    };

    #[cfg(not(feature = "qa-login-start"))]
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    // QA round-trips the same API in an inert test key, never the real Run key.
    #[cfg(feature = "qa-login-start")]
    const RUN: &str = r"Software\ez-ai-llm\LoginStartQA";

    pub(super) struct Entry {
        pub(super) name: String,
        pub(super) command: String,
    }

    impl Entry {
        pub(super) fn new(path: &Path) -> io::Result<Self> {
            let path_text = path
                .to_str()
                .filter(|text| path.is_absolute() && !text.contains(['"', '\0']))
                .ok_or(io::ErrorKind::InvalidInput)?;
            let command = format!("\"{path_text}\" {FLAG}");
            if command.encode_utf16().count() > 260 {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let hash = Sha256::digest(path_text.to_lowercase().as_bytes());
            Ok(Self {
                name: format!("ez-ai-llm-{hash:x}"),
                command,
            })
        }

        fn current() -> io::Result<Self> {
            Self::new(&env::current_exe()?)
        }
    }

    pub(super) fn enabled() -> io::Result<bool> {
        let entry = Entry::current()?;
        match RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN, KEY_QUERY_VALUE)
            .and_then(|key| key.get_value::<String, _>(&entry.name))
        {
            Ok(value) => Ok(value == entry.command),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(super) fn enable() -> io::Result<()> {
        let entry = Entry::current()?;
        let (key, _) =
            RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(RUN, KEY_SET_VALUE)?;
        key.set_value(&entry.name, &entry.command)
    }

    pub(super) fn disable() -> io::Result<()> {
        let entry = Entry::current()?;
        match RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN, KEY_SET_VALUE)
            .and_then(|key| key.delete_value(entry.name))
        {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

#[cfg(not(windows))]
mod registration {
    use std::io;
    pub(super) fn enabled() -> io::Result<bool> {
        Ok(false)
    }
    pub(super) fn enable() -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub(super) fn disable() -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "login_start_tests.rs"]
mod tests;
