use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use bincode::Options;
use sha2::{Digest, Sha256};

use crate::layout::{ChapterLayout, Config};
use crate::FontRegistry;

const CACHE_VERSION: u32 = 9;
const MAX_ENTRY: u64 = 48 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct Cache(PathBuf);

impl Cache {
    pub(crate) fn new(
        root: Option<&Path>,
        path: &Path,
        config: &Config,
        fonts: &FontRegistry,
    ) -> Option<Self> {
        let root = root?;
        let metadata = path.metadata().ok()?;
        let mut key = DefaultHasher::new();
        CACHE_VERSION.hash(&mut key);
        path.canonicalize().ok()?.hash(&mut key);
        metadata.len().hash(&mut key);
        metadata.modified().ok()?.hash(&mut key);
        config.size.hash(&mut key);
        config.reader_css_defaults.hash(&mut key);
        config.script.hash(&mut key);
        format!("{:?}", config.settings).hash(&mut key);
        fonts.hash_config(&mut key);
        Some(Self(root.join(format!("{:016x}", key.finish()))))
    }

    pub(crate) fn load(&self, chapter: usize) -> Option<ChapterLayout> {
        let mut file = File::open(self.0.join(format!("{chapter}.bin"))).ok()?;
        let len = file.metadata().ok()?.len();
        if !(32..=MAX_ENTRY + 32).contains(&len) {
            return None;
        }
        let mut sum = [0; 32];
        file.read_exact(&mut sum).ok()?;
        let mut bytes = Vec::with_capacity((len - 32) as usize);
        file.take(MAX_ENTRY + 1).read_to_end(&mut bytes).ok()?;
        if sum != <[u8; 32]>::from(Sha256::digest(&bytes)) {
            return None;
        }
        let result: ChapterLayout = bincode::DefaultOptions::new()
            .with_limit(MAX_ENTRY)
            .deserialize(&bytes)
            .ok()?;
        (!result.pages.is_empty()).then_some(result)
    }

    pub(crate) fn save(&self, chapter: usize, layout: &ChapterLayout) {
        let Ok(bytes) = bincode::DefaultOptions::new()
            .with_limit(MAX_ENTRY)
            .serialize(layout)
        else {
            return;
        };
        if std::fs::create_dir_all(&self.0).is_err() {
            return;
        }
        let Ok(mut file) = tempfile::NamedTempFile::new_in(&self.0) else {
            return;
        };
        if file.write_all(&Sha256::digest(&bytes)).is_ok() && file.write_all(&bytes).is_ok() {
            let _ = file.persist(self.0.join(format!("{chapter}.bin")));
        }
    }
}
