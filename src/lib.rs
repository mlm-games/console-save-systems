//! Unified GameCube memory-card save backends.
//!
//! One [`CardBackend`] surface over the two ways saves are stored:
//! raw card images ([`raw::RawCard`], via `gc-memcard`) and Dolphin-style
//! GCI folders ([`folder::FolderCard`], via `gc-card`). Payloads are
//! block-aligned (8192 bytes per block), matching how both formats store
//! save data on disk.

pub mod folder;
pub mod raw;
pub mod sd;

use std::fmt;

pub const BLOCK_SIZE: usize = 8192;
pub const MAX_SAVES_PER_CARD: usize = 127;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    RawImage(String),
    GciFolder(String),
    SdLayout(String),
    NotFound,
    InvalidIndex(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "io: {e}"),
            Error::RawImage(msg) => write!(f, "raw card: {msg}"),
            Error::GciFolder(msg) => write!(f, "gci folder: {msg}"),
            Error::SdLayout(msg) => write!(f, "sd layout: {msg}"),
            Error::NotFound => write!(f, "save not found"),
            Error::InvalidIndex(i) => write!(f, "save index {i} out of range"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveInfo {
    pub game_code: [u8; 4],
    pub maker_code: [u8; 2],
    pub file_name: String,
    pub size_bytes: usize,
    pub timestamp: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveData {
    pub info: SaveInfo,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSave {
    pub game_code: [u8; 4],
    pub maker_code: [u8; 2],
    pub file_name: String,
    pub timestamp: u32,
}

pub trait CardBackend {
    fn saves(&self) -> Result<Vec<SaveInfo>>;
    fn read_save(&self, index: usize) -> Result<SaveData>;
    fn free_blocks(&self) -> Result<(u32, u32)>;
    fn write_save(&mut self, save: &NewSave, data: &[u8]) -> Result<SaveInfo>;
    fn delete_save(&mut self, index: usize) -> Result<()>;
}

pub(crate) fn padded_len(len: usize) -> usize {
    len.div_ceil(BLOCK_SIZE) * BLOCK_SIZE
}

pub(crate) fn padded(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    out.resize(padded_len(data.len()), 0);
    out
}

pub(crate) fn dirent_of(dirent: &[u8]) -> Option<gc_card::CardDir> {
    let raw: &[u8; 64] = dirent.try_into().ok()?;
    Some(gc_card::CardDir::decode(raw))
}

pub(crate) fn info_from_dirent(dir: &gc_card::CardDir, size_bytes: usize) -> SaveInfo {
    SaveInfo {
        game_code: dir.game_code,
        maker_code: dir.company,
        file_name: dir.file_name_lossy(),
        size_bytes,
        timestamp: dir.time,
    }
}
