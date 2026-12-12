use hn_pak::{Error, Pak, MAGIC};
use std::io::Cursor;

fn fstr(s: &str) -> Vec<u8> {
    let mut v = ((s.len() + 1) as i32).to_le_bytes().to_vec();
    v.extend(s.as_bytes());
    v.push(0);
    v
}
fn record(offset: i64, size: i64, comp: i32, enc: u8) -> Vec<u8> {
    let mut r = Vec::new();
    r.extend(offset.to_le_bytes());
    r.extend(size.to_le_bytes());
    r.extend(size.to_le_bytes());
    r.extend(comp.to_le_bytes());
    r.extend([0u8; 20]);
    if comp != 0 { r.extend(0i32.to_le_bytes()); }
    r.push(enc);
    r.extend(0i32.to_le_bytes());
    r
}

/// Builds a v3 pak the way the engine lays it out: record + data per file, then index, footer.
fn build(files: &[(&str, &[u8], i32, u8)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut index = fstr("../../../");
    index.extend((files.len() as i32).to_le_bytes());
    for (name, data, comp, enc) in files {
        let at = out.len() as i64;
        out.extend(record(0, data.len() as i64, *comp, *enc));
        out.extend(*data);
        index.extend(fstr(name));
        index.extend(record(at, data.len() as i64, *comp, *enc));
    }
    let idx_off = out.len() as i64;
    out.extend(&index);
    out.extend(MAGIC.to_le_bytes());
    out.extend(3u32.to_le_bytes());
    out.extend(idx_off.to_le_bytes());
    out.extend((index.len() as i64).to_le_bytes());
    out.extend([0u8; 20]);
    out
}

#[test]
fn lists_and_reads_plain_entries() {
    let pak = build(&[("A/one.uasset", b"hello", 0, 0), ("A/two.umap", b"", 0, 0), ("B/three.bin", &[7u8; 1000], 0, 0)]);
    let mut p = Pak::open(Cursor::new(pak)).unwrap();
    assert_eq!(p.version, 3);
    assert_eq!(p.mount_point, "../../../");
    assert_eq!(p.entries.len(), 3);
    assert_eq!(p.read("A/one.uasset").unwrap(), b"hello");
    assert_eq!(p.read("A/two.umap").unwrap(), b"");
    assert_eq!(p.read("B/three.bin").unwrap(), vec![7u8; 1000]);
    assert!(matches!(p.read("nope"), Err(Error::NotFound(_))));
}

#[test]
fn refuses_encrypted_and_compressed() {
    let pak = build(&[("e.bin", b"xx", 0, 1), ("c.bin", b"yy", 1, 0)]);
    let mut p = Pak::open(Cursor::new(pak)).unwrap();
    assert!(matches!(p.read("e.bin"), Err(Error::Encrypted(_))));
    assert!(matches!(p.read("c.bin"), Err(Error::Compressed(_))));
}

#[test]
fn rejects_garbage_and_truncation() {
    assert!(matches!(Pak::open(Cursor::new(vec![0u8; 10])), Err(Error::BadMagic)));
    assert!(matches!(Pak::open(Cursor::new(vec![0u8; 100])), Err(Error::BadMagic)));
    let mut pak = build(&[("a", b"1", 0, 0)]);
    let n = pak.len();
    pak[n - 44 + 8..n - 44 + 16].copy_from_slice(&i64::MAX.to_le_bytes()); // index offset out of range
    assert!(matches!(Pak::open(Cursor::new(pak)), Err(Error::Corrupt(_))));
    let mut v = build(&[("a", b"1", 0, 0)]);
    let n = v.len();
    v[n - 44 + 4] = 9;
    assert!(matches!(Pak::open(Cursor::new(v)), Err(Error::UnsupportedVersion(9))));
}
