//! The 3DS SD card title layout.
//!
//! Layout from 3dbrew (SD Filesystem): titles live under
//! `Nintendo 3DS/<ID0>/<ID1>/title/<title id high>/<title id low>/`, where ID0
//! is derived from the console's movable.sed and ID1 from the SD card's CID.
//! Everything below ID1 is AES-CTR encrypted with a console-unique keyslot, so
//! this reads the directory structure and file sizes; the contents are the
//! 3DS's to decrypt.

use std::fs;
use std::path::{Path, PathBuf};

use crate::Result;

pub const SD_DIR: &str = "Nintendo 3DS";
pub const SAVE_DIR: &str = "data";
pub const SAVE_FILE: &str = "00000001.sav";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleDir {
    pub id0: String,
    pub id1: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleEntry {
    pub title_id: u64,
    pub path: PathBuf,
    /// The `data/00000001.sav` save file, when the title has one.
    pub save: Option<PathBuf>,
    pub save_size: u64,
}

pub struct SdCard {
    root: PathBuf,
}

impl SdCard {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The `<ID0>/<ID1>` directories, one per console and SD card pair.
    pub fn consoles(&self) -> Result<Vec<ConsoleDir>> {
        let mut out = Vec::new();
        for id0 in read_dirs(&self.root.join(SD_DIR))? {
            let Some(id0_name) = file_name(&id0) else {
                continue;
            };
            for id1 in read_dirs(&id0)? {
                let Some(id1_name) = file_name(&id1) else {
                    continue;
                };
                out.push(ConsoleDir {
                    id0: id0_name.clone(),
                    id1: id1_name,
                    path: id1,
                });
            }
        }
        Ok(out)
    }

    /// Every title directory, with its save file when present.
    pub fn titles(&self) -> Result<Vec<TitleEntry>> {
        let mut out = Vec::new();
        for console in self.consoles()? {
            for high in read_dirs(&console.path.join("title"))? {
                for low in read_dirs(&high)? {
                    let (Some(high_id), Some(low_id)) = (title_half(&high), title_half(&low))
                    else {
                        continue;
                    };
                    let save_path = low.join(SAVE_DIR).join(SAVE_FILE);
                    let save_meta = match fs::metadata(&save_path) {
                        Ok(meta) if meta.is_file() => Some(meta),
                        Ok(_) => None,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                        Err(error) => return Err(error.into()),
                    };
                    let save = save_meta.is_some().then_some(save_path);
                    let save_size = save_meta.map(|meta| meta.len()).unwrap_or(0);
                    out.push(TitleEntry {
                        title_id: (u64::from(high_id) << 32) | u64::from(low_id),
                        path: low,
                        save,
                        save_size,
                    });
                }
            }
        }
        Ok(out)
    }
}

fn read_dirs(path: &Path) -> Result<Vec<PathBuf>> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            out.push(entry.path());
        }
    }
    out.sort();
    Ok(out)
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
}

fn title_half(path: &Path) -> Option<u32> {
    let name = path.file_name()?.to_str()?;
    if name.len() != 8 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(name, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("console-save-systems-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn walks_the_sd_title_layout() {
        let root = temp_root("sd");
        let title = root
            .join("Nintendo 3DS")
            .join("id0")
            .join("id1")
            .join("title")
            .join("00040000")
            .join("0017c100");
        fs::create_dir_all(title.join("data")).unwrap();
        fs::write(title.join("data").join("00000001.sav"), [0_u8; 0x200]).unwrap();
        let card = SdCard::new(&root);
        let consoles = card.consoles().unwrap();
        assert_eq!(consoles.len(), 1);
        assert_eq!(
            (consoles[0].id0.as_str(), consoles[0].id1.as_str()),
            ("id0", "id1")
        );
        let titles = card.titles().unwrap();
        assert_eq!(titles.len(), 1);
        assert_eq!(titles[0].title_id, 0x0004_0000_0017_C100);
        assert_eq!(titles[0].save_size, 0x200);
        assert!(titles[0].save.is_some());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ignores_malformed_title_directories() {
        let root = temp_root("sd-malformed");
        let title = root
            .join(SD_DIR)
            .join("id0")
            .join("id1")
            .join("title")
            .join("40000")
            .join("+40000");
        fs::create_dir_all(&title).unwrap();
        let card = SdCard::new(&root);
        assert!(card.titles().unwrap().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_layouts_are_empty() {
        let root = temp_root("sd-empty");
        let card = SdCard::new(&root);
        assert!(card.consoles().unwrap().is_empty());
        assert!(card.titles().unwrap().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }
}
