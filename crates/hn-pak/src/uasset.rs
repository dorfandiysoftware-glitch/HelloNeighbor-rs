//! Parser for the package header of cooked UE4 `.uasset` files from early engine versions.
//!
//! Verified against a real file with: legacy version -6, UE4 file version 482. In that layout
//! names have no hashes, import records are 28 bytes and export records 68 bytes (32-bit
//! serial size and offset). Anything else is reported as unsupported instead of misread.

use std::fmt;

pub const TAG: u32 = 0x9E2A_83C1;

#[derive(Debug)]
pub enum Error {
    BadTag,
    Unsupported(String),
    Corrupt(&'static str),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadTag => write!(f, "not a .uasset (tag C1 83 2A 9E not found)"),
            Error::Unsupported(s) => write!(f, "unsupported package layout: {s}"),
            Error::Corrupt(s) => write!(f, "corrupt package: {s}"),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FName {
    pub index: i32,
    pub number: i32,
}

#[derive(Debug, Clone)]
pub struct Import {
    pub class_package: FName,
    pub class_name: FName,
    /// Package index of the outer object (0 none, negative import, positive export).
    pub outer: i32,
    pub object_name: FName,
}

#[derive(Debug, Clone)]
pub struct Export {
    pub class_index: i32,
    pub super_index: i32,
    pub outer_index: i32,
    pub object_name: FName,
    pub object_flags: u32,
    pub serial_size: i32,
    pub serial_offset: i32,
}

#[derive(Debug)]
pub struct Package {
    pub legacy_version: i32,
    pub ue4_version: i32,
    pub total_header_size: i32,
    pub package_flags: u32,
    pub names: Vec<String>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
}

struct Cur<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Cur<'a> {
    fn at(b: &'a [u8], p: usize) -> Self {
        Cur { b, p }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let e = self.p.checked_add(n).filter(|e| *e <= self.b.len()).ok_or(Error::Corrupt("read past the end"))?;
        let s = &self.b[self.p..e];
        self.p = e;
        Ok(s)
    }
    fn i32(&mut self) -> Result<i32, Error> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn fstring(&mut self) -> Result<String, Error> {
        let n = self.i32()?;
        if n >= 0 {
            let r = self.take(n as usize)?;
            Ok(String::from_utf8_lossy(r.strip_suffix(&[0]).unwrap_or(r)).into_owned())
        } else {
            let u = n.checked_neg().ok_or(Error::Corrupt("string length"))? as usize;
            let r = self.take(u * 2)?;
            let v: Vec<u16> = r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
            Ok(String::from_utf16_lossy(&v))
        }
    }
    fn fname(&mut self) -> Result<FName, Error> {
        Ok(FName { index: self.i32()?, number: self.i32()? })
    }
}

fn count(v: i32, max: i32, what: &'static str) -> Result<usize, Error> {
    if (0..=max).contains(&v) { Ok(v as usize) } else { Err(Error::Corrupt(what)) }
}
fn offset(v: i32, len: usize, what: &'static str) -> Result<usize, Error> {
    if v >= 0 && (v as usize) <= len { Ok(v as usize) } else { Err(Error::Corrupt(what)) }
}

impl Package {
    pub fn parse(b: &[u8]) -> Result<Package, Error> {
        let mut c = Cur::at(b, 0);
        if c.u32()? != TAG {
            return Err(Error::BadTag);
        }
        let legacy_version = c.i32()?;
        if legacy_version != -6 {
            return Err(Error::Unsupported(format!("legacy version {legacy_version} (only -6 is verified)")));
        }
        let _ue3 = c.i32()?;
        let ue4_version = c.i32()?;
        let _licensee = c.i32()?;
        if ue4_version < 459 || ue4_version >= 504 {
            return Err(Error::Unsupported(format!("UE4 file version {ue4_version} (verified: 482; 459..503 expected to match)")));
        }
        let custom = count(c.i32()?, 10_000, "custom version count")?;
        c.take(custom * 20)?;
        let total_header_size = c.i32()?;
        let _folder = c.fstring()?;
        let package_flags = c.u32()?;
        let name_count = count(c.i32()?, 5_000_000, "name count")?;
        let name_offset = offset(c.i32()?, b.len(), "name offset")?;
        c.take(8)?; // gatherable text count + offset
        let export_count = count(c.i32()?, 5_000_000, "export count")?;
        let export_offset = offset(c.i32()?, b.len(), "export offset")?;
        let import_count = count(c.i32()?, 5_000_000, "import count")?;
        let import_offset = offset(c.i32()?, b.len(), "import offset")?;
        let depends_offset = offset(c.i32()?, b.len(), "depends offset")?;

        if export_count > 0 {
            let size = depends_offset.checked_sub(export_offset).ok_or(Error::Corrupt("export table bounds"))? / export_count;
            if size != 68 {
                return Err(Error::Unsupported(format!("export record size {size} (verified: 68)")));
            }
        }
        if import_count > 0 {
            let size = export_offset.checked_sub(import_offset).ok_or(Error::Corrupt("import table bounds"))? / import_count;
            if size != 28 {
                return Err(Error::Unsupported(format!("import record size {size} (verified: 28)")));
            }
        }

        let mut c = Cur::at(b, name_offset);
        let mut names = Vec::with_capacity(name_count);
        for _ in 0..name_count {
            names.push(c.fstring()?);
        }
        let mut c = Cur::at(b, import_offset);
        let mut imports = Vec::with_capacity(import_count);
        for _ in 0..import_count {
            imports.push(Import { class_package: c.fname()?, class_name: c.fname()?, outer: c.i32()?, object_name: c.fname()? });
        }
        let mut c = Cur::at(b, export_offset);
        let mut exports = Vec::with_capacity(export_count);
        for _ in 0..export_count {
            let start = c.p;
            let class_index = c.i32()?;
            let super_index = c.i32()?;
            let outer_index = c.i32()?;
            let object_name = c.fname()?;
            let object_flags = c.u32()?;
            let serial_size = c.i32()?;
            let serial_offset = c.i32()?;
            c.take(68 - (c.p - start))?; // forced/not-for flags, guid, package flags, ...
            exports.push(Export { class_index, super_index, outer_index, object_name, object_flags, serial_size, serial_offset });
        }
        let p = Package { legacy_version, ue4_version, total_header_size, package_flags, names, imports, exports };
        for n in p.imports.iter().flat_map(|i| [i.class_package, i.class_name, i.object_name]).chain(p.exports.iter().map(|e| e.object_name)) {
            if n.index < 0 || n.index as usize >= p.names.len() {
                return Err(Error::Corrupt("name index out of range"));
            }
        }
        Ok(p)
    }

    pub fn name(&self, n: FName) -> String {
        let base = self.names.get(n.index as usize).map(String::as_str).unwrap_or("<bad name>");
        if n.number == 0 { base.to_string() } else { format!("{}_{}", base, n.number - 1) }
    }

    /// Human readable form of a package index: None, `import:Name`, `export:Name`.
    pub fn object(&self, index: i32) -> String {
        match index {
            0 => "None".into(),
            i if i < 0 => self.imports.get((-i - 1) as usize).map(|x| format!("import:{}", self.name(x.object_name))).unwrap_or_else(|| "<bad import>".into()),
            i => self.exports.get((i - 1) as usize).map(|x| format!("export:{}", self.name(x.object_name))).unwrap_or_else(|| "<bad export>".into()),
        }
    }

    /// Full path of an object: imports are followed through their outer packages, exports through
    /// their outers, e.g. `/Game/Objects/Meshes/bed.bed`.
    pub fn object_path(&self, index: i32) -> String {
        let mut parts = Vec::new();
        let mut cur = index;
        for _ in 0..16 {
            match cur {
                0 => break,
                i if i < 0 => match self.imports.get((-i - 1) as usize) {
                    Some(x) => { parts.push(self.name(x.object_name)); cur = x.outer; }
                    None => { parts.push("<bad import>".into()); break }
                },
                i => match self.exports.get((i - 1) as usize) {
                    Some(x) => { parts.push(self.name(x.object_name)); cur = x.outer_index; }
                    None => { parts.push("<bad export>".into()); break }
                },
            }
        }
        parts.reverse();
        let mut out = parts.join(".");
        // package imports already start with '/', so the first separator is spurious
        if out.starts_with('/') { if let Some(pos) = out.find('.') { out.replace_range(pos..pos + 1, "."); } }
        out
    }

    /// The serialized bytes of export `i`, taken from the whole file.
    pub fn export_data<'a>(&self, file: &'a [u8], i: usize) -> Option<&'a [u8]> {
        let e = self.exports.get(i)?;
        if e.serial_offset < 0 || e.serial_size < 0 {
            return None;
        }
        file.get(e.serial_offset as usize..(e.serial_offset as usize).checked_add(e.serial_size as usize)?)
    }
}
