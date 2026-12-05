use anyhow::{Context, Result, bail, ensure};
use std::ops::Range;

/// Accept one baseline JPEG with one scan. Reject auxiliary image containers, XMP,
/// APP-specific offsets, pre-existing EXIF and trailing payloads in the source.
pub fn exif_segment(bytes: &[u8], derived: bool) -> Result<Option<Range<usize>>> {
    ensure!(bytes.starts_with(&[0xff, 0xd8]), "expected JPEG SOI");
    let mut pos = 2;
    let mut frame = false;
    let mut exif = None;
    loop {
        let marker = bytes.get(pos..pos + 2).context("incomplete JPEG marker")?;
        ensure!(marker[0] == 0xff, "invalid JPEG segment");
        let length = bytes
            .get(pos + 2..pos + 4)
            .context("incomplete JPEG length")?;
        let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
        ensure!(length >= 2, "invalid JPEG length");
        let end = pos + 2 + length;
        let body = bytes.get(pos + 4..end).context("truncated JPEG segment")?;
        match marker[1] {
            0xe0 if body.starts_with(b"JFIF\0") => (),
            0xe1 if derived && exif.is_none() && body.starts_with(b"Exif\0\0") => {
                exif = Some(pos..end)
            }
            0xc0 if !frame => frame = true,
            0xc4 | 0xdb | 0xdd | 0xfe => (),
            0xda if frame => {
                let mut scan = end;
                while scan < bytes.len() {
                    let Some(offset) = bytes[scan..].iter().position(|&b| b == 0xff) else {
                        break;
                    };
                    scan += offset + 1;
                    while bytes.get(scan) == Some(&0xff) {
                        scan += 1;
                    }
                    match bytes.get(scan) {
                        Some(0x00 | 0xd0..=0xd7) => scan += 1,
                        Some(0xd9) if scan + 1 == bytes.len() => {
                            ensure!(!derived || exif.is_some(), "derived EXIF missing");
                            return Ok(exif);
                        }
                        _ => bail!("unsupported JPEG scan, trailing data or additional image"),
                    }
                }
                bail!("JPEG missing end-of-image marker")
            }
            _ => bail!(
                "JPEG layout outside verified restoration profile; preserve original and use catalog"
            ),
        }
        pos = end;
    }
}
