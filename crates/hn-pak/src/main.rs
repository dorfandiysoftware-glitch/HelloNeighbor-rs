use hn_pak::Pak;
use std::fs::File;
use std::io::BufReader;
use std::path::{Component, Path, PathBuf};

fn usage() -> ! {
    eprintln!("usage:\n  hn-pak asset-props <file.uasset> [export-name-filter]\n  hn-pak pak-props <file.pak> <name-in-pak> [export-name-filter]\n  hn-pak pak-classes <file.pak> <name-in-pak>\n  hn-pak pak-bps <file.pak>   (all Blueprints as TSV)\n  hn-pak pak-scene <file.pak> <out.obj> [minZ maxZ]   (level assembled into one OBJ)\n  hn-pak pak-natives <file.pak>   (native classes/functions/properties that assets reference)\n  hn-pak pak-bpcode <file.pak>   (functions/variables declared by every Blueprint)\n  hn-pak bp-info <file.uasset>   (Blueprint class components with meshes and relative transforms)\n  hn-pak smesh-info <file.uasset>   |   hn-pak smesh-obj <file.uasset> <out.obj>   (static mesh LOD 0, verified layout only)\n  hn-pak pak-statics <file.pak> <name-in-pak>   (tab separated: actor, actor class, component, mesh path, location, rotation, scale, attach parent)\n  hn-pak anim-info <file.uasset>   |   hn-pak anim-json <file.uasset> <out.json>   (AnimSequence, verified layout only)\n  hn-pak mesh-json <file.uasset> <out.json>   (skeletal mesh data for local tooling)\n  hn-pak tex-png <file.uasset> <out.png>   (Texture2D, DXT1/DXT5, verified layout only)\n  hn-pak mesh-info <file.uasset>   |   hn-pak mesh-obj <file.uasset> <out.obj>   (skeletal mesh, verified layout only)\n  hn-pak pak-locs <file.pak> <name-in-pak> <name-or-class-filter>   (tab separated: name, class, Type, RelativeLocation, RelativeRotation)\n  hn-pak strings <file> <filter> [min-len]   (case-insensitive substring; unique lines)\n  hn-pak asset <file.uasset>\n  hn-pak pak-asset <file.pak> <name-in-pak>\n  hn-pak info <file.pak>\n  hn-pak list <file.pak> [prefix]\n  hn-pak extract <file.pak> <name-in-pak> <output-file>\n  hn-pak extract-all <file.pak> <prefix> <output-dir>");
    std::process::exit(2)
}

/// Joins `name` under `dir`, refusing anything that would leave `dir` (.. or absolute parts).
fn safe_join(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut p = dir.to_path_buf();
    for c in Path::new(name).components() {
        match c {
            Component::Normal(x) => p.push(x),
            _ => return None,
        }
    }
    Some(p)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 2 { usage() }
    fn props(data: &[u8], filter: &str, limit: usize) {
        let p = match hn_pak::uasset::Package::parse(data) { Ok(p) => p, Err(e) => { eprintln!("{e}"); std::process::exit(1) } };
        let f = filter.to_lowercase();
        let mut shown = 0;
        for (i, e) in p.exports.iter().enumerate() {
            let name = p.name(e.object_name);
            if !name.to_lowercase().contains(&f) { continue }
            if shown >= limit { println!("... more matches omitted (use a narrower filter)"); break }
            shown += 1;
            println!("== [{}] {} : {} (outer {})", i, name, p.object(e.class_index), p.object(e.outer_index));
            let Some(d) = p.export_data(data, i) else { println!("   <no data>"); continue };
            let (tags, err) = hn_pak::props::read_tags(d, &p);
            for t in &tags { println!("   {}: {} = {}", t.name, t.ty, hn_pak::props::describe(t, d, &p)); }
            if let Some(er) = err { println!("   (stopped: {er})"); }
        }
    }
    // One line per matching actor: name, class, Type (if any) and world-ish position of its root component.
    fn locs(data: &[u8], filter: &str) {
        let p = match hn_pak::uasset::Package::parse(data) { Ok(p) => p, Err(e) => { eprintln!("{e}"); std::process::exit(1) } };
        let f = filter.to_lowercase();
        let fl = |v: Option<[f32; 3]>| v.map(|v| format!("({:.1}, {:.1}, {:.1})", v[0], v[1], v[2])).unwrap_or_else(|| "(default)".into());
        for (i, e) in p.exports.iter().enumerate() {
            let name = p.name(e.object_name);
            let class = p.object(e.class_index);
            if !(name.to_lowercase().contains(&f) || class.to_lowercase().contains(&f)) { continue }
            let Some(d) = p.export_data(data, i) else { continue };
            let (tags, _) = hn_pak::props::read_tags(d, &p);
            let Some(root) = tags.iter().find(|t| t.name == "RootComponent" && t.ty == "ObjectProperty" && t.end - t.start == 4) else { continue };
            let idx = i32::from_le_bytes(d[root.start..root.end].try_into().unwrap());
            if idx <= 0 { continue }
            let ci = (idx - 1) as usize;
            let Some(cd) = p.export_data(data, ci) else { continue };
            let (ct, _) = hn_pak::props::read_tags(cd, &p);
            let ty = tags.iter().find(|t| t.name == "Type").map(|t| hn_pak::props::describe(t, d, &p)).unwrap_or_default();
            let rot = ct.iter().find(|t| t.name == "RelativeRotation").map(|t| hn_pak::props::describe(t, cd, &p)).unwrap_or_default();
            println!("{}\t{}\t{}\t{}\t{}", name, class, ty, fl(hn_pak::props::vector(&ct, cd, "RelativeLocation")), rot);
        }
    }
    // One line per StaticMeshComponent: owner actor, component, mesh path, relative location/rotation/scale, attach parent.
    fn statics(data: &[u8]) {
        let p = match hn_pak::uasset::Package::parse(data) { Ok(p) => p, Err(e) => { eprintln!("{e}"); std::process::exit(1) } };
        for (i, e) in p.exports.iter().enumerate() {
            if !p.object(e.class_index).ends_with("StaticMeshComponent") { continue }
            let Some(d) = p.export_data(data, i) else { continue };
            let (tags, _) = hn_pak::props::read_tags(d, &p);
            let get = |n: &str| tags.iter().find(|t| t.name == n).map(|t| hn_pak::props::describe(t, d, &p)).unwrap_or_default();
            let obj = |n: &str| tags.iter().find(|t| t.name == n && t.ty == "ObjectProperty" && t.end - t.start == 4)
                .map(|t| p.object_path(i32::from_le_bytes(d[t.start..t.end].try_into().unwrap()))).unwrap_or_default();
            let loc = hn_pak::props::vector(&tags, d, "RelativeLocation").map(|v| format!("({:.1}, {:.1}, {:.1})", v[0], v[1], v[2])).unwrap_or_default();
            let scale = hn_pak::props::vector(&tags, d, "RelativeScale3D").map(|v| format!("({:.3}, {:.3}, {:.3})", v[0], v[1], v[2])).unwrap_or_default();
            let owner = if e.outer_index > 0 { p.name(p.exports[(e.outer_index - 1) as usize].object_name) } else { String::new() };
            let owner_class = if e.outer_index > 0 { p.object(p.exports[(e.outer_index - 1) as usize].class_index) } else { String::new() };
            println!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", owner, owner_class, p.name(e.object_name), obj("StaticMesh"), loc, get("RelativeRotation"), scale, obj("AttachParent"));
        }
    }
    fn classes(data: &[u8]) {
        let p = match hn_pak::uasset::Package::parse(data) { Ok(p) => p, Err(e) => { eprintln!("{e}"); std::process::exit(1) } };
        let mut m: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for e in &p.exports { *m.entry(p.object(e.class_index)).or_default() += 1; }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        println!("exports {} imports {} names {}", p.exports.len(), p.imports.len(), p.names.len());
        for (c, n) in v { println!("{n}\t{c}"); }
    }
    fn show(data: &[u8]) {
        match hn_pak::uasset::Package::parse(data) {
            Err(e) => { eprintln!("{e}"); std::process::exit(1) }
            Ok(p) => {
                println!("legacy {} ue4 {} header {} flags {:#x} names {} imports {} exports {}", p.legacy_version, p.ue4_version, p.total_header_size, p.package_flags, p.names.len(), p.imports.len(), p.exports.len());
                println!("-- exports (name | class | super | size)");
                for e in &p.exports {
                    println!("{} | {} | {} | {}", p.name(e.object_name), p.object(e.class_index), p.object(e.super_index), e.serial_size);
                }
                println!("-- imports (class | name)");
                for i in &p.imports {
                    println!("{} | {}", p.name(i.class_name), p.name(i.object_name));
                }
            }
        }
    }
    let open = |p: &str| -> Pak<BufReader<File>> {
        let f = File::open(p).unwrap_or_else(|e| { eprintln!("{p}: {e}"); std::process::exit(1) });
        Pak::open(BufReader::new(f)).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) })
    };
    match (a[0].as_str(), a.len()) {
        ("asset-props", 2) | ("asset-props", 3) => {
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            props(&d, a.get(2).map(String::as_str).unwrap_or(""), 40);
        }
        ("pak-props", 3) | ("pak-props", 4) => {
            let mut p = open(&a[1]);
            let d = p.read(&a[2]).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            props(&d, a.get(3).map(String::as_str).unwrap_or(""), 40);
        }
        ("pak-locs", 4) => {
            let mut p = open(&a[1]);
            let d = p.read(&a[2]).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            locs(&d, &a[3]);
        }
        ("asset-hex", 4) | ("asset-hex", 5) => {
            // asset-hex <file.uasset> <export> <skip-after-props> [len]: hexdump of export data after its property list.
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            let p = hn_pak::uasset::Package::parse(&d).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let i: usize = a[2].parse().unwrap();
            let ed = p.export_data(&d, i).expect("no data");
            let (tags, _) = hn_pak::props::read_tags(ed, &p);
            let base = tags.last().map(|t| t.end).unwrap_or(0) + 8;
            let skip: usize = a[3].parse().unwrap();
            let len: usize = a.get(4).and_then(|x| x.parse().ok()).unwrap_or(256);
            println!("props end at {} (export size {})", base, ed.len());
            let from = base + skip;
            for (n, ch) in ed[from..(from + len).min(ed.len())].chunks(16).enumerate() {
                println!("{:08x}  {}", from + n * 16, ch.iter().map(|b| format!("{:02x}", b)).collect::<Vec<_>>().join(" "));
            }
        }
        ("mesh-info", 2) | ("mesh-obj", 3) => {
            // mesh-info <file.uasset> | mesh-obj <file.uasset> <out.obj>: skeletal mesh summary / OBJ for local viewing.
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            let p = hn_pak::uasset::Package::parse(&d).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let m = hn_pak::skmesh::parse(&d, &p, 0).unwrap_or_else(|e| { eprintln!("mesh: {e}"); std::process::exit(1) });
            if a[0] == "mesh-obj" {
                let mtl_path = std::path::Path::new(&a[2]).with_extension("mtl");
                let mtl_name = mtl_path.file_name().unwrap().to_string_lossy().to_string();
                std::fs::write(&a[2], m.to_obj(&mtl_name)).unwrap_or_else(|e| { eprintln!("{}: {e}", a[2]); std::process::exit(1) });
                std::fs::write(&mtl_path, m.to_mtl()).unwrap_or_else(|e| { eprintln!("{}: {e}", mtl_path.display()); std::process::exit(1) });
                println!("wrote {} and {} (put the *_dif.png textures next to them)", a[2], mtl_path.display());
            } else {
                println!("vertices {} indices {} bones {} chunks {}", m.vertices.len(), m.indices.len(), m.bones.len(), m.chunks.len());
                println!("bounds origin {:?} extent {:?}", m.bounds_origin, m.bounds_extent);
                for (i, s) in m.sections.iter().enumerate() { println!("section {i}: material {} base {} triangles {}", s.material, s.base_index, s.num_triangles); }
                for (i, x) in m.materials.iter().enumerate() { println!("material {i}: {x}"); }
                for (i, b) in m.bones.iter().take(12).enumerate() { println!("bone {i}: {} parent {}", b.name, b.parent); }
            }
        }
        ("tex-png", 3) => {
            // tex-png <file.uasset> <out.png>: largest mip of a Texture2D as PNG, for local viewing.
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            let p = hn_pak::uasset::Package::parse(&d).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let t = hn_pak::texture::parse(&d, &p, 0).unwrap_or_else(|e| { eprintln!("texture: {e}"); std::process::exit(1) });
            std::fs::write(&a[2], hn_pak::texture::png(t.width, t.height, &t.rgba)).unwrap_or_else(|e| { eprintln!("{}: {e}", a[2]); std::process::exit(1) });
            println!("wrote {} ({}x{}, {})", a[2], t.width, t.height, t.format);
        }
        ("anim-info", 2) | ("anim-json", 3) => {
            // anim-info <file.uasset> | anim-json <file.uasset> <out.json>: AnimSequence summary / key dump for local tooling.
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            let p = hn_pak::uasset::Package::parse(&d).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let an = hn_pak::anim::parse(&d, &p, 0).unwrap_or_else(|e| { eprintln!("anim: {e}"); std::process::exit(1) });
            if a[0] == "anim-json" {
                std::fs::write(&a[2], an.to_json()).unwrap_or_else(|e| { eprintln!("{}: {e}", a[2]); std::process::exit(1) });
                println!("wrote {}", a[2]);
            } else {
                println!("frames {} length {}s tracks {} notifies-bytes {}", an.num_frames, an.length, an.tracks.len(), an.notifies);
                let animated = an.tracks.iter().filter(|t| t.rot.len() > 1 || t.pos.len() > 1).count();
                println!("animated tracks (more than one key): {animated}");
            }
        }
        ("mesh-json", 3) => {
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            let p = hn_pak::uasset::Package::parse(&d).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let m = hn_pak::skmesh::parse(&d, &p, 0).unwrap_or_else(|e| { eprintln!("mesh: {e}"); std::process::exit(1) });
            std::fs::write(&a[2], m.to_json()).unwrap_or_else(|e| { eprintln!("{}: {e}", a[2]); std::process::exit(1) });
            println!("wrote {}", a[2]);
        }
        ("pak-statics", 3) => {
            let mut p = open(&a[1]);
            let d = p.read(&a[2]).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            statics(&d);
        }
        ("smesh-info", 2) | ("smesh-obj", 3) => {
            // smesh-info <file.uasset> | smesh-obj <file.uasset> <out.obj>: static mesh summary / OBJ for local viewing.
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            let p = hn_pak::uasset::Package::parse(&d).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let i = p.exports.iter().position(|e| p.object(e.class_index).ends_with("StaticMesh")).unwrap_or_else(|| { eprintln!("no StaticMesh export"); std::process::exit(1) });
            let m = hn_pak::stmesh::parse(&d, &p, i).unwrap_or_else(|e| { eprintln!("static mesh: {e}"); std::process::exit(1) });
            if a[0] == "smesh-obj" {
                std::fs::write(&a[2], m.to_obj()).unwrap_or_else(|e| { eprintln!("{}: {e}", a[2]); std::process::exit(1) });
                println!("wrote {}", a[2]);
            } else {
                let (lo, hi) = m.bounds();
                println!("vertices {} triangles {} sections {}", m.positions.len(), m.indices.len() / 3, m.sections.len());
                println!("bounds {:?} .. {:?}", lo, hi);
                for (i, s) in m.sections.iter().enumerate() { println!("section {i}: material {} first {} triangles {}", s.material, s.first_index, s.num_triangles); }
            }
        }
        ("pak-bps", 2) => {
            // pak-bps <file.pak>: TSV of every Blueprint class in the pak with its components.
            // Columns: asset, class, super, component, component class, mesh, location, rotation, scale, parent, origin.
            let mut p = open(&a[1]);
            let names: Vec<String> = p.entries.iter().filter(|e| e.name.ends_with(".uasset")).map(|e| e.name.clone()).collect();
            let (mut ok, mut skipped) = (0, 0);
            for n in names {
                let Ok(d) = p.read(&n) else { continue };
                let Ok(pkg) = hn_pak::uasset::Package::parse(&d) else { continue };
                if !pkg.exports.iter().any(|e| pkg.object(e.class_index).ends_with("BlueprintGeneratedClass")) { continue }
                match hn_pak::blueprint::parse(&d, &pkg) {
                    Ok(b) => {
                        ok += 1;
                        for c in &b.components {
                            println!("{n}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{:?}\t{:?}\t{}\t{}\t{}", b.class_name, b.super_name, c.name, c.class, c.mesh.as_deref().unwrap_or("-"), c.location, c.rotation, c.scale, c.parent.as_deref().unwrap_or("root"), if c.native { "native" } else { "scs" }, c.props);
                        }
                    }
                    Err(e) => { skipped += 1; eprintln!("{n}: {e}"); }
                }
            }
            eprintln!("blueprints read: {ok}, failed: {skipped}");
        }
        ("pak-dump", 4) => {
            // pak-dump <pak> <entry suffix, e.g. /Maps/Main.umap> <class,class,...>: nested property dump of matching exports
            let mut p = open(&a[1]);
            let want = a[2].to_lowercase();
            let name = p.entries.iter().find(|e| e.name.to_lowercase().ends_with(&want)).map(|e| e.name.clone()).unwrap_or_else(|| { eprintln!("entry not found"); std::process::exit(1) });
            let d = p.read(&name).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let pkg = hn_pak::uasset::Package::parse(&d).unwrap_or_else(|e| { eprintln!("{e:?}"); std::process::exit(1) });
            let classes: Vec<&str> = a[3].split(',').collect();
            for i in 0..pkg.exports.len() {
                let cls = pkg.object(pkg.exports[i].class_index);
                if !classes.iter().any(|c| cls.ends_with(c)) { continue }
                println!("=== export {} {} {} (outer {})", i + 1, cls, pkg.name(pkg.exports[i].object_name), pkg.object(pkg.exports[i].outer_index));
                if let Some(ed) = pkg.export_data(&d, i) {
                    let mut s = String::new();
                    hn_pak::dump::dump(ed, &pkg, 1, &mut s);
                    print!("{s}");
                }
            }
        }
        ("pak-materials", 2) => {
            // pak-materials <pak>: TSV, one line per material or static mesh package.
            // Material / MaterialInstance*: kind, package, parent (if any), textures it imports, other material imports.
            // StaticMesh: kind, package, materials in slot order (from the `Materials` array when readable).
            let mut p = open(&a[1]);
            let names: Vec<String> = p.entries.iter().filter(|e| e.name.ends_with(".uasset")).map(|e| e.name.clone()).collect();
            let (mut mats, mut meshes) = (0, 0);
            for n in names {
                let Ok(d) = p.read(&n) else { continue };
                let Ok(pkg) = hn_pak::uasset::Package::parse(&d) else { continue };
                let classes: Vec<String> = pkg.exports.iter().map(|e| pkg.object(e.class_index)).collect();
                if let Some(i) = classes.iter().position(|c| c.ends_with("StaticMesh")) {
                    meshes += 1;
                    let mut slots = Vec::new();
                    if let Some(ed) = pkg.export_data(&d, i) {
                        let (tags, _) = hn_pak::props::read_tags(ed, &pkg);
                        for t in tags.iter().filter(|t| t.name == "Materials" || t.name == "StaticMaterials") {
                            let v = &ed[t.start..t.end];
                            if v.len() >= 4 {
                                let c = i32::from_le_bytes(v[0..4].try_into().unwrap()).clamp(0, 64) as usize;
                                if t.size as usize == 4 + 4 * c {
                                    for k in 0..c { slots.push(pkg.object_path(i32::from_le_bytes(v[4 + 4 * k..8 + 4 * k].try_into().unwrap()))); }
                                } else {
                                    slots.push(format!("<{} {} bytes, {} entries>", t.name, t.size, c));
                                }
                            }
                        }
                    }
                    if slots.is_empty() {
                        for (k, im) in pkg.imports.iter().enumerate() {
                            if pkg.name(im.class_name).contains("Material") { slots.push(format!("(import) {}", pkg.object_path(-(k as i32) - 1))); }
                        }
                    }
                    println!("StaticMesh\t{n}\t{}", slots.join(" | "));
                } else if let Some(i) = classes.iter().position(|c| c.contains("Material") && !c.contains("Function") && !c.contains("Collection") && !c.contains("Parameter")) {
                    mats += 1;
                    let mut tex = Vec::new();
                    let mut other = Vec::new();
                    for (k, im) in pkg.imports.iter().enumerate() {
                        let cls = pkg.name(im.class_name);
                        let path = pkg.object_path(-(k as i32) - 1);
                        if cls.starts_with("Texture") { tex.push(path); } else if cls.contains("Material") && !cls.contains("Expression") { other.push(format!("{cls}:{path}")); }
                    }
                    let mut desc = Vec::new();
                    if let Some(ed) = pkg.export_data(&d, i) {
                        let (tags, _) = hn_pak::props::read_tags(ed, &pkg);
                        for t in tags.iter().take(40) { desc.push(format!("{}={}", t.name, hn_pak::props::describe(t, ed, &pkg))); }
                    }
                    println!("Material\t{n}\t{}\ttex: {}\tother: {}\t{}", classes[i], tex.join(" | "), other.join(" | "), desc.join(" "));
                }
            }
            eprintln!("materials: {mats}, static meshes: {meshes}");
        }
        ("pak-scene", 3) | ("pak-scene", 5) => {
            // pak-scene <pak> <out.obj> [minZ maxZ]: whole level as one OBJ (cm -> m, Y mirrored for Blender).
            let mut p = open(&a[1]);
            let (zmin, zmax): (f32, f32) = if a.len() == 5 { (a[3].parse().unwrap(), a[4].parse().unwrap()) } else { (-1e9, 1e9) };
            let names: Vec<String> = p.entries.iter().map(|e| e.name.clone()).collect();
            let index: std::collections::HashMap<String, String> = names.iter().map(|n| (n.to_lowercase(), n.clone())).collect();
            let mut bps = std::collections::HashMap::new();
            for n in names.iter().filter(|n| n.ends_with(".uasset") && n.contains("/Objects/") || n.ends_with(".uasset") && n.contains("BP_")) {
                let Ok(d) = p.read(n) else { continue };
                let Ok(pkg) = hn_pak::uasset::Package::parse(&d) else { continue };
                if let Ok(b) = hn_pak::blueprint::parse(&d, &pkg) { bps.insert(b.class_name.clone(), b); }
            }
            eprintln!("blueprints: {}", bps.len());
            let map = p.read("HelloNeighborReborn/Content/Maps/Gameplay.umap").unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let pkg = hn_pak::uasset::Package::parse(&map).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let placed = hn_pak::scene::place(&map, &pkg, &bps);
            eprintln!("placed components: {}", placed.len());
            let mut cache: std::collections::HashMap<String, Option<hn_pak::stmesh::StaticMesh>> = Default::default();
            // Groups come from data: components of Blueprint classes. An actor is "interactive" when its
            // class has an ActionComponent/ElectricComponent/ApplyComponent; moving/breakable pieces
            // (Part*, PartComponent, GlassMesh*, BoardMesh*) go to a separate "parts" file; actors with
            // Mobility=Movable in the map are "cutscene".
            let mut obj_dyn = String::from("# movable (cutscene) actors, generated locally\n");
            let mut obj_items = String::from("# bodies of actors with Action/Electric/Apply components, generated locally\n");
            let mut obj_parts = String::from("# moving or breakable parts (drawers, doors, glass, levers), generated locally\n");
            let mut obj_pick = String::from("# pickable / physics items, generated locally\n");
            let (mut base_dyn, mut base_items, mut base_parts, mut base_pick) = (1usize, 1usize, 1usize, 1usize);
            let mut classes: std::collections::BTreeMap<(String, &'static str), usize> = Default::default();
            let (mut obj, mut base, mut shown, mut skipped_heavy, mut missing) = (String::from("# generated locally from the player's own game files\n"), 1usize, 0, std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
            for pl in &placed {
                let z = pl.location()[2];
                if z < zmin || z > zmax { continue }
                if !cache.contains_key(&pl.mesh) {
                    let stem = pl.mesh.split('.').next().unwrap_or("").trim_start_matches("/Game/");
                    let key = format!("helloneighborreborn/content/{}.uasset", stem).to_lowercase();
                    let m = index.get(&key).and_then(|n| p.read(n).ok()).and_then(|d| {
                        let pk = hn_pak::uasset::Package::parse(&d).ok()?;
                        let i = pk.exports.iter().position(|e| pk.object(e.class_index).ends_with("StaticMesh"))?;
                        hn_pak::stmesh::parse(&d, &pk, i).ok()
                    });
                    if m.is_none() { missing.insert(pl.mesh.clone()); }
                    cache.insert(pl.mesh.clone(), m);
                }
                let Some(m) = cache[&pl.mesh].as_ref() else { continue };
                if m.indices.len() / 3 > 40000 { skipped_heavy.insert(pl.mesh.clone()); continue }
                let cat = if pl.dynamic { "cutscene" } else if pl.part { "parts" } else if pl.item { "items" } else if pl.interactive { "interactive" } else { "static" };
                let (o, b) = match cat { "cutscene" => (&mut obj_dyn, &mut base_dyn), "interactive" => (&mut obj_items, &mut base_items), "items" => (&mut obj_pick, &mut base_pick), "parts" => (&mut obj_parts, &mut base_parts), _ => (&mut obj, &mut base) };
                *o += &format!("o {}__{}__{}\n", pl.class, pl.actor, pl.component);
                for v in &m.positions { let w = pl.world(*v); *o += &format!("v {:.4} {:.4} {:.4}\n", w[0] * 0.01, -w[1] * 0.01, w[2] * 0.01); }
                for t in m.indices.chunks(3) { *o += &format!("f {} {} {}\n", *b + t[0] as usize, *b + t[2] as usize, *b + t[1] as usize); }
                *b += m.positions.len();
                *classes.entry((pl.class.clone(), cat)).or_default() += 1;
                shown += 1;
            }
            std::fs::write(&a[2], obj).unwrap_or_else(|e| { eprintln!("{}: {e}", a[2]); std::process::exit(1) });
            let pick_path = a[2].replace(".obj", "-items.obj");
            std::fs::write(&pick_path, obj_pick).unwrap_or_else(|e| { eprintln!("{pick_path}: {e}"); std::process::exit(1) });
            let parts_path = a[2].replace(".obj", "-parts.obj");
            std::fs::write(&parts_path, obj_parts).unwrap_or_else(|e| { eprintln!("{parts_path}: {e}"); std::process::exit(1) });
            let items_path = a[2].replace(".obj", "-interactive.obj");
            std::fs::write(&items_path, obj_items).unwrap_or_else(|e| { eprintln!("{items_path}: {e}"); std::process::exit(1) });
            let dyn_path = a[2].replace(".obj", "-cutscene.obj");
            std::fs::write(&dyn_path, obj_dyn).unwrap_or_else(|e| { eprintln!("{dyn_path}: {e}"); std::process::exit(1) });
            let tsv_path = a[2].replace(".obj", "-classes.tsv");
            let tsv: String = classes.iter().map(|((c, d), n)| format!("{c}\t{d}\t{n}\t{}\n", bps.get(c).map(|b| b.super_name.as_str()).unwrap_or("-"))).collect();
            std::fs::write(&tsv_path, tsv).ok();
            println!("wrote {} (static, {} vertices), {items_path} ({} vertices), {parts_path} ({} vertices), {pick_path} ({} vertices), {dyn_path} ({} vertices), {tsv_path}; {} meshes placed", a[2], base - 1, base_items - 1, base_parts - 1, base_pick - 1, base_dyn - 1, shown);
            for m in &skipped_heavy { println!("skipped heavy mesh: {m}"); }
            for m in &missing { println!("mesh not readable: {m}"); }
        }
        ("pak-natives", 2) => {
            // pak-natives <file.pak>: every reference from any asset to native game code (/Script/HelloNeighborReborn):
            // native classes, their functions and properties that Blueprints use. Output: kind, native path, number of assets.
            let mut p = open(&a[1]);
            let names: Vec<String> = p.entries.iter().filter(|e| e.name.ends_with(".uasset") || e.name.ends_with(".umap")).map(|e| e.name.clone()).collect();
            let mut seen: std::collections::BTreeMap<(String, String), usize> = Default::default();
            for n in names {
                let Ok(d) = p.read(&n) else { continue };
                let Ok(pkg) = hn_pak::uasset::Package::parse(&d) else { continue };
                let mut local = std::collections::BTreeSet::new();
                for i in 0..pkg.imports.len() {
                    let path = pkg.object_path(-(i as i32) - 1);
                    if path.starts_with("/Script/HelloNeighborReborn") {
                        local.insert((pkg.name(pkg.imports[i].class_name), path));
                    }
                }
                for k in local { *seen.entry(k).or_default() += 1; }
            }
            for ((kind, path), n) in seen { println!("{kind}\t{path}\t{n}"); }
        }
        ("pak-terrain", 3) => {
            // pak-terrain <file.pak> <out.obj>: the landscape of the main level as an OBJ (m, Y mirrored) plus diagnostics.
            let mut p = open(&a[1]);
            let map = p.read("HelloNeighborReborn/Content/Maps/Gameplay.umap").unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let pkg = hn_pak::uasset::Package::parse(&map).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            match hn_pak::landscape::build(&map, &pkg) {
                Err(e) => { eprintln!("terrain: {e}"); std::process::exit(1) }
                Ok(t) => {
                    for n in &t.notes { println!("{n}"); }
                    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    let mut obj = String::from("# terrain generated locally from the player's own game files\n");
                    for v in &t.positions {
                        for k in 0..3 { lo[k] = lo[k].min(v[k]); hi[k] = hi[k].max(v[k]); }
                        obj += &format!("v {:.3} {:.3} {:.3}\n", v[0] * 0.01, -v[1] * 0.01, v[2] * 0.01);
                    }
                    for tri in t.indices.chunks(3) { obj += &format!("f {} {} {}\n", tri[0] + 1, tri[2] + 1, tri[1] + 1); }
                    std::fs::write(&a[2], obj).unwrap_or_else(|e| { eprintln!("{}: {e}", a[2]); std::process::exit(1) });
                    println!("vertices {} triangles {} bounds (cm) {:?} .. {:?}", t.positions.len(), t.indices.len() / 3, lo, hi);
                }
            }
        }
        ("pak-bpcode", 2) => {
            // pak-bpcode <file.pak>: TSV of what every Blueprint class declares: asset, parent class,
            // kind (function / variable / component / graph), name, type. Behaviour lives in the parent
            // classes (Simple, Stand, Door, ...), so this shows which variables and functions they have.
            let mut p = open(&a[1]);
            let names: Vec<String> = p.entries.iter().filter(|e| e.name.ends_with(".uasset")).map(|e| e.name.clone()).collect();
            for n in names {
                let Ok(d) = p.read(&n) else { continue };
                let Ok(pkg) = hn_pak::uasset::Package::parse(&d) else { continue };
                let Some(ce) = pkg.exports.iter().find(|e| pkg.object(e.class_index).ends_with("BlueprintGeneratedClass")) else { continue };
                let parent = pkg.object(ce.super_index);
                for e in &pkg.exports {
                    let cls = pkg.object(e.class_index).replace("import:", "");
                    let name = pkg.name(e.object_name);
                    let kind = if cls == "Function" { "function" }
                        else if cls.ends_with("Property") { "variable" }
                        else if cls.ends_with("Component") && !name.ends_with("_GEN_VARIABLE") { "component" }
                        else if cls.starts_with("K2Node") || cls == "EdGraph" || cls.contains("Graph") { "graph" }
                        else { continue };
                    println!("{n}\t{parent}\t{kind}\t{name}\t{cls}");
                }
            }
        }
        ("bp-info", 2) => {
            // bp-info <file.uasset>: components of a Blueprint class with meshes and relative transforms.
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            let p = hn_pak::uasset::Package::parse(&d).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            let b = hn_pak::blueprint::parse(&d, &p).unwrap_or_else(|e| { eprintln!("blueprint: {e}"); std::process::exit(1) });
            println!("class {} super {}", b.class_name, b.super_name);
            for c in &b.components {
                println!("{}\t{}\t{}\t{:?}\t{:?}\t{:?}\tparent={}\t{}", c.name, c.class, c.mesh.as_deref().unwrap_or("-"), c.location, c.rotation, c.scale, c.parent.as_deref().unwrap_or("root"), if c.native { "native" } else { "scs" });
            }
        }
        ("pak-classes", 3) => {
            let mut p = open(&a[1]);
            let d = p.read(&a[2]).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            classes(&d);
        }
        ("strings", 3) | ("strings", 4) => {
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            let min = a.get(3).and_then(|x| x.parse().ok()).unwrap_or(4usize);
            let f = a[2].to_lowercase();
            let mut seen = std::collections::BTreeSet::new();
            for s in hn_pak::strings::ascii(&d, min).into_iter().chain(hn_pak::strings::utf16(&d, min)) {
                if s.to_lowercase().contains(&f) && seen.insert(s.clone()) {
                    println!("{s}");
                }
            }
        }
        ("asset", 2) => {
            let d = std::fs::read(&a[1]).unwrap_or_else(|e| { eprintln!("{}: {e}", a[1]); std::process::exit(1) });
            show(&d);
        }
        ("pak-asset", 3) => {
            let mut p = open(&a[1]);
            let d = p.read(&a[2]).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            show(&d);
        }
        ("info", 2) => {
            let p = open(&a[1]);
            let enc = p.entries.iter().filter(|e| e.encrypted).count();
            let comp = p.entries.iter().filter(|e| e.compression != 0).count();
            println!("version {} mount {:?} files {} encrypted {} compressed {}", p.version, p.mount_point, p.entries.len(), enc, comp);
        }
        ("list", 2) | ("list", 3) => {
            let p = open(&a[1]);
            let pre = a.get(2).map(String::as_str).unwrap_or("");
            for e in p.entries.iter().filter(|e| e.name.starts_with(pre)) {
                println!("{}\t{}", e.size, e.name);
            }
        }
        ("extract", 4) => {
            let mut p = open(&a[1]);
            let data = p.read(&a[2]).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            std::fs::write(&a[3], data).unwrap_or_else(|e| { eprintln!("{}: {e}", a[3]); std::process::exit(1) });
        }
        ("extract-all", 4) => {
            let mut p = open(&a[1]);
            let names: Vec<String> = p.entries.iter().filter(|e| e.name.starts_with(&a[2])).map(|e| e.name.clone()).collect();
            let out = Path::new(&a[3]);
            let (mut ok, mut bad) = (0, 0);
            for n in names {
                let Some(dest) = safe_join(out, &n) else { eprintln!("skip unsafe name {n}"); bad += 1; continue };
                match p.read(&n) {
                    Ok(d) => {
                        if let Some(par) = dest.parent() { let _ = std::fs::create_dir_all(par); }
                        match std::fs::write(&dest, d) { Ok(()) => ok += 1, Err(e) => { eprintln!("{n}: {e}"); bad += 1 } }
                    }
                    Err(e) => { eprintln!("{e}"); bad += 1 }
                }
            }
            println!("extracted {ok}, failed {bad}");
        }
        _ => usage(),
    }
}
