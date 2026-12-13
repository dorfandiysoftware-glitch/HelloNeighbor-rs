//! Skeletal mesh reader for the layout of the early UE4 build (file version 482, no custom
//! versions). Verified on one real asset (`neighbour_lowpoly`); anything that does not fit the
//! verified layout is reported as an error instead of being guessed at.
//!
//! After the tagged properties: object-guid flag (i32), strip flags (2), bounds (7 f32),
//! materials (count + 8 bytes each), reference skeleton (bone infos 12 B, poses 40 B, name map),
//! LOD array; per LOD: strip flags, sections (22 B each), 16-bit indices, active bones, chunks,
//! size, vertex count, required bones, import map, tex-coord count, vertex buffer.

use crate::props::read_tags;
use crate::uasset::Package;

#[derive(Debug)]
pub struct Section { pub material: u16, pub base_index: u32, pub num_triangles: u32 }

#[derive(Debug, Clone, Copy)]
pub struct Vertex { pub pos: [f32; 3], pub uv: [f32; 2], pub bones: [u8; 8], pub weights: [u8; 8] }

#[derive(Debug)]
pub struct Chunk { pub base_vertex: u32, pub bone_map: Vec<u16> }

#[derive(Debug)]
pub struct Bone { pub name: String, pub parent: i32, pub rotation: [f32; 4], pub translation: [f32; 3], pub scale: [f32; 3] }

#[derive(Debug)]
pub struct SkeletalMesh {
    pub bounds_origin: [f32; 3],
    pub bounds_extent: [f32; 3],
    pub materials: Vec<String>,
    pub bones: Vec<Bone>,
    pub sections: Vec<Section>,
    pub chunks: Vec<Chunk>,
    pub indices: Vec<u16>,
    pub vertices: Vec<Vertex>,
}

struct R<'a> { b: &'a [u8], p: usize }
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.p..self.p.checked_add(n).ok_or("overflow")?).ok_or_else(|| format!("truncated at {}", self.p))?;
        self.p += n;
        Ok(s)
    }
    fn i32(&mut self) -> Result<i32, String> { Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap())) }
    fn u16(&mut self) -> Result<u16, String> { Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap())) }
    fn f32(&mut self) -> Result<f32, String> { Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap())) }
    fn count(&mut self, max: usize, what: &str) -> Result<usize, String> {
        let n = self.i32()?;
        if n < 0 || n as usize > max { return Err(format!("implausible {what} count {n}")) }
        Ok(n as usize)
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

/// Parses export `export` (a SkeletalMesh) of an already parsed package.
pub fn parse(file: &[u8], pkg: &Package, export: usize) -> Result<SkeletalMesh, String> {
    let d = pkg.export_data(file, export).ok_or("export has no data")?;
    let (tags, err) = read_tags(d, pkg);
    if let Some(e) = err { return Err(format!("properties: {e}")) }
    let start = tags.last().map(|t| t.end).unwrap_or(0) + 8;
    let mut r = R { b: d, p: start };
    if r.i32()? != 0 { return Err("object guid present (unsupported)".into()) }
    r.take(2)?; // strip flags
    let mut f = [0f32; 7];
    for v in &mut f { *v = r.f32()?; }
    let n = r.count(256, "material")?;
    let mut materials = Vec::new();
    for _ in 0..n {
        let o = r.i32()?;
        r.take(4)?; // per-slot flag
        materials.push(pkg.object(o));
    }
    // reference skeleton
    let nb = r.count(4096, "bone")?;
    let mut infos = Vec::new();
    for _ in 0..nb {
        let idx = r.i32()?; let num = r.i32()?; let parent = r.i32()?;
        if idx < 0 || idx as usize >= pkg.names.len() { return Err("bad bone name".into()) }
        infos.push((pkg.name(crate::uasset::FName { index: idx, number: num }), parent));
    }
    if r.count(4096, "pose")? != nb { return Err("pose count differs from bone count".into()) }
    let mut bones = Vec::new();
    for (name, parent) in infos {
        let mut v = [0f32; 10];
        for x in &mut v { *x = r.f32()?; }
        bones.push(Bone { name, parent, rotation: [v[0], v[1], v[2], v[3]], translation: [v[4], v[5], v[6]], scale: [v[7], v[8], v[9]] });
    }
    let nm = r.count(4096, "name map")?;
    r.take(nm * 12)?;
    if r.count(8, "LOD")? != 1 { return Err("only single-LOD meshes are supported".into()) }
    r.take(2)?; // LOD strip flags
    let ns = r.count(64, "section")?;
    let mut sections = Vec::new();
    for _ in 0..ns {
        r.take(2)?; // strip flags
        let material = r.u16()?;
        r.u16()?; // chunk index
        let base_index = r.i32()? as u32;
        let num_triangles = r.i32()? as u32;
        r.take(8)?; // sorting, disabled, cloth section, cloth LOD, recompute-tangent, padding as observed
        sections.push(Section { material, base_index, num_triangles });
    }
    let ds = r.take(1)?[0];
    if ds != 2 { return Err(format!("index data size {ds} unsupported")) }
    if r.i32()? != 2 { return Err("bad index element size".into()) }
    let ni = r.count(10_000_000, "index")?;
    let ib = r.take(ni * 2)?;
    let indices: Vec<u16> = ib.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let na = r.count(4096, "active bone")?;
    r.take(na * 2)?;
    let nc = r.count(64, "chunk")?;
    let mut chunks = Vec::new();
    for _ in 0..nc {
        r.take(2)?;
        let base_vertex = r.i32()? as u32;
        let nbm = r.count(4096, "bone map")?;
        let bm = r.take(nbm * 2)?;
        let bone_map = bm.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        r.take(12)?; // rigid / soft / max influences
        if r.count(0, "cloth mapping")? != 0 { return Err("cloth data unsupported".into()) }
        let pv = r.count(1_000_000, "cloth verts")?; r.take(pv * 12)?;
        let pn = r.count(1_000_000, "cloth normals")?; r.take(pn * 12)?;
        r.take(4)?;
        chunks.push(Chunk { base_vertex, bone_map });
    }
    r.i32()?; // legacy size
    let nverts = r.count(1_000_000, "vertex")?;
    let nrb = r.count(4096, "required bone")?; r.take(nrb * 2)?;
    let nimp = r.count(1_000_000, "import map")?; r.take(nimp * 4)?; r.i32()?;
    r.i32()?; // tex coords (LOD)
    r.take(2)?; // vertex buffer strip flags
    if r.i32()? != 1 { return Err("only one UV set supported".into()) }
    if r.i32()? != 0 { return Err("full precision UVs unsupported".into()) }
    if r.i32()? != 1 { return Err("expected 8 bone influences".into()) }
    r.take(24)?; // mesh extension, origin
    if r.i32()? != 40 { return Err("vertex stride is not 40".into()) }
    if r.count(1_000_000, "vertex")? != nverts { return Err("vertex count mismatch".into()) }
    let vb = r.take(40 * nverts)?;
    let mut vertices = Vec::with_capacity(nverts);
    for v in vb.chunks_exact(40) {
        let fl = |o: usize| f32::from_le_bytes(v[o..o + 4].try_into().unwrap());
        let h = |o: usize| half(u16::from_le_bytes([v[o], v[o + 1]]));
        vertices.push(Vertex {
            pos: [fl(24), fl(28), fl(32)], uv: [h(36), h(38)],
            bones: v[8..16].try_into().unwrap(), weights: v[16..24].try_into().unwrap(),
        });
    }
    if indices.iter().any(|&i| i as usize >= nverts) { return Err("index out of range".into()) }
    Ok(SkeletalMesh {
        bounds_origin: [f[0], f[1], f[2]], bounds_extent: [f[3], f[4], f[5]],
        materials, bones, sections, chunks, indices, vertices,
    })
}

impl SkeletalMesh {
    /// JSON for local tooling: bones (parent, reference pose), vertices, indices, chunk bone maps.
    pub fn to_json(&self) -> String {
        use std::fmt::Write;
        let mut s = String::from("{\"bones\":[");
        for (i, b) in self.bones.iter().enumerate() {
            if i > 0 { s.push(','); }
            let _ = write!(s, "{{\"name\":\"{}\",\"parent\":{},\"rot\":{:?},\"pos\":{:?},\"scale\":{:?}}}", b.name, b.parent, b.rotation, b.translation, b.scale);
        }
        s.push_str("],\"vertices\":[");
        for (i, v) in self.vertices.iter().enumerate() {
            if i > 0 { s.push(','); }
            let _ = write!(s, "[{},{},{},{:?},{:?}]", v.pos[0], v.pos[1], v.pos[2], v.bones, v.weights);
        }
        s.push_str("],\"indices\":[");
        s.push_str(&self.indices.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","));
        s.push_str("],\"chunks\":[");
        for (i, c) in self.chunks.iter().enumerate() {
            if i > 0 { s.push(','); }
            let _ = write!(s, "{{\"base\":{},\"bone_map\":{:?}}}", c.base_vertex, c.bone_map);
        }
        s.push_str("]}");
        s
    }

    /// Texture file name expected next to the OBJ for a material slot: `skin_m` -> `skin_dif.png`.
    pub fn texture_name(&self, material: usize) -> Option<String> {
        let n = self.materials.get(material)?.strip_prefix("import:")?;
        Some(format!("{}_dif.png", n.strip_suffix("_m").unwrap_or(n)))
    }

    /// Material library for `to_obj`: one material per used slot, diffuse (and alpha) from the PNG.
    pub fn to_mtl(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        for (i, _) in self.materials.iter().enumerate() {
            let Some(tex) = self.texture_name(i) else { continue };
            let _ = writeln!(s, "newmtl material{i}\nKd 1 1 1\nmap_Kd {tex}");
            if tex.starts_with("hair") { let _ = writeln!(s, "map_d {tex}"); }
            let _ = writeln!(s);
        }
        s
    }

    /// Wavefront OBJ text (one group per section). For local viewing only. `mtl` names the library file.
    pub fn to_obj(&self, mtl: &str) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        let _ = writeln!(s, "mtllib {mtl}");
        for v in &self.vertices { let _ = writeln!(s, "v {} {} {}", v.pos[0], v.pos[1], v.pos[2]); }
        for v in &self.vertices { let _ = writeln!(s, "vt {} {}", v.uv[0], 1.0 - v.uv[1]); }
        for (i, sec) in self.sections.iter().enumerate() {
            let _ = writeln!(s, "g section{}_material{}\nusemtl material{}", i, sec.material, sec.material);
            for t in 0..sec.num_triangles as usize {
                let b = sec.base_index as usize + t * 3;
                let (a, c, d) = (self.indices[b] as usize + 1, self.indices[b + 1] as usize + 1, self.indices[b + 2] as usize + 1);
                let _ = writeln!(s, "f {a}/{a} {c}/{c} {d}/{d}");
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::half;
    #[test]
    fn half_floats() {
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0xc000), -2.0);
        assert_eq!(half(0x0000), 0.0);
        assert!((half(0x3555) - 0.33325).abs() < 1e-4);
    }
}
