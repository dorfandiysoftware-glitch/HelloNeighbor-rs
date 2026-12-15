//! Assembles a level (`.umap`) into placed static meshes: every actor's root component gives the
//! actor transform, Blueprint classes contribute their components (meshes + local transforms),
//! and per-instance overrides from the map win. Unverified approximations: parent chains inside a
//! Blueprint are followed by component name; inheritance from parent Blueprints is not followed;
//! only exact `StaticMeshComponent`s are placed (no foliage instances, no landscape).

use std::collections::HashMap;

use crate::blueprint::{self, obj_ref};
use crate::props::{read_tags, rotator, vector};
use crate::uasset::Package;

/// Scale, then rotation (UE pitch/yaw/roll, degrees), then translation.
#[derive(Clone, Copy, Debug)]
pub struct Xf { pub loc: [f32; 3], pub rot: [f32; 3], pub scale: [f32; 3] }

impl Xf {
    pub const ID: Xf = Xf { loc: [0.0; 3], rot: [0.0; 3], scale: [1.0; 3] };
    fn axes(&self) -> [[f32; 3]; 3] {
        let [p, y, r] = self.rot.map(f32::to_radians);
        let (sp, cp, sy, cy, sr, cr) = (p.sin(), p.cos(), y.sin(), y.cos(), r.sin(), r.cos());
        [[cp * cy, cp * sy, sp],
         [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp],
         [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp]]
    }
    /// Rotation only (for normals).
    pub fn rotate(&self, v: [f32; 3]) -> [f32; 3] {
        let a = self.axes();
        let mut o = [0.0; 3];
        for i in 0..3 { for k in 0..3 { o[k] += v[i] * a[i][k]; } }
        o
    }
    pub fn apply(&self, v: [f32; 3]) -> [f32; 3] {
        let a = self.axes();
        let s = [v[0] * self.scale[0], v[1] * self.scale[1], v[2] * self.scale[2]];
        let mut o = self.loc;
        for i in 0..3 { for k in 0..3 { o[k] += s[i] * a[i][k]; } }
        o
    }
}

#[derive(Debug)]
pub struct Placed { pub item: bool, pub interactive: bool, pub part: bool, pub dynamic: bool, pub actor: String, pub class: String, pub component: String, pub mesh: String, pub xf: Xf, pub parent_chain: Vec<Xf> }

impl Placed {
    /// Full transform applied from the innermost component outwards.
    pub fn world(&self, mut p: [f32; 3]) -> [f32; 3] {
        p = self.xf.apply(p);
        for x in &self.parent_chain { p = x.apply(p); }
        p
    }
    pub fn world_dir(&self, mut d: [f32; 3]) -> [f32; 3] {
        d = self.xf.rotate(d);
        for x in &self.parent_chain { d = x.rotate(d); }
        d
    }
    /// Group used by the viewers: `cutscene`, `parts`, `items`, `interactive` or `static`.
    pub fn category(&self) -> &'static str {
        if self.dynamic { "cutscene" } else if self.part { "parts" } else if self.item { "items" } else if self.interactive { "interactive" } else { "static" }
    }
    pub fn location(&self) -> [f32; 3] { self.world([0.0; 3]) }
}

struct Local { mesh: Option<String>, xf: Xf, parent: Option<String>, movable: bool }

fn is_movable(tags: &[crate::props::Tag], d: &[u8], pkg: &Package) -> bool {
    tags.iter().any(|t| t.name == "Mobility" && crate::props::describe(t, d, pkg).contains("Movable"))
}

fn xf_of(tags: &[crate::props::Tag], d: &[u8], base: Xf) -> Xf {
    Xf {
        loc: vector(tags, d, "RelativeLocation").unwrap_or(base.loc),
        rot: rotator(tags, d, "RelativeRotation").unwrap_or(base.rot),
        scale: vector(tags, d, "RelativeScale3D").unwrap_or(base.scale),
    }
}

/// `blueprints`: class name (e.g. `BP_Door_C`) -> parsed Blueprint.
pub fn place(file: &[u8], pkg: &Package, blueprints: &HashMap<String, blueprint::Blueprint>) -> Vec<Placed> {
    let mut out = Vec::new();
    for (ai, ae) in pkg.exports.iter().enumerate() {
        let Some(ad) = pkg.export_data(file, ai) else { continue };
        let (atags, _) = read_tags(ad, pkg);
        let Some(root) = obj_ref(&atags, ad, "RootComponent").filter(|&r| r > 0) else { continue };
        let root_i = (root - 1) as usize;
        let actor = pkg.name(ae.object_name);
        let class = pkg.object(ae.class_index).trim_start_matches("import:").to_string();
        let root_name = pkg.name(pkg.exports[root_i].object_name);
        let Some(rd) = pkg.export_data(file, root_i) else { continue };
        let (rtags, _) = read_tags(rd, pkg);
        let t_root = xf_of(&rtags, rd, Xf::ID);
        let root_movable = is_movable(&rtags, rd, pkg);

        // Components of this actor as stored in the map.
        let mut map_comps: HashMap<String, (Option<String>, Option<Xf>, bool)> = HashMap::new();
        for (ci, ce) in pkg.exports.iter().enumerate() {
            if ce.outer_index != ai as i32 + 1 || pkg.object(ce.class_index) != "import:StaticMeshComponent" { continue }
            let Some(cd) = pkg.export_data(file, ci) else { continue };
            let (ct, _) = read_tags(cd, pkg);
            let mesh = obj_ref(&ct, cd, "StaticMesh").filter(|&r| r != 0).map(|r| pkg.object_path(r));
            let has_xf = ["RelativeLocation", "RelativeRotation", "RelativeScale3D"].iter().any(|n| ct.iter().any(|t| t.name == *n));
            map_comps.insert(pkg.name(ce.object_name), (mesh, has_xf.then(|| xf_of(&ct, cd, Xf::ID)), is_movable(&ct, cd, pkg)));
        }

        let mut locals: Vec<(String, Local)> = Vec::new();
        let item = blueprints.get(&class).map_or(false, |b| b.is_item());
        let interactive = blueprints.get(&class).map_or(false, |b| b.is_interactive());
        if let Some(bp) = blueprints.get(&class) {
            for c in &bp.components {
                if c.class != "StaticMeshComponent" { continue }
                let ov = map_comps.get(&c.name);
                let mesh = ov.and_then(|o| o.0.clone()).or_else(|| c.mesh.clone());
                let base = Xf { loc: c.location, rot: c.rotation, scale: c.scale };
                let xf = if c.name == root_name { Xf::ID } else { ov.and_then(|o| o.1).unwrap_or(base) };
                locals.push((c.name.clone(), Local { mesh, xf, parent: c.parent.clone(), movable: c.movable || ov.map_or(false, |o| o.2) }));
            }
        } else {
            for (n, (mesh, xf, mv)) in &map_comps {
                locals.push((n.clone(), Local { mesh: mesh.clone(), xf: if *n == root_name { Xf::ID } else { xf.unwrap_or(Xf::ID) }, parent: None, movable: *mv }));
            }
        }
        let byname: HashMap<&str, &Local> = locals.iter().map(|(n, l)| (n.as_str(), l)).collect();
        for (name, l) in &locals {
            let Some(mesh) = &l.mesh else { continue };
            let mut chain = Vec::new();
            let mut p = l.parent.as_deref();
            let mut depth = 0;
            while let Some(pn) = p {
                if pn == name || pn == root_name || depth > 8 { break }
                let Some(pl) = byname.get(pn) else { break };
                chain.push(pl.xf);
                p = pl.parent.as_deref();
                depth += 1;
            }
            chain.push(t_root);
            out.push(Placed { item, interactive, part: blueprint::is_part_name(name), dynamic: root_movable || l.movable, actor: actor.clone(), class: class.clone(), component: name.clone(), mesh: mesh.clone(), xf: l.xf, parent_chain: chain });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: [f32; 3], b: [f32; 3]) -> bool { (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4) }
    #[test]
    fn yaw_90_turns_x_into_y() {
        let x = Xf { loc: [10.0, 0.0, 0.0], rot: [0.0, 90.0, 0.0], scale: [1.0; 3] };
        assert!(close(x.apply([1.0, 0.0, 0.0]), [10.0, 1.0, 0.0]));
    }
    #[test]
    fn pitch_up_lifts_x() {
        let x = Xf { loc: [0.0; 3], rot: [90.0, 0.0, 0.0], scale: [1.0; 3] };
        assert!(close(x.apply([1.0, 0.0, 0.0]), [0.0, 0.0, 1.0]));
    }
    #[test]
    fn scale_then_move() {
        let x = Xf { loc: [1.0, 2.0, 3.0], rot: [0.0; 3], scale: [2.0, 2.0, 2.0] };
        assert!(close(x.apply([1.0, 1.0, 1.0]), [3.0, 4.0, 5.0]));
    }
}

/// Root transform of every actor whose class name contains `filter` (e.g. `BP_Sosed`, `PlayerStart`).
pub fn actor_transforms(file: &[u8], pkg: &Package, filter: &str) -> Vec<(String, Xf)> {
    let mut out = Vec::new();
    for (ai, ae) in pkg.exports.iter().enumerate() {
        if !pkg.object(ae.class_index).contains(filter) { continue }
        let Some(ad) = pkg.export_data(file, ai) else { continue };
        let (atags, _) = read_tags(ad, pkg);
        let Some(root) = obj_ref(&atags, ad, "RootComponent").filter(|&r| r > 0) else { continue };
        let Some(rd) = pkg.export_data(file, (root - 1) as usize) else { continue };
        let (rtags, _) = read_tags(rd, pkg);
        out.push((pkg.name(ae.object_name), xf_of(&rtags, rd, Xf::ID)));
    }
    out
}

/// Everything a viewer needs: placed meshes of the main level plus the decoded static meshes.
pub struct Level {
    pub placed: Vec<Placed>,
    /// Mesh path -> decoded mesh (`None` when the mesh is an engine asset or could not be read).
    pub meshes: HashMap<String, Option<crate::stmesh::StaticMesh>>,
    pub player_start: Option<Xf>,
    pub sosed: Option<Xf>,
    pub skipped_heavy: Vec<String>,
    pub terrain: Result<crate::landscape::Terrain, String>,
    /// Material object path -> object path of its diffuse texture (`None` when not found).
    pub material_textures: HashMap<String, Option<String>>,
    /// Decoded diffuse textures (at most 512 px), by texture object path.
    pub textures: HashMap<String, crate::texture::Texture>,
    /// Human readable problems met while resolving materials (for the console).
    pub material_notes: Vec<String>,
    /// Flat colours (linear RGB) of materials that have no diffuse texture but store a colour.
    pub material_colors: HashMap<String, [f32; 3]>,
    /// Placed meshes that could not be read (path and reason).
    pub failed_meshes: Vec<String>,
    /// Diffuse texture of the terrain material candidates: (texture path, texture).
    pub ground_textures: Vec<(String, crate::texture::Texture)>,
}

fn load_texture<R: std::io::Read + std::io::Seek>(pak: &mut crate::Pak<R>, index: &HashMap<String, String>, path: &str, max: u32) -> Result<crate::texture::Texture, String> {
    let name = crate::material::asset_file(index, path).ok_or_else(|| format!("{path}: not in pak"))?.clone();
    let d = pak.read(&name).map_err(|e| e.to_string())?;
    let pk = Package::parse(&d).map_err(|e| e.to_string())?;
    let i = pk.exports.iter().position(|e| pk.object(e.class_index).ends_with("Texture2D")).ok_or("no Texture2D export")?;
    Ok(crate::texture::parse(&d, &pk, i).map_err(|e| format!("{path}: {e}"))?.downscaled(max))
}

pub fn load_level<R: std::io::Read + std::io::Seek>(pak: &mut crate::Pak<R>, map: &str, max_triangles: usize) -> Result<Level, String> {
    let names: Vec<String> = pak.entries.iter().map(|e| e.name.clone()).collect();
    let index: HashMap<String, String> = names.iter().map(|n| (n.to_lowercase(), n.clone())).collect();
    let mut bps = HashMap::new();
    for n in names.iter().filter(|n| n.ends_with(".uasset") && (n.contains("/Objects/") || n.contains("BP_"))) {
        let Ok(d) = pak.read(n) else { continue };
        let Ok(pkg) = Package::parse(&d) else { continue };
        if let Ok(b) = blueprint::parse(&d, &pkg) { bps.insert(b.class_name.clone(), b); }
    }
    let data = pak.read(map).map_err(|e| e.to_string())?;
    let pkg = Package::parse(&data).map_err(|e| e.to_string())?;
    let placed = place(&data, &pkg, &bps);
    let mut meshes = HashMap::new();
    let mut skipped_heavy = Vec::new();
    let mut failed_meshes: Vec<String> = Vec::new();
    for pl in &placed {
        if meshes.contains_key(&pl.mesh) { continue }
        let stem = pl.mesh.split('.').next().unwrap_or("");
        let stem = stem.strip_prefix("/Game/").or_else(|| stem.strip_prefix("/game/")).unwrap_or(stem);
        let key = format!("helloneighborreborn/content/{stem}.uasset").to_lowercase();
        let loaded: Result<crate::stmesh::StaticMesh, String> = (|| {
            if pl.mesh.starts_with("/Engine/") { return Err("engine asset (not in this pak)".to_string()) }
            let n = index.get(&key).ok_or_else(|| "not found in pak".to_string())?;
            let d = pak.read(n).map_err(|e| e.to_string())?;
            let pk = Package::parse(&d).map_err(|e| e.to_string())?;
            let i = pk.exports.iter().position(|e| pk.object(e.class_index).ends_with("StaticMesh")).ok_or("no StaticMesh export")?;
            crate::stmesh::parse(&d, &pk, i)
        })();
        let m = match loaded { Ok(m) => Some(m), Err(e) => { failed_meshes.push(format!("{}: {e}", pl.mesh)); None } };
        let m = match m { Some(m) if m.indices.len() / 3 > max_triangles => { skipped_heavy.push(pl.mesh.clone()); None } other => other };
        meshes.insert(pl.mesh.clone(), m);
    }
    // Materials used by the placed meshes -> diffuse textures.
    let mut material_textures = HashMap::new();
    let mut material_notes = Vec::new();
    let mut material_colors: HashMap<String, [f32; 3]> = HashMap::new();
    let mut textures: HashMap<String, crate::texture::Texture> = HashMap::new();
    let mut failed: std::collections::HashSet<String> = Default::default();
    let used: std::collections::BTreeSet<String> = meshes.values().flatten().flat_map(|m| m.materials.iter().cloned()).collect();
    for mat in used {
        if mat == "None" || mat.starts_with("/Engine/") { material_textures.insert(mat, None); continue }
        let Some(tp) = crate::material::diffuse_texture(pak, &index, &mat) else {
            match crate::material::base_color(pak, &index, &mat) {
                Some(c) => { material_colors.insert(mat.clone(), c); }
                None => material_notes.push(format!("{mat}: no texture and no colour found")),
            }
            material_textures.insert(mat, None);
            continue;
        };
        if !textures.contains_key(&tp) && !failed.contains(&tp) {
            match load_texture(pak, &index, &tp, 512) { Ok(t) => { textures.insert(tp.clone(), t); } Err(e) => { material_notes.push(e); failed.insert(tp.clone()); } }
        }
        material_textures.insert(mat, if textures.contains_key(&tp) { Some(tp) } else { None });
    }
    let mut ground_textures = Vec::new();
    for gp in ["/Game/Decors/Landscape/Ground_materials/ground_inst.ground_inst"] {
        if let Some(name) = crate::material::asset_file(&index, gp).cloned() {
            if let Ok(d) = pak.read(&name) {
                if let Ok(pk) = Package::parse(&d) {
                    for (_, tp) in crate::material::texture_params(&d, &pk) {
                        if let Ok(t) = load_texture(pak, &index, &tp, 1024) { ground_textures.push((tp, t)); }
                    }
                }
            }
        }
    }
    Ok(Level {
        material_textures, textures, material_notes, material_colors, failed_meshes, ground_textures,
        placed, meshes, skipped_heavy,
        terrain: crate::landscape::build(&data, &pkg),
        player_start: actor_transforms(&data, &pkg, "PlayerStart").first().map(|x| x.1),
        sosed: actor_transforms(&data, &pkg, "BP_Sosed").first().map(|x| x.1),
    })
}
