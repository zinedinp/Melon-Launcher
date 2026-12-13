//! The client jar assets are extracted from, and whether it is the official one.

use super::kit::theme::{self, Color};
use super::kit::{Cx, Rect};
use melon_base::prepare::hashes::Verdict;
use melon_base::prepare::{self, Found};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::SystemTime;

/// What checking the jar against the official hash found.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HashStatus {
    /// Looking for a jar on this machine.
    Searching,
    Idle,
    Checking,
    Match,
    Mismatch,
    Unknown,
}

/// What the search and hash thread found, as it goes.
enum Update {
    Found(Option<Found>),
    Hashed(Option<String>),
    Verdict(Verdict),
}

pub struct JarSource {
    /// The Minecraft version a jar is looked for and checked as.
    version: String,
    pub found: Option<Found>,
    pub hash: HashStatus,
    /// The jar's SHA-1, once hashed.
    sha1: Option<String>,
    /// The assets were extracted from another jar or by another version.
    stale: bool,
    /// The assets folder and its marker's time `stale` was worked out for.
    stale_for: Option<(PathBuf, Option<SystemTime>)>,
    rx: Option<Receiver<Update>>,
}

impl JarSource {
    /// Looks for a client jar of Minecraft `version` on this machine, off the window's thread.
    pub fn scan(home: &Path, version: &str) -> Self {
        let mut jar = Self {
            version: version.to_owned(),
            found: None,
            hash: HashStatus::Searching,
            sha1: None,
            stale: false,
            stale_for: None,
            rx: None,
        };
        let home = home.to_path_buf();
        let wanted = version.to_owned();
        jar.start(move || prepare::scan_release(&home, &wanted));
        jar
    }

    /// Looks again when the version wanted is another: a jar of one version is never the
    /// source of another's assets.
    pub fn follow(&mut self, home: &Path, version: &str) {
        if self.version != version {
            *self = Self::scan(home, version);
        }
    }

    /// The jar changed: hashes it and checks it against the official hash.
    pub fn set(&mut self, found: Option<Found>) {
        self.found = found.clone();
        self.hash = HashStatus::Idle;
        self.start(move || found);
    }

    /// Searches with `find`, then hashes and verifies what it found, on another thread.
    fn start(&mut self, find: impl FnOnce() -> Option<Found> + Send + 'static) {
        self.sha1 = None;
        self.stale_for = None;
        let (tx, rx) = mpsc::channel();
        let wanted = self.version.clone();
        std::thread::spawn(move || {
            let found = find();
            let jar = found.as_ref().map(|found| found.jar.clone());
            let version = found
                .as_ref()
                .and_then(|found| found.version.clone())
                .unwrap_or(wanted);
            if tx.send(Update::Found(found)).is_err() {
                return;
            }
            let sha1 = jar.and_then(|jar| prepare::sha1_file(&jar));
            if tx.send(Update::Hashed(sha1.clone())).is_err() {
                return;
            }
            if let Some(sha1) = sha1 {
                let _ = tx.send(Update::Verdict(prepare::hashes::verify(&version, &sha1)));
            }
        });
        self.rx = Some(rx);
    }

    /// Takes in what the thread found so far.
    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        let updates: Vec<Update> = rx.try_iter().collect();
        for update in updates {
            match update {
                Update::Found(found) => {
                    self.found = found;
                    self.hash = HashStatus::Idle;
                }
                Update::Hashed(sha1) => {
                    self.hash = if sha1.is_some() {
                        HashStatus::Checking
                    } else {
                        HashStatus::Idle
                    };
                    self.sha1 = sha1;
                    self.stale_for = None;
                }
                Update::Verdict(verdict) => {
                    self.rx = None;
                    self.hash = match verdict {
                        Verdict::Match => HashStatus::Match,
                        Verdict::Mismatch { .. } => HashStatus::Mismatch,
                        Verdict::Unknown | Verdict::Offline => HashStatus::Unknown,
                    };
                }
            }
        }
    }

    /// The assets in `assets` were extracted from another jar or by another version. Worked
    /// out again only when the jar's hash or the folder's marker changed.
    pub fn stale(&mut self, assets: &Path) -> bool {
        if self.sha1.is_none() {
            return false;
        }
        let marker = melon_base::home::prepared_marker(assets);
        let stamp = std::fs::metadata(&marker)
            .and_then(|meta| meta.modified())
            .ok();
        let key = (assets.to_path_buf(), stamp);
        if self.stale_for.as_ref() != Some(&key) {
            self.stale = prepare::is_stale_for(assets, self.sha1.as_deref());
            self.stale_for = Some(key);
        }
        self.stale
    }

    /// Not a jar Mojang shipped, or another version's: extracting from it is blocked.
    pub fn rejected(&self) -> bool {
        self.hash == HashStatus::Mismatch || self.other_version().is_some()
    }

    /// The version the jar names when it is not the one wanted.
    fn other_version(&self) -> Option<&str> {
        self.found
            .as_ref()?
            .version
            .as_deref()
            .filter(|named| !named.is_empty() && *named != self.version)
    }

    fn hash_line(&self) -> Option<(&'static str, Color)> {
        match self.hash {
            HashStatus::Idle => None,
            HashStatus::Searching => Some(("assets.searching", theme::DIM)),
            HashStatus::Checking => Some(("assets.hash_checking", theme::DIM)),
            HashStatus::Match => Some(("assets.hash_ok", theme::ACCENT)),
            HashStatus::Mismatch => Some(("assets.hash_bad", theme::DANGER)),
            HashStatus::Unknown => Some(("assets.hash_unknown", theme::DIM)),
        }
    }

    /// Where the jar is and what its hash says, or `missing` when there is none. Returns the y
    /// below it.
    pub fn draw(&self, cx: &mut Cx, x: f32, y: f32, w: f32, missing: &str) -> f32 {
        let Some(found) = &self.found else {
            if self.hash == HashStatus::Searching {
                cx.small_label(cx.t("assets.searching"), x, y, w, theme::DIM);
                return y + 23.0;
            }
            return y + cx.paragraph(missing, x, y, w, theme::WARN) + 14.0;
        };
        cx.label(&found.label, x, y, w, theme::TEXT);
        let path = found.jar.display().to_string();
        cx.small_label(&path, x, y + 11.0, w, theme::DIM);
        cx.tooltip(Rect::new(x, y + 10.0, w, 9.0), &path);
        let mut y = y + 23.0;
        if let Some(named) = self.other_version() {
            let line = cx.tf("assets.other_version", &[named, &self.version]);
            cx.small_label(&line, x, y, w, theme::DANGER);
        } else if let Some((key, color)) = self.hash_line() {
            cx.small_label(cx.t(key), x, y, w, color);
        }
        y += 12.0;
        y
    }
}
