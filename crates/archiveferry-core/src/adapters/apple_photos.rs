//! Read-only Apple Photos export and `.photoslibrary/originals/` source adapter.
//!
//! Never opens or modifies Apple's private `Photos.sqlite` database; operates exclusively
//! on exported files or the documented `originals/` / `Masters/` media directories.

use crate::{
    contracts::{EntryVisitor, SourceAdapter, SourceCapabilities},
    source,
};
use anyhow::{Result, bail, ensure};
use std::path::{Path, PathBuf};

pub struct ApplePhotosAdapter;

impl ApplePhotosAdapter {
    /// Resolve the safe read-only media root for an Apple Photos export or `.photoslibrary` bundle.
    /// Rejects internal database directories and only traverses `originals/` or `Masters/` inside a bundle.
    pub fn resolve_media_root(path: &Path) -> Result<PathBuf> {
        ensure!(
            path.is_dir(),
            "Apple Photos source must be a directory or .photoslibrary bundle"
        );
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.ends_with(".photoslibrary") {
            let originals = path.join("originals");
            if originals.is_dir() {
                return Ok(originals);
            }
            let masters = path.join("Masters");
            if masters.is_dir() {
                return Ok(masters);
            }
            bail!(
                "Apple Photos bundle does not contain an accessible originals/ or Masters/ folder"
            );
        }
        Ok(path.to_path_buf())
    }
}

impl SourceAdapter for ApplePhotosAdapter {
    fn capabilities(&self) -> SourceCapabilities {
        SourceCapabilities {
            id: "apple-photos-readonly-originals",
            read_only: true,
            supports_random_access: true,
            preserves_internal_paths: true,
        }
    }

    fn visit(&self, root: &Path, visitor: &mut EntryVisitor<'_>) -> Result<()> {
        let media_root = Self::resolve_media_root(root)?;
        source::visit(&media_root, visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn resolves_originals_inside_photoslibrary_without_touching_database() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let bundle = temp.path().join("Photos.photoslibrary");
        let originals = bundle.join("originals/A");
        fs::create_dir_all(&originals)?;
        fs::create_dir_all(bundle.join("database"))?;
        fs::write(bundle.join("database/Photos.sqlite"), b"private-db")?;
        fs::write(originals.join("IMG_001.heic"), b"synthetic-heic")?;

        let resolved = ApplePhotosAdapter::resolve_media_root(&bundle)?;
        assert_eq!(resolved, bundle.join("originals"));

        let mut seen = Vec::new();
        ApplePhotosAdapter.visit(&bundle, &mut |entry, _reader| {
            if !entry.directory {
                seen.push(entry.name.to_owned());
            }
            Ok(())
        })?;
        assert_eq!(seen, vec!["A/IMG_001.heic"]);
        Ok(())
    }
}
