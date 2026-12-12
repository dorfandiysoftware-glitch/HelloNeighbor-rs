//! `strings`-style extraction of printable ASCII and UTF-16LE runs from a binary.

/// Runs of at least `min` printable ASCII bytes, in file order.
pub fn ascii(b: &[u8], min: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, &c) in b.iter().enumerate() {
        let ok = (0x20..0x7F).contains(&c);
        match (ok, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= min {
                    out.push(String::from_utf8_lossy(&b[s..i]).into_owned());
                }
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        if b.len() - s >= min {
            out.push(String::from_utf8_lossy(&b[s..]).into_owned());
        }
    }
    out
}

/// Runs of at least `min` printable ASCII characters stored as UTF-16LE.
pub fn utf16(b: &[u8], min: usize) -> Vec<String> {
    let mut out = Vec::new();
    for phase in 0..2 {
        let mut cur = String::new();
        let mut i = phase;
        while i + 1 < b.len() {
            let (lo, hi) = (b[i], b[i + 1]);
            if hi == 0 && (0x20..0x7F).contains(&lo) {
                cur.push(lo as char);
            } else {
                if cur.len() >= min {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
            i += 2;
        }
        if cur.len() >= min {
            out.push(cur);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ascii_and_utf16_runs() {
        let mut b = b"\x00\x01OnAnimationStep\x00ab\x00\x01".to_vec();
        b.extend("Sosed".encode_utf16().flat_map(|u| u.to_le_bytes()));
        b.extend([0, 0]);
        assert_eq!(ascii(&b, 6), vec!["OnAnimationStep".to_string()]);
        assert!(utf16(&b, 5).iter().any(|s| s == "Sosed"));
        assert!(ascii(b"abc", 6).is_empty());
    }
}
