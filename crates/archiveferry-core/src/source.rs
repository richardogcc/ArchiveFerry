use anyhow::{Context, Result, bail, ensure};
use flate2::read::{DeflateDecoder, MultiGzDecoder};
use rawzip::{CompressionMethod, ZipArchive};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::Path,
};
use walkdir::WalkDir;

const GIB: u64 = 1 << 30;
const MAX_MEMBER: u64 = 64 * GIB;
const MAX_PART: u64 = 4 * 1024 * GIB;
const MAX_ENTRIES: u64 = 4_000_000;

pub struct Entry<'a> {
    pub name: &'a str,
    pub ordinal: u64,
    pub size: u64,
    pub directory: bool,
}
type Visitor<'a> = dyn FnMut(Entry, &mut dyn Read) -> Result<()> + 'a;

fn safe_name(path: &str) -> Result<&str> {
    ensure!(
        path.len() <= 16384 && !path.contains(['\\', '\0']),
        "invalid entry path"
    );
    let path = path.trim_start_matches("./").trim_end_matches('/');
    ensure!(
        !path.starts_with('/')
            && !path.split('/').any(|p| p == "..")
            && path.as_bytes().get(1).is_none_or(|c| *c != b':'),
        "unsafe entry path {path:?}"
    );
    Ok(path)
}

#[derive(Default)]
struct Budget {
    entries: u64,
    bytes: u64,
}

impl Budget {
    fn visit(&mut self, item: Entry, input: &mut dyn Read, callback: &mut Visitor) -> Result<()> {
        self.entries += 1;
        ensure!(
            self.entries <= MAX_ENTRIES && item.size <= MAX_MEMBER,
            "input exceeds entry limits"
        );
        self.bytes += item.size;
        ensure!(self.bytes <= MAX_PART, "input exceeds expansion limit");
        ensure!(
            !item.directory || item.size == 0,
            "directory contains payload"
        );
        let name = safe_name(item.name)?;
        ensure!(
            item.directory || (!name.is_empty() && name != "."),
            "missing filename"
        );
        callback(Entry { name, ..item }, input).with_context(|| format!("entry {name:?}"))
    }
}

pub fn visit(path: &Path, callback: &mut Visitor) -> Result<()> {
    let mut budget = Budget::default();
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for entry in WalkDir::new(path)
            .min_depth(1)
            .follow_links(false)
            .sort_by_file_name()
        {
            let entry = entry?;
            let relative = entry.path().strip_prefix(path)?;
            let name = relative
                .to_str()
                .context("non-UTF-8 input path")?
                .replace(std::path::MAIN_SEPARATOR, "/");
            let ty = entry.file_type();
            ensure!(
                ty.is_dir() || ty.is_file(),
                "unsupported link or special file {name:?}"
            );
            let item = Entry {
                name: &name,
                ordinal: 0,
                directory: ty.is_dir(),
                size: if ty.is_file() {
                    entry.metadata()?.len()
                } else {
                    0
                },
            };
            if ty.is_dir() {
                budget.visit(item, &mut io::empty(), callback)?;
            } else {
                budget.visit(item, &mut File::open(entry.path())?, callback)?;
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
            let flags = e.flags();
            ensure!(
                !flags.is_encrypted() && !flags.has_strong_encryption() && !flags.is_masked(),
                "encrypted ZIP not supported"
            );
            let mode = e.mode().value() & 0o170000;
            ensure!(
                matches!(mode, 0 | 0o100000 | 0o040000),
                "unsupported ZIP link or special entry"
            );
            let raw = e.file_path();
            let name = std::str::from_utf8(raw.as_ref())?;
            let size = e.uncompressed_size_hint();
            ensure!(
                size <= e
                    .compressed_size_hint()
                    .saturating_mul(1024)
                    .saturating_add(1 << 20),
                "ZIP ratio exceeds limit"
            );
            let item = Entry {
                name,
                ordinal: budget.entries,
                size,
                directory: e.is_dir() || mode == 0o040000,
            };
            let data = zip.get_entry(e.wayfinder())?;
            let reader = data.reader();
            match e.compression_method() {
                CompressionMethod::STORE => {
                    budget.visit(item, &mut data.verifying_reader(reader), callback)?
                }
                CompressionMethod::DEFLATE => budget.visit(
                    item,
                    &mut data.verifying_reader(DeflateDecoder::new(reader)),
                    callback,
                )?,
                other => bail!("unsupported ZIP compression {other:?}"),
            }
        }
        ensure!(
            budget.entries == zip.entries_hint(),
            "incomplete ZIP directory"
        );
    } else if name.ends_with(".tgz") || name.ends_with(".tar.gz") {
        // Count expanded TAR bytes including headers, extensions and trailing padding.
        let limit = MAX_PART.min(meta.len().saturating_mul(1024).saturating_add(1 << 20));
        let mut stream = BufReader::new(MultiGzDecoder::new(BufReader::new(file))).take(limit + 1);
        visit_tar(&mut stream, &mut budget, callback)?;
        ensure!(stream.limit() != 0, "TGZ expansion exceeds limit");
    } else {
        bail!("expected a directory, ZIP, TGZ or tar.gz");
    }
    Ok(())
}

fn visit_tar(input: &mut dyn Read, budget: &mut Budget, callback: &mut Visitor) -> Result<()> {
    let mut block = [0; 512];
    let mut extended_name = None;
    loop {
        input
            .read_exact(&mut block)
            .context("incomplete TAR header or terminator")?;
        if block == [0; 512] {
            ensure!(extended_name.is_none(), "orphan TAR extension");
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
        let size = h.entry_size()?;
        let mut payload = (&mut *input).take(size);
        if ty.is_gnu_longname() || ty.is_pax_local_extensions() {
            ensure!(
                size <= 64 * 1024 && extended_name.is_none(),
                "unsupported TAR extension size or nesting"
            );
            let mut data = Vec::new();
            payload.read_to_end(&mut data)?;
            if ty.is_gnu_longname() {
                extended_name = Some(
                    std::str::from_utf8(&data)?
                        .trim_end_matches('\0')
                        .to_owned(),
                );
            } else {
                for field in tar::PaxExtensions::new(&data) {
                    let field = field?;
                    match field.key()? {
                        "path" => extended_name = Some(field.value()?.to_owned()),
                        "atime" | "mtime" | "ctime" | "uid" | "gid" | "uname" | "gname"
                        | "comment" => (),
                        other => bail!("unsupported TAR attribute {other:?}"),
                    }
                }
            }
        } else {
            ensure!(
                ty.is_dir() || ty.is_file(),
                "unsupported TAR link or special member"
            );
            let name_bytes = h.path_bytes();
            let name = extended_name
                .take()
                .unwrap_or(std::str::from_utf8(&name_bytes)?.to_owned());
            let item = Entry {
                name: &name,
                ordinal: budget.entries,
                size,
                directory: ty.is_dir(),
            };
            budget.visit(item, &mut payload, callback)?;
        }
        ensure!(payload.limit() == 0, "incomplete TAR payload");
        let pad = ((512 - size % 512) % 512) as usize;
        input.read_exact(&mut block[..pad])?;
    }
}
