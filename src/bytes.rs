//! Data that isn't text: Base64 and pictures.

use base64::prelude::{Engine, BASE64_STANDARD};
use std::io::Write;

pub fn to_base64(bytes: &[u8]) -> String {
    BASE64_STANDARD.encode(bytes)
}

pub fn from_base64(text: &str) -> Option<Vec<u8>> {
    BASE64_STANDARD.decode(text).ok()
}

/// The number of a color like `#ff8000` or `#f80`.
fn color(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#').filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let part = |i: usize| match hex.len() {
        3 => u8::from_str_radix(&hex[i..=i], 16).ok().map(|n| n * 17),
        6 => u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok(),
        _ => None,
    };
    Some([part(0)?, part(1)?, part(2)?])
}

/// A PNG picture. `points` has the number of a color for every point, row by row.
pub fn png(width: i64, colors: &[&str], points: impl ExactSizeIterator<Item = i64>) -> Result<Vec<u8>, String> {
    if colors.is_empty() || colors.len() > 256 {
        return Err(format!("a picture has 1 to 256 colors, not {}", colors.len()));
    }
    let count = points.len();
    if width < 1 || count == 0 || count as i64 % width != 0 {
        return Err(format!("{count} points don't make a picture with a width of {width}"));
    }
    let width = width as usize;
    let mut palette = Vec::with_capacity(colors.len() * 3);
    for c in colors {
        palette.extend(color(c).ok_or_else(|| format!("{c:?} isn't a color like \"#ff8000\""))?);
    }
    let (Ok(w), Ok(h)) = (u32::try_from(width), u32::try_from(count / width)) else {
        return Err("this picture is too large".to_string());
    };
    let mut rows = Vec::with_capacity(count + h as usize);
    for (i, p) in points.enumerate() {
        if i % width == 0 {
            // No filter, which suits pictures with a list of colors.
            rows.push(0);
        }
        match u8::try_from(p) {
            Ok(p) if (p as usize) < colors.len() => rows.push(p),
            _ => return Err(format!("point {i} has color {p}, but there are only {} colors", colors.len())),
        }
    }
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let packed = packed.write_all(&rows).and_then(|_| packed.finish()).map_err(|e| e.to_string())?;

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8], data: &[u8]| {
        let mut crc = flate2::Crc::new();
        crc.update(name);
        crc.update(data);
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(name);
        out.extend(data);
        out.extend(crc.sum().to_be_bytes());
    };
    // 8 bits for each point, which is a number in the list of colors.
    let head = [&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 3, 0, 0, 0]].concat();
    chunk(b"IHDR", &head);
    chunk(b"PLTE", &palette);
    chunk(b"IDAT", &packed);
    chunk(b"IEND", b"");
    Ok(out)
}

pub fn to_hex(b: &[u8]) -> String {
    let digit = |d: u8| char::from_digit(d as u32, 16).expect("below 16");
    b.iter().flat_map(|b| [digit(b >> 4), digit(b & 15)]).collect()
}

pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    let digits = s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<Vec<u8>>>()?;
    (digits.len() % 2 == 0).then(|| digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect())
}

/// Where `part` starts in `all`.
pub fn find(all: &[u8], part: &[u8]) -> Option<usize> {
    if part.is_empty() {
        return Some(0);
    }
    all.windows(part.len()).position(|w| w == part)
}
