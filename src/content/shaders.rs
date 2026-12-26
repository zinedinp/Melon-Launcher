//! The shader packs of an instance and which one the game runs (`melon.shaderPack` in its
//! `options.txt`; for a Java instance, Iris's `config/iris.properties`). The game loads them;
//! the launcher lists them and picks one.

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

/// Where Iris keeps which pack a Java instance runs.
pub fn iris_file(game_dir: &Path) -> PathBuf {
    game_dir.join("config").join("iris.properties")
}

/// A Java properties value as written: backslashes escaped, as Iris reads them back.
fn property(value: &str) -> String {
    value.replace('\\', "\\\\")
}

/// The value of `key` in a properties text.
fn property_of(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once(['=', ':'])?;
        (k.trim() == key).then(|| v.trim().replace("\\\\", "\\"))
    })
}

/// The pack Iris runs, when it runs one.
pub fn iris_active(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    if property_of(&text, "enableShaders").is_some_and(|on| on == "false") {
        return None;
    }
    property_of(&text, "shaderPack").filter(|name| !name.is_empty())
}

/// Has Iris run `pack` (none: no pack), keeping its other settings.
pub fn set_iris_active(file: &Path, pack: Option<&str>) -> std::io::Result<()> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let wanted = [
        ("shaderPack", property(pack.unwrap_or_default())),
        ("enableShaders", pack.is_some().to_string()),
    ];
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| {
            let key = line.split_once(['=', ':']).map(|(k, _)| k.trim());
            !wanted.iter().any(|(w, _)| Some(*w) == key)
        })
        .map(str::to_owned)
        .collect();
    lines.extend(wanted.iter().map(|(key, value)| format!("{key}={value}")));
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, lines.join("\n") + "\n")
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
    fn iris_runs_the_pack_picked_for_a_java_instance() {
        let dir = crate::store::scratch("shaders-iris");
        let file = iris_file(&dir);
        assert_eq!(iris_active(&file), None);
        set_iris_active(&file, Some("Complementary.zip")).unwrap();
        assert_eq!(iris_active(&file).as_deref(), Some("Complementary.zip"));
        std::fs::write(&file, "#Iris\nmaxShadowRenderDistance=32\nshaderPack=BSL\n").unwrap();
        assert_eq!(iris_active(&file).as_deref(), Some("BSL"));
        set_iris_active(&file, None).unwrap();
        assert_eq!(iris_active(&file), None);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "#Iris\nmaxShadowRenderDistance=32\nshaderPack=\nenableShaders=false\n"
        );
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
