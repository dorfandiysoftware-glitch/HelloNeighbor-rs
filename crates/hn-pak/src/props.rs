//! Tagged property reader for exports of early UE4 packages (file version 482).
//!
//! Each property is: name (FName), type (FName), size (i32), array index (i32), type-specific
//! extras (struct name + struct guid; bool value; enum name; array inner type),
//! then `size` bytes of value. The list ends with the name `None`.

use crate::uasset::{FName, Package};

#[derive(Debug, Clone)]
pub struct Tag {
    pub name: String,
    pub ty: String,
    pub size: i32,
    pub array_index: i32,
    /// StructProperty: struct type; ByteProperty/EnumProperty: enum type; ArrayProperty: inner type.
    pub extra: String,
    /// BoolProperty stores its value in the tag itself.
    pub bool_value: Option<bool>,
    /// Range of the value bytes inside the export data.
    pub start: usize,
    pub end: usize,
}

#[derive(Debug)]
pub enum Error {
    Truncated,
    BadName,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Truncated => write!(f, "property data ends early"),
            Error::BadName => write!(f, "property name index out of range"),
        }
    }
}
impl std::error::Error for Error {}

struct C<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> C<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let e = self.p.checked_add(n).filter(|e| *e <= self.b.len()).ok_or(Error::Truncated)?;
        let s = &self.b[self.p..e];
        self.p = e;
        Ok(s)
    }
    fn i32(&mut self) -> Result<i32, Error> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn fname(&mut self, pkg: &Package) -> Result<String, Error> {
        let index = self.i32()?;
        let number = self.i32()?;
        if index < 0 || index as usize >= pkg.names.len() {
            return Err(Error::BadName);
        }
        Ok(pkg.name(FName { index, number }))
    }
}

/// Reads the property list at the start of an export's data. Stops at `None` or on the first error,
/// returning what was read so far together with the error, if any.
pub fn read_tags(data: &[u8], pkg: &Package) -> (Vec<Tag>, Option<Error>) {
    let mut c = C { b: data, p: 0 };
    let mut out = Vec::new();
    loop {
        let r = (|| -> Result<Option<Tag>, Error> {
            let name = c.fname(pkg)?;
            if name == "None" {
                return Ok(None);
            }
            let ty = c.fname(pkg)?;
            let size = c.i32()?;
            let array_index = c.i32()?;
            let mut extra = String::new();
            let mut bool_value = None;
            match ty.as_str() {
                "StructProperty" => {
                    extra = c.fname(pkg)?;
                    c.take(16)?; // struct guid
                }
                "BoolProperty" => bool_value = Some(c.u8()? != 0),
                "ByteProperty" | "EnumProperty" => extra = c.fname(pkg)?,
                "ArrayProperty" => extra = c.fname(pkg)?,
                _ => {}
            }
            // (Verified on real data: this build stores no per-property guid flag.)
            if size < 0 {
                return Err(Error::Truncated);
            }
            let start = c.p;
            c.take(size as usize)?;
            Ok(Some(Tag { name, ty, size, array_index, extra, bool_value, start, end: c.p }))
        })();
        match r {
            Ok(Some(t)) => out.push(t),
            Ok(None) => return (out, None),
            Err(e) => return (out, Some(e)),
        }
    }
}

fn f32_at(d: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// A short human readable rendering of a property value.
pub fn describe(t: &Tag, data: &[u8], pkg: &Package) -> String {
    let v = &data[t.start..t.end];
    match t.ty.as_str() {
        "BoolProperty" => format!("{}", t.bool_value.unwrap_or(false)),
        "IntProperty" if v.len() == 4 => format!("{}", i32::from_le_bytes(v.try_into().unwrap())),
        "FloatProperty" if v.len() == 4 => format!("{}", f32::from_le_bytes(v.try_into().unwrap())),
        "ByteProperty" if v.len() == 8 && t.extra != "None" => {
            let n = FName { index: i32::from_le_bytes(v[0..4].try_into().unwrap()), number: i32::from_le_bytes(v[4..8].try_into().unwrap()) };
            if n.index >= 0 && (n.index as usize) < pkg.names.len() { pkg.name(n) } else { "<bad name>".into() }
        }
        "ByteProperty" if v.len() == 1 => format!("{}", v[0]),
        "NameProperty" if v.len() == 8 => {
            let n = FName { index: i32::from_le_bytes(v[0..4].try_into().unwrap()), number: i32::from_le_bytes(v[4..8].try_into().unwrap()) };
            if n.index >= 0 && (n.index as usize) < pkg.names.len() { pkg.name(n) } else { "<bad name>".into() }
        }
        "ObjectProperty" if v.len() == 4 => pkg.object(i32::from_le_bytes(v.try_into().unwrap())),
        "StructProperty" if (t.extra == "Vector" || t.extra == "Rotator") && v.len() == 12 => {
            format!("{} ({}, {}, {})", t.extra, f32_at(v, 0).unwrap(), f32_at(v, 4).unwrap(), f32_at(v, 8).unwrap())
        }
        _ => format!("<{} bytes>", t.size),
    }
}

/// `(x, y, z)` of a Vector struct property with this name, if the export has one.
pub fn vector(tags: &[Tag], data: &[u8], name: &str) -> Option<[f32; 3]> {
    let t = tags.iter().find(|t| t.name == name && t.ty == "StructProperty" && t.extra == "Vector")?;
    let v = &data[t.start..t.end];
    Some([f32_at(v, 0)?, f32_at(v, 4)?, f32_at(v, 8)?])
}

/// `(pitch, yaw, roll)` in degrees of a Rotator struct property with this name, if present.
pub fn rotator(tags: &[Tag], data: &[u8], name: &str) -> Option<[f32; 3]> {
    let t = tags.iter().find(|t| t.name == name && t.ty == "StructProperty" && t.extra == "Rotator")?;
    let v = &data[t.start..t.end];
    Some([f32_at(v, 0)?, f32_at(v, 4)?, f32_at(v, 8)?])
}
