use std::path::{Path, PathBuf};

use crate::{CardBackend, Error, NewSave, Result, SaveData, SaveInfo, info_from_dirent, padded};

pub struct FolderCard {
    slot: gc_card::CardSlot,
}

impl FolderCard {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut slot = gc_card::CardSlot::open_folder(path.as_ref()).map_err(folder_err)?;
        slot.mount().map_err(folder_err)?;
        Ok(Self { slot })
    }

    pub fn open_or_create(
        path: impl AsRef<Path>,
        game_code: [u8; 4],
        company: [u8; 2],
    ) -> Result<Self> {
        let slot = gc_card::CardSlot::open_or_create_folder(path.as_ref(), game_code, company)
            .map_err(folder_err)?;
        Ok(Self { slot })
    }

    pub fn path(&self) -> &Path {
        self.slot.folder_path()
    }
}

fn folder_err(e: gc_card::CardError) -> Error {
    Error::GciFolder(e.to_string())
}

impl CardBackend for FolderCard {
    fn saves(&self) -> Result<Vec<SaveInfo>> {
        let mut out = Vec::new();
        for summary in self.slot.list_files().map_err(folder_err)? {
            let gci = self
                .slot
                .read_gci(summary.file_no)
                .map_err(folder_err)
                .ok()
                .filter(|_| summary.file_no >= 0);
            let info = match gci {
                Some(gci) => info_from_dirent(&gci.dir, gci.data.len()),
                None => continue,
            };
            out.push(info);
        }
        Ok(out)
    }

    fn read_save(&self, index: usize) -> Result<SaveData> {
        let summaries = self.slot.list_files().map_err(folder_err)?;
        let summary = summaries.get(index).ok_or(Error::InvalidIndex(index))?;
        let gci = self.slot.read_gci(summary.file_no).map_err(folder_err)?;
        Ok(SaveData {
            info: info_from_dirent(&gci.dir, gci.data.len()),
            data: gci.data,
        })
    }

    fn free_blocks(&self) -> Result<(u32, u32)> {
        let free = self.slot.free_blocks().map_err(folder_err)?;
        Ok((
            (free.free_bytes / crate::BLOCK_SIZE as i32).max(0) as u32,
            free.free_files.max(0) as u32,
        ))
    }

    fn write_save(&mut self, save: &NewSave, data: &[u8]) -> Result<SaveInfo> {
        self.slot
            .set_game_and_company(save.game_code, save.maker_code);
        let data = padded(data);
        let handle = match self.slot.open(&save.file_name) {
            Ok(handle) => handle,
            Err(_) => self
                .slot
                .create(&save.file_name, data.len() as u32, save.timestamp)
                .map_err(folder_err)?,
        };
        self.slot
            .write(handle.file_no, 0, &data)
            .map_err(folder_err)?;
        self.slot.close(handle.file_no).map_err(folder_err)?;
        let index = self
            .slot
            .list_files()
            .map_err(folder_err)?
            .iter()
            .position(|s| s.file_no == handle.file_no)
            .ok_or(Error::NotFound)?;
        self.read_save(index).map(|read| read.info)
    }

    fn delete_save(&mut self, index: usize) -> Result<()> {
        let info = self
            .saves()?
            .into_iter()
            .nth(index)
            .ok_or(Error::InvalidIndex(index))?;
        self.slot
            .set_game_and_company(info.game_code, info.maker_code);
        self.slot.delete(&info.file_name).map_err(folder_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CardBackend as _;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "console-save-systems-{}-{}",
            std::process::id(),
            name
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn folder_round_trip() {
        let dir = temp_dir("folder");
        let mut card = FolderCard::open_or_create(&dir, *b"GZ2E", *b"01").unwrap();
        let save = NewSave {
            game_code: *b"GZ2E",
            maker_code: *b"01",
            file_name: "test-save".to_string(),
            timestamp: 999,
        };
        card.write_save(&save, &[0xCD; 5000]).unwrap();
        let saves = card.saves().unwrap();
        assert_eq!(saves.len(), 1);
        let read = card.read_save(0).unwrap();
        assert_eq!(&read.data[..5000], &[0xCD; 5000]);
        card.delete_save(0).unwrap();
        assert!(card.saves().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
