use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Seek},
    path::{Path, PathBuf},
};

use inkread_core::{cloud::is_book_file_extension, hash::partial_md5};
use rusqlite::Connection;
use serde::Serialize;
use tempfile::NamedTempFile;

use crate::{db, lock, Sdk, SdkError, SdkResult};

use super::{record_import, validate_hash};

/// Local directories for a library profile.
#[derive(Debug, Default)]
pub struct LibraryDirectories {
    /// Where copies are stored. Defaults to `books/` next to the database.
    pub managed_books_dir: Option<PathBuf>,
    /// External folders scanned for books. Originals in these folders are left in place.
    pub associated_books_dirs: Vec<PathBuf>,
}

#[derive(Debug)]
pub(crate) struct ManagedLibrary {
    root: PathBuf,
    associated: Vec<PathBuf>,
}

/// Managed folder and counts of active books with local and cloud files.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct LibraryInfo {
    /// Absolute directory containing the managed copies.
    pub managed_books_dir: String,
    /// Count of active books backed by a readable local file.
    pub local_count: usize,
    /// Count of active books with a known cloud file key.
    pub mapped_cloud_count: usize,
}

impl ManagedLibrary {
    pub(crate) fn open(database: &Path, directories: LibraryDirectories) -> SdkResult<Self> {
        let root = directories.managed_books_dir.unwrap_or_else(|| {
            database
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("books")
        });
        fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        utf8(&root)?;
        let associated = directories
            .associated_books_dirs
            .into_iter()
            .map(std::path::absolute)
            .collect::<io::Result<Vec<_>>>()?;
        Ok(Self { root, associated })
    }

    pub(crate) fn temporary(&self) -> SdkResult<NamedTempFile> {
        Ok(NamedTempFile::new_in(&self.root)?)
    }

    fn path(&self, hash: &str, extension: &str) -> SdkResult<PathBuf> {
        validate_hash(hash)?;
        if !is_book_file_extension(extension) {
            return Err(SdkError::Invalid("unsupported book extension".into()));
        }
        Ok(self.root.join(format!("{hash}.{extension}")))
    }

    pub(crate) fn verified_copy(&self, hash: &str, extension: &str) -> SdkResult<Option<String>> {
        let path = self.path(hash, extension)?;
        Ok(verified(&path, hash).then(|| path.to_string_lossy().into_owned()))
    }

    pub(crate) fn copy_book(
        &self,
        mut file: File,
        hash: &str,
        extension: &str,
    ) -> SdkResult<String> {
        if let Some(path) = self.verified_copy(hash, extension)? {
            return Ok(path);
        }
        file.rewind()?;
        let mut temporary = self.temporary()?;
        io::copy(&mut file, temporary.as_file_mut())?;
        verify_hash(temporary.as_file_mut(), hash)?;
        self.publish(temporary, hash, extension)
    }

    // Call while holding the database writer so imports, downloads and reconciliation
    // cannot race to publish different files at the same path.
    pub(crate) fn publish(
        &self,
        temporary: NamedTempFile,
        hash: &str,
        extension: &str,
    ) -> SdkResult<String> {
        let destination = self.path(hash, extension)?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(&destination)
            .map_err(|error| error.error)?;
        #[cfg(unix)]
        File::open(&self.root)?.sync_all()?;
        Ok(utf8(&destination)?.to_owned())
    }

    fn is_managed(&self, path: &Path, hash: &str) -> bool {
        path.parent() == Some(self.root.as_path())
            && path.file_stem().is_some_and(|stem| stem == hash)
            && book_extension(path).is_ok()
            && regular_file(path)
    }
}

fn utf8(path: &Path) -> SdkResult<&str> {
    path.to_str()
        .ok_or_else(|| SdkError::Invalid("book path must be valid UTF-8".into()))
}

pub(crate) fn book_extension(path: &Path) -> SdkResult<String> {
    utf8(path)?;
    path.extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| is_book_file_extension(extension))
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| SdkError::Invalid("unsupported book extension".into()))
}

fn regular_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|info| info.is_file())
}

fn nonempty(file: &File) -> bool {
    file.metadata()
        .is_ok_and(|info| info.is_file() && info.len() != 0)
}

pub(crate) fn readable_book(path: &Path) -> bool {
    // Check the file type before opening to avoid blocking on a FIFO.
    path.is_file() && File::open(path).is_ok_and(|file| nonempty(&file))
}

pub(crate) fn verify_hash(file: &mut File, expected: &str) -> SdkResult<()> {
    if !nonempty(file) || partial_md5(file)? != expected {
        return Err(SdkError::Data(
            "book file does not match its registered hash".into(),
        ));
    }
    Ok(())
}

fn verified(path: &Path, hash: &str) -> bool {
    regular_file(path)
        && File::open(path).is_ok_and(|mut file| verify_hash(&mut file, hash).is_ok())
}

/// Return the current managed book directory and local/cloud mapping counts.
pub fn library_info(sdk: &Sdk) -> SdkResult<LibraryInfo> {
    let connection = lock(&sdk.db)?;
    info(&sdk.library, &connection)
}

fn info(library: &ManagedLibrary, connection: &Connection) -> SdkResult<LibraryInfo> {
    let mut statement = connection.prepare(
        "SELECT local_path, file_key FROM books LEFT JOIN book_cloud_files USING (book_hash)
         WHERE json_extract(record, '$.deleted_at') IS NULL",
    )?;
    let counts = statement.query_map([], |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, Option<String>>(1)?,
        ))
    })?;
    let (mut local_count, mut mapped_cloud_count) = (0, 0);
    for row in counts {
        let (path, key) = row?;
        local_count += usize::from(path.is_some_and(|path| readable_book(Path::new(&path))));
        mapped_cloud_count += usize::from(key.is_some());
    }
    Ok(LibraryInfo {
        managed_books_dir: utf8(&library.root)?.to_owned(),
        local_count,
        mapped_cloud_count,
    })
}

/// Recover live paths, copy readable legacy imports and discover orphaned books.
/// Files for deletion tombstones are left alone until explicitly reimported.
pub fn library_reconcile(sdk: &Sdk) -> SdkResult<LibraryInfo> {
    let library = &sdk.library;
    let mut candidates = scan(&library.root, None, false)?;
    for directory in &library.associated {
        // An associated volume or sandbox grant can be unavailable at startup.
        if let Ok(directory) = directory.canonicalize() {
            if !directory.starts_with(&library.root) {
                candidates.extend(scan(&directory, Some(&library.root), true).unwrap_or_default());
            }
        }
    }

    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let (mut attached, mut legacy) = (HashSet::new(), HashMap::new());
    let mut attached_paths = HashSet::new();
    {
        let mut statement = tx.prepare(
            "SELECT book_hash, local_path FROM books
             WHERE local_path IS NOT NULL AND json_extract(record, '$.deleted_at') IS NULL",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (hash, path) = row?;
            let path = PathBuf::from(path);
            if library.is_managed(&path, &hash) {
                if verified(&path, &hash) {
                    attached.insert(hash);
                    attached_paths.insert(path);
                } else {
                    tx.execute(
                        "UPDATE books SET local_path=NULL WHERE book_hash=?1",
                        [&hash],
                    )?;
                }
            } else if readable_book(&path) {
                legacy.insert(hash, path);
            } else {
                tx.execute(
                    "UPDATE books SET local_path=NULL WHERE book_hash=?1",
                    [&hash],
                )?;
            }
        }
    }
    // Try the managed folder first, so a recovered copy wins over an older path.
    for (path, expected) in candidates
        .into_iter()
        .map(|path| (path, None))
        .chain(legacy.into_iter().map(|(hash, path)| (path, Some(hash))))
    {
        if attached_paths.contains(&path) {
            continue;
        }
        let Some((file, hash, extension)) = candidate(&path) else {
            continue;
        };
        let named_hash = path
            .file_stem()
            .and_then(|name| name.to_str())
            .filter(|name| library.is_managed(&path, name) && validate_hash(name).is_ok());
        if expected
            .as_deref()
            .or(named_hash)
            .is_some_and(|expected| expected != hash)
            || attached.contains(&hash)
        {
            continue;
        }
        if db::book(&tx, &hash)?.is_some_and(|(book, _)| book.deleted_at.is_some()) {
            continue;
        }
        let local_path = match library.copy_book(file, &hash, &extension) {
            Ok(local_path) => local_path,
            // The source may vanish or lose permission while being scanned.
            Err(SdkError::Io(_) | SdkError::Data(_)) => continue,
            Err(error) => return Err(error),
        };
        record_import(&tx, &path, &hash, &extension)?;
        db::set_book_path(&tx, &hash, &local_path)?;
        attached.insert(hash);
    }
    let result = info(library, &tx)?;
    tx.commit()?;
    Ok(result)
}

fn candidate(path: &Path) -> Option<(File, String, String)> {
    let extension = book_extension(path).ok()?;
    if !path.is_file() {
        return None;
    }
    let mut file = File::open(path).ok()?;
    if !nonempty(&file) {
        return None;
    }
    let hash = partial_md5(&mut file).ok()?;
    Some((file, hash, extension))
}

fn scan(root: &Path, excluded: Option<&Path>, recursive: bool) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![fs::read_dir(root)?];
    while let Some(entries) = pending.pop() {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(kind) = entry.file_type() {
                if kind.is_file() && book_extension(&path).is_ok() {
                    files.push(path);
                } else if recursive && kind.is_dir() && Some(path.as_path()) != excluded {
                    if let Ok(children) = fs::read_dir(path) {
                        pending.push(children);
                    }
                }
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}
