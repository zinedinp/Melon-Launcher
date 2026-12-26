//! What is in an instance: its mods, plugins and shader packs, as rows to show, switch,
//! delete, copy and export.

pub mod export;
pub mod hashes;
pub mod jars;
pub mod mods;
pub mod plugins;
pub mod shaders;
pub mod sources;
pub mod wasm;

use crate::loaders::Loader;
use hashes::Stamp;
use melon_base::shaderpack::Format;
use sources::{Record, Sources};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The three kinds of content, each with its folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Mods,
    Plugins,
    Shaders,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Mods, Kind::Plugins, Kind::Shaders];

    /// The kinds an instance holds: a Java game has no Pumpkin plugins.
    pub fn of(java: bool) -> &'static [Kind] {
        if java {
            &[Kind::Mods, Kind::Shaders]
        } else {
            &Kind::ALL
        }
    }

    /// The folder below the instance.
    pub fn folder(self) -> &'static str {
        match self {
            Kind::Mods => "mods",
            Kind::Plugins => "plugins",
            Kind::Shaders => "shaderpacks",
        }
    }
}

/// Where a row's icon comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Icon {
    #[default]
    None,
    /// A picture in a mod zip: the zip and the file in it.
    Zip(PathBuf, String),
    /// A picture on the web, cached on disk.
    Url(String),
}

/// One mod, plugin or shader pack.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub path: PathBuf,
    /// The file or folder name, `.deactivated` left out.
    pub file: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// The API it is written against: a mod's API, a plugin's Pumpkin API, a pack's format.
    pub api: Option<String>,
    /// A mod as its zip holds it: manifest, icon and config.
    pub installed: Option<Arc<pumpkin_mod::InstalledMod>>,
    pub icon: Icon,
    /// On or off; `None` when it has no switch.
    pub enabled: Option<bool>,
    /// The name of the mod a plugin was copied from: its switch follows the mod.
    pub from_mod: Option<String>,
    pub error: Option<String>,
    /// For a mod written for another mod API than the game's: that API. It stays off.
    pub foreign_api: Option<u32>,
    /// The file or folder that holds its settings, when there is one.
    pub config: Option<PathBuf>,
    /// A mod's id.
    pub id: Option<String>,
    /// A market plugin's number there, which its file holds.
    pub market: Option<i64>,
    /// A plugin bought on the market: never exported.
    pub paid: bool,
    pub source: Option<Record>,
    /// For files: what the hash is kept by.
    pub stamp: Option<Stamp>,
}

impl Entry {
    /// "Name Version (sha256)", for sharing one entry.
    pub fn info_line(&self, sha: Option<&str>) -> String {
        let mut line = self.name.clone();
        if !self.version.is_empty() {
            line = format!("{line} {}", self.version);
        }
        match sha {
            Some(sha) => format!("{line} (sha256:{sha})"),
            None => line,
        }
    }
}

/// What a Java instance's mods are made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaGame {
    pub minecraft: String,
    pub loader: Option<Loader>,
}

/// What the selected instance holds.
#[derive(Default)]
pub struct Contents {
    pub game_dir: Option<PathBuf>,
    /// The `options.txt` the instance's next game reads; for a Java game Iris's settings, which
    /// say the shader pack it runs.
    pub options: Option<PathBuf>,
    /// For a Java instance its game: its mods are jars, it has no plugins.
    pub java: Option<JavaGame>,
    pub state: mods::State,
    pub mods: Vec<Entry>,
    pub plugins: Vec<Entry>,
    pub shaders: Vec<Entry>,
    /// The shader pack the game runs.
    pub active_shader: Option<String>,
    /// The files as they were when last read.
    seen: Vec<(PathBuf, Stamp)>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// `path` when it exists.
fn existing(path: PathBuf) -> Option<PathBuf> {
    path.exists().then_some(path)
}

/// A Java instance's mods: what each jar says of itself, its download record over that.
fn read_jars(dir: &Path) -> Vec<Entry> {
    let sources = Sources::load(dir);
    jars::list(dir)
        .into_iter()
        .map(|jar| {
            let source = sources.files.get(&jar.file).cloned();
            let meta = jar.meta;
            let icon = match (&source, meta.icon) {
                (
                    Some(Record {
                        icon_url: Some(url),
                        ..
                    }),
                    _,
                ) => Icon::Url(url.clone()),
                (_, Some(inside)) => Icon::Zip(jar.path.clone(), inside),
                _ => Icon::None,
            };
            let named = |own: String, recorded: Option<&String>| match own.is_empty() {
                true => recorded.cloned().unwrap_or_default(),
                false => own,
            };
            let name = named(meta.name, source.as_ref().map(|r| &r.title));
            Entry {
                name: if name.is_empty() {
                    jar.file.clone()
                } else {
                    name
                },
                version: named(meta.version, source.as_ref().map(|r| &r.version)),
                description: named(meta.description, source.as_ref().map(|r| &r.description)),
                api: source.as_ref().and_then(|r| r.api.clone()),
                id: Some(meta.id).filter(|id| !id.is_empty()),
                enabled: Some(jar.enabled),
                icon,
                stamp: hashes::stamp(&jar.path),
                file: jar.file,
                path: jar.path,
                source,
                ..Entry::default()
            }
        })
        .collect()
}

impl Contents {
    /// Reads an instance's folders; `options` is the `options.txt` its game reads. A Java
    /// instance's game reads Iris's settings instead.
    pub fn load(game_dir: PathBuf, options: PathBuf, java: Option<JavaGame>) -> Self {
        let options = match java {
            Some(_) => shaders::iris_file(&game_dir),
            None => options,
        };
        let mut contents = Self {
            game_dir: Some(game_dir),
            options: Some(options),
            java,
            ..Self::default()
        };
        contents.reload();
        contents
    }

    /// The files [`Self::reload`] reads, the launcher's own and unfinished ones left out.
    fn files(&self) -> Vec<(PathBuf, Stamp)> {
        let Some(game_dir) = &self.game_dir else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = Kind::ALL
            .iter()
            .filter_map(|kind| std::fs::read_dir(game_dir.join(kind.folder())).ok())
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                !file_name(path).starts_with('.') && path.extension().is_none_or(|e| e != "part")
            })
            .collect();
        paths.sort();
        paths.push(game_dir.join(mods::STATE_FILE));
        paths.extend(self.options.clone());
        paths
            .into_iter()
            .filter_map(|path| {
                let meta = std::fs::metadata(&path).ok()?;
                Some((path, (meta.len(), meta.modified().ok())))
            })
            .collect()
    }

    /// Reads the folders again when something in them changed; true when it did.
    pub fn reload_changed(&mut self) -> bool {
        let changed = self.files() != self.seen;
        if changed {
            self.reload();
        }
        changed
    }

    /// Reads the folders again.
    pub fn reload(&mut self) {
        self.seen = self.files();
        self.active_shader = match self.java {
            Some(_) => self.options.as_deref().and_then(shaders::iris_active),
            None => self.options.as_deref().and_then(shaders::active),
        };
        let Some(game_dir) = self.game_dir.clone() else {
            return;
        };
        if self.java.is_some() {
            self.mods = read_jars(&game_dir.join(Kind::Mods.folder()));
            self.plugins = Vec::new();
            self.shaders = self.read_shaders(&game_dir.join(Kind::Shaders.folder()));
            return;
        }
        self.state = mods::State::load(&game_dir);
        self.mods = self.read_mods(&game_dir);
        self.plugins = self.read_plugins(&game_dir.join(Kind::Plugins.folder()));
        self.shaders = self.read_shaders(&game_dir.join(Kind::Shaders.folder()));
    }

    /// The mods of `game_dir`; those written for another mod API are switched off first, as
    /// the game would refuse them.
    fn read_mods(&mut self, game_dir: &Path) -> Vec<Entry> {
        let installed = mods::list(game_dir);
        if mods::switch_off_foreign(&installed, &mut self.state)
            && let Err(error) = self.state.save(game_dir)
        {
            eprintln!("{}: {error}", mods::STATE_FILE);
        }
        installed
            .into_iter()
            .map(|installed| {
                let path = installed.zip_path.clone();
                let stamp = hashes::stamp(&path);
                let file = file_name(&path);
                match &installed.manifest {
                    Ok(manifest) => Entry {
                        name: manifest.display_name().to_owned(),
                        version: manifest.info.version.to_string(),
                        description: manifest.info.description.clone().unwrap_or_default(),
                        api: Some(format!("API {}", manifest.info.api)),
                        enabled: Some(self.state.is_enabled(manifest.id())),
                        icon: Icon::Zip(path.clone(), mods::icon_name(manifest).to_owned()),
                        id: Some(manifest.id().to_owned()),
                        file,
                        path,
                        stamp,
                        installed: Some(Arc::new(installed)),
                        ..Entry::default()
                    },
                    Err(error) => match mods::foreign(&installed) {
                        Some(foreign) => Entry {
                            name: foreign.name,
                            version: foreign.version,
                            description: foreign.description,
                            api: Some(format!("API {}", foreign.api)),
                            enabled: Some(false),
                            foreign_api: Some(foreign.api),
                            icon: Icon::Zip(path.clone(), foreign.icon),
                            id: Some(foreign.id),
                            file,
                            path,
                            stamp,
                            ..Entry::default()
                        },
                        None => Entry {
                            name: file.clone(),
                            error: Some(error.clone()),
                            file,
                            path,
                            stamp,
                            ..Entry::default()
                        },
                    },
                }
            })
            .collect()
    }

    fn read_plugins(&self, dir: &Path) -> Vec<Entry> {
        let sources = Sources::load(dir);
        plugins::list(dir)
            .into_iter()
            .map(|plugin| {
                let stem = plugin.stem().to_owned();
                let parent = self
                    .mods
                    .iter()
                    .find(|m| m.id.as_deref() == Some(stem.as_str()));
                let market = plugin.wasm.as_ref().and_then(|w| w.market.clone());
                let source = sources.files.get(&plugin.file).cloned();
                let api = match &plugin.wasm {
                    Some(info) => info.api.clone(),
                    None => Some("native".to_owned()),
                };
                let data_name = market
                    .as_ref()
                    .map_or(stem.as_str(), |m| m.plugin_name.as_str());
                let config = existing(dir.join(plugins::DATA).join(data_name));
                let mut entry = Entry {
                    name: stem.clone(),
                    api,
                    enabled: Some(plugin.enabled),
                    config,
                    stamp: hashes::stamp(&plugin.path),
                    file: plugin.file,
                    path: plugin.path,
                    ..Entry::default()
                };
                if let Some(parent) = parent {
                    entry.name = parent.name.clone();
                    entry.version = parent.version.clone();
                    entry.description = parent.description.clone();
                    entry.icon = parent.icon.clone();
                    entry.from_mod = Some(parent.name.clone());
                    entry.enabled = parent.enabled;
                }
                if let Some(market) = market {
                    entry.name = market.plugin_name;
                    entry.version = market.version;
                    entry.paid = market.is_paid;
                    entry.market = Some(market.plugin_id);
                }
                if let Some(record) = &source {
                    entry.description = record.description.clone();
                    entry.icon = record.icon_url.clone().map_or(entry.icon, Icon::Url);
                    if entry.version.is_empty() {
                        entry.version = record.version.clone();
                    }
                }
                entry.source = source;
                entry
            })
            .collect()
    }

    fn read_shaders(&self, dir: &Path) -> Vec<Entry> {
        let sources = Sources::load(dir);
        shaders::list(dir)
            .into_iter()
            .map(|pack| {
                let source = sources.files.get(&pack.name).cloned();
                let name = pack
                    .name
                    .strip_suffix(".zip")
                    .unwrap_or(&pack.name)
                    .to_owned();
                let api = pack.format.map(|format| match format {
                    Format::OptiFine => "OptiFine/Iris".to_owned(),
                    Format::Aperture => "Aperture".to_owned(),
                });
                Entry {
                    name: source.as_ref().map_or(name, |r| r.title.clone()),
                    version: source
                        .as_ref()
                        .map(|r| r.version.clone())
                        .unwrap_or_default(),
                    description: source
                        .as_ref()
                        .map(|r| r.description.clone())
                        .unwrap_or_default(),
                    icon: source
                        .as_ref()
                        .and_then(|r| r.icon_url.clone())
                        .map_or(Icon::None, Icon::Url),
                    api,
                    enabled: Some(self.active_shader.as_deref() == Some(pack.name.as_str())),
                    config: existing(shaders::settings_file(dir, &pack.name)),
                    stamp: hashes::stamp(&pack.path),
                    file: pack.name,
                    path: pack.path,
                    source,
                    ..Entry::default()
                }
            })
            .collect()
    }

    pub fn entries(&self, kind: Kind) -> &[Entry] {
        match kind {
            Kind::Mods => &self.mods,
            Kind::Plugins => &self.plugins,
            Kind::Shaders => &self.shaders,
        }
    }

    /// Switched-on mods the game builds with Rust: source code, nothing prebuilt for here.
    pub fn source_mods(&self) -> usize {
        self.mods
            .iter()
            .filter(|entry| entry.enabled == Some(true))
            .filter_map(|entry| entry.installed.as_ref()?.manifest.as_ref().ok())
            .filter(|manifest| mods::needs_rust(manifest))
            .count()
    }

    /// Flips the switch of row `index`: a mod (and its plugin copy), a plugin, or the shader
    /// pack the game runs (one at a time).
    pub fn switch(&mut self, kind: Kind, index: usize) -> Result<(), String> {
        let Some(game_dir) = self.game_dir.clone() else {
            return Ok(());
        };
        let Some(entry) = self.entries(kind).get(index).cloned() else {
            return Ok(());
        };
        let on = entry.enabled != Some(true);
        let java = self.java.is_some();
        match kind {
            Kind::Mods if java => {
                jars::set_enabled(&entry.path, on).map_err(|e| format!("{}: {e}", entry.file))?;
            }
            Kind::Shaders if java => {
                let Some(options) = &self.options else {
                    return Ok(());
                };
                let pick = on.then_some(entry.file.as_str());
                shaders::set_iris_active(options, pick)
                    .map_err(|e| format!("iris.properties: {e}"))?;
            }
            Kind::Mods => {
                let Some(id) = &entry.id else {
                    return Ok(());
                };
                self.state.set_enabled(id, on);
                self.state
                    .save(&game_dir)
                    .map_err(|e| format!("{}: {e}", mods::STATE_FILE))?;
                plugins::follow_mod(&game_dir.join(Kind::Plugins.folder()), id, on)
                    .map_err(|e| format!("{}: {e}", entry.file))?;
            }
            Kind::Plugins if entry.from_mod.is_none() => {
                plugins::set_enabled(&entry.path, on)
                    .map_err(|e| format!("{}: {e}", entry.file))?;
            }
            Kind::Plugins => {}
            Kind::Shaders => {
                let Some(options) = &self.options else {
                    return Ok(());
                };
                let pick = on.then_some(entry.file.as_str());
                shaders::set_active(options, pick).map_err(|e| format!("options.txt: {e}"))?;
            }
        }
        self.reload();
        Ok(())
    }

    /// Deletes row `index`: a mod's zip (see [`mods::delete`]), a plugin file, or a shader
    /// pack, which is no longer the one the game runs. Their settings stay.
    pub fn delete(&mut self, kind: Kind, index: usize) -> Result<(), String> {
        let Some(game_dir) = self.game_dir.clone() else {
            return Ok(());
        };
        let Some(entry) = self.entries(kind).get(index).cloned() else {
            return Ok(());
        };
        let failed = |e: std::io::Error| format!("{}: {e}", entry.file);
        let java = self.java.is_some();
        match kind {
            Kind::Mods if !java => mods::delete(&game_dir, &entry.path).map_err(failed)?,
            Kind::Mods | Kind::Plugins | Kind::Shaders => {
                if entry.path.is_dir() {
                    std::fs::remove_dir_all(&entry.path).map_err(failed)?;
                } else {
                    std::fs::remove_file(&entry.path).map_err(failed)?;
                }
                let dir = game_dir.join(kind.folder());
                Sources::forget(&dir, &entry.file).map_err(failed)?;
                if kind == Kind::Shaders
                    && entry.enabled == Some(true)
                    && let Some(options) = &self.options
                {
                    match java {
                        true => shaders::set_iris_active(options, None),
                        false => shaders::set_active(options, None),
                    }
                    .map_err(|e| format!("{}: {e}", file_name(options)))?;
                }
            }
        }
        self.reload();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mod_zip(path: &Path, id: &str) {
        mods::tests::zip_with(path, &mods::tests::manifest(id, ""));
    }

    #[test]
    fn a_mod_switches_its_plugin_copy_along() {
        let dir = crate::store::scratch("contents");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        mod_zip(&dir.join("mods/hello.zip"), "hello");
        std::fs::write(dir.join("plugins/hello.wasm"), b"").unwrap();
        std::fs::write(dir.join("plugins/Other.wasm"), b"").unwrap();
        let mut contents = Contents::load(dir.clone(), dir.join("options.txt"), None);
        assert_eq!(contents.mods[0].api.as_deref(), Some("API 1"));
        let copy = &contents.plugins[0];
        assert_eq!(
            (copy.name.as_str(), copy.from_mod.as_deref()),
            ("Hello", Some("Hello"))
        );
        contents.switch(Kind::Mods, 0).unwrap();
        assert_eq!(contents.mods[0].enabled, Some(false));
        assert!(dir.join("plugins/hello.wasm.deactivated").is_file());
        assert_eq!(contents.plugins[0].enabled, Some(false));
        contents.switch(Kind::Plugins, 0).unwrap();
        assert!(
            dir.join("plugins/hello.wasm.deactivated").is_file(),
            "a mod's copy follows the mod only"
        );
        contents.switch(Kind::Plugins, 1).unwrap();
        assert!(dir.join("plugins/Other.wasm.deactivated").is_file());
        assert_eq!(
            contents.mods[0].info_line(Some("ab")),
            "Hello 1.0.0 (sha256:ab)"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_put_in_by_hand_are_noticed() {
        let dir = crate::store::scratch("contents-by-hand");
        let mut contents = Contents::load(dir.clone(), dir.join("options.txt"), None);
        assert!(!contents.reload_changed());
        for kind in Kind::ALL {
            std::fs::create_dir_all(dir.join(kind.folder())).unwrap();
        }
        mod_zip(&dir.join("mods/hello.zip"), "hello");
        let market = br#"{"plugin_id":15,"plugin_name":"VEssentials","version":"1.2.7"}"#;
        let plugin = wasm::tests::component("pumpkin.metadata", market, b"");
        std::fs::write(dir.join("plugins/renamed.wasm"), plugin).unwrap();
        std::fs::create_dir_all(dir.join("shaderpacks/BSL/shaders")).unwrap();
        assert!(contents.reload_changed());
        assert_eq!(contents.mods[0].id.as_deref(), Some("hello"));
        assert_eq!(
            (
                contents.plugins[0].name.as_str(),
                contents.plugins[0].market
            ),
            ("VEssentials", Some(15))
        );
        assert_eq!(contents.shaders[0].name, "BSL");
        std::fs::write(dir.join("mods/new.zip.part"), b"").unwrap();
        assert!(!contents.reload_changed(), "an unfinished download");
        std::fs::remove_file(dir.join("mods/hello.zip")).unwrap();
        assert!(contents.reload_changed() && contents.mods.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_mod_for_another_api_shows_switched_off() {
        let dir = crate::store::scratch("contents-foreign");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        let newer = mods::tests::manifest("newer", "")
            .replace("api = 1", &format!("api = {}", mods::game_api() + 1));
        mods::tests::zip_with(&dir.join("mods/newer.zip"), &newer);
        let mut contents = Contents::load(dir.clone(), dir.join("options.txt"), None);
        let entry = &contents.mods[0];
        assert_eq!(
            (entry.name.as_str(), entry.id.as_deref(), entry.enabled),
            ("Hello", Some("newer"), Some(false))
        );
        assert_eq!(entry.foreign_api, Some(mods::game_api() + 1));
        assert!(entry.error.is_none());
        assert!(!mods::State::load(&dir).is_enabled("newer"));
        contents.delete(Kind::Mods, 0).unwrap();
        assert!(contents.mods.is_empty());
        assert!(mods::State::load(&dir).disabled.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_java_instance_lists_jars_and_runs_its_pack_through_iris() {
        let dir = crate::store::scratch("contents-java");
        let mods = dir.join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::create_dir_all(dir.join("shaderpacks/BSL/shaders")).unwrap();
        std::fs::write(mods.join("sodium.jar"), "no zip, but a jar by name").unwrap();
        mod_zip(&mods.join("melon.zip"), "melon");
        std::fs::write(dir.join("plugins/p.wasm"), "").unwrap();
        Sources::add(
            &mods,
            "sodium.jar",
            Record {
                site: sources::Site::Modrinth,
                project: "AANobbMI".into(),
                title: "Sodium".into(),
                description: "Fast".into(),
                version: "0.8.0".into(),
                api: Some("fabric, quilt".into()),
                icon_url: Some("https://cdn/sodium.png".into()),
                page: None,
            },
        )
        .unwrap();
        let java = JavaGame {
            minecraft: "26.4.1".into(),
            loader: Some(Loader::Fabric),
        };
        let mut contents = Contents::load(dir.clone(), dir.join("options.txt"), Some(java));
        // The jar, by its record; no Melon mod zip, no plugin.
        assert_eq!(contents.mods.len(), 1);
        let sodium = &contents.mods[0];
        assert_eq!(
            (sodium.name.as_str(), sodium.version.as_str()),
            ("Sodium", "0.8.0")
        );
        assert_eq!(sodium.icon, Icon::Url("https://cdn/sodium.png".into()));
        assert!(contents.plugins.is_empty());

        contents.switch(Kind::Mods, 0).unwrap();
        assert!(mods.join("sodium.jar.disabled").is_file());
        assert_eq!(contents.mods[0].enabled, Some(false));
        assert_eq!(contents.mods[0].name, "Sodium", "its record follows it");

        contents.switch(Kind::Shaders, 0).unwrap();
        let iris = dir.join("config/iris.properties");
        assert_eq!(shaders::iris_active(&iris).as_deref(), Some("BSL"));
        assert!(!dir.join("options.txt").exists());
        assert_eq!(contents.shaders[0].enabled, Some(true));

        contents.delete(Kind::Mods, 0).unwrap();
        assert!(!mods.join("sodium.jar.disabled").exists());
        assert!(Sources::load(&mods).files.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_running_shader_pack_is_let_go_when_deleted() {
        let dir = crate::store::scratch("contents-delete");
        std::fs::create_dir_all(dir.join("shaderpacks/Folder/shaders")).unwrap();
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::write(dir.join("plugins/Chat.wasm"), b"").unwrap();
        let options = dir.join("options.txt");
        shaders::set_active(&options, Some("Folder")).unwrap();
        let mut contents = Contents::load(dir.clone(), options.clone(), None);
        assert_eq!(contents.shaders[0].enabled, Some(true));
        contents.delete(Kind::Shaders, 0).unwrap();
        assert!(contents.shaders.is_empty() && !dir.join("shaderpacks/Folder").exists());
        assert_eq!(shaders::active(&options), None);
        contents.delete(Kind::Plugins, 0).unwrap();
        assert!(contents.plugins.is_empty() && !dir.join("plugins/Chat.wasm").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
