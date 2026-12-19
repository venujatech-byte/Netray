use super::{get_config_path, AppData, AppDataRef};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub(super) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("Missing storage directory")?;
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    };
    write().map_err(|e| format!("Could not save {}: {e}", path.display()))
}

fn read_existing(path: &Path) -> Result<Option<AppData>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| {
            format!(
                "Invalid {}: {e}. Repair it and restart. Saving is disabled.",
                path.display()
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => Ok(None),
        Err(e) => Err(format!(
            "Cannot read {}: {e}. Saving is disabled.",
            path.display()
        )),
    }
}

pub fn try_load_data() -> Result<AppData, String> {
    let path = get_config_path();
    if let Some(data) = read_existing(&path)? {
        return Ok(data);
    }
    let defaults = AppData::default();
    save_state_ref(&defaults.as_ref())?;
    Ok(defaults)
}

pub fn load_data() -> AppData {
    try_load_data().unwrap_or_else(|error| {
        eprintln!("{error}");
        AppData::default()
    })
}

pub fn save_state_ref(data: &AppDataRef<'_>) -> Result<PathBuf, String> {
    let path = get_config_path();
    // A later autosave must never overwrite a profile that failed to load.
    read_existing(&path)?;
    let bytes =
        serde_json::to_vec_pretty(data).map_err(|e| format!("Cannot serialize profiles: {e}"))?;
    atomic_write(&path, &bytes)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broken_profiles_survive_load_and_autosave() {
        let path = get_config_path();
        fs::write(&path, b"{broken").unwrap();
        assert!(try_load_data().is_err());
        assert!(save_state_ref(&AppData::default().as_ref()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{broken");
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(try_load_data().is_err());
        assert!(path.is_dir());
        fs::remove_dir(path).unwrap();
    }
}
