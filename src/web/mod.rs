//! The sites content is downloaded from: the MelonMC portal for mods, the Pumpkin market for
//! plugins and Modrinth for shader packs. Anonymous requests only; every call runs off the
//! window's thread.

pub mod identify;
pub mod melon;
pub mod modrinth;
pub mod pumpkin;

use crate::cdn::{self, Progress};
use crate::download::{download_checked, patient};
use serde::de::DeserializeOwned;
use sha2::Digest;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

/// Who asks, as Modrinth wants it: the project, its version and where to find it.
pub const UA: &str = concat!(
    "zinedinp/Melon-Launcher/",
    env!("CARGO_PKG_VERSION"),
    " (github.com/zinedinp/Melon-Launcher)"
);
/// The most icon bytes read.
const ICON_LIMIT: u64 = 2 * 1024 * 1024;
/// Icons fetched at the same time.
const ICON_FETCHES: usize = 4;

/// GETs `url` with `query` and reads the JSON answer.
pub fn get_json<T: DeserializeOwned>(url: &str, query: &[(&str, &str)]) -> Result<T, String> {
    let mut request = crate::download::agent().get(url).header("User-Agent", UA);
    for (key, value) in query {
        request = request.query(*key, *value);
    }
    let mut response = patient(request).call().map_err(|e| e.to_string())?;
    response.body_mut().read_json().map_err(|e| e.to_string())
}

/// POSTs `body` to `url` as JSON and reads the JSON answer.
fn post_json<T: DeserializeOwned>(url: &str, body: &serde_json::Value) -> Result<T, String> {
    let mut response = patient(crate::download::agent().post(url).header("User-Agent", UA))
        .send_json(body)
        .map_err(|e| e.to_string())?;
    response.body_mut().read_json().map_err(|e| e.to_string())
}

/// GETs `url`'s bytes, at most `limit` of them.
fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut response = patient(crate::download::agent().get(url).header("User-Agent", UA))
        .call()
        .map_err(|e| e.to_string())?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// Downloads `url` to `dest`; with `sha512`, the file has to have that hash.
pub fn download(
    url: &str,
    dest: &Path,
    sha512: Option<&str>,
    progress: &dyn Fn(Progress),
) -> Result<(), String> {
    download_checked::<sha2::Sha512>(url, UA, dest, sha512, progress)
}

/// Downloads `url` to `dest`, which has to have the SHA-256 `sha256`.
pub fn download_sha256(
    url: &str,
    dest: &Path,
    sha256: &str,
    progress: &dyn Fn(Progress),
) -> Result<(), String> {
    download_checked::<sha2::Sha256>(url, UA, dest, Some(sha256), progress)
}

/// `name` made safe as a file name: no separators, no reserved characters.
pub fn safe_file_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let safe = safe.trim().trim_matches('.').to_owned();
    if safe.is_empty() {
        "download".to_owned()
    } else {
        safe
    }
}

/// Work on another thread whose answer the window picks up.
pub struct Job<T> {
    rx: Receiver<Result<T, String>>,
    /// Bytes so far and in all, for downloads.
    pub progress: Arc<Mutex<Option<(u64, u64)>>>,
}

impl<T: Send + 'static> Job<T> {
    pub fn spawn(
        work: impl FnOnce(&dyn Fn(Progress)) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Mutex::new(None));
        let shared = Arc::clone(&progress);
        std::thread::spawn(move || {
            let report = |p: Progress| {
                if let (Some(bytes), Ok(mut slot)) = (p.bytes, shared.lock()) {
                    *slot = Some(bytes);
                }
            };
            let _ = tx.send(work(&report));
        });
        Self { rx, progress }
    }

    /// The answer, once.
    pub fn poll(&self) -> Option<Result<T, String>> {
        self.rx.try_recv().ok()
    }

    /// How far a download is, 0 to 1.
    pub fn fraction(&self) -> Option<f32> {
        let (done, total) = (*self.progress.lock().ok()?)?;
        (total > 0).then_some(done as f32 / total as f32)
    }
}

/// Icons from the web, cached in `<home>/cache/content-icons`, fetched a few at a time.
pub struct Icons {
    dir: PathBuf,
    queue: VecDeque<String>,
    asked: HashSet<String>,
    running: usize,
    done: (mpsc::Sender<String>, Receiver<String>),
}

impl Icons {
    pub fn new(home: &Path) -> Self {
        Self {
            dir: home.join("cache").join("content-icons"),
            queue: VecDeque::new(),
            asked: HashSet::new(),
            running: 0,
            done: mpsc::channel(),
        }
    }

    fn path(&self, url: &str) -> PathBuf {
        self.dir
            .join(cdn::hex(&sha2::Sha256::digest(url.as_bytes())[..16]))
    }

    /// The cached file of `url`; starts fetching it the first time it is missing.
    pub fn file(&mut self, url: &str) -> Option<PathBuf> {
        let path = self.path(url);
        if path.is_file() {
            return Some(path);
        }
        if self.asked.insert(url.to_owned()) {
            self.queue.push_back(url.to_owned());
        }
        None
    }

    /// Starts queued fetches and counts finished ones; call once a frame.
    pub fn poll(&mut self) {
        while self.done.1.try_recv().is_ok() {
            self.running -= 1;
        }
        while self.running < ICON_FETCHES
            && let Some(url) = self.queue.pop_front()
        {
            self.running += 1;
            let (path, dir, tx) = (self.path(&url), self.dir.clone(), self.done.0.clone());
            std::thread::spawn(move || {
                if let Ok(bytes) = get_bytes(&url, ICON_LIMIT)
                    && image::load_from_memory(&bytes).is_ok()
                    && std::fs::create_dir_all(&dir).is_ok()
                {
                    let part = path.with_extension("part");
                    if std::fs::write(&part, &bytes).is_ok() {
                        let _ = std::fs::rename(&part, &path);
                    }
                }
                let _ = tx.send(url);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_lose_what_windows_forbids() {
        assert_eq!(safe_file_name("Voice: Chat/2?.wasm"), "Voice_ Chat_2_.wasm");
        assert_eq!(safe_file_name(" .. "), "download");
    }
}
