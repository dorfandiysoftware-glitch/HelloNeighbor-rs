//! Landscape (terrain) reader: builds a triangle mesh from the heightmap of every LandscapeComponent.
//!
//! Format notes (UE4): a component covers `ComponentSizeQuads + 1` vertices per side starting at
//! (`SectionBaseX`, `SectionBaseY`) quads; its heights live in a shared heightmap texture where
//! `HeightmapScaleBias.zw` is the component's offset in UV (so texel = zw * size + vertex index) and
//! a height is `(R << 8 | G)`, 32768 being zero, one unit = 1/128 of the Z scale of the landscape actor.
//! Unverified here: single subsection only, no holes (visibility mask), no layer weights.

use std::collections::HashMap;

use crate::props::{read_tags, vector};
use crate::scene::Xf;
use crate::uasset::Package;

#[derive(Debug, Default)]
pub struct Terrain {
    /// Unreal world space, centimetres.
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub notes: Vec<String>,
}

fn obj_ref(tags: &[crate::props::Tag], d: &[u8], name: &str) -> Option<i32> { crate::blueprint::obj_ref(tags, d, name) }
fn int(tags: &[crate::props::Tag], d: &[u8], name: &str, default: i32) -> i32 {
    tags.iter().find(|t| t.name == name && t.ty == "IntProperty" && t.end - t.start == 4).map(|t| i32::from_le_bytes(d[t.start..t.end].try_into().unwrap())).unwrap_or(default)
}

pub fn build(file: &[u8], pkg: &Package) -> Result<Terrain, String> {
    let actor = pkg.exports.iter().position(|e| pkg.object(e.class_index) == "import:Landscape").ok_or("no Landscape actor")?;
    let ad = pkg.export_data(file, actor).ok_or("landscape has no data")?;
    let (atags, _) = read_tags(ad, pkg);
    let root = obj_ref(&atags, ad, "RootComponent").filter(|&r| r > 0).ok_or("landscape has no root component")?;
    let rd = pkg.export_data(file, (root - 1) as usize).ok_or("root has no data")?;
    let (rtags, _) = read_tags(rd, pkg);
    let xf = Xf {
        loc: vector(&rtags, rd, "RelativeLocation").unwrap_or([0.0; 3]),
        rot: crate::props::rotator(&rtags, rd, "RelativeRotation").unwrap_or([0.0; 3]),
        scale: vector(&rtags, rd, "RelativeScale3D").unwrap_or([1.0; 3]),
    };
    let mut t = Terrain::default();
    t.notes.push(format!("landscape root: location {:?} rotation {:?} scale {:?}", xf.loc, xf.rot, xf.scale));

    let mut textures: HashMap<i32, crate::texture::Texture> = HashMap::new();
    let mut components = 0;
    for (ci, ce) in pkg.exports.iter().enumerate() {
        if pkg.object(ce.class_index) != "import:LandscapeComponent" { continue }
        let Some(cd) = pkg.export_data(file, ci) else { continue };
        let (tags, _) = read_tags(cd, pkg);
        let (bx, by) = (int(&tags, cd, "SectionBaseX", 0), int(&tags, cd, "SectionBaseY", 0));
        let quads = int(&tags, cd, "ComponentSizeQuads", 63);
        let subs = int(&tags, cd, "NumSubsections", 1);
        if subs != 1 { return Err(format!("NumSubsections {subs} unsupported")) }
        let tex_ref = obj_ref(&tags, cd, "HeightmapTexture").filter(|&r| r > 0).ok_or("component has no heightmap")?;
        let bias = tags.iter().find(|t| t.name == "HeightmapScaleBias").ok_or("no HeightmapScaleBias")?;
        let bv = &cd[bias.start..bias.end];
        if bv.len() < 16 { return Err("HeightmapScaleBias too short".into()) }
        let f = |i: usize| f32::from_le_bytes(bv[i * 4..i * 4 + 4].try_into().unwrap());
        if !textures.contains_key(&tex_ref) {
            let tx = crate::texture::parse(file, pkg, (tex_ref - 1) as usize).map_err(|e| format!("heightmap texture: {e}"))?;
            t.notes.push(format!("heightmap {}x{} {}", tx.width, tx.height, tx.format));
            textures.insert(tex_ref, tx);
        }
        let tx = &textures[&tex_ref];
        let (w, h) = (tx.width as usize, tx.height as usize);
        let (ox, oy) = ((f(2) * w as f32).round() as usize, (f(3) * h as f32).round() as usize);
        let n = quads as usize + 1;
        if ox + n > w || oy + n > h { return Err(format!("component at ({bx},{by}) reads outside the heightmap (offset {ox},{oy})")) }
        let base = t.positions.len() as u32;
        for y in 0..n {
            for x in 0..n {
                let px = &tx.rgba[((oy + y) * w + ox + x) * 4..][..4];
                let height = ((px[0] as u32) << 8 | px[1] as u32) as f32;
                let z = (height - 32768.0) / 128.0;
                t.positions.push(xf.apply([(bx + x as i32) as f32, (by + y as i32) as f32, z]));
                t.uvs.push([(bx as f32 + x as f32) / 512.0, (by as f32 + y as f32) / 512.0]);
            }
        }
        for y in 0..n - 1 {
            for x in 0..n - 1 {
                let a = base + (y * n + x) as u32;
                let b = a + 1;
                let c = a + n as u32;
                let d = c + 1;
                t.indices.extend([a, c, b, b, c, d]);
            }
        }
        components += 1;
    }
    t.notes.push(format!("components: {components}"));
    if components == 0 { return Err("no landscape components".into()) }
    Ok(t)
}

#[cfg(test)]
mod tests {
    #[test]
    fn height_encoding() {
        // 32768 is zero; one step is 1/128 unit
        let h = (0x80u32 << 8 | 0x00) as f32;
        assert_eq!((h - 32768.0) / 128.0, 0.0);
        let h = (0x80u32 << 8 | 0x80) as f32;
        assert_eq!((h - 32768.0) / 128.0, 1.0);
    }
}
