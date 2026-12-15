//! Texture2D reader for the early UE4 layout (file version 482), verified on one real asset
//! (`skin_dif`, PF_DXT5, 1024x1024, 11 mips). Only the largest mip is decoded.
//!
//! After the tagged properties: object-guid flag (i32), two strip-flag pairs (4 bytes), cooked
//! flag (i32), pixel format FName, skip offset (i32), size x/y, slices (i32 each), pixel format
//! string, first mip (i32), mip count (i32), one extra i32, then 32-byte mip records
//! (bulk flags, element count, size on disk, offset i64, x, y, z). A mip with flag bit 0 set
//! keeps its pixels at the end of the export, `offset` bytes after the export's last byte.

use crate::props::read_tags;
use crate::uasset::Package;

#[derive(Debug)]
pub struct Texture { pub width: u32, pub height: u32, pub format: String, pub rgba: Vec<u8> }

fn rd(d: &[u8], p: usize) -> Result<i32, String> {
    Ok(i32::from_le_bytes(d.get(p..p + 4).ok_or("truncated")?.try_into().unwrap()))
}

fn c565(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 31) as u32; let g = ((c >> 5) & 63) as u32; let b = (c & 31) as u32;
    [((r * 255 + 15) / 31) as u8, ((g * 255 + 31) / 63) as u8, ((b * 255 + 15) / 31) as u8]
}

/// Decodes DXT1 (`alpha_block = false`) or DXT5 (`true`) data into RGBA8.
impl Texture {
    /// Number of mip levels and the concatenated pixel data of the whole chain (box filtered);
    /// only for power-of-two sizes, otherwise a single level.
    pub fn mip_chain(&self) -> (u32, Vec<u8>) {
        let pot = self.width.is_power_of_two() && self.height.is_power_of_two();
        let mut data = self.rgba.clone();
        if !pot { return (1, data) }
        let mut levels = 1;
        let mut cur = Texture { width: self.width, height: self.height, format: String::new(), rgba: self.rgba.clone() };
        while cur.width > 1 && cur.height > 1 {
            let target = cur.width.max(cur.height) / 2;
            cur = cur.downscaled(target);
            data.extend_from_slice(&cur.rgba);
            levels += 1;
        }
        (levels, data)
    }

    /// Share of pixels that are clearly transparent.
    pub fn transparent_share(&self) -> f32 {
        let n = self.rgba.len() / 4;
        if n == 0 { return 0.0 }
        self.rgba.chunks_exact(4).filter(|p| p[3] < 128).count() as f32 / n as f32
    }

    /// Box-filter the image down by powers of two until neither side exceeds `max`.
    pub fn downscaled(mut self, max: u32) -> Texture {
        while (self.width > max || self.height > max) && self.width >= 2 && self.height >= 2 {
            let (w, h) = (self.width as usize / 2, self.height as usize / 2);
            let ow = self.width as usize;
            let mut o = vec![0u8; w * h * 4];
            for y in 0..h { for x in 0..w { for c in 0..4 {
                let s = |dx: usize, dy: usize| self.rgba[((y * 2 + dy) * ow + x * 2 + dx) * 4 + c] as u32;
                o[(y * w + x) * 4 + c] = ((s(0, 0) + s(1, 0) + s(0, 1) + s(1, 1) + 2) / 4) as u8;
            }}}
            self = Texture { width: w as u32, height: h as u32, format: self.format, rgba: o };
        }
        self
    }
}

pub fn decode_dxt(data: &[u8], w: usize, h: usize, alpha_block: bool) -> Result<Vec<u8>, String> {
    let bs = if alpha_block { 16 } else { 8 };
    let (bw, bh) = ((w + 3) / 4, (h + 3) / 4);
    if data.len() < bw * bh * bs { return Err("not enough pixel data".into()) }
    let mut out = vec![0u8; w * h * 4];
    for by in 0..bh { for bx in 0..bw {
        let blk = &data[(by * bw + bx) * bs..][..bs];
        let (a, c) = if alpha_block { (&blk[..8], &blk[8..]) } else { (&blk[..0], blk) };
        let c0 = u16::from_le_bytes([c[0], c[1]]); let c1 = u16::from_le_bytes([c[2], c[3]]);
        let (p0, p1) = (c565(c0), c565(c1));
        let mut pal = [[0u8; 4]; 4];
        pal[0] = [p0[0], p0[1], p0[2], 255]; pal[1] = [p1[0], p1[1], p1[2], 255];
        if c0 > c1 || alpha_block {
            for i in 0..3 { pal[2][i] = ((2 * p0[i] as u32 + p1[i] as u32) / 3) as u8; pal[3][i] = ((p0[i] as u32 + 2 * p1[i] as u32) / 3) as u8; }
            pal[2][3] = 255; pal[3][3] = 255;
        } else {
            for i in 0..3 { pal[2][i] = ((p0[i] as u32 + p1[i] as u32) / 2) as u8; }
            pal[2][3] = 255; pal[3] = [0, 0, 0, 0];
        }
        let idx = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
        let mut al = [255u8; 16];
        if alpha_block {
            let (a0, a1) = (a[0] as u32, a[1] as u32);
            let mut tab = [0u32; 8]; tab[0] = a0; tab[1] = a1;
            if a0 > a1 { for i in 1..7 { tab[i + 1] = ((7 - i as u32) * a0 + i as u32 * a1) / 7; } }
            else { for i in 1..5 { tab[i + 1] = ((5 - i as u32) * a0 + i as u32 * a1) / 5; } tab[6] = 0; tab[7] = 255; }
            let bits = u64::from_le_bytes([a[2], a[3], a[4], a[5], a[6], a[7], 0, 0]);
            for i in 0..16 { al[i] = tab[((bits >> (3 * i)) & 7) as usize] as u8; }
        }
        for py in 0..4 { for px in 0..4 {
            let (x, y) = (bx * 4 + px, by * 4 + py);
            if x >= w || y >= h { continue }
            let i = py * 4 + px;
            let col = pal[((idx >> (2 * i)) & 3) as usize];
            let o = (y * w + x) * 4;
            out[o..o + 3].copy_from_slice(&col[..3]);
            out[o + 3] = if alpha_block { al[i] } else { col[3] };
        }}
    }}
    Ok(out)
}

pub fn parse(file: &[u8], pkg: &Package, export: usize) -> Result<Texture, String> {
    let d = pkg.export_data(file, export).ok_or("export has no data")?;
    let (tags, err) = read_tags(d, pkg);
    if let Some(e) = err { return Err(format!("properties: {e}")) }
    let mut p = tags.last().map(|t| t.end).unwrap_or(0) + 8;
    if rd(d, p)? != 0 { return Err("object guid present (unsupported)".into()) }
    p += 4 + 4; // strip flags
    if rd(d, p)? != 1 { return Err("texture is not cooked (unsupported)".into()) }
    p += 4;
    let (ni, nn) = (rd(d, p)?, rd(d, p + 4)?);
    if ni < 0 || ni as usize >= pkg.names.len() { return Err("bad pixel format name".into()) }
    let fmt = pkg.name(crate::uasset::FName { index: ni, number: nn });
    p += 8 + 4; // name + skip offset
    let (w, h, slices) = (rd(d, p)?, rd(d, p + 4)?, rd(d, p + 8)?);
    if w <= 0 || h <= 0 || w > 16384 || h > 16384 || slices != 1 { return Err("unsupported texture size".into()) }
    p += 12;
    let sl = rd(d, p)?; p += 4;
    if sl <= 0 || sl > 64 { return Err("bad format string".into()) }
    p += sl as usize;
    let (first, nm) = (rd(d, p)?, rd(d, p + 4)?);
    if first != 0 || nm <= 0 || nm > 20 { return Err("unexpected mip table".into()) }
    p += 8 + 4; // + extra i32
    let flags = rd(d, p)?; let count = rd(d, p + 4)?; let size = rd(d, p + 8)?;
    let off = rd(d, p + 12)?;
    if count != size || size < 0 { return Err("mip 0 record: size mismatch".into()) }
    let px: &[u8] = if flags & 1 != 0 {
        // payload at the end of the file; offsets count from the end of the last export (identical to this
        // export's own end in single-export packages, which is where this was verified)
        let (mw, mh) = (rd(d, p + 20)?, rd(d, p + 24)?);
        if mw != w || mh != h || off < 0 { return Err("mip 0 record does not match texture size".into()) }
        let exports_end = pkg.exports.iter().map(|e| (e.serial_offset + e.serial_size) as usize).max().unwrap_or(0);
        let start = exports_end + off as usize;
        file.get(start..start + size as usize).ok_or("pixel data outside file")?
    } else if flags & 0x40 != 0 && flags & 2 == 0 {
        // inline payload: the pixels follow the 20-byte bulk header, then the mip's width and height
        let at = p + 20;
        let (mw, mh) = (rd(d, at + size as usize)?, rd(d, at + size as usize + 4)?);
        if mw != w || mh != h { return Err("inline mip 0 does not match texture size".into()) }
        d.get(at..at + size as usize).ok_or("inline pixel data outside export")?
    } else {
        return Err(format!("mip 0 bulk flags {flags} unsupported"));
    };
    let rgba = match fmt.as_str() {
        "PF_DXT1" => decode_dxt(px, w as usize, h as usize, false)?,
        "PF_DXT5" => decode_dxt(px, w as usize, h as usize, true)?,
        "PF_B8G8R8A8" => {
            if px.len() < w as usize * h as usize * 4 { return Err("pixel data too short".into()) }
            let mut o = px[..w as usize * h as usize * 4].to_vec();
            for c in o.chunks_exact_mut(4) { c.swap(0, 2); }
            o
        }
        other => return Err(format!("pixel format {other} unsupported")),
    };
    Ok(Texture { width: w as u32, height: h as u32, format: fmt, rgba })
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data { c ^= b as u32; for _ in 0..8 { c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }; } }
    !c
}

/// Minimal PNG writer (RGBA8, uncompressed deflate blocks) so no image dependency is needed.
pub fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    for row in rgba.chunks(width as usize * 4) { raw.push(0); raw.extend_from_slice(row); }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw { a = (a + x as u32) % 65521; b = (b + a) % 65521; }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut chunk = |ty: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = ty.to_vec(); body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes()); ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr); chunk(b"IDAT", &z); chunk(b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dxt1_solid_red() {
        // c0 = c1 = pure red (0xF800), all indices 0
        let blk = [0x00, 0xf8, 0x00, 0xf8, 0, 0, 0, 0];
        let px = decode_dxt(&blk, 4, 4, false).unwrap();
        assert_eq!(&px[..4], &[255, 0, 0, 255]);
        assert_eq!(px.len(), 64);
    }
    #[test]
    fn dxt5_alpha_table() {
        // alpha a0=255 a1=0, all indices 1 -> alpha 0; color black
        let mut blk = [0u8; 16];
        blk[0] = 255; blk[1] = 0;
        for i in 0..6 { blk[2 + i] = 0b0010_0100 << 0; } // pattern irrelevant, only checks no panic
        let px = decode_dxt(&blk, 4, 4, true).unwrap();
        assert_eq!(px.len(), 64);
    }
    #[test]
    fn png_signature_and_size() {
        let p = png(2, 2, &[255; 16]);
        assert_eq!(&p[1..4], b"PNG");
        assert!(p.len() > 60);
    }
}
