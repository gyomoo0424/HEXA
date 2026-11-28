pub mod trace;
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const MAX_FILES: usize = 4096;
pub const PACKAGE_BYTES: usize = 64 * 1024 * 1024;
pub type Files = BTreeMap<String, Vec<u8>>;

pub fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn component(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.len() <= 180
            && !s.ends_with([' ', '.'])
            && !s
                .chars()
                .any(|c| c.is_control() || "/\\:\"*?<>|".contains(c)),
        "invalid portable path component {s:?}"
    );
    let stem = s.split('.').next().unwrap().trim_end().to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"]
        .contains(&stem.as_str())
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|v| {
                ["1", "2", "3", "4", "5", "6", "7", "8", "9", "¹", "²", "³"].contains(&v)
            })
        });
    ensure!(!reserved, "reserved device name {s:?}");
    Ok(())
}
pub fn relative(s: &str) -> Result<&str> {
    ensure!(s.len() <= 1024, "path exceeds 1024 bytes");
    for part in s.split('/') {
        component(part)?;
    }
    Ok(s)
}
pub fn id(s: &str) -> Result<()> {
    component(s)?;
    ensure!(
        s.len() <= 80
            && s.bytes()
                .all(|v| v.is_ascii_alphanumeric() || b"_-".contains(&v)),
        "invalid identifier {s:?}"
    );
    Ok(())
}
pub fn plain(path: &Path) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(path).with_context(|| format!("inspect {}", path.display()))?;
    ensure!(!m.is_symlink(), "link forbidden: {}", path.display());
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            m.file_attributes() & 0x400 == 0,
            "reparse point forbidden: {}",
            path.display()
        );
    }
    ensure!(
        m.is_file() || m.is_dir(),
        "special file forbidden: {}",
        path.display()
    );
    Ok(m)
}
pub fn checked(root: &Path, name: &str) -> Result<PathBuf> {
    relative(name)?;
    let mut p = root.to_path_buf();
    plain(&p)?;
    for part in name.split('/') {
        p.push(part);
        if p.try_exists()? || fs::symlink_metadata(&p).is_ok() {
            plain(&p)?;
        }
    }
    Ok(p)
}
pub fn read_file(path: &Path, cap: usize) -> Result<Vec<u8>> {
    ensure!(plain(path)?.is_file(), "expected file: {}", path.display());
    let f = File::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(f.metadata()?.nlink() == 1, "hard link forbidden");
    }
    #[cfg(windows)]
    {
        use std::{mem::MaybeUninit, os::windows::io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        // The handle belongs to f and Windows initializes the complete struct on success.
        ensure!(
            unsafe { GetFileInformationByHandle(f.as_raw_handle(), info.as_mut_ptr()) } != 0,
            "file identity unavailable"
        );
        ensure!(
            unsafe { info.assume_init() }.nNumberOfLinks == 1,
            "hard link forbidden"
        );
    }
    ensure!(
        f.metadata()?.len() <= cap as u64,
        "file exceeds {cap} bytes: {}",
        path.display()
    );
    let mut data = Vec::new();
    f.take(cap as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= cap, "file grew beyond limit");
    Ok(data)
}
pub fn list(root: &Path, prefix: &str) -> Result<Vec<String>> {
    let base = if prefix.is_empty() {
        root.to_owned()
    } else {
        checked(root, prefix)?
    };
    let mut stack = vec![(prefix.to_owned(), base)];
    let mut names = Vec::new();
    let mut visited = 0;
    while let Some((rel, p)) = stack.pop() {
        visited += 1;
        ensure!(visited <= MAX_FILES, "directory entry limit exceeded");
        if plain(&p)?.is_file() {
            names.push(rel);
            continue;
        }
        for e in fs::read_dir(&p)? {
            let e = e?;
            let n = e
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("non-UTF8 filename"))?;
            component(&n)?;
            let key = if rel.is_empty() {
                n
            } else {
                format!("{rel}/{n}")
            };
            relative(&key)?;
            stack.push((key, e.path()));
            ensure!(
                stack.len() + visited <= MAX_FILES,
                "directory entry limit exceeded"
            );
        }
    }
    names.sort();
    Ok(names)
}
pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing parent")?;
    fs::create_dir_all(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file_mut().sync_all()?;
    tmp.persist(path)
        .with_context(|| format!("persist {}", path.display()))?;
    Ok(())
}
pub fn json(path: &Path, v: &impl Serialize) -> Result<()> {
    atomic(path, &serde_json::to_vec_pretty(v)?)
}
pub fn publish(root: &Path, files: &Files) -> Result<Vec<serde_json::Value>> {
    let parent = root.parent().context("missing collection parent")?;
    fs::create_dir_all(parent)?;
    ensure!(!root.exists(), "collection already exists");
    let tmp = tempfile::tempdir_in(parent)?;
    let mut manifest = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (name, data) in files {
        if !seen.insert(name.to_lowercase()) {
            bail!("case-colliding submission {name}");
        }
        let destination = checked(tmp.path(), name)?;
        atomic(&destination, data)?;
        let mut permissions = fs::metadata(&destination)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(destination, permissions)?;
        manifest.push(serde_json::json!({"path":name,"bytes":data.len(),"sha256":sha(data)}));
    }
    fs::rename(tmp.path(), root)?;
    Ok(manifest)
}
