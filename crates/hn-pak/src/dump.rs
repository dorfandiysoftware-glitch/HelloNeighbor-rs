//! Generic, human readable dump of an export's tagged properties, including nested structs and arrays of
//! structs. Used to look at data whose layout is not known yet (Matinee tracks, curves, ...).

use crate::props::{read_tags, Tag};
use crate::uasset::Package;

const FLOAT_STRUCTS: &[&str] = &["Vector", "Rotator", "Quat", "LinearColor", "Vector2D", "Vector4", "Plane"];

fn floats(v: &[u8]) -> String {
    v.chunks_exact(4).map(|c| format!("{:.4}", f32::from_le_bytes(c.try_into().unwrap()))).collect::<Vec<_>>().join(", ")
}

/// Parses `v` as consecutive tagged property lists (each ends with `None`); Some only if it uses all bytes.
fn struct_list(v: &[u8], pkg: &Package, count: usize) -> Option<Vec<(Vec<Tag>, usize)>> {
    let mut p = 0;
    let mut out = Vec::new();
    for _ in 0..count {
        let (tags, err) = read_tags(&v[p..], pkg);
        if err.is_some() { return None }
        let end = tags.last().map_or(0, |t| t.end) + 8;
        out.push((tags, p));
        p += end;
        if p > v.len() { return None }
    }
    if p == v.len() { Some(out) } else { None }
}

fn line(out: &mut String, ind: usize, s: &str) {
    out.push_str(&"  ".repeat(ind));
    out.push_str(s);
    out.push('\n');
}

pub fn dump(data: &[u8], pkg: &Package, ind: usize, out: &mut String) {
    if ind > 6 { return }
    let (tags, err) = read_tags(data, pkg);
    for t in &tags {
        let v = &data[t.start..t.end];
        let head = format!("{}[{}] ({} {})", t.name, t.array_index, t.ty, t.extra);
        match t.ty.as_str() {
            "StructProperty" if FLOAT_STRUCTS.contains(&t.extra.as_str()) && v.len() % 4 == 0 => line(out, ind, &format!("{head} = {}", floats(v))),
            "StructProperty" => {
                if let Some(l) = struct_list(v, pkg, 1) {
                    line(out, ind, &format!("{head} {{"));
                    dump(v, pkg, ind + 1, out);
                    let _ = l;
                    line(out, ind, "}");
                } else {
                    line(out, ind, &format!("{head} = <{} bytes: {}>", v.len(), v.iter().take(24).map(|b| format!("{b:02x}")).collect::<String>()));
                }
            }
            "ArrayProperty" if v.len() >= 4 => {
                let n = i32::from_le_bytes(v[0..4].try_into().unwrap()).max(0) as usize;
                let body = &v[4..];
                match t.extra.as_str() {
                    "ObjectProperty" if body.len() == 4 * n => {
                        let s: Vec<String> = body.chunks_exact(4).map(|c| pkg.object(i32::from_le_bytes(c.try_into().unwrap()))).collect();
                        line(out, ind, &format!("{head} = [{}]", s.join(", ")));
                    }
                    "FloatProperty" if body.len() == 4 * n => line(out, ind, &format!("{head} = [{}]", floats(body))),
                    "IntProperty" if body.len() == 4 * n => {
                        let s: Vec<String> = body.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap()).to_string()).collect();
                        line(out, ind, &format!("{head} = [{}]", s.join(", ")));
                    }
                    "StructProperty" => {
                        // elements either directly, or after one inner tag (name, type, size, index, struct name, guid)
                        let direct = struct_list(body, pkg, n);
                        let tagged = if body.len() > 8 + 8 + 8 + 8 + 16 { struct_list(&body[8 + 8 + 4 + 4 + 8 + 16..], pkg, n) } else { None };
                        let (elems, base) = match (direct, tagged) { (Some(d), _) => (Some(d), 0), (None, Some(g)) => (Some(g), 8 + 8 + 4 + 4 + 8 + 16), _ => (None, 0) };
                        match elems {
                            Some(es) => {
                                line(out, ind, &format!("{head} count={n} {{"));
                                for (i, (_, p)) in es.iter().enumerate() {
                                    line(out, ind + 1, &format!("#{i}"));
                                    dump(&body[base + p..], pkg, ind + 2, out);
                                }
                                line(out, ind, "}");
                            }
                            None => line(out, ind, &format!("{head} count={n} <{} bytes, layout not recognised: {}>", body.len(), body.iter().take(24).map(|b| format!("{b:02x}")).collect::<String>())),
                        }
                    }
                    _ => line(out, ind, &format!("{head} count={n} <{} bytes>", body.len())),
                }
            }
            _ => line(out, ind, &format!("{head} = {}", crate::props::describe(t, data, pkg))),
        }
    }
    if let Some(e) = err { line(out, ind, &format!("(stopped: {e:?})")) }
}
