use gc_memcard::{
    BAT_BLOCK, BLOCK, CHAIN_END, DIR_BLOCK, ENTRY_LEN, MAP_OFFSET, MAX_ENTRIES, MemoryCard,
    RESERVED_BLOCKS, directory_is_valid, stamp_directory_checksum, stamp_table_checksum,
    table_is_valid,
};

use crate::{Error, Result};

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
}

fn put(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}

fn link(block: usize) -> usize {
    MAP_OFFSET + (block - RESERVED_BLOCKS) * 2
}

fn mirror(
    image: &[u8],
    first: usize,
    offset: usize,
    valid: fn(&[u8]) -> bool,
) -> Result<(usize, Vec<u8>)> {
    let primary = &image[first * BLOCK..(first + 1) * BLOCK];
    let secondary = &image[(first + 1) * BLOCK..(first + 2) * BLOCK];
    let use_second = match (valid(primary), valid(secondary)) {
        (false, false) => return Err(Error::RawImage("both metadata copies are invalid".into())),
        (false, true) => true,
        (true, false) => false,
        (true, true) => {
            let distance = word(secondary, offset).wrapping_sub(word(primary, offset));
            if (distance == 0 && primary != secondary) || distance == 0x8000 {
                return Err(Error::RawImage("ambiguous metadata copies".into()));
            }
            (1..0x8000).contains(&distance)
        }
    };
    let (dest, source) = if use_second {
        (first, secondary)
    } else {
        (first + 1, primary)
    };
    let mut updated = source.to_vec();
    put(&mut updated, offset, word(source, offset).wrapping_add(1));
    Ok((dest, updated))
}

pub fn edit_image(card: &MemoryCard, index: Option<usize>, gci: Option<&[u8]>) -> Result<Vec<u8>> {
    let image = card.image();
    let blocks = card.blocks();
    let header = card.header_block();
    if word(header, 0x22) as usize * 16 != blocks
        || gc_memcard::checksum(&header[..0x1fc]) != (word(header, 0x1fc), word(header, 0x1fe))
    {
        return Err(Error::RawImage("invalid card header".into()));
    }
    let (dir_dest, mut directory) = mirror(image, DIR_BLOCK, BLOCK - 6, directory_is_valid)?;
    let (bat_dest, mut table) = mirror(image, BAT_BLOCK, 4, table_is_valid)?;
    let slot = match index {
        Some(i) => card.saves().get(i).ok_or(Error::InvalidIndex(i))?.slot,
        None if gci.is_none() => return Err(Error::NotFound),
        None => (0..MAX_ENTRIES)
            .find(|i| directory[i * ENTRY_LEN..i * ENTRY_LEN + 4] == [0xff; 4])
            .ok_or_else(|| Error::RawImage("no free directory entries".into()))?,
    };
    let mut used = vec![false; blocks];
    let mut chain = Vec::new();
    for save in card.saves() {
        let mut block = word(&save.dirent, 0x36) as usize;
        for _ in 0..save.data.len() / BLOCK {
            if !(RESERVED_BLOCKS..blocks).contains(&block) || used[block] {
                return Err(Error::RawImage(
                    "invalid or overlapping save allocation".into(),
                ));
            }
            used[block] = true;
            if save.slot == slot {
                chain.push(block);
            }
            block = word(&table, link(block)) as usize;
        }
        if block != CHAIN_END as usize {
            return Err(Error::RawImage("invalid block chain".into()));
        }
    }
    let mut free = (RESERVED_BLOCKS..blocks)
        .filter(|&b| word(&table, link(b)) == 0)
        .count();
    if free != word(&table, 6) as usize {
        return Err(Error::RawImage(
            "free block count disagrees with the allocation table".into(),
        ));
    }
    let count = match gci {
        None => 0,
        Some(bytes) => {
            if bytes.len() < ENTRY_LEN + BLOCK
                || !(bytes.len() - ENTRY_LEN).is_multiple_of(BLOCK)
                || word(bytes, 0x38) as usize != (bytes.len() - ENTRY_LEN) / BLOCK
                || bytes[..4] == [0xff; 4]
            {
                return Err(Error::RawImage("invalid GCI header or payload".into()));
            }
            let name = |entry: &[u8]| entry[8..40].iter().position(|b| *b == 0).unwrap_or(32);
            if card.saves().iter().any(|save| {
                save.slot != slot
                    && save.dirent[..6] == bytes[..6]
                    && save.dirent[8..8 + name(&save.dirent)] == bytes[8..8 + name(bytes)]
            }) {
                return Err(Error::RawImage("duplicate save identity".into()));
            }
            word(bytes, 0x38) as usize
        }
    };
    if count > free + chain.len() {
        return Err(Error::RawImage("not enough free blocks".into()));
    }
    free = free + chain.len() - count;
    for block in chain.drain(count.min(chain.len())..) {
        put(&mut table, link(block), 0);
    }
    if chain.len() < count {
        let start = (word(&table, 8) as usize + 1).clamp(RESERVED_BLOCKS, blocks);
        let available = (start..blocks)
            .chain(RESERVED_BLOCKS..start)
            .filter(|&block| word(&table, link(block)) == 0);
        chain.extend(available.take(count - chain.len()));
        put(&mut table, 8, chain[count - 1] as u16);
    }
    put(&mut table, 6, free as u16);
    let entry = &mut directory[slot * ENTRY_LEN..(slot + 1) * ENTRY_LEN];
    let mut updated = image.to_vec();
    if let Some(gci) = gci {
        entry.copy_from_slice(&gci[..ENTRY_LEN]);
        put(entry, 0x36, chain[0] as u16);
        for (i, &block) in chain.iter().enumerate() {
            let from = ENTRY_LEN + i * BLOCK;
            updated[block * BLOCK..(block + 1) * BLOCK].copy_from_slice(&gci[from..from + BLOCK]);
            put(
                &mut table,
                link(block),
                chain.get(i + 1).map_or(CHAIN_END, |&b| b as u16),
            );
        }
    } else {
        entry.fill(0xff);
    }
    stamp_directory_checksum(&mut directory);
    stamp_table_checksum(&mut table);
    for (dest, bytes) in [(dir_dest, directory), (bat_dest, table)] {
        updated[dest * BLOCK..(dest + 1) * BLOCK].copy_from_slice(&bytes);
    }
    Ok(updated)
}
