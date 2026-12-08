//! The mod zips of an instance and which of them are switched off. The launcher lists them,
//! edits their config, checks before a start that the switched-on ones fit together, and
//! extracts and builds them, through `pumpkin-mod` as the game does; the game loads them.

use pumpkin_mod::deps::{self, Problem};
use pumpkin_mod::{InstalledMod, Manifest, Side};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

pub const STATE_FILE: &str = "mods.json";
/// A mod's icon when its manifest names none.
pub const ICON: &str = "icon.png";

/// The zips of `<game_dir>/mods` with their manifests, by file name.
pub fn list(game_dir: &Path) -> Vec<InstalledMod> {
    pumpkin_mod::installed_mods(game_dir)
}

/// The icon a mod's zip holds: its manifest's, else [`ICON`].
pub fn icon_name(manifest: &Manifest) -> &str {
    manifest.info.icon.as_deref().unwrap_or(ICON)
}

/// Whether the launcher readies the mods before a start: it can when its `PATH` finds Rust's
/// tools as the game's would (see [`crate::toolchain::game_path`]); else the game does it.
pub fn launcher_prepares() -> bool {
    crate::toolchain::game_path().is_none()
}

/// Extracts and builds the switched-on mods of `game_dir` as the game would before its title
/// screen, again only what changed; `log` gets a line per step.
///
/// # Errors
///
/// When the mods do not fit together; a mod that fails alone is only logged.
pub fn prepare(game_dir: &Path, log: &dyn Fn(String)) -> Result<(), String> {
    let opts = pumpkin_mod::PrepareOpts::for_game_dir(game_dir);
    let report = pumpkin_mod::prepare(&opts, |event| {
        log(format!("{}: {}", event.id, event.message))
    })
    .map_err(|e| e.to_string())?;
    for step in &report.steps {
        let cache = if step.cached { " (cache)" } else { "" };
        log(format!(
            "{} {}: {} ms{cache}",
            step.id, step.step, step.millis
        ));
    }
    Ok(())
}

/// Whether the game has to build a switched-on mod with Rust: source code and no library
/// prebuilt for this computer.
pub fn needs_rust(manifest: &Manifest) -> bool {
    let host = pumpkin_mod::host_triple();
    manifest
        .provides
        .native
        .as_ref()
        .is_some_and(|native| native.source && !native.prebuilt_triples().any(|t| t == host))
}

/// Why the switched-on mods of `game_dir` cannot start together: what the game would refuse
/// to start with. A Melon instance runs both sides, its own server included.
pub fn problems(game_dir: &Path) -> Vec<Problem> {
    let state = State::load(game_dir);
    let mods = list(game_dir);
    let enabled: Vec<&Manifest> = mods
        .iter()
        .filter_map(|m| m.manifest.as_ref().ok())
        .filter(|m| state.is_enabled(m.id()))
        .collect();
    deps::check(&enabled, Side::Both)
}

/// Largest lang file read out of a mod zip.
const MAX_LANG: u64 = 1 << 20;

/// A mod's own texts (its `assets/*/lang/*.json`) in the language `code`, English under it:
/// what the names in its config stand for.
pub fn texts(zip: &Path, code: &str) -> HashMap<String, String> {
    let mut texts = HashMap::new();
    let Ok(file) = std::fs::File::open(zip) else {
        return texts;
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return texts;
    };
    let wanted = |name: &str, lang: &str| {
        name.starts_with("assets/")
            && name.split('/').rev().nth(1) == Some("lang")
            && name.ends_with(&format!("/{lang}.json"))
    };
    for lang in ["en_us", code] {
        let names: Vec<String> = archive
            .file_names()
            .filter_map(Result::ok)
            .filter(|n| wanted(n, lang))
            .map(std::borrow::Cow::into_owned)
            .collect();
        for name in names {
            let Ok(entry) = archive.by_name(&name) else {
                continue;
            };
            if entry.size() > MAX_LANG {
                continue;
            }
            let mut text = String::new();
            if entry.take(MAX_LANG).read_to_string(&mut text).is_err() {
                continue;
            }
            let Ok(map) = serde_json::from_str::<HashMap<String, serde_json::Value>>(&text) else {
                continue;
            };
            for (key, value) in map {
                if let serde_json::Value::String(value) = value {
                    texts.insert(key, value);
                }
            }
        }
    }
    texts
}

/// `mods.json`: the ids of the mods switched off, as the game reads it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub disabled: Vec<String>,
}

impl State {
    pub fn load(game_dir: &Path) -> Self {
        melon_base::json_file::load(&game_dir.join(STATE_FILE)).unwrap_or_default()
    }

    pub fn save(&self, game_dir: &Path) -> std::io::Result<()> {
        melon_base::json_file::save(&game_dir.join(STATE_FILE), self)
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.iter().any(|d| d == id)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        self.disabled.retain(|d| d != id);
        if !enabled {
            self.disabled.push(id.to_owned());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// A mod zip with `manifest` as its `melon-mod.toml`.
    pub(crate) fn zip_with(path: &Path, manifest: &str) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("melon-mod.toml", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    /// A manifest of the current schema.
    pub(crate) fn manifest(id: &str, extra: &str) -> String {
        format!(
            "[mod]\nid = \"{id}\"\nversion = \"1.0.0\"\nname = \"Hello\"\ndescription = \"Says hello\"\napi = 1\n{extra}\n[origin]\nai = \"none\"\n"
        )
    }

    #[test]
    fn a_zip_is_listed_with_its_description() {
        let dir = crate::store::scratch("mods");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        zip_with(
            &dir.join("mods/hello.zip"),
            &manifest("hello", "side = \"client\""),
        );
        std::fs::write(dir.join("mods/broken.zip"), b"not a zip").unwrap();
        std::fs::write(dir.join("mods/notes.txt"), b"").unwrap();

        let found = list(&dir);
        assert_eq!(found.len(), 2);
        assert!(found[0].manifest.is_err());
        let manifest = found[1].manifest.as_ref().unwrap();
        assert_eq!(manifest.display_name(), "Hello");
        assert_eq!(manifest.info.description.as_deref(), Some("Says hello"));
        assert_eq!(manifest.info.side, Side::Client);
        assert_eq!(icon_name(manifest), ICON);
        assert!(!needs_rust(manifest));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_dependency_stops_the_start_until_it_is_off() {
        let dir = crate::store::scratch("mods-deps");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        let needs = manifest("needs", "\n[dependencies]\nlib = \"^2\"");
        zip_with(&dir.join("mods/needs.zip"), &needs);
        let problems = problems(&dir);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(matches!(&problems[0], Problem::Missing { dependency, .. } if dependency == "lib"));
        let mut state = State::default();
        state.set_enabled("needs", false);
        state.save(&dir).unwrap();
        assert!(super::problems(&dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_mod_brings_its_own_texts() {
        let dir = crate::store::scratch("mods-texts");
        let path = dir.join("hello.zip");
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for (name, text) in [
            (
                "assets/hello/lang/en_us.json",
                r#"{"config.hello.a": "A", "config.hello.b": "B"}"#,
            ),
            (
                "assets/hello/lang/de_de.json",
                r#"{"config.hello.a": "Ah"}"#,
            ),
            (
                "assets/hello/textures/en_us.json",
                r#"{"config.hello.b": "no lang folder"}"#,
            ),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let texts = texts(&path, "de_de");
        assert_eq!(texts.get("config.hello.a").map(String::as_str), Some("Ah"));
        assert_eq!(texts.get("config.hello.b").map(String::as_str), Some("B"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn switching_a_mod_off_is_remembered() {
        let dir = crate::store::scratch("mods-state");
        let mut state = State::load(&dir);
        assert!(state.is_enabled("hello"));
        state.set_enabled("hello", false);
        state.save(&dir).unwrap();
        assert!(!State::load(&dir).is_enabled("hello"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
