//! Blueprint class reader (early UE4, file version 482): lists the visual components a class
//! contributes (native overrides on the class default object plus Simple Construction Script
//! components) with their meshes and relative transforms. Inheritance between Blueprints is not
//! followed here; `super_name` tells which parent class to look at.

use crate::props::{read_tags, rotator, vector, Tag};
use crate::uasset::Package;

#[derive(Debug, Clone)]
pub struct Component {
    pub name: String,
    pub class: String,
    /// Full object path of the mesh, e.g. `/Game/Objects/Meshes/bed.bed`.
    pub mesh: Option<String>,
    pub location: [f32; 3],
    /// Pitch, yaw, roll in degrees.
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    /// Name of the parent component, `None` when attached to the class root.
    pub parent: Option<String>,
    /// `true` for components that come from the class default object (native components).
    pub native: bool,
    /// `Mobility` is `Movable` on this component.
    pub movable: bool,
}

#[derive(Debug)]
pub struct Blueprint { pub class_name: String, pub super_name: String, pub components: Vec<Component> }

pub(crate) fn obj_ref(tags: &[Tag], d: &[u8], name: &str) -> Option<i32> {
    let t = tags.iter().find(|t| t.name == name && t.ty == "ObjectProperty" && t.end - t.start == 4)?;
    Some(i32::from_le_bytes(d[t.start..t.end].try_into().unwrap()))
}

pub fn parse(file: &[u8], pkg: &Package) -> Result<Blueprint, String> {
    let class_idx = pkg.exports.iter().position(|e| pkg.object(e.class_index).ends_with("BlueprintGeneratedClass")).ok_or("not a Blueprint class")?;
    let class = &pkg.exports[class_idx];
    let class_name = pkg.name(class.object_name);
    let super_name = pkg.object(class.super_index);

    // component template export index -> parent name, from the SCS nodes
    let mut parents = std::collections::HashMap::new();
    for (i, e) in pkg.exports.iter().enumerate() {
        if !pkg.object(e.class_index).ends_with("SCS_Node") { continue }
        let Some(d) = pkg.export_data(file, i) else { continue };
        let (tags, _) = read_tags(d, pkg);
        let Some(tpl) = obj_ref(&tags, d, "ComponentTemplate") else { continue };
        let parent = tags.iter().find(|t| t.name == "ParentComponentOrVariableName").map(|t| crate::props::describe(t, d, pkg));
        parents.insert(tpl, parent);
    }

    let mut components = Vec::new();
    for (i, e) in pkg.exports.iter().enumerate() {
        let cls = pkg.object(e.class_index);
        if !cls.ends_with("Component") { continue }
        let name = pkg.name(e.object_name);
        let outer_is_cdo = e.outer_index > 0 && pkg.name(pkg.exports[(e.outer_index - 1) as usize].object_name).starts_with("Default__");
        let is_scs = name.ends_with("_GEN_VARIABLE");
        if !outer_is_cdo && !is_scs { continue }
        let Some(d) = pkg.export_data(file, i) else { continue };
        let (tags, _) = read_tags(d, pkg);
        let mesh = obj_ref(&tags, d, "StaticMesh").filter(|&r| r != 0).map(|r| pkg.object_path(r));
        let parent = parents.get(&(i as i32 + 1)).cloned().flatten().filter(|p| p != "None");
        components.push(Component {
            name: name.trim_end_matches("_GEN_VARIABLE").to_string(),
            class: cls.trim_start_matches("import:").to_string(),
            mesh,
            location: vector(&tags, d, "RelativeLocation").unwrap_or([0.0; 3]),
            rotation: rotator(&tags, d, "RelativeRotation").unwrap_or([0.0; 3]),
            scale: vector(&tags, d, "RelativeScale3D").unwrap_or([1.0; 3]),
            parent,
            native: outer_is_cdo,
            movable: tags.iter().any(|t| t.name == "Mobility" && crate::props::describe(t, d, pkg).contains("Movable")),
        });
    }
    Ok(Blueprint { class_name, super_name, components })
}
