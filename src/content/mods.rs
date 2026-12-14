//! The mod zips of an instance and which of them are switched off. The launcher lists them,
//! edits their config, switches off those written for another mod API, deletes them, checks
//! before a start that the switched-on ones fit together, and extracts and builds them,
//! through `pumpkin-mod` as the game does; the game loads them.

use pumpkin_mod::deps::{self, Problem};
use pumpkin_mod::{InstalledMod, MODULES_API, Manifest, Side};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

pub const STATE_FILE: &str = "mods.json";
/// A mod's icon when its manifest names none.
pub const ICON: &str = "icon.png";
/// What a mod zip says of itself.
const MANIFEST: &str = "melon-mod.toml";

/// The mod API the game runs. The launcher reads mods with the `pumpkin-mod` the game is built
/// with, so its newest API is the game's.
pub fn game_api() -> u32 {
    pumpkin_mod::HOST_API
}

/// Whether a mod written for `api` runs in a game of [`game_api`]; `api1_code` when its code
/// is listed as API 1 lists it (`[provides.wasm]`), which a game with modules no longer reads.
fn fits(api: u32, api1_code: bool) -> bool {
    (1..=game_api()).contains(&api) && !(api1_code && game_api() >= MODULES_API)
}

/// A mod written for a mod API the game does not run: what its manifest still tells. The game
/// would refuse it, so it stays switched off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foreign {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub icon: String,
    /// The API it is written for.
    pub api: u32,
}

/// What a mod whose manifest does not read is, when that is because it is written for another
/// mod API; `None` for a mod that reads or is broken for another reason.
pub fn foreign(installed: &InstalledMod) -> Option<Foreign> {
    if installed.manifest.is_ok() {
        return None;
    }
    let text = String::from_utf8(installed.read(MANIFEST)?).ok()?;
    let table: toml::Table = toml::from_str(&text).ok()?;
    let info = table.get("mod")?.as_table()?;
    let api = u32::try_from(info.get("api")?.as_integer()?).ok()?;
    let api1_code = table
        .get("provides")
        .and_then(toml::Value::as_table)
        .is_some_and(|provides| provides.contains_key("wasm"));
    if fits(api, api1_code) {
        return None;
    }
    let id = info.get("id")?.as_str()?;
    let is_id = (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if !is_id {
        return None;
    }
    let text_of = |key: &str| {
        info.get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
    };
    Some(Foreign {
        id: id.to_owned(),
        name: text_of("name").unwrap_or_else(|| id.to_owned()),
        version: text_of("version").unwrap_or_default(),
        description: text_of("description").unwrap_or_default(),
        icon: text_of("icon").unwrap_or_else(|| ICON.to_owned()),
        api,
    })
}

/// A mod's id, also of one written for another mod API.
fn id_of(installed: &InstalledMod) -> Option<String> {
    match installed.id() {
        Some(id) => Some(id.to_owned()),
        None => foreign(installed).map(|f| f.id),
    }
}

/// Switches off in `state` the mods of `mods` written for another mod API, unless a zip of the
/// same id fits; true when one was switched off.
pub fn switch_off_foreign(mods: &[InstalledMod], state: &mut State) -> bool {
    let foreign: Vec<String> = mods
        .iter()
        .filter_map(foreign)
        .map(|f| f.id)
        .filter(|id| state.is_enabled(id))
        .filter(|id| !mods.iter().any(|m| m.id() == Some(id.as_str())))
        .collect();
    for id in &foreign {
        state.set_enabled(id, false);
    }
    !foreign.is_empty()
}

/// Switches off in `game_dir`'s `mods.json` the mods written for another mod API, as the
/// game would refuse them.
///
/// # Errors
///
/// When `mods.json` cannot be written.
pub fn switch_off_foreign_in(game_dir: &Path) -> std::io::Result<()> {
    let mut state = State::load(game_dir);
    if switch_off_foreign(&list(game_dir), &mut state) {
        state.save(game_dir)?;
    }
    Ok(())
}

/// Deletes the mod zip `zip` of `game_dir`. When no other zip has its id, its line in
/// `mods.json` and the plugin copy an older game left go too; its settings in `config/` stay.
///
/// # Errors
///
/// When the zip, `mods.json` or the copy cannot be removed.
pub fn delete(game_dir: &Path, zip: &Path) -> std::io::Result<()> {
    let id = list(game_dir)
        .iter()
        .find(|m| m.zip_path == zip)
        .and_then(id_of);
    std::fs::remove_file(zip)?;
    let Some(id) = id else {
        return Ok(());
    };
    if list(game_dir)
        .iter()
        .any(|m| id_of(m).as_deref() == Some(&id))
    {
        return Ok(());
    }
    let mut state = State::load(game_dir);
    if !state.is_enabled(&id) {
        state.set_enabled(&id, true);
        state.save(game_dir)?;
    }
    super::plugins::remove_mod_copy(&game_dir.join(super::Kind::Plugins.folder()), &id)
}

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
    fn a_mod_for_another_api_is_switched_off() {
        let dir = crate::store::scratch("mods-foreign");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        let newer = manifest("newer", "")
            .replace("api = 1", &format!("api = {}", game_api() + 1))
            .replace("[origin]", "icon = \"logo.png\"\n[origin]");
        zip_with(&dir.join("mods/newer.zip"), &newer);
        let api1 = manifest("old", "").replace(
            "[origin]",
            "[provides.wasm]\nserver = [\"logic\"]\n[origin]",
        );
        zip_with(&dir.join("mods/old.zip"), &api1);
        zip_with(&dir.join("mods/fits.zip"), &manifest("fits", ""));
        std::fs::write(dir.join("mods/broken.zip"), b"not a zip").unwrap();

        let mods = list(&dir);
        let found: Vec<Option<Foreign>> = mods.iter().map(foreign).collect();
        assert_eq!(found[0], None, "broken for another reason");
        assert_eq!(found[1], None, "fits");
        let newer = found[2].as_ref().unwrap();
        assert_eq!(
            (
                newer.id.as_str(),
                newer.name.as_str(),
                newer.version.as_str()
            ),
            ("newer", "Hello", "1.0.0")
        );
        assert_eq!(
            (newer.api, newer.icon.as_str()),
            (game_api() + 1, "logo.png")
        );
        let old = found[3].as_ref().unwrap();
        assert_eq!((old.id.as_str(), old.api), ("old", 1));

        switch_off_foreign_in(&dir).unwrap();
        let state = State::load(&dir);
        assert!(!state.is_enabled("newer") && !state.is_enabled("old"));
        assert!(state.is_enabled("fits"));
        assert!(problems(&dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_both_mod_a_client_may_lack_reads() {
        let dir = crate::store::scratch("mods-client-optional");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        let both = manifest("glance", "side = \"both\"\nclient = \"optional\"")
            .replace("api = 1", "api = 2");
        zip_with(&dir.join("mods/glance.zip"), &both);
        let found = list(&dir);
        let manifest = found[0].manifest.as_ref().unwrap();
        assert_eq!(manifest.info.side, Side::Both);
        assert_eq!(
            manifest.info.client,
            pumpkin_mod::manifest::ClientNeed::Optional
        );
        assert!(foreign(&found[0]).is_none());
        assert!(problems(&dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_fitting_zip_keeps_its_id_on() {
        let dir = crate::store::scratch("mods-foreign-twin");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        let newer = manifest("hello", "").replace("api = 1", &format!("api = {}", game_api() + 1));
        zip_with(&dir.join("mods/hello-2.zip"), &newer);
        zip_with(&dir.join("mods/hello-1.zip"), &manifest("hello", ""));
        let mut state = State::default();
        assert!(!switch_off_foreign(&list(&dir), &mut state));
        assert!(state.is_enabled("hello"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deleting_a_mod_takes_its_traces() {
        let dir = crate::store::scratch("mods-delete");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        zip_with(&dir.join("mods/hello.zip"), &manifest("hello", ""));
        zip_with(&dir.join("mods/other.zip"), &manifest("other", ""));
        std::fs::write(dir.join("plugins/hello.wasm.deactivated"), b"").unwrap();
        std::fs::write(dir.join("config/hello.toml"), b"").unwrap();
        let mut state = State::default();
        state.set_enabled("hello", false);
        state.set_enabled("other", false);
        state.save(&dir).unwrap();

        delete(&dir, &dir.join("mods/hello.zip")).unwrap();
        assert!(!dir.join("mods/hello.zip").exists());
        assert!(!dir.join("plugins/hello.wasm.deactivated").exists());
        assert!(dir.join("config/hello.toml").is_file(), "settings stay");
        assert_eq!(State::load(&dir).disabled, ["other"]);
        assert_eq!(list(&dir).len(), 1);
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
