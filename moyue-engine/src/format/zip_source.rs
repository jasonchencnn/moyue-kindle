use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

use inkread_engine::{Error, Result};
use zip::ZipArchive;

use super::open_error;

const MAX_MEMBER: u64 = 64 * 1024 * 1024;

#[derive(Clone)]
struct Reader {
    file: Arc<Mutex<File>>,
    length: u64,
    position: u64,
}

impl Read for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut file = self
            .file
            .lock()
            .map_err(|_| io::Error::other("ZIP reader lock"))?;
        file.seek(SeekFrom::Start(self.position))?;
        let count = file.read(buffer)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for Reader {
    fn seek(&mut self, seek: SeekFrom) -> io::Result<u64> {
        self.position = match seek {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            SeekFrom::End(offset) => self.length.checked_add_signed(offset),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid ZIP offset"))?;
        Ok(self.position)
    }
}

pub(super) struct ZipSource(ZipArchive<Reader>);

impl ZipSource {
    pub(super) fn open(file: File) -> Result<Self> {
        let length = file.metadata().map_err(open_error)?.len();
        let reader = Reader {
            file: Arc::new(Mutex::new(file)),
            length,
            position: 0,
        };
        let archive = ZipArchive::new(reader).map_err(open_error)?;
        Ok(Self(archive))
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.0.file_names()
    }

    pub(super) fn contains(&self, key: &str) -> bool {
        self.0.index_for_name(key).is_some()
    }

    pub(super) fn size(&self, key: &str) -> Option<u64> {
        let mut archive = self.0.clone();
        let index = archive.index_for_name(key)?;
        let entry = archive.by_index_raw(index).ok()?;
        Some(entry.size())
    }

    pub(super) fn read(&self, key: &str) -> Result<Vec<u8>> {
        self.read_bounded(key, MAX_MEMBER as usize)
    }

    pub(super) fn read_bounded(&self, key: &str, limit: usize) -> Result<Vec<u8>> {
        let limit = (limit as u64).min(MAX_MEMBER);
        let mut archive = self.0.clone();
        let file = archive
            .by_name(key)
            .map_err(|error| Error::Open(format!("{key}: {error}")))?;
        let too_large = || Error::Open(format!("ZIP 资源 {key} 超过 {limit} 字节"));
        if file.size() > limit {
            return Err(too_large());
        }
        let mut bytes = Vec::with_capacity(file.size().min(512 * 1024) as usize);
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(open_error)?;
        if bytes.len() as u64 > limit {
            return Err(too_large());
        }
        Ok(bytes)
    }
}

pub(super) fn natural_order(left: &str, right: &str) -> Ordering {
    let mut left_at = 0;
    let mut right_at = 0;
    let a = left.as_bytes();
    let b = right.as_bytes();
    while let (Some(&x), Some(&y)) = (a.get(left_at), b.get(right_at)) {
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let la = a[left_at..]
                .iter()
                .take_while(|v| v.is_ascii_digit())
                .count();
            let lb = b[right_at..]
                .iter()
                .take_while(|v| v.is_ascii_digit())
                .count();
            let p = &left[left_at..left_at + la].trim_start_matches('0');
            let q = &right[right_at..right_at + lb].trim_start_matches('0');
            let order = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
            if order != Ordering::Equal {
                return order;
            }
            left_at += la;
            right_at += lb;
        } else {
            let order = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
            if order != Ordering::Equal {
                return order;
            }
            left_at += 1;
            right_at += 1;
        }
    }
    (a.len() - left_at)
        .cmp(&(b.len() - right_at))
        .then_with(|| left.cmp(right))
}
