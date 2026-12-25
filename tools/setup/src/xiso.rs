//! Reads Xbox 360 disc images (.iso): checks what is on them and extracts them.
//!
//! An Xbox 360 game disc stores its files in XDVDFS. The game partition starts at a fixed offset that depends on the
//! disc format (XGD1, XGD2 or XGD3), or at 0 for an image already trimmed to it. Inside it, sector 32 holds the volume
//! descriptor: "MICROSOFT*XBOX*MEDIA", then the root directory's sector and size. A directory is a binary tree of
//! entries, each with the offsets (in 4-byte words) of its left and right neighbours, the file's first sector and
//! size, its attributes and its name.
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

const SECTOR: u64 = 2048;
const MAGIC: &[u8] = b"MICROSOFT*XBOX*MEDIA";
const PARTITION_OFFSETS: [u64; 4] = [0, 0x2080000, 0xFD90000, 0x18300000];
const EMPTY: u16 = 0xFFFF;

pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub start: u32,
    pub size: u32,
}

pub struct Xiso {
    f: File,
    base: u64,
    root_sector: u32,
    root_size: u32,
}

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

impl Xiso {
    pub fn open(path: &Path) -> io::Result<Xiso> {
        let mut f = File::open(path)?;
        let size = f.metadata()?.len();
        let mut head = vec![0u8; SECTOR as usize];
        for base in PARTITION_OFFSETS {
            if base + 33 * SECTOR > size {
                continue;
            }
            f.seek(SeekFrom::Start(base + 32 * SECTOR))?;
            f.read_exact(&mut head)?;
            if &head[..20] == MAGIC && &head[SECTOR as usize - 20..] == MAGIC {
                let root_sector = u32::from_le_bytes(head[20..24].try_into().unwrap());
                let root_size = u32::from_le_bytes(head[24..28].try_into().unwrap());
                return Ok(Xiso { f, base, root_sector, root_size });
            }
        }
        Err(err("it is not an Xbox disc image"))
    }

    pub fn read(&mut self, sector: u32, size: usize) -> io::Result<Vec<u8>> {
        let mut data = vec![0u8; size];
        self.f.seek(SeekFrom::Start(self.base + sector as u64 * SECTOR))?;
        self.f.read_exact(&mut data).map_err(|_| err("the image ends early: is it complete?"))?;
        Ok(data)
    }

    pub fn directory(&mut self, sector: u32, size: u32) -> io::Result<Vec<Entry>> {
        if size == 0 {
            return Ok(vec![]);
        }
        let table = self.read(sector, size as usize)?;
        let (mut found, mut pending, mut seen) = (vec![], vec![0usize], std::collections::HashSet::new());
        while let Some(at) = pending.pop() {
            if at + 14 > table.len() || !seen.insert(at) {
                continue;
            }
            let u16_at = |o: usize| u16::from_le_bytes([table[o], table[o + 1]]);
            let u32_at = |o: usize| u32::from_le_bytes(table[o..o + 4].try_into().unwrap());
            let (left, right, start, length) = (u16_at(at), u16_at(at + 2), u32_at(at + 4), u32_at(at + 8));
            let (attributes, name_len) = (table[at + 12], table[at + 13] as usize);
            if left == EMPTY && right == EMPTY && start == 0xFFFFFFFF {
                continue; // sector padding
            }
            let name: String = table[at + 14..(at + 14 + name_len).min(table.len())].iter().map(|&b| b as char).collect();
            if !name.is_empty() {
                found.push(Entry { name, is_dir: attributes & 0x10 != 0, start, size: length });
            }
            for link in [left, right] {
                if link != 0 && link != EMPTY {
                    pending.push(link as usize * 4);
                }
            }
        }
        found.sort_by_key(|e| e.name.to_lowercase());
        Ok(found)
    }

    pub fn root(&mut self) -> io::Result<Vec<Entry>> {
        self.directory(self.root_sector, self.root_size)
    }

    /// Every file as (relative path, first sector, size).
    fn walk(&mut self, sector: u32, size: u32, prefix: &str, out: &mut Vec<(String, u32, u32)>) -> io::Result<()> {
        for e in self.directory(sector, size)? {
            let rel = format!("{prefix}{}", e.name);
            if e.is_dir {
                self.walk(e.start, e.size, &format!("{rel}/"), out)?;
            } else {
                out.push((rel, e.start, e.size));
            }
        }
        Ok(())
    }

    /// Copies the files into out; skip(relative path) leaves a file out. Files already there with the right size are
    /// kept, so an interrupted extraction carries on.
    pub fn extract(
        &mut self,
        out: &Path,
        skip: impl Fn(&str) -> bool,
        mut progress: impl FnMut(u64, u64, &str),
    ) -> io::Result<usize> {
        let mut files = vec![];
        self.walk(self.root_sector, self.root_size, "", &mut files)?;
        files.retain(|f| !skip(&f.0));
        let total = files.iter().map(|f| f.2 as u64).sum::<u64>().max(1);
        let (mut done, mut buf) = (0u64, vec![0u8; 4 << 20]);
        for (rel, start, length) in &files {
            let dst = rel.split('/').fold(out.to_path_buf(), |p, s| p.join(s));
            if !fs::metadata(&dst).is_ok_and(|m| m.is_file() && m.len() == *length as u64) {
                fs::create_dir_all(dst.parent().unwrap())?;
                let mut part = dst.clone().into_os_string();
                part.push(".part");
                self.f.seek(SeekFrom::Start(self.base + *start as u64 * SECTOR))?;
                let mut w = File::create(&part)?;
                let mut left = *length as usize;
                while left > 0 {
                    let n = left.min(buf.len());
                    self.f.read_exact(&mut buf[..n]).map_err(|_| err(format!("the image ends early in {rel}")))?;
                    w.write_all(&buf[..n])?;
                    left -= n;
                }
                drop(w);
                fs::rename(&part, &dst)?;
            }
            done += *length as u64;
            progress(done, total, rel);
        }
        Ok(files.len())
    }
}
