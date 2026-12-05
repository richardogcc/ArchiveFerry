use serde_json::Value;

pub fn category(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "heic" | "heif" | "avif" | "png" | "webp" | "gif" | "tif" | "tiff"
        | "bmp" | "dng" | "nef" | "cr2" | "cr3" | "arw" | "raf" => "photo",
        "mp4" | "mov" | "mkv" | "avi" | "mts" | "m2ts" | "3gp" | "webm" | "mp" | "mv" => "video",
        "json" => "json",
        _ => "auxiliary",
    }
}

pub fn signature(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(b"II*\0")
        || bytes.starts_with(b"MM\0*")
    {
        return Some("photo");
    }
    if bytes.starts_with(b"RIFF") {
        return match bytes.get(8..12) {
            Some(b"WEBP") => Some("photo"),
            Some(b"AVI ") => Some("video"),
            _ => None,
        };
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        return match bytes.get(8..12) {
            Some(b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"avif" | b"avis") => {
                Some("photo")
            }
            Some(b"mp41" | b"mp42" | b"qt  " | b"avc1") => Some("video"),
            _ => None,
        };
    }
    None
}

pub struct Sidecar {
    pub kind: &'static str,
    pub target: Option<String>,
    pub title: Option<String>,
    pub captured: Option<i64>,
}
impl Sidecar {
    pub fn parse(path: &str, data: &[u8]) -> Self {
        let mut s = Self {
            kind: "other-json",
            target: None,
            title: None,
            captured: None,
        };
        let Ok(value) = serde_json::from_slice::<Value>(data) else {
            s.kind = "unparsed-json";
            return s;
        };
        if value.get("albumData").is_some() {
            s.kind = "album";
            return s;
        }
        if value.get("photoTakenTime").is_none() && value.get("geoData").is_none() {
            return s;
        }
        s.kind = "sidecar";
        s.title = value["title"].as_str().map(str::to_owned);
        s.captured = value["photoTakenTime"]["timestamp"]
            .as_str()
            .and_then(|v| v.parse().ok())
            .filter(|&v| v != 0 && (-62_135_596_800..=253_402_300_799).contains(&v));
        s.target = path
            .strip_suffix(".supplemental-metadata.json")
            .or_else(|| path.strip_suffix(".json"))
            .map(str::to_owned);
        s
    }
}

// Use a portable display name. The manifest retains the original UTF-8 path.
pub fn output_name(path: &str, key: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or("file");
    let (stem, ext) = base.rsplit_once('.').unwrap_or((base, ""));
    let clean = |s: &str, limit| {
        s.chars()
            .take(limit)
            .map(|c| {
                if c.is_control() || "<>:\"/\\|?*".contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .collect::<String>()
    };
    let stem = clean(stem, 32);
    let ext = clean(ext, 10);
    let suffix = if ext.is_empty() {
        String::new()
    } else {
        format!(".{}", ext.trim_end_matches([' ', '.']))
    };
    format!(
        "{}--{}{}",
        stem.trim_matches([' ', '.']),
        &key[..24],
        suffix.trim_end_matches('.')
    )
}
