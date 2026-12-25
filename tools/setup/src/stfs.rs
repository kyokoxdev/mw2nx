//! Reads files from an Xbox 360 STFS package (CON/LIVE/PIRS), as tools/inspect/stfs_extract.py.
//! Block math follows ReXGlue's stfs_container_device.cpp (Xenia-derived).
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const BLOCK: u64 = 0x1000;
const L0: u64 = 170;
const L1: u64 = 170 * 170;
const END_OF_CHAIN: u64 = 0xFFFFFF;

pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    start: u64,
    size: u64,
}

pub struct Stfs {
    f: File,
    pub title_id: u32,
    read_only: bool,
    root_active: bool,
    ft_count: u16,
    ft_block: u64,
    total_blocks: u32,
    bpht: u64,
    base: u64,
    tables: HashMap<u64, Vec<u8>>,
}

fn u24le(b: &[u8]) -> u64 {
    b[0] as u64 | (b[1] as u64) << 8 | (b[2] as u64) << 16
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}

impl Stfs {
    pub fn open(path: &Path) -> io::Result<Stfs> {
        let mut f = File::open(path)?;
        let mut head = vec![0u8; 0x971A];
        f.read_exact(&mut head)?;
        if !matches!(&head[..4], b"CON " | b"LIVE" | b"PIRS") {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not an STFS package"));
        }
        let header_size = be32(&head[0x340..]) as u64;
        let vd = &head[0x379..0x379 + 0x24];
        let read_only = vd[2] & 1 != 0;
        Ok(Stfs {
            title_id: be32(&head[0x360..]),
            read_only,
            root_active: vd[2] & 2 != 0,
            ft_count: u16::from_le_bytes([vd[3], vd[4]]),
            ft_block: u24le(&vd[5..8]),
            total_blocks: be32(&vd[0x1C..]),
            bpht: if read_only { 1 } else { 2 },
            base: (header_size + BLOCK - 1) & !(BLOCK - 1),
            tables: HashMap::new(),
            f,
        })
    }

    fn block_offset(&self, index: u64) -> u64 {
        let (mut base, mut block) = (L0, index);
        for _ in 0..3 {
            block += (index + base) / base * self.bpht;
            if index < base {
                break;
            }
            base *= L0;
        }
        self.base + (block << 12)
    }

    fn hash_offset(&self, index: u64, level: u32) -> u64 {
        let step0 = L0 + self.bpht;
        let step1 = L1 + (L0 + 1) * self.bpht;
        let block = match level {
            0 if index < L0 => 0,
            0 => {
                let b = index / L0 * step0 + (index / L1 + 1) * self.bpht;
                if index < L1 { b } else { b + self.bpht }
            }
            1 if index < L1 => step0,
            1 => index / L1 * step1 + self.bpht,
            _ => step1,
        };
        self.base + (block << 12)
    }

    fn table(&mut self, offset: u64) -> io::Result<&[u8]> {
        if !self.tables.contains_key(&offset) {
            let mut t = vec![0u8; BLOCK as usize];
            self.f.seek(SeekFrom::Start(offset))?;
            self.f.read_exact(&mut t)?;
            self.tables.insert(offset, t);
        }
        Ok(&self.tables[&offset])
    }

    fn next_block(&mut self, index: u64) -> io::Result<u64> {
        let mut secondary = 0;
        if !self.read_only {
            secondary = if self.root_active { BLOCK } else { 0 };
            if self.total_blocks as u64 > L0 {
                if self.total_blocks as u64 > L1 {
                    let o = self.hash_offset(index, 2) + secondary;
                    let rec = (index / L1 % L0) as usize;
                    secondary = if self.table(o)?[rec * 24 + 20] & 0x40 != 0 { BLOCK } else { 0 };
                }
                let o = self.hash_offset(index, 1) + secondary;
                let rec = (index / L0 % L0) as usize;
                secondary = if self.table(o)?[rec * 24 + 20] & 0x40 != 0 { BLOCK } else { 0 };
            }
        }
        let o = self.hash_offset(index, 0) + secondary;
        let rec = (index % L0) as usize;
        Ok(be32(&self.table(o)?[rec * 24 + 20..]) as u64 & 0xFFFFFF)
    }

    pub fn entries(&mut self) -> io::Result<Vec<Entry>> {
        let (mut out, mut block, mut data) = (vec![], self.ft_block, vec![0u8; BLOCK as usize]);
        for _ in 0..self.ft_count {
            self.f.seek(SeekFrom::Start(self.block_offset(block)))?;
            self.f.read_exact(&mut data)?;
            for e in data.chunks(0x40) {
                if e[0] == 0 {
                    break;
                }
                let flags = e[0x28];
                out.push(Entry {
                    name: String::from_utf8_lossy(&e[..(flags & 0x3F) as usize]).into_owned(),
                    is_dir: flags & 0x80 != 0,
                    start: u24le(&e[0x2F..0x32]),
                    size: be32(&e[0x34..]) as u64,
                });
            }
            block = self.next_block(block)?;
            if block == END_OF_CHAIN {
                break;
            }
        }
        Ok(out)
    }

    pub fn read(&mut self, entry: &Entry) -> io::Result<Vec<u8>> {
        let (mut out, mut block, mut left) = (Vec::with_capacity(entry.size as usize), entry.start, entry.size);
        let mut buf = vec![0u8; BLOCK as usize];
        while left > 0 && block != END_OF_CHAIN {
            let n = left.min(BLOCK) as usize;
            self.f.seek(SeekFrom::Start(self.block_offset(block)))?;
            self.f.read_exact(&mut buf[..n])?;
            out.extend_from_slice(&buf[..n]);
            left -= n as u64;
            block = self.next_block(block)?;
        }
        if left > 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format!("{}: chain ends early", entry.name)));
        }
        Ok(out)
    }
}
