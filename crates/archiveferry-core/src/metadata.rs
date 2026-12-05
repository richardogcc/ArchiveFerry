use crate::contracts::{MetadataProvider, NormalizedSidecar};
use serde_json::Value;

/// Google Takeout metadata provider implementing `MetadataProvider`.
pub struct GoogleTakeoutMetadataProvider;

impl MetadataProvider for GoogleTakeoutMetadataProvider {
    fn id(&self) -> &'static str {
        "google-takeout-json"
    }

    fn parse_sidecar(&self, path: &str, data: &[u8]) -> NormalizedSidecar {
        let parsed = Sidecar::parse(path, data);
        NormalizedSidecar {
            kind: parsed.kind,
            target: parsed.target,
            title: parsed.title,
            captured_epoch_utc: parsed.captured,
        }
    }
}

pub fn category(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "heic" | "heif" | "avif" | "png" | "webp" | "gif" | "tif" | "tiff"
        | "bmp" | "dng" | "nef" | "cr2" | "cr3" | "arw" | "raf" | "orf" | "rw2" | "pef" | "srw" => {
            "photo"
        }
        "mp4" | "mov" | "mkv" | "avi" | "mts" | "m2ts" | "3gp" | "webm" | "mp" | "mv" | "m4v"
        | "mpg" | "mpeg" => "video",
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
        || bytes.starts_with(b"BM")
        || bytes.starts_with(b"FUJIFILMCCD-RAW")
    {
        return Some("photo");
    }
    if bytes.starts_with(b"\x1a\x45\xdf\xa3") {
        // EBML container (Matroska / WebM)
        return Some("video");
    }
    if bytes.starts_with(b"RIFF") {
        return match bytes.get(8..12) {
            Some(b"WEBP") => Some("photo"),
            Some(b"AVI ") => Some("video"),
            _ => None,
        };
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        let brand = bytes.get(8..12);
        return match brand {
            Some(
                b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"avif" | b"avis"
                | b"crx ",
            ) => Some("photo"),
            Some(b"mp41" | b"mp42" | b"qt  " | b"avc1" | b"isom" | b"iso2" | b"M4V " | b"mp71") => {
                Some("video")
            }
            Some(b) if b.starts_with(b"3gp") || b.starts_with(b"3g2") => Some("video"),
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

fn is_album_json(path: &str, value: &Value) -> bool {
    if value.get("albumData").is_some() {
        return true;
    }
    // Modern Google Photos Takeout exports write `metadata.json` inside each album folder
    // with `title` plus `access`/`date`/`enrichments` (and optionally `geoData`), without `photoTakenTime`.
    let base = path.rsplit('/').next().unwrap_or(path);
    base.eq_ignore_ascii_case("metadata.json")
        && value.get("photoTakenTime").is_none()
        && value.get("title").and_then(Value::as_str).is_some()
        && (value.get("access").is_some()
            || value.get("date").is_some()
            || value.get("enrichments").is_some()
            || value.get("sharedAlbumComments").is_some())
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
        if is_album_json(path, &value) {
            s.kind = "album";
            s.title = value["title"].as_str().map(str::to_owned);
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

/// Canonical NFC composition for common Latin-1 / Latin Extended-A combining pairs
/// (such as macOS APFS NFD filenames vs Google Takeout NFC JSON titles) plus
/// algorithmic Hangul Jamo composition (Unicode Standard §3.12).
pub fn normalize_nfc(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut iter = input.chars().peekable();
    while let Some(ch) = iter.next() {
        // Algorithmic Hangul L + V (+ T) composition
        if ('\u{1100}'..='\u{1112}').contains(&ch)
            && let Some(&v) = iter.peek()
            && ('\u{1161}'..='\u{1175}').contains(&v)
        {
            iter.next();
            let l_idx = (ch as u32) - 0x1100;
            let v_idx = (v as u32) - 0x1161;
            let mut s = 0xAC00 + (l_idx * 21 + v_idx) * 28;
            if let Some(&t) = iter.peek()
                && ('\u{11A8}'..='\u{11C2}').contains(&t)
            {
                iter.next();
                s += (t as u32) - 0x11A7;
            }
            if let Some(composed) = char::from_u32(s) {
                out.push(composed);
                continue;
            }
        }
        let mut current = ch;
        while let Some(&next) = iter.peek() {
            if let Some(composed) = compose_latin(current, next) {
                current = composed;
                iter.next();
            } else {
                break;
            }
        }
        out.push(current);
    }
    out
}

fn compose_latin(base: char, comb: char) -> Option<char> {
    match (base, comb) {
        // Grave (U+0300)
        ('A', '\u{0300}') => Some('À'),
        ('E', '\u{0300}') => Some('È'),
        ('I', '\u{0300}') => Some('Ì'),
        ('O', '\u{0300}') => Some('Ò'),
        ('U', '\u{0300}') => Some('Ù'),
        ('a', '\u{0300}') => Some('à'),
        ('e', '\u{0300}') => Some('è'),
        ('i', '\u{0300}') => Some('ì'),
        ('o', '\u{0300}') => Some('ò'),
        ('u', '\u{0300}') => Some('ù'),
        // Acute (U+0301)
        ('A', '\u{0301}') => Some('Á'),
        ('E', '\u{0301}') => Some('É'),
        ('I', '\u{0301}') => Some('Í'),
        ('O', '\u{0301}') => Some('Ó'),
        ('U', '\u{0301}') => Some('Ú'),
        ('Y', '\u{0301}') => Some('Ý'),
        ('C', '\u{0301}') => Some('Ć'),
        ('N', '\u{0301}') => Some('Ń'),
        ('S', '\u{0301}') => Some('Ś'),
        ('Z', '\u{0301}') => Some('Ź'),
        ('a', '\u{0301}') => Some('á'),
        ('e', '\u{0301}') => Some('é'),
        ('i', '\u{0301}') => Some('í'),
        ('o', '\u{0301}') => Some('ó'),
        ('u', '\u{0301}') => Some('ú'),
        ('y', '\u{0301}') => Some('ý'),
        ('c', '\u{0301}') => Some('ć'),
        ('n', '\u{0301}') => Some('ń'),
        ('s', '\u{0301}') => Some('ś'),
        ('z', '\u{0301}') => Some('ź'),
        // Circumflex (U+0302)
        ('A', '\u{0302}') => Some('Â'),
        ('E', '\u{0302}') => Some('Ê'),
        ('I', '\u{0302}') => Some('Î'),
        ('O', '\u{0302}') => Some('Ô'),
        ('U', '\u{0302}') => Some('Û'),
        ('a', '\u{0302}') => Some('â'),
        ('e', '\u{0302}') => Some('ê'),
        ('i', '\u{0302}') => Some('î'),
        ('o', '\u{0302}') => Some('ô'),
        ('u', '\u{0302}') => Some('û'),
        // Tilde (U+0303)
        ('A', '\u{0303}') => Some('Ã'),
        ('N', '\u{0303}') => Some('Ñ'),
        ('O', '\u{0303}') => Some('Õ'),
        ('a', '\u{0303}') => Some('ã'),
        ('n', '\u{0303}') => Some('ñ'),
        ('o', '\u{0303}') => Some('õ'),
        // Diaeresis (U+0308)
        ('A', '\u{0308}') => Some('Ä'),
        ('E', '\u{0308}') => Some('Ë'),
        ('I', '\u{0308}') => Some('Ï'),
        ('O', '\u{0308}') => Some('Ö'),
        ('U', '\u{0308}') => Some('Ü'),
        ('Y', '\u{0308}') => Some('Ÿ'),
        ('a', '\u{0308}') => Some('ä'),
        ('e', '\u{0308}') => Some('ë'),
        ('i', '\u{0308}') => Some('ï'),
        ('o', '\u{0308}') => Some('ö'),
        ('u', '\u{0308}') => Some('ü'),
        ('y', '\u{0308}') => Some('ÿ'),
        // Ring above (U+030A)
        ('A', '\u{030A}') => Some('Å'),
        ('a', '\u{030A}') => Some('å'),
        ('U', '\u{030A}') => Some('Ů'),
        ('u', '\u{030A}') => Some('ů'),
        // Caron (U+030C)
        ('C', '\u{030C}') => Some('Č'),
        ('c', '\u{030C}') => Some('č'),
        ('S', '\u{030C}') => Some('Š'),
        ('s', '\u{030C}') => Some('š'),
        ('Z', '\u{030C}') => Some('Ž'),
        ('z', '\u{030C}') => Some('ž'),
        ('R', '\u{030C}') => Some('Ř'),
        ('r', '\u{030C}') => Some('ř'),
        ('E', '\u{030C}') => Some('Ě'),
        ('e', '\u{030C}') => Some('ě'),
        // Cedilla (U+0327)
        ('C', '\u{0327}') => Some('Ç'),
        ('c', '\u{0327}') => Some('ç'),
        ('S', '\u{0327}') => Some('Ş'),
        ('s', '\u{0327}') => Some('ş'),
        // Breve (U+0306) & Dot above (U+0307) & Ogonek (U+0328)
        ('G', '\u{0306}') => Some('Ğ'),
        ('g', '\u{0306}') => Some('ğ'),
        ('A', '\u{0306}') => Some('Ă'),
        ('a', '\u{0306}') => Some('ă'),
        ('I', '\u{0307}') => Some('İ'),
        ('Z', '\u{0307}') => Some('Ż'),
        ('z', '\u{0307}') => Some('ż'),
        ('A', '\u{0328}') => Some('Ą'),
        ('a', '\u{0328}') => Some('ą'),
        ('E', '\u{0328}') => Some('Ę'),
        ('e', '\u{0328}') => Some('ę'),
        _ => None,
    }
}

pub(crate) fn is_windows_reserved(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_component(s: &str, limit: usize) -> String {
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
}

/// Sanitize a basename while preserving the original filename when safe and non-colliding.
/// Appends a deterministic suffix only when `force_suffix` is true, when the stem is empty,
/// or when the stem is a Windows reserved device name.
pub fn safe_filename(path: &str, key: &str, force_suffix: bool) -> String {
    let base = path.rsplit('/').next().unwrap_or("file");
    let (raw_stem, raw_ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, e),
        _ => (base, ""),
    };
    let stem = sanitize_component(raw_stem, 120)
        .trim_matches([' ', '.'])
        .to_owned();
    let ext = sanitize_component(raw_ext, 12)
        .trim_end_matches([' ', '.'])
        .to_owned();
    let suffix = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    if !force_suffix && !stem.is_empty() && !is_windows_reserved(&stem) {
        format!("{stem}{suffix}")
    } else {
        let short_stem: String = stem.chars().take(64).collect();
        format!("{short_stem}--{}{suffix}", &key[..16])
    }
}

/// Sanitize a multi-segment relative source path for `{original_path}` organization.
pub fn safe_relative_dir(path: &str) -> String {
    let Some((dir, _)) = path.rsplit_once('/') else {
        return String::new();
    };
    let mut parts = Vec::new();
    for segment in dir.split('/') {
        let clean = sanitize_component(segment, 64)
            .trim_matches([' ', '.'])
            .to_owned();
        if clean.is_empty() || clean == "." || clean == ".." {
            continue;
        }
        if is_windows_reserved(&clean) {
            parts.push(format!("{clean}_"));
        } else {
            parts.push(clean);
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_json_without_album_data_is_not_misclassified_as_sidecar() {
        let modern_album = br#"{"title":"Vacaciones 2024","description":"Playa","access":"protected","date":{"timestamp":"1700000000"},"geoData":{"latitude":40.4,"longitude":-3.7}}"#;
        let parsed = Sidecar::parse(
            "Takeout/Google Photos/Vacaciones/metadata.json",
            modern_album,
        );
        assert_eq!(parsed.kind, "album");
        assert_eq!(parsed.title.as_deref(), Some("Vacaciones 2024"));

        let legacy_album = br#"{"albumData":{},"title":"Legacy"}"#;
        let parsed_legacy = Sidecar::parse("Takeout/Album/metadata.json", legacy_album);
        assert_eq!(parsed_legacy.kind, "album");
    }

    #[test]
    fn photo_sidecar_and_extended_signatures() {
        let photo_json = br#"{"title":"IMG_001.jpg","photoTakenTime":{"timestamp":"1700000000"}}"#;
        let parsed = Sidecar::parse("Photos/IMG_001.jpg.supplemental-metadata.json", photo_json);
        assert_eq!(parsed.kind, "sidecar");
        assert_eq!(parsed.target.as_deref(), Some("Photos/IMG_001.jpg"));
        assert_eq!(parsed.captured, Some(1700000000));

        assert_eq!(signature(b"BM\x00\x00"), Some("photo"));
        assert_eq!(signature(b"\x1a\x45\xdf\xa3xxxx"), Some("video"));
        assert_eq!(signature(b"\x00\x00\x00\x18ftypcrx "), Some("photo"));
        assert_eq!(signature(b"\x00\x00\x00\x18ftyp3gp5"), Some("video"));
        assert_eq!(signature(b"\x00\x00\x00\x18ftypisom"), Some("video"));
        assert_eq!(signature(b"FUJIFILMCCD-RAW "), Some("photo"));
    }

    #[test]
    fn nfc_composition_handles_macos_nfd_and_hangul() {
        // "e\u{0301}te\u{0301}.jpg" (NFD) -> "été.jpg" (NFC)
        assert_eq!(normalize_nfc("e\u{0301}te\u{0301}.jpg"), "été.jpg");
        assert_eq!(normalize_nfc("Espan\u{0303}a 2024"), "España 2024");
        // Hangul: ᄀ (1100) + ᅡ (1161) + ᆨ (11A8) -> 각 (AC01)
        assert_eq!(normalize_nfc("\u{1100}\u{1161}\u{11A8}"), "각");
    }

    #[test]
    fn safe_filename_preserves_clean_names_and_guards_reserved() {
        let digest = "a".repeat(32);
        assert_eq!(
            safe_filename("Fotos/IMG_0001.jpg", &digest, false),
            "IMG_0001.jpg"
        );
        assert_eq!(
            safe_filename("Fotos/CON.jpg", &digest, false),
            "CON--aaaaaaaaaaaaaaaa.jpg"
        );
        assert_eq!(
            safe_filename("Fotos/IMG_0001.jpg", &digest, true),
            "IMG_0001--aaaaaaaaaaaaaaaa.jpg"
        );
    }
}
