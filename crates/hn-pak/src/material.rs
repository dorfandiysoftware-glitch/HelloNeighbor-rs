//! Finds the diffuse texture of a material from the player's own pak.
//!
//! Materials of this game are mostly `MaterialInstanceConstant`s of a few parent materials. An instance
//! stores `TextureParameterValues` (array of structs: ParameterName, ParameterValue = texture reference).
//! The diffuse texture is the parameter whose name says so; if the names do not help, texture file names
//! are used (`*_dif`, `*_diff`, `*albedo*`, ...), and finally the parent material is searched.

use std::collections::HashMap;
use std::io::{Read, Seek};

use crate::props::read_tags;
use crate::uasset::Package;
use crate::Pak;

/// Maps an object path such as `/Game/objects/textures/a.a` to the pak entry name, if present.
pub fn asset_file<'a>(index: &'a HashMap<String, String>, path: &str) -> Option<&'a String> {
    let stem = path.split('.').next().unwrap_or("");
    let key = if let Some(s) = stem.strip_prefix("/Game/").or_else(|| stem.strip_prefix("/game/")) {
        format!("helloneighborreborn/content/{s}.uasset")
    } else if let Some(s) = stem.strip_prefix("/Engine/") {
        format!("engine/content/{s}.uasset")
    } else {
        return None;
    };
    index.get(&key.to_lowercase())
}

fn is_diffuse_name(n: &str) -> bool {
    let n = n.to_lowercase();
    let bad = ["norm", "rough", "met", "mask", "spec", "emis", "_ao", "height", "opac"];
    if bad.iter().any(|b| n.contains(b)) { return false }
    ["dif", "albedo", "basecolor", "base_color", "color", "colour", "_d."].iter().any(|g| n.contains(g))
}

/// `(parameter name, texture path)` pairs of a material instance (empty for plain materials).
pub fn texture_params(file: &[u8], pkg: &Package) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for i in 0..pkg.exports.len() {
        if !pkg.object(pkg.exports[i].class_index).ends_with("MaterialInstanceConstant") { continue }
        let Some(ed) = pkg.export_data(file, i) else { continue };
        let (tags, _) = read_tags(ed, pkg);
        for t in tags.iter().filter(|t| t.name == "TextureParameterValues") {
            let v = &ed[t.start..t.end];
            if v.len() < 4 { continue }
            let count = i32::from_le_bytes(v[0..4].try_into().unwrap()).clamp(0, 64);
            let mut p = 4usize;
            for _ in 0..count {
                let (etags, _) = read_tags(&v[p..], pkg);
                let Some(last) = etags.last() else { break };
                let mut name = String::new();
                let mut tex = String::new();
                for et in &etags {
                    let b = &v[p + et.start..p + et.end];
                    if et.name == "ParameterName" { name = crate::props::describe(et, &v[p..], pkg); }
                    if et.name == "ParameterValue" && b.len() == 4 { tex = pkg.object_path(i32::from_le_bytes(b.try_into().unwrap())); }
                }
                if !tex.is_empty() && tex != "None" { out.push((name, tex)); }
                p += last.end + 8; // the terminating `None` name
            }
        }
    }
    out
}

/// Every texture the package imports, in import order.
pub fn texture_imports(pkg: &Package) -> Vec<String> {
    pkg.imports.iter().enumerate().filter(|(_, im)| pkg.name(im.class_name).starts_with("Texture"))
        .map(|(k, _)| pkg.object_path(-(k as i32) - 1)).collect()
}

fn parent_path(file: &[u8], pkg: &Package) -> Option<String> {
    for i in 0..pkg.exports.len() {
        if !pkg.object(pkg.exports[i].class_index).ends_with("MaterialInstanceConstant") { continue }
        let ed = pkg.export_data(file, i)?;
        let (tags, _) = read_tags(ed, pkg);
        let t = tags.iter().find(|t| t.name == "Parent")?;
        let b = &ed[t.start..t.end];
        if b.len() == 4 { return Some(pkg.object_path(i32::from_le_bytes(b.try_into().unwrap()))); }
    }
    None
}

/// Texture path (object path) used as the diffuse/base colour of `material`, or `None`.
pub fn diffuse_texture<R: Read + Seek>(pak: &mut Pak<R>, index: &HashMap<String, String>, material: &str) -> Option<String> {
    diffuse_inner(pak, index, material, 0)
}

fn diffuse_inner<R: Read + Seek>(pak: &mut Pak<R>, index: &HashMap<String, String>, material: &str, depth: u32) -> Option<String> {
    if depth > 3 { return None }
    let name = asset_file(index, material)?.clone();
    let d = pak.read(&name).ok()?;
    let pkg = Package::parse(&d).ok()?;
    let params = texture_params(&d, &pkg);
    let leaf = |p: &str| p.rsplit('.').next().unwrap_or(p).to_string();
    // 1. a parameter whose name says diffuse, 2. a parameter whose texture name says so
    if let Some((_, t)) = params.iter().find(|(n, _)| is_diffuse_name(n)) { return Some(t.clone()) }
    if let Some((_, t)) = params.iter().find(|(_, t)| is_diffuse_name(&leaf(t))) { return Some(t.clone()) }
    let imports = texture_imports(&pkg);
    if let Some(t) = imports.iter().find(|t| is_diffuse_name(&leaf(t))) { return Some(t.clone()) }
    if let Some(parent) = parent_path(&d, &pkg) {
        if let Some(t) = diffuse_inner(pak, index, &parent, depth + 1) { return Some(t) }
    }
    // last resort: the first texture that is not obviously a normal/roughness/metal map
    imports.into_iter().find(|t| { let l = leaf(t).to_lowercase(); !["norm", "rough", "met", "mask", "spec", "emis"].iter().any(|b| l.contains(b)) })
}

fn linear(b: &[u8]) -> Option<[f32; 3]> {
    if b.len() < 12 { return None }
    let f = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    Some([f(0), f(4), f(8)])
}

/// `(parameter name, colour)` pairs of a material instance (`VectorParameterValues`).
pub fn vector_params(file: &[u8], pkg: &Package) -> Vec<(String, [f32; 3])> {
    let mut out = Vec::new();
    for i in 0..pkg.exports.len() {
        if !pkg.object(pkg.exports[i].class_index).ends_with("MaterialInstanceConstant") { continue }
        let Some(ed) = pkg.export_data(file, i) else { continue };
        let (tags, _) = read_tags(ed, pkg);
        for t in tags.iter().filter(|t| t.name == "VectorParameterValues") {
            let v = &ed[t.start..t.end];
            if v.len() < 4 { continue }
            let count = i32::from_le_bytes(v[0..4].try_into().unwrap()).clamp(0, 64);
            let mut p = 4usize;
            for _ in 0..count {
                let (etags, _) = read_tags(&v[p..], pkg);
                let Some(last) = etags.last() else { break };
                let mut name = String::new();
                let mut col = None;
                for et in &etags {
                    if et.name == "ParameterName" { name = crate::props::describe(et, &v[p..], pkg); }
                    if et.name == "ParameterValue" { col = linear(&v[p + et.start..p + et.end]); }
                }
                if let Some(c) = col { out.push((name, c)); }
                p += last.end + 8;
            }
        }
    }
    out
}

/// First constant colour expression of a plain material.
fn constant_color(file: &[u8], pkg: &Package) -> Option<[f32; 3]> {
    for i in 0..pkg.exports.len() {
        let cls = pkg.object(pkg.exports[i].class_index);
        if !(cls.ends_with("MaterialExpressionConstant3Vector") || cls.ends_with("MaterialExpressionConstant4Vector")) { continue }
        let ed = pkg.export_data(file, i)?;
        let (tags, _) = read_tags(ed, pkg);
        if let Some(t) = tags.iter().find(|t| t.name == "Constant") { if let Some(c) = linear(&ed[t.start..t.end]) { return Some(c) } }
    }
    None
}

/// Flat colour (linear RGB) of a material without a usable diffuse texture, if the material stores one.
pub fn base_color<R: Read + Seek>(pak: &mut Pak<R>, index: &HashMap<String, String>, material: &str) -> Option<[f32; 3]> {
    color_inner(pak, index, material, 0)
}

fn color_inner<R: Read + Seek>(pak: &mut Pak<R>, index: &HashMap<String, String>, material: &str, depth: u32) -> Option<[f32; 3]> {
    if depth > 3 { return None }
    let name = asset_file(index, material)?.clone();
    let d = pak.read(&name).ok()?;
    let pkg = Package::parse(&d).ok()?;
    let v = vector_params(&d, &pkg);
    let pick = v.iter().find(|(n, _)| { let n = n.to_lowercase(); ["color", "colour", "diff", "base", "tint"].iter().any(|g| n.contains(g)) }).or(v.first());
    if let Some((_, c)) = pick { return Some(*c) }
    if let Some(c) = constant_color(&d, &pkg) { return Some(c) }
    let parent = parent_path(&d, &pkg)?;
    color_inner(pak, index, &parent, depth + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert!(is_diffuse_name("sink_dif"));
        assert!(is_diffuse_name("BaseColor"));
        assert!(!is_diffuse_name("sink_norm"));
        assert!(!is_diffuse_name("bed_rough"));
    }
    #[test]
    fn paths() {
        let mut m = HashMap::new();
        m.insert("helloneighborreborn/content/objects/textures/a.uasset".to_string(), "X".to_string());
        assert_eq!(asset_file(&m, "/Game/Objects/Textures/a.a").map(String::as_str), Some("X"));
        assert!(asset_file(&m, "/Script/Engine.Foo").is_none());
    }
}
