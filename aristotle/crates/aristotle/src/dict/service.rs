// SPDX-License-Identifier: AGPL-3.0-or-later
//! Lookups on a thread of their own.
//!
//! A lookup is normally a few milliseconds, but the first one after a
//! while may wait for flash reads, and the reader must give feedback when
//! a long press fires, not when the dictionary answers. So the reader asks
//! here and waits a short while ([`Service::wait`]); if the answer is late
//! it shows the selected word first and the popup when the answer comes.
//!
//! The thread owns the [`Dictionaries`]. Missing fold indexes are built by
//! another thread at idle priority, so they never delay a lookup.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use super::{build_indexes, Dictionaries, Lookup};

/// A dictionary as the switcher and the dictionary manager show it.
#[derive(Clone, Debug)]
pub struct DictLabel {
    /// The file stem, e.g. "grc-pl".
    pub id: String,
    /// The label of the switcher: the language pair, or the book name.
    pub label: String,
    /// The `.ifo`'s `bookname`.
    pub name: String,
    /// Whether the fold index is there, so a lookup answers at once.
    pub ready: bool,
}

pub enum Request {
    Lookup {
        word: String,
        book_lang: Option<String>,
    },
    /// Show the lookup from another dictionary (index into the labels).
    Switch { lookup: Lookup, dict: usize },
    /// Make the dictionary with this id (or label) the first one tried.
    SetDefault(String),
    /// A word-by-word gloss of a phrase.
    Gloss {
        words: Vec<String>,
        book_lang: Option<String>,
    },
}

pub enum Reply {
    Lookup(Lookup),
    /// (word, short gloss or "—").
    Gloss(Vec<(String, String)>),
}

pub struct Service {
    tx: Sender<Request>,
    rx: Receiver<Reply>,
    pub dicts: Vec<DictLabel>,
    /// Each label's `.fold` file, so the manager can see an index the
    /// background thread built after the service started.
    fold_files: Vec<PathBuf>,
}

impl Service {
    /// Find the dictionaries (cheap: a few file opens) and start the
    /// lookup thread and, if needed, the index builder.
    pub fn start(dirs: Vec<PathBuf>, cache: PathBuf, state: PathBuf) -> Service {
        Self::start_with_default(dirs, cache, state, None)
    }

    /// [`Service::start`], with the reader's default dictionary (an id or a
    /// label) tried first. `None` keeps the order the language and the
    /// remembered choices give.
    pub fn start_with_default(
        dirs: Vec<PathBuf>,
        cache: PathBuf,
        state: PathBuf,
        default: Option<&str>,
    ) -> Service {
        let mut d = Dictionaries::discover(&dirs, &cache, Some(state));
        if let Some(default) = default {
            d.set_default(default);
        }
        let dicts = d
            .dicts
            .iter()
            .map(|x| DictLabel {
                id: x.id.clone(),
                label: x.label(),
                name: x.name.clone(),
                ready: x.fold.is_some(),
            })
            .collect();
        let fold_files = d
            .dicts
            .iter()
            .map(|x| x.fold_file().to_path_buf())
            .collect();
        let missing = d.missing_indexes();
        if !missing.is_empty() {
            let _ = thread::Builder::new()
                .name("dict-index".into())
                .spawn(move || {
                    crate::pagecache::lower_priority();
                    build_indexes(&missing);
                });
        }
        let (tx, requests) = mpsc::channel::<Request>();
        let (answers, rx) = crate::wake::channel();
        let _ = thread::Builder::new().name("dict".into()).spawn(move || {
            for r in requests {
                let reply = match r {
                    Request::Lookup { word, book_lang } => {
                        Reply::Lookup(d.lookup(&word, book_lang.as_deref()))
                    }
                    Request::Switch { mut lookup, dict } => {
                        d.switch(&mut lookup, dict);
                        Reply::Lookup(lookup)
                    }
                    Request::SetDefault(id) => {
                        d.set_default(&id);
                        continue;
                    }
                    Request::Gloss { words, book_lang } => Reply::Gloss(
                        words
                            .iter()
                            .map(|w| {
                                let l = d.lookup(w, book_lang.as_deref());
                                let g = l.found.as_ref().map(super::gloss).unwrap_or_default();
                                // "mori  morior — umierać", but "memento
                                // przypomnienie", not "memento — memento — …".
                                let same = format!("{} — ", l.word.to_lowercase());
                                let g = if g.to_lowercase().starts_with(&same) {
                                    g.chars().skip(same.chars().count()).collect()
                                } else {
                                    g
                                };
                                (l.word, if g.is_empty() { "—".into() } else { g })
                            })
                            .collect(),
                    ),
                };
                if answers.send(reply).is_err() {
                    break;
                }
            }
        });
        Service {
            tx,
            rx,
            dicts,
            fold_files,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.dicts.is_empty()
    }

    /// Brings `ready` up to date: the index builder writes a dictionary's
    /// `.fold` file in the background, after the service captured the list.
    pub fn refresh_ready(&mut self) {
        for (label, fold) in self.dicts.iter_mut().zip(&self.fold_files) {
            if !label.ready && fold.is_file() {
                label.ready = true;
            }
        }
    }

    pub fn ask(&self, r: Request) {
        // Drop answers nobody waited for.
        while self.rx.try_recv().is_ok() {}
        let _ = self.tx.send(r);
    }

    /// Makes the dictionary with this id (or label) the default for the
    /// lookups that follow. The lookup thread applies it in order, so a
    /// lookup already waiting is answered with the old order.
    pub fn set_default(&self, id: &str) {
        let _ = self.tx.send(Request::SetDefault(id.to_string()));
    }

    /// The answer, if it comes within `timeout`.
    pub fn wait(&self, timeout: Duration) -> Option<Reply> {
        self.rx.recv_timeout(timeout).ok()
    }
}
