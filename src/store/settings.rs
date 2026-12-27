//! `launcher.json`: what the launcher remembers between runs.

use melon_base::home;
use melon_base::i18n::languages::Language;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "launcher.json";
/// Heap for Java instances when nothing is set.
pub const DEFAULT_MEMORY_MB: u32 = 2048;

/// The first six fields are the ones the game client reads; their names must stay.
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Settings {
    /// The selected instance's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(default)]
    pub validation: bool,
    #[serde(default)]
    pub probe: bool,
    /// Leave when the game ends instead of coming back.
    #[serde(default)]
    pub exit_after_game: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets_dir: Option<String>,
    /// A local Melon client for instances set to the local binary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub melon_binary: Option<String>,
    /// Language code (`de_de`); none until one is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Keep the launcher window open while the game runs.
    #[serde(default)]
    pub keep_open: bool,
    /// The Java runtime for Java instances without their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_memory_mb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jvm_args: Option<String>,
    /// Instance groups folded shut in the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_groups: Vec<String>,
    /// The instance groups in the order the list shows them, empty ones too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// Instance ids in the order they were dragged into; others follow by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instance_order: Vec<String>,
    /// The first-run setup is still to be finished or skipped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub welcome: bool,
    /// Another CDN (a mirror, a fork's); the official one when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdn_origin: Option<String>,
    /// The minisign public key that CDN signs with; the official key when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdn_public_key: Option<String>,
    /// The graphics API Melon starts with (`--api`); Melon's own choice when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_api: Option<GraphicsApi>,
    /// Read by the client: songs only come when they first play, not all at its start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub music_on_demand: bool,
}

/// The graphics APIs a Melon client draws with: vanilla's `PreferredGraphicsApi`, which Melon
/// sets at start instead of in its video settings.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GraphicsApi {
    Vulkan,
    /// Both on Windows, and only with clients that list them
    /// ([`crate::client_apis`]).
    DirectX12,
    DirectX11,
    OpenGl,
}

impl GraphicsApi {
    pub const ALL: [Self; 4] = [Self::Vulkan, Self::DirectX12, Self::DirectX11, Self::OpenGl];

    /// Whether every client has it, those too old for `--apis` as well.
    pub const fn is_everywhere(self) -> bool {
        matches!(self, Self::Vulkan | Self::OpenGl)
    }

    /// The name the client's `--api` takes.
    pub const fn flag(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::DirectX12 => "directx12",
            Self::DirectX11 => "directx11",
            Self::OpenGl => "opengl",
        }
    }

    /// The name shown in the settings.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Vulkan => "Vulkan",
            Self::DirectX12 => "DirectX 12",
            Self::DirectX11 => "DirectX 11",
            Self::OpenGl => "OpenGL",
        }
    }
}

impl Settings {
    /// The settings of the data folder `main`, from the settings' folder
    /// ([`melon_base::folders`]).
    pub fn load(main: &Path) -> Self {
        melon_base::json_file::load(&melon_base::folders::settings_dir(main).join(FILE))
            .unwrap_or_default()
    }

    /// Writes the settings, or says why not.
    pub fn try_save(&self, main: &Path) -> std::io::Result<()> {
        let dir = melon_base::folders::settings_dir(main);
        std::fs::create_dir_all(&dir)?;
        melon_base::json_file::save(&dir.join(FILE), self)
    }

    pub fn save(&self, main: &Path) {
        if let Err(e) = self.try_save(main) {
            eprintln!("{FILE} not saved: {e}");
        }
    }

    /// Base folder for extracted assets: the chosen one, else the personal folder, else the
    /// folder older versions extracted into next to the launcher.
    pub fn assets_dir(&self, main: &Path) -> PathBuf {
        if let Some(path) = self
            .assets_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return PathBuf::from(path);
        }
        let personal = home::default_assets_dir();
        if !crate::assets::prepared_releases(&personal).is_empty()
            || home::is_prepared_at(&personal)
            || !home::is_prepared(main)
        {
            personal
        } else {
            home::assets_root(main)
        }
    }

    /// Where the assets of Minecraft `minecraft` are prepared: `<assets base>/<minecraft>`, beside
    /// the other versions' folders (see [`melon_base::prepare::gather_version`]).
    pub fn melon_extract(&self, main: &Path, minecraft: &str) -> PathBuf {
        home::version_assets(&self.assets_dir(main), minecraft)
    }

    /// The assets folder a Melon client of Minecraft `minecraft` reads: that version's, or the
    /// flat one of old when it holds that version's tree. Never another version's.
    pub fn melon_play_assets(&self, main: &Path, minecraft: &str) -> PathBuf {
        let base = self.assets_dir(main);
        let versioned = home::version_assets(&base, minecraft);
        let flat_is_it = home::is_prepared_at(&base)
            && melon_base::prepare::prepared_version(&base).as_deref() == Some(minecraft);
        if !home::is_prepared_at(&versioned) && flat_is_it {
            base
        } else {
            versioned
        }
    }

    pub fn set_assets_path(&mut self, home: &Path, path: &Path) {
        let path = home::assets_base_from_pick(path);
        self.assets_dir = (path != home::default_assets_dir()).then(|| path.display().to_string());
        self.save(home);
    }

    /// A Melon client outside `versions/`: the configured one, else one found nearby.
    pub fn local_binary(&self, home: &Path) -> Option<PathBuf> {
        self.melon_binary
            .as_deref()
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .or_else(|| melon_base::prepare::scan_binaries(home).map(|found| found.path))
    }

    /// The launcher's language: the picked one, else what the game used, else English.
    pub fn language(&self, home: &Path) -> Language {
        self.language
            .as_deref()
            .and_then(Language::from_code)
            .or_else(|| legacy_language(home))
            .unwrap_or(Language::EnUs)
    }

    pub fn memory_mb(&self) -> u32 {
        self.java_memory_mb.unwrap_or(DEFAULT_MEMORY_MB)
    }
}

/// The `lang:` of the options the launcher used to read its language from.
fn legacy_language(home: &Path) -> Option<Language> {
    ["global", "instances/melon"].iter().find_map(|dir| {
        let text = std::fs::read_to_string(home.join(dir).join("options.txt")).ok()?;
        let code = text.lines().find_map(|line| line.strip_prefix("lang:"))?;
        Language::from_code(code.trim())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_json_keeps_the_fields_the_client_reads() {
        let main = crate::store::scratch("settings");
        let settings = Settings {
            instance: Some("survival".into()),
            assets_dir: Some("D:/assets".into()),
            keep_open: true,
            language: Some("de_de".into()),
            graphics_api: Some(GraphicsApi::OpenGl),
            ..Settings::default()
        };
        settings.save(&main);
        let text = std::fs::read_to_string(main.join(FILE)).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["instance"], "survival");
        assert_eq!(json["assets_dir"], "D:/assets");
        assert_eq!(json["graphics_api"], GraphicsApi::OpenGl.flag());
        assert_eq!(settings.assets_dir(&main), PathBuf::from("D:/assets"));
        let again = Settings::load(&main);
        assert!(again.keep_open);
        assert_eq!(again.language(&main), Language::DeDe);
        assert_eq!(again.graphics_api, Some(GraphicsApi::OpenGl));
        assert!(
            !serde_json::to_string(&Settings::default())
                .unwrap()
                .contains("graphics_api"),
            "Melon's own choice stays unwritten"
        );
        let _ = std::fs::remove_dir_all(main);
    }

    #[test]
    fn an_api_is_written_as_its_flag() {
        for api in GraphicsApi::ALL {
            assert_eq!(serde_json::to_value(api).unwrap(), api.flag());
        }
    }

    #[test]
    fn each_minecraft_version_has_its_own_assets_folder() {
        let main = crate::store::scratch("settings-assets");
        let base = main.join("assets");
        let settings = Settings {
            assets_dir: Some(base.display().to_string()),
            ..Settings::default()
        };
        assert_eq!(settings.melon_extract(&main, "26.4"), base.join("26.4"));
        assert_eq!(settings.melon_extract(&main, "26.3"), base.join("26.3"));
        // Only 26.3 prepared: a 26.4 build still reads (and waits for) its own folder.
        let v263 = base.join("26.3");
        std::fs::create_dir_all(v263.join("minecraft/textures")).unwrap();
        std::fs::create_dir_all(v263.join("minecraft/lang")).unwrap();
        std::fs::write(v263.join("minecraft/lang/en_us.json"), "{}").unwrap();
        std::fs::write(home::prepared_marker(&v263), r#"{"version":"26.3"}"#).unwrap();
        assert_eq!(settings.melon_play_assets(&main, "26.3"), v263);
        assert_eq!(settings.melon_play_assets(&main, "26.4"), base.join("26.4"));
        // A flat tree of old counts for the version its marker names only.
        let flat = main.join("flat");
        std::fs::create_dir_all(flat.join("minecraft/textures")).unwrap();
        std::fs::create_dir_all(flat.join("minecraft/lang")).unwrap();
        std::fs::write(flat.join("minecraft/lang/en_us.json"), "{}").unwrap();
        std::fs::write(home::prepared_marker(&flat), r#"{"version":"26.3"}"#).unwrap();
        let settings = Settings {
            assets_dir: Some(flat.display().to_string()),
            ..Settings::default()
        };
        assert_eq!(settings.melon_play_assets(&main, "26.3"), flat);
        assert_eq!(settings.melon_play_assets(&main, "26.4"), flat.join("26.4"));
        let _ = std::fs::remove_dir_all(main);
    }
}
