//! Reader for Unreal Engine 4 `.pak` archives, format version 3 (UE 4.3 era), the kind that
//! early builds of the game ship. Only plain entries are supported: compressed or encrypted
//! entries are reported, never guessed at.
//!
//! Layout (little endian):
//! * footer, the last 44 bytes: magic `0x5A6F12E1`, version, index offset, index size, SHA-1;
//! * index at `index offset`: mount point (FString), entry count, then per entry:
//!   name (FString), offset, size, uncompressed size (i64 each), compression method (i32),
//!   SHA-1 (20 bytes), [block count + 16 bytes per block if compressed], encrypted flag (u8),
//!   block size (u32);
//! * at an entry's offset the same record repeats (with offset 0) and the data follows it.

pub mod anim;
pub mod blueprint;
pub mod dump;
pub mod landscape;
pub mod material;
pub mod scene;
pub mod props;
pub mod skmesh;
pub mod stmesh;
pub mod texture;
pub mod strings;
pub mod uasset;

use std::fmt;
use std::io::{Read, Seek, SeekFrom};

pub const MAGIC: u32 = 0x5A6F_12E1;
const FOOTER_LEN: i64 = 44;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    BadMagic,
    UnsupportedVersion(u32),
    Corrupt(&'static str),
    Compressed(String),
    Encrypted(String),
    NotFound(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::BadMagic => write!(f, "not a .pak file (magic not found at the end)"),
            Error::UnsupportedVersion(v) => write!(f, "pak version {v} is not supported (only 3)"),
            Error::Corrupt(w) => write!(f, "corrupt pak: {w}"),
            Error::Compressed(n) => write!(f, "{n}: compressed entries are not supported yet"),
            Error::Encrypted(n) => write!(f, "{n}: encrypted entries are not supported"),
            Error::NotFound(n) => write!(f, "{n}: no such file in the pak"),
        }
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub offset: u64,
    pub size: u64,
    pub uncompressed_size: u64,
    pub compression: u32,
    pub encrypted: bool,
}

#[derive(Debug)]
pub struct Pak<R> {
    reader: R,
    pub version: u32,
    pub mount_point: String,
    pub entries: Vec<Entry>,
}

struct Cur<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.p.checked_add(n).filter(|e| *e <= self.b.len()).ok_or(Error::Corrupt("index ends early"))?;
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn i32(&mut self) -> Result<i32, Error> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64, Error> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    /// Unreal FString: i32 length (negative = UTF-16 code units), including the terminator.
    fn fstring(&mut self) -> Result<String, Error> {
        let n = self.i32()?;
        if n >= 0 {
            let raw = self.take(n as usize)?;
            let raw = raw.strip_suffix(&[0]).unwrap_or(raw);
            Ok(String::from_utf8_lossy(raw).into_owned())
        } else {
            let units = n.checked_neg().ok_or(Error::Corrupt("string length"))? as usize;
            let raw = self.take(units * 2)?;
            let v: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
            Ok(String::from_utf16_lossy(&v))
        }
    }
}

/// One serialized entry record; returns its length in bytes too.
fn read_record(c: &mut Cur) -> Result<(u64, u64, u64, u32, bool), Error> {
    let offset = c.i64()?;
    let size = c.i64()?;
    let usize_ = c.i64()?;
    let comp = c.i32()?;
    c.take(20)?;
    if comp != 0 {
        let blocks = c.i32()?;
        if !(0..=1_000_000).contains(&blocks) {
            return Err(Error::Corrupt("block count"));
        }
        c.take(blocks as usize * 16)?;
    }
    let enc = c.u8()? != 0;
    c.i32()?;
    if offset < 0 || size < 0 || usize_ < 0 || comp < 0 {
        return Err(Error::Corrupt("negative size or offset"));
    }
    Ok((offset as u64, size as u64, usize_ as u64, comp as u32, enc))
}

impl<R: Read + Seek> Pak<R> {
    pub fn open(mut reader: R) -> Result<Self, Error> {
        let len = reader.seek(SeekFrom::End(0))? as i64;
        if len < FOOTER_LEN {
            return Err(Error::BadMagic);
        }
        reader.seek(SeekFrom::End(-FOOTER_LEN))?;
        let mut f = [0u8; 44];
        reader.read_exact(&mut f)?;
        if u32::from_le_bytes(f[0..4].try_into().unwrap()) != MAGIC {
            return Err(Error::BadMagic);
        }
        let version = u32::from_le_bytes(f[4..8].try_into().unwrap());
        if version != 3 {
            return Err(Error::UnsupportedVersion(version));
        }
        let off = i64::from_le_bytes(f[8..16].try_into().unwrap());
        let size = i64::from_le_bytes(f[16..24].try_into().unwrap());
        if off < 0 || size < 0 || off.checked_add(size).map_or(true, |e| e > len) || size > 1 << 30 {
            return Err(Error::Corrupt("index outside the file"));
        }
        reader.seek(SeekFrom::Start(off as u64))?;
        let mut idx = vec![0u8; size as usize];
        reader.read_exact(&mut idx)?;
        let mut c = Cur { b: &idx, p: 0 };
        let mount_point = c.fstring()?;
        let count = c.i32()?;
        if !(0..=10_000_000).contains(&count) {
            return Err(Error::Corrupt("entry count"));
        }
        let mut entries = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let name = c.fstring()?;
            let (offset, size, uncompressed_size, compression, encrypted) = read_record(&mut c)?;
            entries.push(Entry { name, offset, size, uncompressed_size, compression, encrypted });
        }
        Ok(Pak { reader, version, mount_point, entries })
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    /// Reads an entry's bytes. Refuses compressed and encrypted entries.
    pub fn read(&mut self, name: &str) -> Result<Vec<u8>, Error> {
        let e = self.find(name).cloned().ok_or_else(|| Error::NotFound(name.to_string()))?;
        if e.encrypted {
            return Err(Error::Encrypted(e.name));
        }
        if e.compression != 0 {
            return Err(Error::Compressed(e.name));
        }
        self.reader.seek(SeekFrom::Start(e.offset))?;
        // the record repeats in front of the data: read enough to measure it
        let mut head = [0u8; 53];
        self.reader.read_exact(&mut head)?;
        let mut c = Cur { b: &head, p: 0 };
        read_record(&mut c)?; // uncompressed entries have a fixed 53-byte record
        let data_at = e.offset + c.p as u64;
        self.reader.seek(SeekFrom::Start(data_at))?;
        let mut out = vec![0u8; e.size as usize];
        self.reader.read_exact(&mut out)?;
        Ok(out)
    }
}
