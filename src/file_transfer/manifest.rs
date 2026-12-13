use std::{
    collections::HashMap,
    fs::{self, File, Metadata, OpenOptions},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub(crate) const MAX_ENTRIES: usize = 4096;
pub(crate) const MAX_MANIFEST_BYTES: usize = 256 * 1024;
const MAX_DEPTH: usize = 32;
const MAX_PATH_BYTES: usize = 4096;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub path: String,
    pub size: u64,
    pub directory: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub entries: Vec<Entry>,
}

impl Manifest {
    pub fn validate(&self) -> Result<(), String> {
        if self.entries.is_empty() || self.entries.len() > MAX_ENTRIES {
            return Err("invalid number of transfer entries".into());
        }
        let mut paths = HashMap::new();
        let mut total = 0_u64;
        for entry in &self.entries {
            validate_path(&entry.path)?;
            if entry.directory && entry.size != 0 {
                return Err("folder entries must declare zero bytes".into());
            }
            if paths.insert(entry.path.to_uppercase(), entry).is_some() {
                return Err(format!("transfer paths collide: {}", entry.path));
            }
            total = total
                .checked_add(entry.size)
                .ok_or("declared transfer size overflows")?;
        }
        for entry in &self.entries {
            if let Some((parent, _)) = entry.path.rsplit_once('/') {
                if !paths
                    .get(&parent.to_uppercase())
                    .is_some_and(|entry| entry.directory && entry.path == parent)
                {
                    return Err(format!(
                        "missing or invalid parent folder for {}",
                        entry.path
                    ));
                }
            }
        }

        if serde_json::to_vec(self)
            .map_err(|error| error.to_string())?
            .len()
            > MAX_MANIFEST_BYTES
        {
            return Err("file transfer manifest exceeds the size limit".into());
        }
        Ok(())
    }
}

fn validate_path(path: &str) -> Result<(), String> {
    let invalid = path.len() > MAX_PATH_BYTES
        || path.split('/').count() > MAX_DEPTH
        || path.split('/').any(invalid_component);
    if invalid {
        return Err(format!("invalid or non-portable transfer path: {path:?}"));
    }
    Ok(())
}

fn invalid_component(component: &str) -> bool {
    if component.is_empty()
        || component == "."
        || component == ".."
        || component.len() > 255
        || component.ends_with(['.', ' '])
        || component.chars().any(|ch| {
            ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*')
        })
    {
        return true;
    }

    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(crate) fn scan(paths: Vec<PathBuf>) -> Result<(Manifest, Vec<Option<PathBuf>>), String> {
    let mut manifest = Manifest {
        entries: Vec::new(),
    };
    let mut sources = Vec::new();
    for source in paths {
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("select a file or folder with a UTF-8 name")?
            .to_owned();
        scan_entry(source, name, &mut manifest.entries, &mut sources)?;
    }
    manifest.validate()?;
    Ok((manifest, sources))
}

fn scan_entry(
    source: PathBuf,
    path: String,
    entries: &mut Vec<Entry>,
    sources: &mut Vec<Option<PathBuf>>,
) -> Result<(), String> {
    if entries.len() == MAX_ENTRIES {
        return Err("too many file transfer entries".into());
    }
    validate_path(&path)?;
    let metadata = fs::symlink_metadata(&source).map_err(|error| error.to_string())?;
    if is_link(&metadata) || !(metadata.is_file() || metadata.is_dir()) {
        return Err(format!(
            "only regular files and real folders can be transferred: {path}"
        ));
    }

    let directory = metadata.is_dir();
    entries.push(Entry {
        path: path.clone(),
        directory,
        size: if directory { 0 } else { metadata.len() },
    });
    if directory {
        sources.push(None);
        for child in fs::read_dir(&source).map_err(|error| error.to_string())? {
            let child = child.map_err(|error| error.to_string())?;
            let name = child.file_name();
            let name = name.to_str().ok_or("file and folder names must be UTF-8")?;
            scan_entry(child.path(), format!("{path}/{name}"), entries, sources)?;
        }
    } else {
        sources.push(Some(source));
    }
    Ok(())
}

pub(crate) fn open_source(path: &Path, expected: u64) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK prevents a replaced file from blocking open as a FIFO.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if is_link(&metadata) || !metadata.is_file() || metadata.len() != expected {
        return Err("source file changed after the transfer was offered".into());
    }
    Ok(file)
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, directory: bool, size: u64) -> Entry {
        Entry {
            path: path.into(),
            directory,
            size,
        }
    }

    #[test]
    fn validate_rejects_nonportable_paths() {
        for path in [
            "",
            ".",
            "..",
            "/root",
            "folder//child",
            "folder/../child",
            "folder/",
            "C:/file",
            "file:stream",
            "share\\name",
            "CON.txt",
            "lPt².log",
            "bad.",
            "bad ",
            "bad\u{0}",
            "bad\n",
            "PRN .txt",
            "NUL.any.more",
        ] {
            assert!(
                Manifest {
                    entries: vec![item(path, false, 0)]
                }
                .validate()
                .is_err(),
                "{path:?}"
            );
        }
    }

    #[test]
    fn validate_rejects_conflicts_and_overflow() {
        for entries in [
            vec![item("Aa", false, 0), item("aA", false, 0)],
            vec![item("folder", false, 0), item("folder/x", false, 0)],
            vec![item("F", true, 0), item("f/x", false, 0)],
            vec![item("missing/x", false, 0)],
            vec![item("folder", true, 1)],
            vec![item("a", false, u64::MAX), item("b", false, 1)],
        ] {
            assert!(Manifest { entries }.validate().is_err());
        }
    }

    #[test]
    fn validates_manifest_limits() {
        let paths = (0..4096)
            .map(|index| item(&format!("{index:04}-{}", "x".repeat(100)), false, 0))
            .collect();
        assert!(Manifest { entries: paths }.validate().is_err());
        assert!(
            Manifest {
                entries: vec![item("x", false, 0); MAX_ENTRIES + 1]
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn scan_preserves_empty_folders_and_checks_reopened_files() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("folder");
        fs::create_dir_all(home.join("empty")).unwrap();
        let file = home.join("test");
        fs::write(&file, b"data").unwrap();

        let (manifest, sources) = scan(vec![home]).unwrap();
        assert!(manifest.entries.contains(&item("folder/empty", true, 0)));
        let index = manifest
            .entries
            .iter()
            .position(|item| item.path == "folder/test")
            .unwrap();
        assert_eq!(sources[index], Some(file.clone()));
        assert!(open_source(&file, 4).is_ok());
        fs::write(&file, b"different").unwrap();
        assert!(open_source(&file, 4).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn scan_and_reopen_reject_symlinks() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        let link = temp.path().join("link");
        fs::write(&real, b"real").unwrap();
        symlink(&real, &link).unwrap();
        assert!(scan(vec![link.clone()]).is_err());
        assert!(open_source(&link, 4).is_err());
    }
}
