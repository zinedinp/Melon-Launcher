//! The mods of a Java instance: jars in its `mods/` folder, switched off as `.jar.disabled`
//! the way other launchers do. What a jar is comes from the metadata its loader reads:
//! `fabric.mod.json`, `quilt.mod.json`, or (Forge, NeoForge) `META-INF/neoforge.mods.toml`
//! and `META-INF/mods.toml`.

use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

const OFF: &str = ".disabled";

/// One jar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Jar {
    pub path: PathBuf,
    /// The file name with `.disabled` left out.
    pub file: String,
    pub enabled: bool,
    pub meta: Meta,
}

/// What a jar says about itself; empty where it says nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// The icon's path inside the jar.
    pub icon: Option<String>,
}

/// The jars in `dir`, by file name.
pub fn list(dir: &Path) -> Vec<Jar> {
    let mut jars: Vec<Jar> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().into_string().ok()?;
            let (file, enabled) = match name.strip_suffix(OFF) {
                Some(file) => (file.to_owned(), false),
                None => (name.clone(), true),
            };
            if name.starts_with('.') || !file.to_ascii_lowercase().ends_with(".jar") {
                return None;
            }
            if !path.is_file() {
                return None;
            }
            let meta = read(&path).unwrap_or_default();
            Some(Jar {
                path,
                file,
                enabled,
                meta,
            })
        })
        .collect();
    jars.sort_by_key(|jar| jar.file.to_lowercase());
    jars
}

/// Switches the jar at `path` on or off by its name; returns where it is now.
pub fn set_enabled(path: &Path, on: bool) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(std::io::ErrorKind::InvalidInput)?;
    let target = match (on, name.strip_suffix(OFF)) {
        (true, Some(file)) => path.with_file_name(file),
        (false, None) => path.with_file_name(format!("{name}{OFF}")),
        _ => return Ok(path.to_path_buf()),
    };
    std::fs::rename(path, &target)?;
    Ok(target)
}

/// A jar's metadata, from the first file of its loaders that it has.
fn read(path: &Path) -> Option<Meta> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let mut text = |name: &str| -> Option<String> {
        let mut entry = zip.by_name(name).ok()?;
        let mut out = String::new();
        entry.by_ref().take(1 << 20).read_to_string(&mut out).ok()?;
        Some(out)
    };
    if let Some(meta) = text("fabric.mod.json").and_then(|t| fabric(&t)) {
        return Some(meta);
    }
    if let Some(meta) = text("quilt.mod.json").and_then(|t| quilt(&t)) {
        return Some(meta);
    }
    let toml = text("META-INF/neoforge.mods.toml").or_else(|| text("META-INF/mods.toml"))?;
    let mut meta = forge(&toml)?;
    if meta.version.is_empty() || meta.version.contains("${") {
        meta.version = text("META-INF/MANIFEST.MF")
            .and_then(|m| implementation_version(&m))
            .unwrap_or_default();
    }
    Some(meta)
}

/// A string field, or "".
fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().trim().to_owned()
}

/// An icon field: a path, or paths by size of which the largest is taken.
fn icon(value: &Value) -> Option<String> {
    match value {
        Value::String(path) => Some(path.clone()),
        Value::Object(sizes) => sizes
            .iter()
            .max_by_key(|(size, _)| size.parse::<u32>().unwrap_or(0))
            .and_then(|(_, path)| path.as_str().map(str::to_owned)),
        _ => None,
    }
    .map(|path| path.trim_start_matches('/').to_owned())
    .filter(|path| !path.is_empty())
}

fn fabric(text: &str) -> Option<Meta> {
    let json: Value = serde_json::from_str(text).ok()?;
    let id = string(&json["id"]);
    Some(Meta {
        name: Some(string(&json["name"]))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.clone()),
        id,
        version: string(&json["version"]),
        description: string(&json["description"]),
        icon: icon(&json["icon"]),
    })
}

fn quilt(text: &str) -> Option<Meta> {
    let json: Value = serde_json::from_str(text).ok()?;
    let loader = &json["quilt_loader"];
    let meta = &loader["metadata"];
    let id = string(&loader["id"]);
    Some(Meta {
        name: Some(string(&meta["name"]))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.clone()),
        id,
        version: string(&loader["version"]),
        description: string(&meta["description"]),
        icon: icon(&meta["icon"]),
    })
}

/// The first mod of a `mods.toml`.
fn forge(text: &str) -> Option<Meta> {
    let table: toml::Table = text.parse().ok()?;
    let first = table.get("mods")?.as_array()?.first()?.as_table()?;
    let field = |key: &str| {
        first
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let id = field("modId");
    let logo = first
        .get("logoFile")
        .or_else(|| table.get("logoFile"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    Some(Meta {
        name: Some(field("displayName"))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.clone()),
        id,
        version: field("version"),
        description: field("description"),
        icon: icon(&logo.map_or(Value::Null, Value::String)),
    })
}

/// `Implementation-Version` of a jar manifest, what `${file.jarVersion}` stands for.
fn implementation_version(manifest: &str) -> Option<String> {
    manifest
        .lines()
        .find_map(|line| line.strip_prefix("Implementation-Version:"))
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn jar(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn jars_tell_what_they_are_for_each_loader() {
        let dir = crate::store::scratch("java-jars");
        jar(
            &dir.join("sodium.jar"),
            &[(
                "fabric.mod.json",
                r#"{"id":"sodium","name":"Sodium","version":"0.8.0","description":"Fast",
                   "icon":{"16":"s16.png","128":"assets/s128.png"}}"#,
            )],
        );
        jar(
            &dir.join("qsl.jar"),
            &[(
                "quilt.mod.json",
                r#"{"quilt_loader":{"id":"qsl","version":"9.0","metadata":{"name":"QSL","icon":"/q.png"}}}"#,
            )],
        );
        jar(
            &dir.join("jei.jar.disabled"),
            &[
                (
                    "META-INF/neoforge.mods.toml",
                    "modLoader=\"javafml\"\nlogoFile=\"logo.png\"\n[[mods]]\nmodId=\"jei\"\ndisplayName=\"Just Enough Items\"\nversion=\"${file.jarVersion}\"\ndescription='''\nRecipes\n'''\n",
                ),
                (
                    "META-INF/MANIFEST.MF",
                    "Manifest-Version: 1.0\nImplementation-Version: 20.1.5\n",
                ),
            ],
        );
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        std::fs::write(dir.join("broken.jar"), "not a zip").unwrap();
        let jars = list(&dir);
        let files: Vec<&str> = jars.iter().map(|j| j.file.as_str()).collect();
        assert_eq!(files, ["broken.jar", "jei.jar", "qsl.jar", "sodium.jar"]);
        assert_eq!(jars[0].meta, Meta::default());
        let jei = &jars[1];
        assert!(!jei.enabled);
        assert_eq!(
            (jei.meta.name.as_str(), jei.meta.version.as_str()),
            ("Just Enough Items", "20.1.5")
        );
        assert_eq!(jei.meta.description, "Recipes");
        assert_eq!(jei.meta.icon.as_deref(), Some("logo.png"));
        assert_eq!(jars[2].meta.icon.as_deref(), Some("q.png"));
        let sodium = &jars[3];
        assert_eq!(sodium.meta.icon.as_deref(), Some("assets/s128.png"));
        assert_eq!(sodium.meta.version, "0.8.0");

        let off = set_enabled(&sodium.path, false).unwrap();
        assert_eq!(off, dir.join("sodium.jar.disabled"));
        let on = set_enabled(&jei.path, true).unwrap();
        assert_eq!(on, dir.join("jei.jar"));
        assert_eq!(set_enabled(&on, true).unwrap(), on);
        let _ = std::fs::remove_dir_all(dir);
    }
}
