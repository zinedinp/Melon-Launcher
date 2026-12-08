//! The shader packs of an instance and which one the game runs (`melon.shaderPack` in its
//! `options.txt`). The game loads them; the launcher lists them and picks one.

use melon_base::shaderpack::Format;
use std::path::{Path, PathBuf};

const KEY: &str = "melon.shaderPack:";

/// A pack in `shaderpacks/`: a zip or a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    /// File or folder name, what `melon.shaderPack` names.
    pub name: String,
    pub path: PathBuf,
    /// A zip's size in bytes; none for a folder.
    pub zip_bytes: Option<u64>,
    /// Which loader reads it; none when it is no pack the game knows.
    pub format: Option<Format>,
}

/// The packs in `dir`, by name.
pub fn list(dir: &Path) -> Vec<Pack> {
    let mut packs: Vec<Pack> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            let zip = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
            let zip_bytes = match (path.is_dir(), zip) {
                (true, _) => None,
                (false, true) => Some(entry.metadata().ok()?.len()),
                (false, false) => return None,
            };
            let format = melon_base::shaderpack::format_at(&path);
            Some(Pack {
                name,
                path,
                zip_bytes,
                format,
            })
        })
        .collect();
    packs.sort_by_key(|pack| pack.name.to_lowercase());
    packs
}

/// Where the game keeps the option values of the pack `name` in `dir`.
pub fn settings_file(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.txt"))
}

/// The pack `options` turns on, if any.
pub fn active(options: &Path) -> Option<String> {
    let text = std::fs::read_to_string(options).ok()?;
    let value = text.lines().find_map(|line| line.strip_prefix(KEY))?;
    let name = value.trim().trim_matches('"');
    (!name.is_empty()).then(|| name.to_owned())
}

/// Turns `pack` on in `options` (none: no pack), keeping every other line.
pub fn set_active(options: &Path, pack: Option<&str>) -> std::io::Result<()> {
    let line = format!("{KEY}\"{}\"", pack.unwrap_or_default());
    let text = match std::fs::read_to_string(options) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut found = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|old| match old.starts_with(KEY) {
            true => {
                found = true;
                line.clone()
            }
            false => old.to_owned(),
        })
        .collect();
    if !found {
        lines.push(line);
    }
    if let Some(dir) = options.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(options, lines.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zips_and_folders_are_packs() {
        let dir = crate::store::scratch("shaders");
        std::fs::write(dir.join("Bliss.zip"), b"zip").unwrap();
        std::fs::create_dir_all(dir.join("BSL/shaders")).unwrap();
        std::fs::write(dir.join("notes.txt"), b"").unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        let found = list(&dir);
        let names: Vec<&str> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Bliss.zip", "BSL"]);
        assert_eq!(found[0].zip_bytes, Some(3));
        assert_eq!(found[1].zip_bytes, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn picking_a_pack_keeps_the_other_options() {
        let dir = crate::store::scratch("shaders-options");
        let options = dir.join("options.txt");
        assert_eq!(active(&options), None);
        set_active(&options, Some("Bliss.zip")).unwrap();
        assert_eq!(active(&options).as_deref(), Some("Bliss.zip"));
        std::fs::write(&options, "fov:90\nmelon.shaderPack:\"BSL\"\nguiScale:2\n").unwrap();
        set_active(&options, None).unwrap();
        assert_eq!(active(&options), None);
        assert_eq!(
            std::fs::read_to_string(&options).unwrap(),
            "fov:90\nmelon.shaderPack:\"\"\nguiScale:2\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
