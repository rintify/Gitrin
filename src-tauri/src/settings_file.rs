use serde::Serialize;
use std::{fs, io::Write, path::Path};

pub fn save_json(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(file.as_file_mut(), value)?;
    file.flush()?;
    file.persist(path).map_err(|err| err.error)?;
    Ok(())
}
