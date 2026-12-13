//! AnimSequence reader for the early UE4 layout (file version 482), verified on two real assets
//! (`Idle`, `Walking`): key encoding AKF_VariableKeyLerp, rotations ACF_Float96NoW, translations
//! uncompressed (property absent, so the engine default), no scale tracks.
//!
//! After the tagged properties: object-guid flag (i32), skeleton guid (16 bytes), strip flags (2,
//! editor data stripped), compressed byte stream (i32 length + bytes). The properties
//! `CompressedTrackOffsets` (4 ints per track: translation offset/count, rotation offset/count)
//! and `TrackToSkeletonMapTable` (one `BoneTreeIndex` struct per track) index into that stream.
//! Per key list: keys (translation 12 bytes, rotation 3 floats with w rebuilt), padding to 4
//! bytes, then, if there is more than one key, one frame index per key (u8 below 256 frames),
//! padding to 4 bytes again.

use crate::props::{describe, read_tags, Tag};
use crate::uasset::Package;

#[derive(Debug, Clone)]
pub struct Track {
    /// Index into the skeleton's bone list.
    pub bone: usize,
    pub pos: Vec<(u16, [f32; 3])>,
    /// Quaternion x, y, z, w as stored (no handedness conversion).
    pub rot: Vec<(u16, [f32; 4])>,
}

#[derive(Debug)]
pub struct Animation { pub num_frames: u32, pub length: f32, pub tracks: Vec<Track>, pub notifies: usize }

fn rd32(d: &[u8], p: usize) -> Result<i32, String> {
    Ok(i32::from_le_bytes(d.get(p..p + 4).ok_or("truncated")?.try_into().unwrap()))
}
fn rdf(d: &[u8], p: usize) -> Result<f32, String> { Ok(f32::from_bits(rd32(d, p)? as u32)) }
fn align4(p: usize) -> usize { (p + 3) & !3 }

fn tag<'a>(tags: &'a [Tag], name: &str) -> Option<&'a Tag> { tags.iter().find(|t| t.name == name) }

pub fn parse(file: &[u8], pkg: &Package, export: usize) -> Result<Animation, String> {
    let d = pkg.export_data(file, export).ok_or("export has no data")?;
    let (tags, err) = read_tags(d, pkg);
    if let Some(e) = err { return Err(format!("properties: {e}")) }
    let val = |n: &str| tag(&tags, n).map(|t| describe(t, d, pkg));
    if val("KeyEncodingFormat").as_deref() != Some("AKF_VariableKeyLerp") { return Err("only AKF_VariableKeyLerp is supported".into()) }
    if val("RotationCompressionFormat").as_deref() != Some("ACF_Float96NoW") { return Err("only ACF_Float96NoW rotations are supported".into()) }
    if tag(&tags, "TranslationCompressionFormat").is_some() { return Err("non-default translation format unsupported".into()) }
    let num_frames: u32 = val("NumFrames").and_then(|v| v.parse().ok()).ok_or("NumFrames missing")?;
    let length: f32 = val("SequenceLength").and_then(|v| v.parse().ok()).ok_or("SequenceLength missing")?;
    if num_frames == 0 || num_frames >= 256 { return Err("frame count outside the supported 1..255".into()) }

    // CompressedTrackOffsets: array of ints
    let t = tag(&tags, "CompressedTrackOffsets").ok_or("CompressedTrackOffsets missing")?;
    let n = rd32(d, t.start)?;
    if n < 0 || t.end - t.start != 4 + 4 * n as usize || n % 4 != 0 { return Err("bad CompressedTrackOffsets".into()) }
    let offsets: Vec<i32> = (0..n as usize).map(|i| rd32(d, t.start + 4 + 4 * i).unwrap()).collect();

    // TrackToSkeletonMapTable: array of structs, each a tagged property list with BoneTreeIndex
    let t = tag(&tags, "TrackToSkeletonMapTable").ok_or("TrackToSkeletonMapTable missing")?;
    let ntracks = rd32(d, t.start)?;
    if ntracks < 0 || ntracks as usize * 4 != offsets.len() { return Err("track count does not match offsets".into()) }
    let mut bones = Vec::new();
    let mut p = t.start + 4;
    for _ in 0..ntracks {
        let (etags, e) = read_tags(&d[p..t.end], pkg);
        if let Some(e) = e { return Err(format!("track map: {e}")) }
        let b = etags.iter().find(|x| x.name == "BoneTreeIndex").ok_or("BoneTreeIndex missing")?;
        bones.push(rd32(&d[p..], b.start)? as usize);
        p += etags.last().map(|x| x.end).unwrap_or(0) + 8;
    }

    // binary part
    let mut q = tags.last().map(|x| x.end).unwrap_or(0) + 8;
    if rd32(d, q)? != 0 { return Err("object guid present (unsupported)".into()) }
    q += 4 + 16 + 2;
    let len = rd32(d, q)?;
    q += 4;
    if len < 0 || q + len as usize != d.len() { return Err(format!("byte stream length {len} does not end at the export end")) }
    let s = &d[q..];

    let times = |at: &mut usize, count: usize| -> Result<Vec<u16>, String> {
        if count <= 1 { return Ok(vec![0; count]) }
        let v = s.get(*at..*at + count).ok_or("time table outside stream")?.iter().map(|&b| b as u16).collect();
        *at = align4(*at + count);
        Ok(v)
    };
    let mut tracks = Vec::new();
    for (i, &bone) in bones.iter().enumerate() {
        let (to, tn, ro, rn) = (offsets[i * 4], offsets[i * 4 + 1] as usize, offsets[i * 4 + 2], offsets[i * 4 + 3] as usize);
        let mut pos = Vec::new();
        if tn > 0 {
            let mut at = to as usize;
            let mut keys = Vec::new();
            for _ in 0..tn { keys.push([rdf(s, at)?, rdf(s, at + 4)?, rdf(s, at + 8)?]); at += 12; }
            at = align4(at);
            let tm = times(&mut at, tn)?;
            pos = tm.into_iter().zip(keys).collect();
        }
        let mut rot = Vec::new();
        if rn > 0 {
            let mut at = ro as usize;
            let mut keys = Vec::new();
            for _ in 0..rn {
                let (x, y, z) = (rdf(s, at)?, rdf(s, at + 4)?, rdf(s, at + 8)?);
                let w = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
                keys.push([x, y, z, w]); at += 12;
            }
            at = align4(at);
            let tm = times(&mut at, rn)?;
            rot = tm.into_iter().zip(keys).collect();
        }
        tracks.push(Track { bone, pos, rot });
    }
    let notifies = tag(&tags, "Notifies").map(|t| t.size as usize).unwrap_or(0);
    Ok(Animation { num_frames, length, tracks, notifies })
}

impl Animation {
    /// Compact JSON for local tooling: tracks with `[frame, ...]` key lists.
    pub fn to_json(&self) -> String {
        use std::fmt::Write;
        let mut s = format!("{{\"num_frames\":{},\"length\":{},\"tracks\":[", self.num_frames, self.length);
        for (i, t) in self.tracks.iter().enumerate() {
            if i > 0 { s.push(','); }
            let _ = write!(s, "{{\"bone\":{},\"pos\":[", t.bone);
            for (j, (f, p)) in t.pos.iter().enumerate() { if j > 0 { s.push(','); } let _ = write!(s, "[{f},{},{},{}]", p[0], p[1], p[2]); }
            s.push_str("],\"rot\":[");
            for (j, (f, r)) in t.rot.iter().enumerate() { if j > 0 { s.push(','); } let _ = write!(s, "[{f},{},{},{},{}]", r[0], r[1], r[2], r[3]); }
            s.push_str("]}");
        }
        s.push_str("]}");
        s
    }
}
