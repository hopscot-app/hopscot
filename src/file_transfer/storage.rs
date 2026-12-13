use std::{
    collections::HashMap,
    fs::{self},
    io,
    path::{Path, PathBuf},
};

use tempfile::{Builder, TempDir};

use super::manifest::{Entry, Manifest};

pub(crate) struct Stage {
    root: PathBuf,
    temp: TempDir,
    files: HashMap<String, u64>,
    name: String,
    single_root: bool,
}

impl Stage {
    pub fn new(root: &Path, manifest: &Manifest) -> Result<Self, String> {
        manifest.validate()?;
        let root = fs::canonicalize(root).map_err(|error| error.to_string())?;
        let temp = Builder::new()
            .prefix(".hopscot-transfer-")
            .tempdir_in(&root)
            .map_err(|error| error.to_string())?;
        let mut roots = manifest
            .entries
            .iter()
            .filter(|entry| !entry.path.contains('/'));
        let first = roots.next().ok_or("missing transfer root")?;
        let single_root = roots.next().is_none();
        let name = if single_root {
            first.path.clone()
        } else {
            let staging_name = temp
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("could not name the staged transfer")?;
            let suffix = staging_name.trim_start_matches(".hopscot-transfer-");
            format!("Hopscot transfer {suffix}")
        };

        let mut directories: Vec<_> = manifest
            .entries
            .iter()
            .filter(|entry| entry.directory)
            .collect();
        directories.sort_unstable_by_key(|entry| entry.path.matches('/').count());
        for entry in directories {
            // create_dir fails on native filesystem aliases even if portable validation missed one.
            fs::create_dir(temp.path().join(&entry.path)).map_err(|error| error.to_string())?;
        }

        let files = manifest
            .entries
            .iter()
            .filter(|entry| !entry.directory)
            .map(|entry| (entry.path.clone(), entry.size))
            .collect();
        Ok(Self {
            root,
            temp,
            files,
            name,
            single_root,
        })
    }

    pub fn file_path(&self, entry: &Entry) -> Result<PathBuf, String> {
        if entry.directory || self.files.get(&entry.path) != Some(&entry.size) {
            return Err("file is outside the accepted transfer manifest".into());
        }
        Ok(self.temp.path().join(&entry.path))
    }

    #[cfg(test)]
    fn file(&self, entry: &Entry) -> Result<fs::File, String> {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.file_path(entry)?)
            .map_err(|error| error.to_string())
    }

    pub fn publish(self) -> Result<PathBuf, String> {
        for (path, size) in &self.files {
            let metadata = fs::symlink_metadata(self.temp.path().join(path))
                .map_err(|error| format!("staged file is missing: {error}"))?;
            if !metadata.is_file() || metadata.len() != *size {
                return Err("staged file does not match its declared size".into());
            }
        }

        let destination = self.root.join(&self.name);
        let source = if self.single_root {
            self.temp.path().join(&self.name)
        } else {
            self.temp.path().to_path_buf()
        };
        rename_no_replace(&source, &destination)
            .map_err(|error| format!("could not publish completed transfer: {error}"))?;
        if !self.single_root {
            // The staging directory itself moved. Disarm cleanup of its old pathname.
            let _ = self.temp.keep();
        }
        Ok(destination)
    }
}

#[cfg(target_os = "linux")]
fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    // Both paths are NUL-terminated and remain valid for the system call.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;

    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let mut chars: Vec<_> = path.as_os_str().encode_wide().collect();
        if chars.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "NUL in transfer path",
            ));
        }
        chars.push(0);
        Ok(chars)
    };
    let source = wide(source)?;
    let destination = wide(destination)?;
    // Source and destination share the selected volume and both buffers outlive the call.
    if unsafe { MoveFileW(source.as_ptr(), destination.as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn rename_no_replace(_source: &Path, _destination: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "file transfer is unavailable on this OS",
    ))
}

#[cfg(all(test, any(target_os = "linux", windows)))]
mod tests {
    use super::*;
    use std::io::Write;

    fn file(path: &str, size: u64) -> Entry {
        Entry {
            path: path.to_owned(),
            size,
            directory: false,
        }
    }

    #[test]
    fn cancelled_incomplete_and_oversized_transfers_leave_no_output() {
        let root = tempfile::tempdir().unwrap();
        let entry = file("notes", 4);
        let manifest = Manifest {
            entries: vec![entry.clone()],
        };
        let stage = Stage::new(root.path(), &manifest).unwrap();
        stage.file(&entry).unwrap().write_all(b"no").unwrap();
        drop(stage);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);

        for contents in [b"no".as_slice(), b"longer"] {
            let stage = Stage::new(root.path(), &manifest).unwrap();
            stage.file(&entry).unwrap().write_all(contents).unwrap();
            assert!(stage.publish().is_err());
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        }
    }

    #[test]
    fn publishes_verified_file_and_preserves_existing_destinations() {
        let root = tempfile::tempdir().unwrap();
        let entry = file("notes", 4);
        let manifest = Manifest {
            entries: vec![entry.clone()],
        };

        let stage = Stage::new(root.path(), &manifest).unwrap();
        assert!(stage.file(&file("../outside", 4)).is_err());
        stage.file(&entry).unwrap().write_all(b"data").unwrap();
        assert!(stage.file(&entry).is_err());
        let published = stage.publish().unwrap();
        assert_eq!(fs::read(&published).unwrap(), b"data");

        let stage = Stage::new(root.path(), &manifest).unwrap();
        stage.file(&entry).unwrap().write_all(b"else").unwrap();
        assert!(stage.publish().is_err());
        assert_eq!(fs::read(&published).unwrap(), b"data");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn refuses_to_replace_an_existing_empty_folder() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("folder");
        let entries = vec![
            Entry {
                path: "folder".into(),
                size: 0,
                directory: true,
            },
            file("folder/notes", 0),
        ];
        let manifest = Manifest { entries };
        let stage = Stage::new(root.path(), &manifest).unwrap();
        stage.file(&manifest.entries[1]).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(stage.publish().is_err());
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    }

    #[test]
    fn publishes_multiple_roots_in_one_final_folder() {
        let root = tempfile::tempdir().unwrap();
        let entries = vec![
            file("first", 0),
            Entry {
                path: "empty".into(),
                size: 0,
                directory: true,
            },
        ];
        let manifest = Manifest { entries };
        let stage = Stage::new(root.path(), &manifest).unwrap();
        stage.file(&manifest.entries[0]).unwrap();
        let published = stage.publish().unwrap();
        assert!(published.join("first").is_file());
        assert!(published.join("empty").is_dir());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
