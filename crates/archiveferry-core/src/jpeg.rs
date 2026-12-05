use anyhow::{Context, Result, bail, ensure};
use std::ops::Range;

/// Accept baseline (`SOF0`) or progressive (`SOF2`) JPEGs with standard JFIF, ICC profile,
/// Adobe APP14 and comment segments. Reject auxiliary image containers, XMP, unknown APP
/// segments, pre-existing EXIF in the source, and any trailing payloads (such as Motion Photos).
pub fn exif_segment(bytes: &[u8], derived: bool) -> Result<Option<Range<usize>>> {
    ensure!(bytes.starts_with(&[0xff, 0xd8]), "expected JPEG SOI");
    let mut pos = 2;
    let mut frame = false;
    let mut progressive = false;
    let mut exif = None;
    loop {
        let marker = bytes.get(pos..pos + 2).context("incomplete JPEG marker")?;
        ensure!(marker[0] == 0xff, "invalid JPEG segment");
        if marker[1] == 0xd9 {
            ensure!(
                frame && pos + 2 == bytes.len(),
                "unexpected JPEG EOI or trailing data"
            );
            ensure!(!derived || exif.is_some(), "derived EXIF missing");
            return Ok(exif);
        }
        let length = bytes
            .get(pos + 2..pos + 4)
            .context("incomplete JPEG length")?;
        let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
        ensure!(length >= 2, "invalid JPEG length");
        let end = pos + 2 + length;
        let body = bytes.get(pos + 4..end).context("truncated JPEG segment")?;
        match marker[1] {
            0xe0 if body.starts_with(b"JFIF\0") => pos = end,
            0xe1 if derived && exif.is_none() && body.starts_with(b"Exif\0\0") => {
                exif = Some(pos..end);
                pos = end;
            }
            0xe2 if body.starts_with(b"ICC_PROFILE\0") => pos = end,
            0xee if body.starts_with(b"Adobe") => pos = end,
            0xc0 if !frame => {
                frame = true;
                pos = end;
            }
            0xc2 if !frame => {
                frame = true;
                progressive = true;
                pos = end;
            }
            0xc4 | 0xdb | 0xdd | 0xfe => pos = end,
            0xda if frame => {
                let mut scan = end;
                let mut next_segment = None;
                while scan < bytes.len() {
                    let Some(offset) = bytes[scan..].iter().position(|&b| b == 0xff) else {
                        break;
                    };
                    let marker_start = scan + offset;
                    scan = marker_start + 1;
                    while bytes.get(scan) == Some(&0xff) {
                        scan += 1;
                    }
                    match bytes.get(scan) {
                        Some(0x00 | 0xd0..=0xd7) => scan += 1,
                        Some(0xd9) if scan + 1 == bytes.len() => {
                            ensure!(!derived || exif.is_some(), "derived EXIF missing");
                            return Ok(exif);
                        }
                        Some(0xc4 | 0xda | 0xdb | 0xdd | 0xfe) if progressive => {
                            // Progressive JPEG starts the next scan or table segment.
                            next_segment = Some(scan - 1);
                            break;
                        }
                        _ => bail!("unsupported JPEG scan, trailing data or additional image"),
                    }
                }
                if let Some(next) = next_segment {
                    pos = next;
                } else {
                    bail!("JPEG missing end-of-image marker");
                }
            }
            _ => bail!(
                "JPEG layout outside verified restoration profile; preserve original and use catalog"
            ),
        }
    }
}

/// Detect whether a JPEG buffer contains a trailing payload after its EOI (`0xff 0xd9`) marker
/// (e.g. Android/Pixel Motion Photos with an appended MP4 container).
/// Returns the byte offset of the trailer if present.
pub fn trailing_payload_offset(bytes: &[u8]) -> Option<usize> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    // Find the first EOI marker after scanning segments or searching from start.
    // Motion Photos append an MP4 (`ftyp` box) immediately after EOI.
    let mut i = 2;
    while i + 1 < bytes.len() {
        if bytes[i] == 0xff && bytes[i + 1] == 0xd9 {
            let after = i + 2;
            if after < bytes.len() {
                return Some(after);
            }
            return None;
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_jpeg(sof_marker: u8, extra_segment: Option<&[u8]>, trailer: &[u8]) -> Vec<u8> {
        let mut out = vec![0xff, 0xd8];
        if let Some(seg) = extra_segment {
            out.extend_from_slice(seg);
        }
        // Minimal SOF + SOS + EOI
        out.extend_from_slice(&[0xff, sof_marker, 0x00, 0x02]);
        out.extend_from_slice(&[0xff, 0xda, 0x00, 0x02, 0x11, 0x22]);
        out.extend_from_slice(&[0xff, 0xd9]);
        out.extend_from_slice(trailer);
        out
    }

    #[test]
    fn accepts_baseline_progressive_and_icc_and_rejects_trailers_and_existing_exif() {
        let baseline = minimal_jpeg(0xc0, None, b"");
        assert!(exif_segment(&baseline, false).unwrap().is_none());

        let mut icc = vec![0xff, 0xe2, 0x00, 0x10];
        icc.extend_from_slice(b"ICC_PROFILE\0\x01\x01");
        let with_icc = minimal_jpeg(0xc2, Some(&icc), b"");
        assert!(exif_segment(&with_icc, false).unwrap().is_none());

        let with_trailer = minimal_jpeg(0xc0, None, b"motion-trailer");
        assert!(exif_segment(&with_trailer, false).is_err());

        let mut exif = vec![0xff, 0xe1, 0x00, 0x08];
        exif.extend_from_slice(b"Exif\0\0");
        let with_exif = minimal_jpeg(0xc0, Some(&exif), b"");
        assert!(exif_segment(&with_exif, false).is_err());
        assert!(exif_segment(&with_exif, true).unwrap().is_some());
    }
}
