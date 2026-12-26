//! Mojang's Java runtimes, the ones the official launcher starts each version with: fetched
//! into the launcher's cache when no runtime on this machine is the major version a client
//! asks for.
//!
//! `all.json` names, per platform and component (`java-runtime-epsilon`, `jre-legacy`, ...), a
//! file manifest by SHA-1; the manifest lists every file with its SHA-1, directories and links.

use crate::download::download_checked;
use melon_base::home;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const INDEX: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
const UA: &str = concat!(
    "Melon-Launcher/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/zinedinp/Melon-Launcher)"
);
/// The file a finished runtime holds: its manifest's SHA-1.
const MARKER: &str = ".melon-runtime";
/// Files fetched at the same time.
const WORKERS: usize = 6;

/// What a version file asks for: `javaVersion`, else Java 8 as before it existed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub component: String,
    pub major: u32,
}

impl Wanted {
    pub fn of(version: &Value) -> Self {
        let java = &version["javaVersion"];
        Self {
            component: java["component"]
                .as_str()
                .filter(|c| safe_name(c))
                .unwrap_or("jre-legacy")
                .to_owned(),
            major: java["majorVersion"]
                .as_u64()
                .and_then(|m| u32::try_from(m).ok())
                .unwrap_or(8),
        }
    }
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Mojang's name for this platform; `None` where Mojang ships no runtimes.
pub fn platform() -> Option<&'static str> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    Some(match (os, arch) {
        ("linux", "x86_64") => "linux",
        ("linux", "x86") => "linux-i386",
        ("macos", "x86_64") => "mac-os",
        ("macos", "aarch64") => "mac-os-arm64",
        ("windows", "x86_64") => "windows-x64",
        ("windows", "x86") => "windows-x86",
        ("windows", "aarch64") => "windows-arm64",
        _ => return None,
    })
}

fn root(home: &Path, component: &str) -> PathBuf {
    home::minecraft_cache(home).join("runtime").join(component)
}

/// The `java` of a runtime in `dir`: `bin/java`, or inside the macOS bundle.
fn java_in(dir: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    [
        dir.join("bin").join(exe),
        dir.join("jre.bundle/Contents/Home/bin").join(exe),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// The `java` of `component` when a fetch of it finished.
pub fn installed(home: &Path, component: &str) -> Option<PathBuf> {
    let dir = root(home, component);
    dir.join(MARKER).is_file().then(|| java_in(&dir)).flatten()
}

fn fetch_json(url: &str, sha1: Option<&str>, dest: &Path) -> Result<Value, String> {
    download_checked::<sha1::Sha1>(url, UA, dest, sha1, &|_| {})?;
    let text = std::fs::read_to_string(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{url}: {e}"))
}

/// `component`'s manifest for this platform: its URL and SHA-1.
fn manifest_of(index: &Value, platform: &str, component: &str) -> Option<(String, String)> {
    let entry = index[platform][component].as_array()?.first()?;
    let manifest = &entry["manifest"];
    Some((
        manifest["url"].as_str()?.to_owned(),
        manifest["sha1"].as_str()?.to_owned(),
    ))
}

/// A manifest path that stays inside the runtime folder.
fn inside(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && !rel.contains(':')
        && rel.split('/').all(|part| part != "..")
}

/// The runtime for `wanted`: the one fetched before when Mojang has nothing newer, else
/// fetched now, each file checked against its SHA-1. Files already there and right stay.
pub fn ensure(home: &Path, wanted: &Wanted, log: &dyn Fn(String)) -> Result<PathBuf, String> {
    let platform = platform().ok_or("Mojang has no Java runtime for this system")?;
    let dir = root(home, &wanted.component);
    let marker = dir.join(MARKER);
    let parent = dir.parent().unwrap_or(&dir).to_path_buf();
    log(format!(
        "Looking up Mojang's {} runtime...",
        wanted.component
    ));
    let index = match fetch_json(INDEX, None, &parent.join("all.json")) {
        Ok(index) => index,
        Err(e) => {
            return installed(home, &wanted.component).ok_or(format!(
                "Java {} is needed and Mojang can't be reached: {e}",
                wanted.major
            ));
        }
    };
    let (url, sha1) = manifest_of(&index, platform, &wanted.component).ok_or_else(|| {
        format!(
            "Mojang has no {} runtime for {platform}: install Java {} and pick it in the settings",
            wanted.component, wanted.major
        )
    })?;
    if std::fs::read_to_string(&marker).is_ok_and(|have| have.trim() == sha1)
        && let Some(java) = java_in(&dir)
    {
        return Ok(java);
    }
    let manifest = fetch_json(
        &url,
        Some(&sha1),
        &parent.join(format!("{}.json", wanted.component)),
    )?;
    let files = manifest["files"]
        .as_object()
        .ok_or("the runtime manifest lists no files")?;
    let _ = std::fs::remove_file(&marker);
    let mut fetch = Vec::new();
    let mut executables = Vec::new();
    let mut links = Vec::new();
    for (rel, entry) in files {
        if !inside(rel) {
            return Err(format!("the runtime manifest names {rel}"));
        }
        let path = dir.join(rel);
        match entry["type"].as_str() {
            Some("directory") => {
                std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            }
            Some("file") => {
                let raw = &entry["downloads"]["raw"];
                let (Some(url), Some(sha1)) = (raw["url"].as_str(), raw["sha1"].as_str()) else {
                    return Err(format!("{rel}: no download"));
                };
                let executable = entry["executable"].as_bool().unwrap_or(false);
                if melon_base::util::crypto::hash::sha1_file(&path)
                    .is_none_or(|have| !have.eq_ignore_ascii_case(sha1))
                {
                    fetch.push((path.clone(), url.to_owned(), Some(sha1.to_owned())));
                }
                if executable {
                    executables.push(path);
                }
            }
            Some("link") => {
                let target = entry["target"].as_str().unwrap_or_default();
                if !link_inside(rel, target) {
                    return Err(format!("the runtime manifest links {rel} to {target}"));
                }
                links.push((path, target.to_owned()));
            }
            _ => {}
        }
    }
    log(format!(
        "Downloading Java {} ({}, {} files)...",
        wanted.major,
        wanted.component,
        fetch.len()
    ));
    download_all(&fetch, log)?;
    for path in &executables {
        make_executable(path)?;
    }
    for (path, target) in &links {
        link(path, target)?;
    }
    let java = java_in(&dir).ok_or("the runtime holds no java executable")?;
    std::fs::write(&marker, &sha1).map_err(|e| format!("{}: {e}", marker.display()))?;
    log(format!(
        "Java {} is ready: {}",
        wanted.major,
        java.display()
    ));
    Ok(java)
}

/// A file to fetch: where it goes, from where, and its SHA-1 when known.
pub type Fetch = (PathBuf, String, Option<String>);

/// Fetches `files` with a few workers; the first error stops the rest.
pub fn download_all(files: &[Fetch], log: &dyn Fn(String)) -> Result<(), String> {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let error: Mutex<Option<String>> = Mutex::new(None);
    let failed = || error.lock().is_ok_and(|e| e.is_some());
    let (sender, lines) = std::sync::mpsc::channel::<String>();
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(files.len()) {
            let sender = sender.clone();
            let (next, done, error) = (&next, &done, &error);
            scope.spawn(move || {
                while !failed() {
                    let Some((path, url, sha1)) = files.get(next.fetch_add(1, Ordering::Relaxed))
                    else {
                        break;
                    };
                    if let Err(e) =
                        download_checked::<sha1::Sha1>(url, UA, path, sha1.as_deref(), &|_| {})
                    {
                        if let Ok(mut slot) = error.lock() {
                            slot.get_or_insert(format!("{}: {e}", path.display()));
                        }
                        break;
                    }
                    let count = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if count % 25 == 0 || count == files.len() {
                        let _ = sender.send(format!("{count} / {} files", files.len()));
                    }
                }
            });
        }
        drop(sender);
        for line in lines {
            log(line);
        }
    });
    match error.into_inner().ok().flatten() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<(), String> {
    Ok(())
}

/// Whether the link `rel` → `target` (relative to the link's folder) points inside the runtime.
fn link_inside(rel: &str, target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') || target.contains('\\') || target.contains(':')
    {
        return false;
    }
    let mut parts: Vec<&str> = rel.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            ".." => {
                if parts.pop().is_none() {
                    return false;
                }
            }
            "." | "" => {}
            part => parts.push(part),
        }
    }
    !parts.is_empty()
}

/// A manifest link: a symbolic link on Unix, a copy of its target elsewhere.
fn link(path: &Path, target: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("a link without folder")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let _ = std::fs::remove_file(path);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, path);
    #[cfg(not(unix))]
    let made = std::fs::copy(parent.join(target), path).map(|_| ());
    made.map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Many small files over a few connections, kept open and used again: one connection each
    /// floods the resolver until lookups fail with "Device or resource busy".
    #[test]
    fn many_files_share_a_few_connections() {
        use std::io::{BufRead, BufReader, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let connections = std::sync::Arc::new(AtomicUsize::new(0));
        let counted = std::sync::Arc::clone(&connections);
        std::thread::spawn(move || {
            for stream in server.incoming().flatten() {
                counted.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut stream = stream;
                    loop {
                        // One request: lines up to the empty one.
                        let mut line = String::new();
                        loop {
                            line.clear();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                return;
                            }
                            if line == "\r\n" {
                                break;
                            }
                        }
                        let answer = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
                        if stream.write_all(answer.as_bytes()).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        let dir = crate::store::scratch("runtime-pool");
        let files: Vec<Fetch> = (0..120)
            .map(|i| {
                let url = format!("http://127.0.0.1:{port}/objects/{i}");
                (dir.join(format!("{i}")), url, None)
            })
            .collect();
        download_all(&files, &|_| {}).unwrap();
        assert!(
            files
                .iter()
                .all(|(path, _, _)| std::fs::read(path).unwrap() == b"hello")
        );
        let used = connections.load(Ordering::SeqCst);
        assert!(
            used <= WORKERS,
            "{used} connections for {} files",
            files.len()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_version_file_names_its_runtime() {
        let modern = serde_json::json!({
            "javaVersion": {"component": "java-runtime-epsilon", "majorVersion": 25}
        });
        assert_eq!(
            Wanted::of(&modern),
            Wanted {
                component: "java-runtime-epsilon".into(),
                major: 25
            }
        );
        let legacy = Wanted::of(&serde_json::json!({"id": "1.12.2"}));
        assert_eq!((legacy.component.as_str(), legacy.major), ("jre-legacy", 8));
        let hostile = serde_json::json!({"javaVersion": {"component": "../x", "majorVersion": 21}});
        assert_eq!(Wanted::of(&hostile).component, "jre-legacy");
    }

    #[test]
    fn the_index_gives_the_platforms_manifest() {
        let index = serde_json::json!({"linux": {"java-runtime-delta": [
            {"manifest": {"sha1": "abc", "url": "https://x/manifest.json"}}
        ], "jre-legacy": []}});
        assert_eq!(
            manifest_of(&index, "linux", "java-runtime-delta"),
            Some(("https://x/manifest.json".into(), "abc".into()))
        );
        assert_eq!(manifest_of(&index, "linux", "jre-legacy"), None);
        assert_eq!(manifest_of(&index, "mac-os", "java-runtime-delta"), None);
    }

    #[test]
    fn manifest_paths_stay_in_the_runtime() {
        assert!(inside("bin/java"));
        assert!(inside("legal/java.base/LICENSE"));
        assert!(!inside("../bin/java"));
        assert!(!inside("bin/../../x"));
        assert!(!inside("/etc/passwd"));
        assert!(!inside("C:/x"));
        assert!(!inside(""));
        assert!(link_inside(
            "legal/java.compiler/LICENSE",
            "../java.base/LICENSE"
        ));
        assert!(!link_inside("legal/LICENSE", "../../x"));
        assert!(!link_inside("bin/java", "/usr/bin/java"));
    }

    #[test]
    fn only_a_finished_runtime_is_installed() {
        let home = crate::store::scratch("java-runtime");
        let dir = root(&home, "java-runtime-delta");
        let exe = if cfg!(windows) { "java.exe" } else { "java" };
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join(exe), "").unwrap();
        assert_eq!(installed(&home, "java-runtime-delta"), None);
        std::fs::write(dir.join(MARKER), "abc").unwrap();
        assert_eq!(
            installed(&home, "java-runtime-delta"),
            Some(dir.join("bin").join(exe))
        );
        let _ = std::fs::remove_dir_all(home);
    }

    /// Fetches Mojang's Java 25 and runs it: needs the network.
    #[test]
    #[ignore = "downloads a runtime from Mojang"]
    fn a_fetched_runtime_runs() {
        let home = crate::store::scratch("java-runtime-fetch");
        let wanted = Wanted {
            component: "java-runtime-epsilon".into(),
            major: 25,
        };
        let java = ensure(&home, &wanted, &|line| eprintln!("{line}")).unwrap();
        let out = std::process::Command::new(&java)
            .arg("-version")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{text}");
        assert!(text.contains("\"25"), "{text}");
        assert_eq!(installed(&home, &wanted.component), Some(java.clone()));
        // A second call finds it finished and fetches nothing.
        assert_eq!(ensure(&home, &wanted, &|_| {}).unwrap(), java);
        let _ = std::fs::remove_dir_all(home);
    }
}
