//! StaticMesh reader for the early UE4 layout (file version 482), verified on one real asset
//! (`Cube`, plus others listed in the tests). Only LOD 0 is read.
//!
//! After the tagged properties: object-guid flag (i32), strip flags (2), cooked flag (i32),
//! body setup and nav collision object references (i32 each), lighting guid (16), socket count
//! (i32, must be 0), LOD count (i32). LOD 0: strip flags (2), sections (count + 28 bytes each),
//! max deviation (f32), position buffer (stride, count, bulk f32 x3), vertex buffer (strip flags,
//! UV set count, stride, count, full-precision flag, bulk of packed tangents + half UVs), colour
//! buffer (strip flags, stride, count, bulk if count > 0), index buffer (is32 flag + bulk bytes,
//! 16 or 32 bit). Every "bool" in this build occupies 4 bytes.

use crate::props::read_tags;
use crate::uasset::Package;

#[derive(Debug, Clone)]
pub struct Section { pub material: i32, pub first_index: u32, pub num_triangles: u32 }

#[derive(Debug)]
pub struct StaticMesh {
    pub sections: Vec<Section>,
    pub positions: Vec<[f32; 3]>,
    /// Unit normals decoded from the packed tangent-Z.
    pub normals: Vec<[f32; 3]>,
    /// First UV set.
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub materials: Vec<String>,
}

struct R<'a> { b: &'a [u8], p: usize }
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.p..self.p.checked_add(n).ok_or("overflow")?).ok_or_else(|| format!("truncated at {}", self.p))?;
        self.p += n;
        Ok(s)
    }
    fn i32(&mut self) -> Result<i32, String> { Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap())) }
    fn count(&mut self, max: usize, what: &str) -> Result<usize, String> {
        let n = self.i32()?;
        if n < 0 || n as usize > max { return Err(format!("implausible {what} count {n}")) }
        Ok(n as usize)
    }
    /// Bulk array header: element size and count.
    fn bulk(&mut self, max: usize, what: &str) -> Result<(usize, usize), String> {
        let size = self.i32()?;
        let n = self.count(max, what)?;
        if size <= 0 { return Err(format!("bad {what} element size {size}")) }
        Ok((size as usize, n))
    }
}

fn half(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1f) as i32;
    let m = (h & 0x3ff) as f32;
    match e {
        0 => s * m * 2f32.powi(-24),
        31 => if m == 0.0 { s * f32::INFINITY } else { f32::NAN },
        _ => s * (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

fn unpack(b: u8) -> f32 { b as f32 / 127.5 - 1.0 }

pub fn parse(file: &[u8], pkg: &Package, export: usize) -> Result<StaticMesh, String> {
    let d = pkg.export_data(file, export).ok_or("export has no data")?;
    let (tags, err) = read_tags(d, pkg);
    if let Some(e) = err { return Err(format!("properties: {e}")) }
    let mut r = R { b: d, p: tags.last().map(|t| t.end).unwrap_or(0) + 8 };
    if r.i32()? != 0 { return Err("object guid present (unsupported)".into()) }
    r.take(2)?;
    if r.i32()? != 1 { return Err("mesh is not cooked (unsupported)".into()) }
    r.take(8 + 16)?; // body setup, nav collision, lighting guid
    if r.count(1000, "socket")? != 0 { return Err("sockets unsupported".into()) }
    if r.count(8, "LOD")? == 0 { return Err("no LODs".into()) }
    r.take(2)?; // LOD strip flags
    let ns = r.count(256, "section")?;
    let mut sections = Vec::new();
    for _ in 0..ns {
        let material = r.i32()?;
        let first_index = r.i32()? as u32;
        let num_triangles = r.i32()? as u32;
        r.take(16)?; // min/max vertex, collision, shadow
        sections.push(Section { material, first_index, num_triangles });
    }
    r.take(4)?; // max deviation
    // positions
    if r.i32()? != 12 { return Err("position stride is not 12".into()) }
    let nv = r.count(5_000_000, "vertex")?;
    let (es, n) = r.bulk(5_000_000, "position")?;
    if es != 12 || n != nv { return Err("position buffer mismatch".into()) }
    let pb = r.take(12 * nv)?;
    let positions: Vec<[f32; 3]> = pb.chunks_exact(12).map(|c| [
        f32::from_le_bytes(c[0..4].try_into().unwrap()), f32::from_le_bytes(c[4..8].try_into().unwrap()), f32::from_le_bytes(c[8..12].try_into().unwrap())]).collect();
    // tangents + UVs
    r.take(2)?;
    let nuv = r.count(8, "UV set")?;
    let stride = r.i32()? as usize;
    if r.count(5_000_000, "vertex")? != nv { return Err("vertex buffer count mismatch".into()) }
    let full = r.i32()?;
    let uv_bytes = if full != 0 { 8 } else { 4 };
    if nuv == 0 || stride != 8 + nuv * uv_bytes { return Err(format!("unexpected vertex stride {stride} for {nuv} UV sets")) }
    let (es, n) = r.bulk(5_000_000, "vertex")?;
    if es != stride || n != nv { return Err("vertex buffer mismatch".into()) }
    let vb = r.take(stride * nv)?;
    let mut normals = Vec::with_capacity(nv);
    let mut uvs = Vec::with_capacity(nv);
    for v in vb.chunks_exact(stride) {
        normals.push([unpack(v[4]), unpack(v[5]), unpack(v[6])]);
        let uv = if full != 0 {
            [f32::from_le_bytes(v[8..12].try_into().unwrap()), f32::from_le_bytes(v[12..16].try_into().unwrap())]
        } else {
            [half(u16::from_le_bytes([v[8], v[9]])), half(u16::from_le_bytes([v[10], v[11]]))]
        };
        uvs.push(uv);
    }
    // colours
    r.take(2)?;
    r.i32()?; // stride
    let nc = r.count(5_000_000, "colour")?;
    if nc > 0 { let (es, n) = r.bulk(5_000_000, "colour")?; r.take(es * n)?; }
    // indices
    let wide = r.i32()? != 0;
    let (es, n) = r.bulk(60_000_000, "index")?;
    let w = if wide { 4 } else { 2 };
    if es != 1 || n % w != 0 { return Err("unexpected index buffer".into()) }
    let ib = r.take(n)?;
    let indices: Vec<u32> = if wide {
        ib.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
    } else {
        ib.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect()
    };
    if indices.iter().any(|&i| i as usize >= nv) { return Err("index out of range".into()) }
    for s in &sections {
        if (s.first_index + s.num_triangles * 3) as usize > indices.len() { return Err("section outside index buffer".into()) }
    }
    Ok(StaticMesh { sections, positions, normals, uvs, indices, materials: material_slots(d, &tags, pkg) })
}

impl StaticMesh {
    pub fn to_obj(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        for p in &self.positions { let _ = writeln!(s, "v {} {} {}", p[0], p[1], p[2]); }
        for t in &self.uvs { let _ = writeln!(s, "vt {} {}", t[0], 1.0 - t[1]); }
        for n in &self.normals { let _ = writeln!(s, "vn {} {} {}", n[0], n[1], n[2]); }
        for (i, sec) in self.sections.iter().enumerate() {
            let _ = writeln!(s, "g section{}_material{}", i, sec.material);
            for t in 0..sec.num_triangles as usize {
                let b = sec.first_index as usize + t * 3;
                let (a, c, d) = (self.indices[b] + 1, self.indices[b + 1] + 1, self.indices[b + 2] + 1);
                let _ = writeln!(s, "f {a}/{a}/{a} {c}/{c}/{c} {d}/{d}/{d}");
            }
        }
        s
    }

    /// Axis-aligned bounds `(min, max)`.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3]; let mut hi = [f32::MIN; 3];
        for p in &self.positions { for i in 0..3 { lo[i] = lo[i].min(p[i]); hi[i] = hi[i].max(p[i]); } }
        (lo, hi)
    }
}

/// Material object paths in slot order (the `Materials` array property of the mesh).
fn material_slots(d: &[u8], tags: &[crate::props::Tag], pkg: &Package) -> Vec<String> {
    let mut out = Vec::new();
    for t in tags.iter().filter(|t| t.name == "Materials" || t.name == "StaticMaterials") {
        let v = &d[t.start..t.end];
        if v.len() < 4 { continue }
        let c = i32::from_le_bytes(v[0..4].try_into().unwrap()).clamp(0, 64) as usize;
        if v.len() == 4 + 4 * c {
            for k in 0..c { out.push(pkg.object_path(i32::from_le_bytes(v[4 + 4 * k..8 + 4 * k].try_into().unwrap()))); }
        }
    }
    out
}
