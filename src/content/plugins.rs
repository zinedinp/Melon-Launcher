//! The plugin files of an instance. Pumpkin loads `wasm`, `dll`, `so` and `dylib` files from
//! `plugins/` and skips those ending in `.deactivated`, which is how one is switched off.

use super::wasm;
use std::path::{Path, PathBuf};

/// What Pumpkin loads as a plugin.
const EXTENSIONS: [&str; 4] = ["wasm", "dll", "so", "dylib"];
/// The suffix Pumpkin skips.
const OFF: &str = ".deactivated";
/// Where plugins keep their data, below `plugins/`.
pub const DATA: &str = "data";

/// A plugin file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plugin {
    pub path: PathBuf,
    /// The name it loads under: the file name without `.deactivated`.
    pub file: String,
    pub enabled: bool,
    /// For WASM plugins: its API and the market's section.
    pub wasm: Option<wasm::Info>,
}

impl Plugin {
    /// The file name without its extension, what a mod's copy is named by.
    pub fn stem(&self) -> &str {
        Path::new(&self.file)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.file)
    }
}

fn is_plugin(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// The plugins in `dir`, switched off ones included, by file name.
pub fn list(dir: &Path) -> Vec<Plugin> {
    let mut plugins: Vec<Plugin> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let name = entry.file_name().into_string().ok()?;
            let (file, enabled) = match name.strip_suffix(OFF) {
                Some(file) => (file.to_owned(), false),
                None => (name, true),
            };
            if !is_plugin(&file) {
                return None;
            }
            let wasm = file
                .to_ascii_lowercase()
                .ends_with(".wasm")
                .then(|| {
                    std::fs::read(&path)
                        .ok()
                        .and_then(|bytes| wasm::read(&bytes))
                })
                .flatten();
            Some(Plugin {
                path,
                file,
                enabled,
                wasm,
            })
        })
        .collect();
    plugins.sort_by_key(|p| p.file.to_lowercase());
    plugins
}

/// Switches the plugin at `path` on or off by renaming it. Returns where it is now.
pub fn set_enabled(path: &Path, on: bool) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let target = match (name.strip_suffix(OFF), on) {
        (Some(file), true) => path.with_file_name(file),
        (None, false) => path.with_file_name(format!("{name}{OFF}")),
        _ => return Ok(path.to_path_buf()),
    };
    if target.exists() {
        std::fs::remove_file(&target)?;
    }
    std::fs::rename(path, &target)?;
    Ok(target)
}

/// Switches the copy a mod with a server part leaves in `plugins/` (`<id>.wasm`) along with the
/// mod: the game copies it in, but never takes it away.
pub fn follow_mod(dir: &Path, id: &str, on: bool) -> std::io::Result<()> {
    let file = dir.join(format!("{id}.wasm"));
    let off = dir.join(format!("{id}.wasm{OFF}"));
    let from = if on { &off } else { &file };
    if from.is_file() {
        set_enabled(from, on)?;
    }
    Ok(())
}

/// Removes the copy a mod with a server part left in `plugins/`, switched on or off.
pub fn remove_mod_copy(dir: &Path, id: &str) -> std::io::Result<()> {
    for file in [format!("{id}.wasm"), format!("{id}.wasm{OFF}")] {
        let path = dir.join(file);
        if path.is_file() {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_off_renames_and_back() {
        let dir = crate::store::scratch("plugins");
        std::fs::write(dir.join("Chat.wasm"), b"").unwrap();
        std::fs::write(dir.join("Native.dll.deactivated"), b"").unwrap();
        std::fs::write(dir.join("permission_cache.json"), b"{}").unwrap();
        std::fs::create_dir_all(dir.join(DATA)).unwrap();
        let found = list(&dir);
        let names: Vec<(&str, bool)> = found.iter().map(|p| (p.file.as_str(), p.enabled)).collect();
        assert_eq!(names, [("Chat.wasm", true), ("Native.dll", false)]);
        assert_eq!(found[0].stem(), "Chat");
        let off = set_enabled(&found[0].path, false).unwrap();
        assert_eq!(off, dir.join("Chat.wasm.deactivated"));
        let on = set_enabled(&found[1].path, true).unwrap();
        assert_eq!(on, dir.join("Native.dll"));
        assert!(on.is_file() && off.is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_mods_copy_follows_the_mod() {
        let dir = crate::store::scratch("plugins-mod");
        std::fs::write(dir.join("hello.wasm"), b"").unwrap();
        follow_mod(&dir, "hello", false).unwrap();
        assert!(!dir.join("hello.wasm").exists() && dir.join("hello.wasm.deactivated").is_file());
        follow_mod(&dir, "hello", true).unwrap();
        assert!(dir.join("hello.wasm").is_file() && !dir.join("hello.wasm.deactivated").exists());
        follow_mod(&dir, "absent", false).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
