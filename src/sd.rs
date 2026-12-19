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

use crate::{Error, Result};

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
            for id1 in read_dirs(&id0)? {
                out.push(ConsoleDir {
                    id0: file_name(&id0)?,
                    id1: file_name(&id1)?,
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
                    let (Ok(high_id), Ok(low_id)) = (
                        u32::from_str_radix(&file_name(&high)?, 16),
                        u32::from_str_radix(&file_name(&low)?, 16),
                    ) else {
                        continue;
                    };
                    let save_path = low.join(SAVE_DIR).join(SAVE_FILE);
                    let save = save_path.exists().then_some(save_path.clone());
                    let save_size = match &save {
                        Some(path) => fs::metadata(path)?.len(),
                        None => 0,
                    };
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
    if !path.is_dir() {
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

fn file_name(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::SdLayout(format!("non-UTF-8 name under {}", path.display())))?;
    Ok(name.to_string())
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
            .join(SD_DIR)
            .join("id0")
            .join("id1")
            .join("title")
            .join("00040000")
            .join("0017c100");
        fs::create_dir_all(title.join(SAVE_DIR)).unwrap();
        fs::write(title.join(SAVE_DIR).join(SAVE_FILE), [0_u8; 0x200]).unwrap();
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
    fn missing_layouts_are_empty() {
        let root = temp_root("sd-empty");
        let card = SdCard::new(&root);
        assert!(card.consoles().unwrap().is_empty());
        assert!(card.titles().unwrap().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }
}
