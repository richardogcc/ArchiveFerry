use crate::contracts::{EntryVisitor, SourceAdapter, SourceCapabilities, SourceEntry};
use anyhow::{Context, Result, bail, ensure};
use flate2::read::{DeflateDecoder, MultiGzDecoder};
use rawzip::{CompressionMethod, FileReader, ZipArchive, ZipArchiveEntryWayfinder};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

const GIB: u64 = 1 << 30;
const MAX_MEMBER: u64 = 64 * GIB;
const MAX_PART: u64 = 4 * 1024 * GIB;
const MAX_ENTRIES: u64 = 4_000_000;

pub type Entry<'a> = SourceEntry<'a>;
type Visitor<'a> = EntryVisitor<'a>;
pub type ReaderOpener<'a> =
    dyn FnMut(&mut dyn FnMut(&mut dyn Read) -> Result<()>) -> Result<()> + 'a;
pub type LazyVisitor<'a> = dyn FnMut(SourceEntry<'_>, &mut ReaderOpener<'_>) -> Result<()> + 'a;
pub type QuarantineSink<'a> = dyn FnMut(&str, u64, &str) -> Result<()> + 'a;

/// Local filesystem, ZIP and TGZ source adapter.
pub struct LocalSourceAdapter;

impl SourceAdapter for LocalSourceAdapter {
    fn capabilities(&self) -> SourceCapabilities {
        SourceCapabilities {
            id: "local-fs-zip-tgz",
            read_only: true,
            supports_random_access: true,
            preserves_internal_paths: true,
        }
    }

    fn visit(&self, root: &Path, visitor: &mut EntryVisitor<'_>) -> Result<()> {
        visit(root, visitor)
    }
}

pub(crate) fn safe_name(path: &str) -> Result<String> {
    ensure!(
        path.len() <= 16384 && !path.contains(['\\', '\0']),
        "invalid entry path"
    );
    ensure!(
        !path.starts_with('/') && path.as_bytes().get(1).is_none_or(|c| *c != b':'),
        "unsafe entry path {path:?}"
    );
    let mut parts = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => (),
            ".." => bail!("unsafe entry path {path:?}"),
            other => parts.push(other),
        }
    }
    Ok(parts.join("/"))
}

#[derive(Default)]
struct Budget {
    entries: u64,
    bytes: u64,
}

impl Budget {
    fn check_and_prepare(&mut self, item: &Entry<'_>) -> Result<String> {
        self.entries += 1;
        ensure!(
            self.entries <= MAX_ENTRIES && item.size <= MAX_MEMBER,
            "input exceeds entry limits"
        );
        self.bytes = self
            .bytes
            .checked_add(item.size)
            .context("input exceeds expansion limit")?;
        ensure!(self.bytes <= MAX_PART, "input exceeds expansion limit");
        ensure!(
            !item.directory || item.size == 0,
            "directory contains payload"
        );
        let name = safe_name(item.name)?;
        ensure!(item.directory || !name.is_empty(), "missing filename");
        Ok(name)
    }
}

fn is_supported_archive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".zip") || lower.ends_with(".tgz") || lower.ends_with(".tar.gz")
}

fn is_ignorable_os_junk(name: &str) -> bool {
    name.starts_with('.')
        || name.eq_ignore_ascii_case("thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
}

/// If `dir` is a real directory whose visible direct children are exclusively regular archive
/// files (`.zip`, `.tgz`, `.tar.gz`) with no subdirectories, symlinks, or loose media files,
/// returns those archive paths sorted by filename so selecting a folder of Google Takeout parts
/// expands them automatically instead of copying opaque `.zip` blobs.
pub fn expand_archive_directory(dir: &Path) -> Option<Vec<PathBuf>> {
    let meta = fs::symlink_metadata(dir).ok()?;
    if meta.is_symlink() || !meta.is_dir() {
        return None;
    }
    let rd = fs::read_dir(dir).ok()?;
    let mut archives = Vec::new();
    for entry in rd {
        let entry = entry.ok()?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignorable_os_junk(&name) {
            continue;
        }
        let path = entry.path();
        let emeta = fs::symlink_metadata(&path).ok()?;
        if emeta.is_symlink() || !emeta.is_file() || !is_supported_archive_name(&name) {
            return None;
        }
        archives.push(path);
    }
    if archives.is_empty() {
        return None;
    }
    archives.sort();
    Some(archives)
}

const STREAM_READER_BUF: usize = 256 * 1024;

#[derive(Clone)]
pub(crate) enum IndexedSourceKind {
    Directory,
    Zip(PathBuf),
}

pub(crate) enum IndexedEntryLocator {
    DirectoryFile(PathBuf),
    Zip {
        method: CompressionMethod,
        wayfinder: ZipArchiveEntryWayfinder,
    },
}

pub(crate) struct IndexedEntry {
    pub(crate) name: String,
    pub(crate) ordinal: u64,
    pub(crate) size: u64,
    pub(crate) directory: bool,
    pub(crate) locator: IndexedEntryLocator,
}

pub(crate) struct QuarantinedSourceEntry {
    pub(crate) path: String,
    pub(crate) ordinal: u64,
    pub(crate) reason: String,
}

pub(crate) struct IndexedPart {
    pub(crate) kind: IndexedSourceKind,
    pub(crate) entries: Vec<IndexedEntry>,
    pub(crate) quarantined: Vec<QuarantinedSourceEntry>,
    pub(crate) total_bytes: u64,
}

/// Per-worker reader cache so parallel workers open each ZIP file handle once and reuse it
/// across all entries via lock-free random access (`pread`).
pub(crate) struct WorkerSourceHandle {
    zip: Option<ZipArchive<FileReader>>,
}

impl WorkerSourceHandle {
    pub(crate) fn open(kind: &IndexedSourceKind) -> Result<Self> {
        match kind {
            IndexedSourceKind::Directory => Ok(Self { zip: None }),
            IndexedSourceKind::Zip(path) => {
                let file = File::open(path)?;
                let mut buf = vec![0; rawzip::RECOMMENDED_BUFFER_SIZE];
                let zip = ZipArchive::from_file(file, &mut buf)?;
                Ok(Self { zip: Some(zip) })
            }
        }
    }

    pub(crate) fn read_entry<T>(
        &self,
        entry: &IndexedEntry,
        f: impl FnOnce(&mut dyn Read) -> Result<T>,
    ) -> Result<T> {
        if entry.directory {
            return f(&mut io::empty());
        }
        match &entry.locator {
            IndexedEntryLocator::DirectoryFile(path) => {
                let mut file = File::open(path)?;
                f(&mut file)
            }
            IndexedEntryLocator::Zip { method, wayfinder } => {
                let zip = self
                    .zip
                    .as_ref()
                    .context("missing worker ZIP archive handle")?;
                let data = zip.get_entry(*wayfinder)?;
                let buffered = BufReader::with_capacity(STREAM_READER_BUF, data.reader());
                match *method {
                    CompressionMethod::STORE => f(&mut data.verifying_reader(buffered)),
                    CompressionMethod::DEFLATE => {
                        f(&mut data.verifying_reader(DeflateDecoder::new(buffered)))
                    }
                    other => bail!("unsupported ZIP compression {other:?}"),
                }
            }
        }
    }
}

/// Fast metadata-only pre-index for random-access sources (directories and `.zip` archives).
/// Returns `Ok(None)` for sequential streams (`.tgz` / `.tar.gz`), which fall back to streaming.
pub(crate) fn index_random_access_part(
    path: &Path,
    quarantine_errors: bool,
) -> Result<Option<IndexedPart>> {
    let mut budget = Budget::default();
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        let mut entries = Vec::new();
        let mut quarantined = Vec::new();
        let mut total_bytes = 0u64;
        for entry in WalkDir::new(path)
            .min_depth(1)
            .follow_links(false)
            .sort_by_file_name()
        {
            let entry = match entry {
                Ok(e) => e,
                Err(err) => {
                    if quarantine_errors {
                        let p = err
                            .path()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "<unreadable>".to_owned());
                        quarantined.push(QuarantinedSourceEntry {
                            path: p,
                            ordinal: budget.entries,
                            reason: format!("directory read error: {err}"),
                        });
                        budget.entries += 1;
                        continue;
                    }
                    return Err(err.into());
                }
            };
            let relative = entry.path().strip_prefix(path)?;
            let Some(raw_str) = relative.to_str() else {
                if quarantine_errors {
                    quarantined.push(QuarantinedSourceEntry {
                        path: relative.to_string_lossy().into_owned(),
                        ordinal: budget.entries,
                        reason: "non-UTF-8 input path".to_owned(),
                    });
                    budget.entries += 1;
                    continue;
                }
                bail!("non-UTF-8 input path");
            };
            let raw_name = raw_str.replace(std::path::MAIN_SEPARATOR, "/");
            let ty = entry.file_type();
            if !(ty.is_dir() || ty.is_file()) {
                if quarantine_errors {
                    quarantined.push(QuarantinedSourceEntry {
                        path: raw_name,
                        ordinal: 0,
                        reason: "unsupported link or special file".to_owned(),
                    });
                    continue;
                }
                bail!("unsupported link or special file {raw_name:?}");
            }
            let size = if ty.is_file() {
                match entry.metadata() {
                    Ok(m) => m.len(),
                    Err(err) => {
                        if quarantine_errors {
                            quarantined.push(QuarantinedSourceEntry {
                                path: raw_name,
                                ordinal: 0,
                                reason: format!("metadata error: {err}"),
                            });
                            continue;
                        }
                        return Err(err.into());
                    }
                }
            } else {
                0
            };
            let raw_item = Entry {
                name: &raw_name,
                ordinal: 0,
                directory: ty.is_dir(),
                size,
            };
            let clean = match budget.check_and_prepare(&raw_item) {
                Ok(c) => c,
                Err(err) => {
                    if quarantine_errors {
                        quarantined.push(QuarantinedSourceEntry {
                            path: raw_name,
                            ordinal: 0,
                            reason: format!("{err:#}"),
                        });
                        continue;
                    }
                    return Err(err);
                }
            };
            total_bytes = total_bytes.saturating_add(size);
            entries.push(IndexedEntry {
                name: clean,
                ordinal: 0,
                size,
                directory: ty.is_dir(),
                locator: IndexedEntryLocator::DirectoryFile(entry.path().to_path_buf()),
            });
        }
        return Ok(Some(IndexedPart {
            kind: IndexedSourceKind::Directory,
            entries,
            quarantined,
            total_bytes,
        }));
    }

    ensure!(
        meta.is_file(),
        "source must be a regular archive or directory"
    );
    let name = path.to_string_lossy().to_ascii_lowercase();
    if !name.ends_with(".zip") {
        return Ok(None);
    }

    let file = File::open(path)?;
    let mut buf = vec![0; rawzip::RECOMMENDED_BUFFER_SIZE];
    let zip = ZipArchive::from_file(file, &mut buf)?;
    let mut zip_entries = zip.entries(&mut buf);
    let mut entries =
        Vec::with_capacity(usize::try_from(zip.entries_hint().min(1_000_000)).unwrap_or(0));
    let mut quarantined = Vec::new();
    let mut total_bytes = 0u64;

    while let Some(e) = zip_entries.next_entry()? {
        let ordinal = budget.entries;
        let raw = e.file_path();
        let lossy_name = String::from_utf8_lossy(raw.as_ref()).into_owned();
        let flags = e.flags();
        if flags.is_encrypted() || flags.has_strong_encryption() || flags.is_masked() {
            if quarantine_errors {
                budget.entries += 1;
                quarantined.push(QuarantinedSourceEntry {
                    path: lossy_name,
                    ordinal,
                    reason: "encrypted ZIP entry not supported".to_owned(),
                });
                continue;
            }
            bail!("encrypted ZIP not supported");
        }
        let mode = e.mode().value() & 0o170000;
        if !matches!(mode, 0 | 0o100000 | 0o040000) {
            if quarantine_errors {
                budget.entries += 1;
                quarantined.push(QuarantinedSourceEntry {
                    path: lossy_name,
                    ordinal,
                    reason: "unsupported ZIP link or special entry".to_owned(),
                });
                continue;
            }
            bail!("unsupported ZIP link or special entry");
        }
        let raw_name = match std::str::from_utf8(raw.as_ref()) {
            Ok(s) => s,
            Err(err) => {
                if quarantine_errors {
                    budget.entries += 1;
                    quarantined.push(QuarantinedSourceEntry {
                        path: lossy_name,
                        ordinal,
                        reason: format!("non-UTF-8 ZIP path: {err}"),
                    });
                    continue;
                }
                return Err(err.into());
            }
        };
        let size = e.uncompressed_size_hint();
        if size
            > e.compressed_size_hint()
                .saturating_mul(1024)
                .saturating_add(1 << 20)
        {
            if quarantine_errors {
                budget.entries += 1;
                quarantined.push(QuarantinedSourceEntry {
                    path: raw_name.to_owned(),
                    ordinal,
                    reason: "ZIP ratio exceeds limit".to_owned(),
                });
                continue;
            }
            bail!("ZIP ratio exceeds limit");
        }
        let directory = e.is_dir() || mode == 0o040000;
        let raw_item = Entry {
            name: raw_name,
            ordinal,
            size,
            directory,
        };
        let clean = match budget.check_and_prepare(&raw_item) {
            Ok(c) => c,
            Err(err) => {
                if quarantine_errors {
                    quarantined.push(QuarantinedSourceEntry {
                        path: raw_name.to_owned(),
                        ordinal,
                        reason: format!("{err:#}"),
                    });
                    continue;
                }
                return Err(err);
            }
        };
        let method = e.compression_method();
        if !matches!(
            method,
            CompressionMethod::STORE | CompressionMethod::DEFLATE
        ) {
            if quarantine_errors {
                quarantined.push(QuarantinedSourceEntry {
                    path: clean,
                    ordinal,
                    reason: format!("unsupported ZIP compression {method:?}"),
                });
                continue;
            }
            bail!("unsupported ZIP compression {method:?}");
        }
        total_bytes = total_bytes.saturating_add(size);
        entries.push(IndexedEntry {
            name: clean,
            ordinal,
            size,
            directory,
            locator: IndexedEntryLocator::Zip {
                method,
                wayfinder: e.wayfinder(),
            },
        });
    }
    ensure!(
        budget.entries == zip.entries_hint(),
        "incomplete ZIP directory"
    );
    Ok(Some(IndexedPart {
        kind: IndexedSourceKind::Zip(path.to_path_buf()),
        entries,
        quarantined,
        total_bytes,
    }))
}

pub fn visit(path: &Path, callback: &mut Visitor<'_>) -> Result<()> {
    visit_lazy(path, &mut |item, open| {
        open(&mut |reader| callback(item.clone(), reader))
    })
}

/// Visit entries while quarantining individual unreadable, symlinked, unsafe or corrupt entries
/// instead of aborting the entire export.
pub fn visit_quarantining(
    path: &Path,
    on_quarantine: &mut QuarantineSink<'_>,
    callback: &mut Visitor<'_>,
) -> Result<()> {
    visit_internal(path, Some(on_quarantine), &mut |item, open| {
        open(&mut |reader| callback(item.clone(), reader))
    })
}

/// Lazy variant of `visit_quarantining` for replay/resume on jobs with quarantined entries.
pub fn visit_quarantining_lazy(
    path: &Path,
    on_quarantine: &mut QuarantineSink<'_>,
    callback: &mut LazyVisitor<'_>,
) -> Result<()> {
    visit_internal(path, Some(on_quarantine), callback)
}

/// Visit entries in a directory, ZIP or TGZ lazily: `open` is only invoked if the caller
/// decides to read the payload (leveraging random access in directories and ZIPs).
pub fn visit_lazy(path: &Path, callback: &mut LazyVisitor<'_>) -> Result<()> {
    visit_internal(path, None, callback)
}

fn visit_internal(
    path: &Path,
    mut quarantine: Option<&mut QuarantineSink<'_>>,
    callback: &mut LazyVisitor<'_>,
) -> Result<()> {
    let mut budget = Budget::default();
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for entry in WalkDir::new(path)
            .min_depth(1)
            .follow_links(false)
            .sort_by_file_name()
        {
            let entry = match entry {
                Ok(e) => e,
                Err(err) => {
                    if let Some(q) = quarantine.as_deref_mut() {
                        let p = err
                            .path()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "<unreadable>".to_owned());
                        q(&p, budget.entries, &format!("directory read error: {err}"))?;
                        budget.entries += 1;
                        continue;
                    }
                    return Err(err.into());
                }
            };
            let relative = entry.path().strip_prefix(path)?;
            let Some(raw_str) = relative.to_str() else {
                if let Some(q) = quarantine.as_deref_mut() {
                    q(
                        &relative.to_string_lossy(),
                        budget.entries,
                        "non-UTF-8 input path",
                    )?;
                    budget.entries += 1;
                    continue;
                }
                bail!("non-UTF-8 input path");
            };
            let raw_name = raw_str.replace(std::path::MAIN_SEPARATOR, "/");
            let ty = entry.file_type();
            if !(ty.is_dir() || ty.is_file()) {
                if let Some(q) = quarantine.as_deref_mut() {
                    q(&raw_name, 0, "unsupported link or special file")?;
                    continue;
                }
                bail!("unsupported link or special file {raw_name:?}");
            }
            let size = if ty.is_file() {
                match entry.metadata() {
                    Ok(m) => m.len(),
                    Err(err) => {
                        if let Some(q) = quarantine.as_deref_mut() {
                            q(&raw_name, 0, &format!("metadata error: {err}"))?;
                            continue;
                        }
                        return Err(err.into());
                    }
                }
            } else {
                0
            };
            let raw_item = Entry {
                name: &raw_name,
                ordinal: 0,
                directory: ty.is_dir(),
                size,
            };
            let clean = match budget.check_and_prepare(&raw_item) {
                Ok(c) => c,
                Err(err) => {
                    if let Some(q) = quarantine.as_deref_mut() {
                        q(&raw_name, 0, &format!("{err:#}"))?;
                        continue;
                    }
                    return Err(err);
                }
            };
            let item = Entry {
                name: &clean,
                ..raw_item
            };
            let entry_path = entry.path();
            let mut open = |f: &mut dyn FnMut(&mut dyn Read) -> Result<()>| -> Result<()> {
                if ty.is_dir() {
                    f(&mut io::empty())
                } else {
                    f(&mut File::open(entry_path)?)
                }
            };
            if let Err(err) = callback(item, &mut open).with_context(|| format!("entry {clean:?}"))
            {
                if let Some(q) = quarantine.as_deref_mut() {
                    q(&clean, 0, &format!("{err:#}"))?;
                    continue;
                }
                return Err(err);
            }
        }
        return Ok(());
    }
    ensure!(
        meta.is_file(),
        "source must be a regular archive or directory"
    );
    let name = path.to_string_lossy().to_ascii_lowercase();
    let file = File::open(path)?;
    if name.ends_with(".zip") {
        let mut buf = vec![0; rawzip::RECOMMENDED_BUFFER_SIZE];
        let zip = ZipArchive::from_file(file, &mut buf)?;
        let mut entries = zip.entries(&mut buf);
        while let Some(e) = entries.next_entry()? {
            let ordinal = budget.entries;
            let raw = e.file_path();
            let lossy_name = String::from_utf8_lossy(raw.as_ref()).into_owned();
            let flags = e.flags();
            if flags.is_encrypted() || flags.has_strong_encryption() || flags.is_masked() {
                if let Some(q) = quarantine.as_deref_mut() {
                    budget.entries += 1;
                    q(&lossy_name, ordinal, "encrypted ZIP entry not supported")?;
                    continue;
                }
                bail!("encrypted ZIP not supported");
            }
            let mode = e.mode().value() & 0o170000;
            if !matches!(mode, 0 | 0o100000 | 0o040000) {
                if let Some(q) = quarantine.as_deref_mut() {
                    budget.entries += 1;
                    q(
                        &lossy_name,
                        ordinal,
                        "unsupported ZIP link or special entry",
                    )?;
                    continue;
                }
                bail!("unsupported ZIP link or special entry");
            }
            let raw_name = match std::str::from_utf8(raw.as_ref()) {
                Ok(s) => s,
                Err(err) => {
                    if let Some(q) = quarantine.as_deref_mut() {
                        budget.entries += 1;
                        q(&lossy_name, ordinal, &format!("non-UTF-8 ZIP path: {err}"))?;
                        continue;
                    }
                    return Err(err.into());
                }
            };
            let size = e.uncompressed_size_hint();
            if size
                > e.compressed_size_hint()
                    .saturating_mul(1024)
                    .saturating_add(1 << 20)
            {
                if let Some(q) = quarantine.as_deref_mut() {
                    budget.entries += 1;
                    q(raw_name, ordinal, "ZIP ratio exceeds limit")?;
                    continue;
                }
                bail!("ZIP ratio exceeds limit");
            }
            let raw_item = Entry {
                name: raw_name,
                ordinal,
                size,
                directory: e.is_dir() || mode == 0o040000,
            };
            let clean = match budget.check_and_prepare(&raw_item) {
                Ok(c) => c,
                Err(err) => {
                    if let Some(q) = quarantine.as_deref_mut() {
                        q(raw_name, ordinal, &format!("{err:#}"))?;
                        continue;
                    }
                    return Err(err);
                }
            };
            let item = Entry {
                name: &clean,
                ..raw_item
            };
            let method = e.compression_method();
            if !matches!(
                method,
                CompressionMethod::STORE | CompressionMethod::DEFLATE
            ) {
                if let Some(q) = quarantine.as_deref_mut() {
                    q(
                        &clean,
                        ordinal,
                        &format!("unsupported ZIP compression {method:?}"),
                    )?;
                    continue;
                }
                bail!("unsupported ZIP compression {method:?}");
            }
            let wayfinder = e.wayfinder();
            let mut open = |f: &mut dyn FnMut(&mut dyn Read) -> Result<()>| -> Result<()> {
                let data = zip.get_entry(wayfinder)?;
                let buffered = BufReader::with_capacity(STREAM_READER_BUF, data.reader());
                match method {
                    CompressionMethod::STORE => f(&mut data.verifying_reader(buffered)),
                    CompressionMethod::DEFLATE => {
                        f(&mut data.verifying_reader(DeflateDecoder::new(buffered)))
                    }
                    other => bail!("unsupported ZIP compression {other:?}"),
                }
            };
            if let Err(err) = callback(item, &mut open).with_context(|| format!("entry {clean:?}"))
            {
                if let Some(q) = quarantine.as_deref_mut() {
                    q(&clean, ordinal, &format!("{err:#}"))?;
                    continue;
                }
                return Err(err);
            }
        }
        ensure!(
            budget.entries == zip.entries_hint(),
            "incomplete ZIP directory"
        );
    } else if name.ends_with(".tgz") || name.ends_with(".tar.gz") {
        // Count expanded TAR bytes including headers, extensions and trailing padding.
        let limit = MAX_PART.min(meta.len().saturating_mul(1024).saturating_add(1 << 20));
        let mut stream = BufReader::with_capacity(
            STREAM_READER_BUF,
            MultiGzDecoder::new(BufReader::with_capacity(STREAM_READER_BUF, file)),
        )
        .take(limit + 1);
        visit_tar(&mut stream, &mut budget, callback)?;
        ensure!(stream.limit() != 0, "TGZ expansion exceeds limit");
    } else {
        bail!("expected a directory, ZIP, TGZ or tar.gz");
    }
    Ok(())
}

fn is_safe_pax_metadata_key(key: &str) -> bool {
    matches!(
        key,
        "atime"
            | "mtime"
            | "ctime"
            | "uid"
            | "gid"
            | "uname"
            | "gname"
            | "comment"
            | "hdrcharset"
            | "SCHILY.fflags"
            | "SCHILY.devmajor"
            | "SCHILY.devminor"
            | "SCHILY.ino"
            | "SCHILY.nlink"
    ) || key.starts_with("LIBARCHIVE.xattr.")
        || key.starts_with("SCHILY.xattr.")
}

fn visit_tar(
    input: &mut dyn Read,
    budget: &mut Budget,
    callback: &mut LazyVisitor<'_>,
) -> Result<()> {
    let mut block = [0; 512];
    let mut extended_name = None;
    let mut extended_size: Option<u64> = None;
    loop {
        input
            .read_exact(&mut block)
            .context("incomplete TAR header or terminator")?;
        if block == [0; 512] {
            ensure!(
                extended_name.is_none() && extended_size.is_none(),
                "orphan TAR extension"
            );
            input.read_exact(&mut block)?;
            ensure!(block == [0; 512], "incomplete TAR terminator");
            let mut tail = [0; 8192];
            loop {
                let n = input.read(&mut tail)?;
                if n == 0 {
                    return Ok(());
                }
                ensure!(
                    tail[..n].iter().all(|&b| b == 0),
                    "unexpected data after TAR terminator"
                );
            }
        }
        let h = tar::Header::from_byte_slice(&block);
        let sum: u32 = block[..148]
            .iter()
            .chain(&block[156..])
            .map(|b| u32::from(*b))
            .sum();
        ensure!(sum + 8 * 32 == h.cksum()?, "invalid TAR header checksum");
        let ty = h.entry_type();
        let header_size = h.entry_size()?;
        if ty.is_gnu_longname() || ty.is_pax_local_extensions() || ty.is_pax_global_extensions() {
            ensure!(header_size <= 64 * 1024, "unsupported TAR extension size");
            if !ty.is_pax_global_extensions() {
                ensure!(
                    extended_name.is_none() && extended_size.is_none(),
                    "unsupported TAR extension nesting"
                );
            }
            let mut payload = (&mut *input).take(header_size);
            let mut data = Vec::new();
            payload.read_to_end(&mut data)?;
            ensure!(payload.limit() == 0, "incomplete TAR payload");
            if ty.is_gnu_longname() {
                extended_name = Some(
                    std::str::from_utf8(&data)?
                        .trim_end_matches('\0')
                        .to_owned(),
                );
            } else {
                for field in tar::PaxExtensions::new(&data) {
                    let field = field?;
                    let key = field.key()?;
                    if key == "path" && !ty.is_pax_global_extensions() {
                        extended_name = Some(field.value()?.to_owned());
                    } else if key == "size" && !ty.is_pax_global_extensions() {
                        let parsed: u64 = field
                            .value()?
                            .parse()
                            .context("invalid PAX size attribute")?;
                        extended_size = Some(parsed);
                    } else if is_safe_pax_metadata_key(key) {
                        // Safe non-payload metadata (xattrs, timestamps, ownership, charset).
                    } else {
                        bail!("unsupported TAR attribute {key:?}");
                    }
                }
            }
            let pad = ((512 - header_size % 512) % 512) as usize;
            input.read_exact(&mut block[..pad])?;
        } else {
            ensure!(
                ty.is_dir() || ty.is_file(),
                "unsupported TAR link or special member"
            );
            let size = extended_size.take().unwrap_or(header_size);
            let mut payload = (&mut *input).take(size);
            let name_bytes = h.path_bytes();
            let raw_name = extended_name
                .take()
                .unwrap_or(std::str::from_utf8(&name_bytes)?.to_owned());
            let raw_item = Entry {
                name: &raw_name,
                ordinal: budget.entries,
                size,
                directory: ty.is_dir(),
            };
            let clean = budget.check_and_prepare(&raw_item)?;
            let item = Entry {
                name: &clean,
                ..raw_item
            };
            let mut opened = false;
            let mut open = |f: &mut dyn FnMut(&mut dyn Read) -> Result<()>| -> Result<()> {
                opened = true;
                f(&mut payload)
            };
            callback(item, &mut open).with_context(|| format!("entry {clean:?}"))?;
            if !opened && payload.limit() > 0 {
                io::copy(&mut payload, &mut io::sink())?;
            }
            ensure!(payload.limit() == 0, "incomplete TAR payload");
            let pad = ((512 - size % 512) % 512) as usize;
            input.read_exact(&mut block[..pad])?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};

    #[test]
    fn safe_name_normalizes_and_rejects_traversal() -> Result<()> {
        assert_eq!(safe_name("./Fotos//./2024/a.jpg")?, "Fotos/2024/a.jpg");
        assert_eq!(safe_name("a/b/")?, "a/b");
        assert!(safe_name("../escape").is_err());
        assert!(safe_name("a/../b").is_err());
        assert!(safe_name("/abs/path").is_err());
        assert!(safe_name("C:drive/file").is_err());
        assert!(safe_name("a\\b").is_err());
        assert!(safe_name("a\0b").is_err());
        Ok(())
    }

    fn pax_record(key: &str, value: &str) -> Vec<u8> {
        let body = format!(" {key}={value}\n");
        let mut len = body.len() + 1;
        loop {
            let candidate = format!("{len}{body}");
            if candidate.len() == len {
                return candidate.into_bytes();
            }
            len = candidate.len();
        }
    }

    fn write_tar_header(buf: &mut Vec<u8>, name: &str, entry_type: tar::EntryType, size: u64) {
        let mut h = tar::Header::new_ustar();
        h.set_path(name).unwrap();
        h.set_entry_type(entry_type);
        h.set_size(size);
        h.set_mode(0o644);
        h.set_cksum();
        buf.extend_from_slice(h.as_bytes());
    }

    fn pad_tar(buf: &mut Vec<u8>, data: &[u8]) {
        buf.extend_from_slice(data);
        let pad = (512 - data.len() % 512) % 512;
        buf.extend(std::iter::repeat_n(0u8, pad));
    }

    #[test]
    fn visit_tar_accepts_pax_xattrs_global_header_and_pax_size() -> Result<()> {
        let mut raw = Vec::new();
        // Global PAX header with comment and hdrcharset
        let mut global = pax_record("comment", "synthetic");
        global.extend(pax_record("hdrcharset", "UTF-8"));
        write_tar_header(
            &mut raw,
            "pax_global_header",
            tar::EntryType::XGlobalHeader,
            global.len() as u64,
        );
        pad_tar(&mut raw, &global);

        // Local PAX header with xattr and explicit size
        let payload = b"hello world!";
        let mut local = pax_record("LIBARCHIVE.xattr.com.apple.quarantine", "0081");
        local.extend(pax_record("size", &payload.len().to_string()));
        local.extend(pax_record("path", "Takeout/Google Photos/clip.mp4"));
        write_tar_header(
            &mut raw,
            "PaxHeaders/clip.mp4",
            tar::EntryType::XHeader,
            local.len() as u64,
        );
        pad_tar(&mut raw, &local);

        write_tar_header(&mut raw, "clip.mp4", tar::EntryType::Regular, 0);
        pad_tar(&mut raw, payload);
        raw.extend(std::iter::repeat_n(0u8, 1024));

        let temp = tempfile::tempdir()?;
        let tgz = temp.path().join("export.tgz");
        {
            let mut gz = GzEncoder::new(File::create(&tgz)?, Compression::default());
            io::Write::write_all(&mut gz, &raw)?;
            gz.finish()?;
        }

        let mut seen = Vec::new();
        visit(&tgz, &mut |entry, reader| {
            let mut body = Vec::new();
            reader.read_to_end(&mut body)?;
            seen.push((entry.name.to_owned(), entry.size, body));
            Ok(())
        })?;
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "Takeout/Google Photos/clip.mp4");
        assert_eq!(seen[0].1, payload.len() as u64);
        assert_eq!(seen[0].2, payload);
        Ok(())
    }

    #[test]
    fn expand_archive_directory_detects_archive_bundles_safely() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let bundle = temp.path().join("Photos Backup");
        fs::create_dir(&bundle)?;
        fs::write(bundle.join(".DS_Store"), b"junk")?;
        fs::write(bundle.join("takeout-002.zip"), b"")?;
        fs::write(bundle.join("takeout-001.zip"), b"")?;
        fs::write(bundle.join("takeout-003.tgz"), b"")?;

        let expanded = expand_archive_directory(&bundle).expect("should expand archive bundle");
        let names: Vec<_> = expanded
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["takeout-001.zip", "takeout-002.zip", "takeout-003.tgz"]
        );

        // Adding a loose photo disables expansion so no non-archive file is ever skipped.
        fs::write(bundle.join("extra.jpg"), b"img")?;
        assert!(expand_archive_directory(&bundle).is_none());

        // Empty directories never expand.
        let empty = temp.path().join("empty");
        fs::create_dir(&empty)?;
        assert!(expand_archive_directory(&empty).is_none());
        Ok(())
    }
}
