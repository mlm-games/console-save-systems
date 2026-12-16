use std::path::{Path, PathBuf};

use crate::{CardBackend, Error, NewSave, Result, SaveData, SaveInfo, dirent_of, info_from_dirent, padded};

pub struct RawCard {
    path: PathBuf,
    card: gc_memcard::MemoryCard,
}

impl RawCard {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let bytes = std::fs::read(path.as_ref())?;
        let card = gc_memcard::MemoryCard::parse(&bytes).map_err(|e| Error::RawImage(e.to_string()))?;
        Ok(Self {
            path: path.as_ref().to_path_buf(),
            card,
        })
    }

    pub fn create(path: impl AsRef<Path>, save: &NewSave, data: &[u8]) -> Result<Self> {
        let mut card = Self::empty(path)?;
        card.write_save(save, data)?;
        Ok(card)
    }

    pub fn empty(path: impl AsRef<Path>) -> Result<Self> {
        let mut builder = gc_memcard::CardBuilder::new();
        builder.capacity(16 * 1024 * 1024);
        let bytes = builder.build().map_err(|e| Error::RawImage(e.to_string()))?;
        std::fs::write(path.as_ref(), &bytes)?;
        Self::open(path)
    }

    fn rebuild(&mut self, saves: Vec<gc_memcard::Save>) -> Result<()> {
        let mut builder = gc_memcard::CardBuilder::new();
        builder.header_block(self.card.header_block().to_vec());
        builder.capacity(self.card.capacity());
        for save in saves {
            builder.add(save);
        }
        let bytes = builder.build().map_err(|e| Error::RawImage(e.to_string()))?;
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, &bytes)?;
        std::fs::rename(&tmp, &self.path)?;
        self.card = gc_memcard::MemoryCard::parse(&bytes).map_err(|e| Error::RawImage(e.to_string()))?;
        Ok(())
    }
}

impl CardBackend for RawCard {
    fn saves(&self) -> Result<Vec<SaveInfo>> {
        Ok(self
            .card
            .saves()
            .iter()
            .map(|save| match dirent_of(&save.dirent) {
                Some(dir) => info_from_dirent(&dir, save.data.len()),
                None => SaveInfo {
                    game_code: code4(&save.game_code),
                    maker_code: code2(&save.maker_code),
                    file_name: save.filename.clone(),
                    size_bytes: save.data.len(),
                    timestamp: 0,
                },
            })
            .collect())
    }

    fn read_save(&self, index: usize) -> Result<SaveData> {
        let save = self.card.saves().get(index).ok_or(Error::InvalidIndex(index))?;
        let info = match dirent_of(&save.dirent) {
            Some(dir) => info_from_dirent(&dir, save.data.len()),
            None => SaveInfo {
                game_code: code4(&save.game_code),
                maker_code: code2(&save.maker_code),
                file_name: save.filename.clone(),
                size_bytes: save.data.len(),
                timestamp: 0,
            },
        };
        Ok(SaveData {
            info,
            data: save.data.clone(),
        })
    }

    fn free_blocks(&self) -> Result<(u32, u32)> {
        let total = (self.card.capacity() / crate::BLOCK_SIZE) as u32;
        let used: usize = self.card.saves().iter().map(|s| s.data.len()).sum();
        let used_blocks = (used.div_ceil(crate::BLOCK_SIZE)) as u32;
        let free_entries = (crate::MAX_SAVES_PER_CARD - self.card.saves().len().min(crate::MAX_SAVES_PER_CARD)) as u32;
        Ok((total.saturating_sub(used_blocks), free_entries))
    }

    fn write_save(&mut self, new_save: &NewSave, data: &[u8]) -> Result<SaveInfo> {
        let mut saves = self.card.saves().to_vec();
        let data = padded(data);
        let block_count = (data.len() / crate::BLOCK_SIZE) as u16;
        let mut found = None;
        for (i, save) in saves.iter_mut().enumerate() {
            if save.game_code.as_bytes() == new_save.game_code
                && save.maker_code.as_bytes() == new_save.maker_code
                && save.filename == new_save.file_name
            {
                save.data = data.clone();
                if let Some(mut dir) = dirent_of(&save.dirent) {
                    dir.time = new_save.timestamp;
                    dir.block_count = block_count;
                    save.dirent = dir.encode().to_vec();
                }
                found = Some(i);
                break;
            }
        }
        if found.is_none() {
            let dir = gc_card::CardDir::new(
                new_save.game_code,
                new_save.maker_code,
                new_save.file_name.as_bytes(),
                block_count,
                new_save.timestamp,
            )
            .map_err(|e| Error::GciFolder(e.to_string()))?;
            saves.push(gc_memcard::Save {
                slot: 0,
                game_code: String::from_utf8_lossy(&new_save.game_code).into_owned(),
                maker_code: String::from_utf8_lossy(&new_save.maker_code).into_owned(),
                filename: new_save.file_name.clone(),
                dirent: dir.encode().to_vec(),
                data,
            });
        }
        self.rebuild(saves)?;
        let index = found.unwrap_or_else(|| self.card.saves().len() - 1);
        self.read_save(index).map(|read| read.info)
    }

    fn delete_save(&mut self, index: usize) -> Result<()> {
        let mut saves = self.card.saves().to_vec();
        if index >= saves.len() {
            return Err(Error::InvalidIndex(index));
        }
        saves.remove(index);
        self.rebuild(saves)
    }
}

fn code4(s: &str) -> [u8; 4] {
    let mut out = [0u8; 4];
    out[..s.len().min(4)].copy_from_slice(&s.as_bytes()[..s.len().min(4)]);
    out
}

fn code2(s: &str) -> [u8; 2] {
    let mut out = [0u8; 2];
    out[..s.len().min(2)].copy_from_slice(&s.as_bytes()[..s.len().min(2)]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CardBackend as _;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("console-save-systems-{}-{}", std::process::id(), name))
    }

    #[test]
    fn raw_round_trip() {
        let path = temp_path("raw.bin");
        let _ = std::fs::remove_file(&path);
        let mut card = RawCard::empty(&path).unwrap();
        let save = NewSave {
            game_code: *b"GZ2E",
            maker_code: *b"01",
            file_name: "test-save".to_string(),
            timestamp: 12345,
        };
        let info = card.write_save(&save, &[0xAB; 9000]).unwrap();
        assert_eq!(info.file_name, "test-save");
        assert_eq!(info.size_bytes, 16384);
        let saves = card.saves().unwrap();
        assert_eq!(saves.len(), 1);
        let read = card.read_save(0).unwrap();
        assert_eq!(&read.data[..9000], &[0xAB; 9000]);
        assert_eq!(read.info.timestamp, 12345);
        let reopened = RawCard::open(&path).unwrap();
        assert_eq!(reopened.saves().unwrap().len(), 1);
        card.delete_save(0).unwrap();
        assert!(card.saves().unwrap().is_empty());
        let _ = std::fs::remove_file(&path);
    }
}
