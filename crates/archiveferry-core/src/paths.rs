use anyhow::{Context, Result, bail, ensure};
use std::fs;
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

pub fn inside(path: &Path, root: &Path) -> Result<bool> {
    for parent in path.ancestors().filter(|p| p.exists()) {
        if same_file::is_same_file(parent, root)? {
            return Ok(true);
        }
    }
    Ok(false)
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
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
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
