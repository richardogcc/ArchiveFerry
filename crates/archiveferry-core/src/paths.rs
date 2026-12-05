use anyhow::{Context, Result, bail, ensure};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub fn existing(path: &Path) -> Result<PathBuf> {
    ensure!(
        !fs::symlink_metadata(path)?.is_symlink(),
        "root is a symbolic link"
    );
    let path = path.canonicalize()?;
    ensure!(path.to_str().is_some(), "non-UTF-8 root path");
    Ok(path)
}

/// Return true if `path` is equal to or contained inside `root`.
///
/// Uses canonical prefix matching plus `stat`-based `(dev, ino)` comparison on Unix so
/// traverse-only (`0711`) or sandboxed ancestor directories never fail with `EACCES`/`EPERM`.
pub fn inside(path: &Path, root: &Path) -> Result<bool> {
    if path.starts_with(root) {
        return Ok(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let root_meta = fs::metadata(root)?;
        let target = (root_meta.dev(), root_meta.ino());
        for parent in path.ancestors() {
            match fs::metadata(parent) {
                Ok(meta) if (meta.dev(), meta.ino()) == target => return Ok(true),
                Ok(_) => (),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                    ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(false)
    }
    #[cfg(not(unix))]
    {
        for parent in path.ancestors().filter(|p| p.exists()) {
            match same_file::is_same_file(parent, root) {
                Ok(true) => return Ok(true),
                Ok(false) => (),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => (),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(false)
    }
}

pub fn identity(path: &Path) -> Result<String> {
    let m = fs::symlink_metadata(path)?;
    ensure!(m.is_dir(), "destination must be an existing directory");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}:{}", m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        bail!("destination identity is not yet validated on this OS")
    }
}

pub fn output(root: &Path, relative: &str, create: bool) -> Result<PathBuf> {
    let path = Path::new(relative);
    let mut current = root.to_owned();
    for component in path.parent().context("missing output parent")?.components() {
        let Component::Normal(name) = component else {
            bail!("invalid output path")
        };
        current.push(name);
        if create {
            match fs::create_dir(&current) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
        }
        ensure!(
            fs::symlink_metadata(&current)?.is_dir(),
            "unsafe output directory"
        );
    }
    current.push(path.file_name().context("missing output filename")?);
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_detects_containment_and_disjoint_roots() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let a = root.join("a");
        let nested = a.join("sub");
        let b = root.join("b");
        fs::create_dir_all(&nested)?;
        fs::create_dir_all(&b)?;
        assert!(inside(&a, &a)?);
        assert!(inside(&nested, &a)?);
        assert!(!inside(&a, &nested)?);
        assert!(!inside(&b, &a)?);
        assert!(!inside(&a, &b)?);
        Ok(())
    }

    #[test]
    fn output_rejects_traversal_and_creates_safe_subdirectories() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        assert!(output(&root, "../escape.jpg", true).is_err());
        assert!(output(&root, "Library/../../escape.jpg", true).is_err());
        let ok = output(&root, "Library/2024/05/photo.jpg", true)?;
        assert_eq!(ok, root.join("Library/2024/05/photo.jpg"));
        assert!(root.join("Library/2024/05").is_dir());
        Ok(())
    }
}
