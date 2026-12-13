use hn_pak::uasset::{Error, Package, TAG};

fn fstr(s: &str) -> Vec<u8> {
    let mut v = ((s.len() + 1) as i32).to_le_bytes().to_vec();
    v.extend(s.as_bytes());
    v.push(0);
    v
}
fn i(v: i32) -> [u8; 4] {
    v.to_le_bytes()
}

/// A tiny hand-made package in the verified layout (legacy -6, UE4 482).
fn build(ue4: i32) -> Vec<u8> {
    let names = ["/Script/Engine", "Package", "Thing_C", "Actor", "Default__Thing_C"];
    let mut name_tab = Vec::new();
    for n in names {
        name_tab.extend(fstr(n));
    }
    // header: tag, legacy, ue3, ue4, licensee, custom count, total size, folder, flags, then counts
    let mut h = Vec::new();
    h.extend(TAG.to_le_bytes());
    h.extend(i(-6));
    h.extend(i(864));
    h.extend(i(ue4));
    h.extend(i(0));
    h.extend(i(0)); // no custom versions
    let total_at = h.len();
    h.extend(i(0)); // total header size, patched later
    h.extend(fstr("None"));
    h.extend(0x8000_0000u32.to_le_bytes());
    let fixed_at = h.len();
    h.extend([0u8; 4 * 11]); // name cnt/off, gather x2, export cnt/off, import cnt/off, depends, string refs x2, thumbs
    let name_off = h.len();
    h.extend(&name_tab);
    let import_off = h.len();
    // one import = 28 bytes: Package "/Script/Engine", class "Package", outer 0, name "Actor"
    h.extend(i(0)); h.extend(i(0)); // class package = name 0
    h.extend(i(1)); h.extend(i(0)); // class name = name 1 "Package"
    h.extend(i(0));                 // outer
    h.extend(i(3)); h.extend(i(0)); // object name = "Actor"
    let export_off = h.len();
    // one export = 68 bytes
    let mut e = Vec::new();
    e.extend(i(0));                 // class
    e.extend(i(-1));                // super = import #0
    e.extend(i(0));                 // outer
    e.extend(i(2)); e.extend(i(0)); // name "Thing_C"
    e.extend(9u32.to_le_bytes());   // flags
    e.extend(i(4));                 // size
    e.extend(i(0));                 // offset, patched later
    e.resize(68, 0);
    h.extend(&e);
    let depends_off = h.len();
    let total = h.len();
    let mut out = h;
    out[total_at..total_at + 4].copy_from_slice(&i(total as i32));
    let fixed = [names.len() as i32, name_off as i32, 0, 0, 1, export_off as i32, 1, import_off as i32, depends_off as i32, 0, 0];
    for (k, v) in fixed.iter().enumerate() {
        out[fixed_at + 4 * k..fixed_at + 4 * k + 4].copy_from_slice(&i(*v));
    }
    // patch export offset to the payload appended at the end
    let payload_at = out.len();
    out[export_off + 28..export_off + 32].copy_from_slice(&i(payload_at as i32));
    out.extend([1u8, 2, 3, 4]);
    out
}

#[test]
fn parses_the_verified_layout() {
    let b = build(482);
    let p = Package::parse(&b).unwrap();
    assert_eq!((p.legacy_version, p.ue4_version), (-6, 482));
    assert_eq!(p.names.len(), 5);
    assert_eq!(p.imports.len(), 1);
    assert_eq!(p.exports.len(), 1);
    assert_eq!(p.name(p.exports[0].object_name), "Thing_C");
    assert_eq!(p.object(p.exports[0].super_index), "import:Actor");
    assert_eq!(p.export_data(&b, 0).unwrap(), &[1, 2, 3, 4]);
}

#[test]
fn refuses_other_layouts_and_garbage() {
    assert!(matches!(Package::parse(&build(510)), Err(Error::Unsupported(_))));
    assert!(matches!(Package::parse(&[0u8; 64]), Err(Error::BadTag)));
    let b = build(482);
    for cut in [8, 30, 60, b.len() - 20] {
        assert!(Package::parse(&b[..cut]).is_err(), "cut at {cut}");
    }
}

/// Optional check on a real file: `HN_UASSET=path cargo test -- --ignored`.
#[test]
#[ignore]
fn real_file() {
    let path = std::env::var("HN_UASSET").expect("set HN_UASSET");
    let b = std::fs::read(path).unwrap();
    let p = Package::parse(&b).unwrap();
    assert!(!p.exports.is_empty());
}

/// Optional check on a real file: properties of the sample neighbour blueprint parse to the end.
/// `HN_UASSET=path cargo test -- --ignored`.
#[test]
#[ignore]
fn real_file_properties() {
    use hn_pak::props::{read_tags, vector};
    let path = std::env::var("HN_UASSET").expect("set HN_UASSET");
    let b = std::fs::read(path).unwrap();
    let p = Package::parse(&b).unwrap();
    for i in 0..p.exports.len() {
        let d = p.export_data(&b, i).unwrap();
        let (tags, err) = read_tags(d, &p);
        assert!(err.is_none(), "export {i} stopped: {:?}", err.map(|e| e.to_string()));
        let _ = (tags.len(), vector(&tags, d, "RelativeLocation"));
    }
}

/// Needs the user's own copy of `neighbour_lowpoly.uasset`: `HN_MESH=path cargo test -- --ignored`.
#[test]
#[ignore]
fn real_skeletal_mesh() {
    let path = std::env::var("HN_MESH").expect("set HN_MESH");
    let d = std::fs::read(path).unwrap();
    let p = hn_pak::uasset::Package::parse(&d).unwrap();
    let m = hn_pak::skmesh::parse(&d, &p, 0).unwrap();
    assert_eq!(m.vertices.len(), 9318);
    assert_eq!(m.bones.len(), 225);
    assert_eq!(m.sections.iter().map(|s| s.num_triangles).sum::<u32>() as usize * 3, m.indices.len());
}

/// Needs the user's own copy of an `AnimSequence` (Idle): `HN_ANIM=path cargo test -- --ignored`.
#[test]
#[ignore]
fn real_anim_sequence() {
    let path = std::env::var("HN_ANIM").expect("set HN_ANIM");
    let d = std::fs::read(path).unwrap();
    let p = hn_pak::uasset::Package::parse(&d).unwrap();
    let a = hn_pak::anim::parse(&d, &p, 0).unwrap();
    assert_eq!(a.num_frames, 35);
    assert_eq!(a.tracks.len(), 225);
}

/// Needs the user's own copy of a static mesh (`Cube`): `HN_STMESH=path cargo test -- --ignored`.
#[test]
#[ignore]
fn real_static_mesh() {
    let path = std::env::var("HN_STMESH").expect("set HN_STMESH");
    let d = std::fs::read(path).unwrap();
    let p = hn_pak::uasset::Package::parse(&d).unwrap();
    let i = p.exports.iter().position(|e| p.object(e.class_index).ends_with("StaticMesh")).unwrap();
    let m = hn_pak::stmesh::parse(&d, &p, i).unwrap();
    assert_eq!(m.positions.len(), 54);
    assert_eq!(m.indices.len(), 144);
    let (lo, hi) = m.bounds();
    assert_eq!((lo[0], hi[0]), (-50.0, 50.0));
}
