//! Small helpers: RFC 3339 timestamps without chrono, slugs, URLs, file names.

use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

/// Format a `SystemTime` as RFC 3339 UTC with second precision,
/// e.g. `2026-12-19T07:41:00Z` (the format `base.schema.json` requires).
pub fn rfc3339_utc(t: SystemTime) -> String {
    let secs = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Days since 1970-01-01 -> (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Current time as RFC 3339 UTC.
pub fn now_rfc3339() -> String {
    rfc3339_utc(SystemTime::now())
}

/// Slug per `docs/seed-format.md`: lower-case, apostrophes and periods removed,
/// every other run of non-alphanumerics replaced by `_`, trimmed.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut pending_sep = false;
    for c in name.chars() {
        if c == '\'' || c == '.' || c == '\u{2019}' {
            continue;
        }
        if c.is_ascii_alphanumeric() {
            if pending_sep && !out.is_empty() {
                out.push('_');
            }
            pending_sep = false;
            out.push(c.to_ascii_lowercase());
        } else {
            pending_sep = true;
        }
    }
    out
}

/// Wiki page title (spaces or underscores, may carry `#anchor`) -> page URL.
pub fn page_url(wiki_base: &str, title: &str) -> String {
    format!("{wiki_base}{}", title.trim().replace(' ', "_"))
}

/// Title -> safe, collision-free file stem. Spaces become `_` (MediaWiki treats
/// them as equal); anything outside `[A-Za-z0-9_-]` becomes `~XX` per UTF-8 byte.
pub fn sanitize_title(title: &str) -> String {
    let mut out = String::new();
    for b in title.trim().replace(' ', "_").bytes() {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
            out.push(b as char);
        } else {
            out.push_str(&format!("~{b:02X}"));
        }
    }
    out
}

/// Percent-encode a query component (RFC 3986 unreserved kept).
pub fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Serialise to a `serde_json::Value` through text, so `f32` confidences come
/// out as the short decimal (`0.7`), not the widened `f64` (`0.699999988`).
pub fn canon<T: Serialize>(t: &T) -> serde_json::Value {
    let s = serde_json::to_string(t).expect("serialisable");
    serde_json::from_str(&s).expect("round-trip")
}

/// Write `contents` atomically-ish (temp file + rename), creating parent dirs.
pub fn write_file(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp-write");
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rfc3339_known_values() {
        assert_eq!(rfc3339_utc(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339_utc(UNIX_EPOCH + Duration::from_secs(951_782_400)),
            "2000-02-29T00:00:00Z"
        );
        assert_eq!(
            rfc3339_utc(UNIX_EPOCH + Duration::from_secs(1_797_638_461)),
            "2026-12-19T00:01:01Z"
        );
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Pierre's General Store"), "pierres_general_store");
        assert_eq!(slugify("Blue Jazz"), "blue_jazz");
        assert_eq!(slugify("Linus' Tent"), "linus_tent");
        assert_eq!(slugify("Mr. Qi"), "mr_qi");
        assert_eq!(slugify("  Joja-Mart!  "), "joja_mart");
    }

    #[test]
    fn sanitize() {
        assert_eq!(
            sanitize_title("Pierre's General Store"),
            "Pierre~27s_General_Store"
        );
        assert_eq!(sanitize_title("Linus' Tent"), sanitize_title("Linus'_Tent"));
        assert_ne!(sanitize_title("A/B"), sanitize_title("A_B"));
        assert_eq!(sanitize_title("../x"), "~2E~2E~2Fx");
    }
}

/// Longest side of a picture stored in a pack, in pixels.
pub const THUMB_SIZE: u32 = 64;

/// Decode a PNG or WebP picture and re-encode it as a PNG no larger than
/// [`THUMB_SIZE`] on its longest side (smaller pictures keep their size).
pub fn thumbnail_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let img = if img.width().max(img.height()) > THUMB_SIZE {
        img.resize(
            THUMB_SIZE,
            THUMB_SIZE,
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        img
    };
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Write `bytes` as a thumbnail for entity `id` into `dir` (see
/// `oa_core::pack::image_file_name`).
pub fn save_thumbnail(dir: &std::path::Path, id: &str, bytes: &[u8]) -> Result<(), String> {
    let png = thumbnail_png(bytes)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(oa_core::pack::image_file_name(id)), png).map_err(|e| e.to_string())
}

#[cfg(test)]
mod thumb_tests {
    #[test]
    fn shrinks_large_pictures_and_keeps_small_ones() {
        let encode = |w, h| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(w, h)
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        let big =
            image::load_from_memory(&super::thumbnail_png(&encode(128, 96)).unwrap()).unwrap();
        assert_eq!((big.width(), big.height()), (64, 48));
        let small =
            image::load_from_memory(&super::thumbnail_png(&encode(48, 48)).unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (48, 48));
        assert!(super::thumbnail_png(b"not a picture").is_err());
    }
}
