//! Sharing an instance's content: the mod list as text, and a modpack zip with a
//! `melon-pack.json` manifest, the files and, if wanted, their settings.

use super::sources::Record;
use super::{Entry, Kind, plugins, shaders, sources};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The manifest's name in the zip.
pub const MANIFEST: &str = "melon-pack.json";
/// The manifest's layout version.
const FORMAT: u32 = 1;

/// The mods as lines "Name Version (id) sha256:..."; switched-off ones marked.
pub fn list_text(mods: &[Entry], sha: impl Fn(&Entry) -> Option<String>) -> String {
    mods.iter()
        .map(|entry| {
            let mut line = format!("{} {}", entry.name, entry.version);
            if let Some(id) = &entry.id {
                line.push_str(&format!(" ({id})"));
            }
            if let Some(sha) = sha(entry) {
                line.push_str(&format!(" sha256:{sha}"));
            }
            if entry.enabled == Some(false) {
                line.push_str(" [off]");
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Which parts besides the mods go into a modpack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts(u8);

impl Parts {
    pub const CONFIGS: Parts = Parts(1);
    pub const PLUGINS: Parts = Parts(2);
    pub const PLUGIN_DATA: Parts = Parts(4);
    pub const SHADERS: Parts = Parts(8);
    pub const OPTIONS: Parts = Parts(16);
    /// Each part with its text key, in the order they are offered.
    pub const ALL: [(Parts, &'static str); 5] = [
        (Parts::CONFIGS, "export.part.configs"),
        (Parts::PLUGINS, "export.part.plugins"),
        (Parts::PLUGIN_DATA, "export.part.plugin_data"),
        (Parts::SHADERS, "export.part.shaders"),
        (Parts::OPTIONS, "export.part.options"),
    ];

    pub fn contains(self, part: Parts) -> bool {
        self.0 & part.0 != 0
    }

    pub fn toggle(&mut self, part: Parts) {
        self.0 ^= part.0;
    }
}

impl Default for Parts {
    /// Everything but the game's options, which are personal.
    fn default() -> Self {
        Parts(Parts::CONFIGS.0 | Parts::PLUGINS.0 | Parts::PLUGIN_DATA.0 | Parts::SHADERS.0)
    }
}

/// What a modpack is made of, taken from the instance when the export starts.
pub struct Pack {
    pub name: String,
    pub game: String,
    pub engine: String,
    pub game_dir: PathBuf,
    pub options: Option<PathBuf>,
    pub mods: Vec<Entry>,
    pub plugins: Vec<Entry>,
    pub shaders: Vec<Entry>,
    pub parts: Parts,
}

#[derive(Serialize)]
struct Manifest<'a> {
    format: u32,
    name: &'a str,
    launcher: &'static str,
    game: &'a str,
    engine: &'a str,
    entries: Vec<Listed<'a>>,
}

#[derive(Serialize)]
struct Listed<'a> {
    kind: &'static str,
    /// The path in the zip.
    file: String,
    name: &'a str,
    version: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    api: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a Record>,
}

/// Where an export of `name` goes: `<home>/exports/<name>-<date>.zip`.
pub fn dest(home: &Path, name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    home.join("exports")
        .join(format!("{safe}-{}.zip", stamp(crate::store::now_secs())))
}

/// `YYYY-MM-DD-HHMMSS` in UTC.
fn stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}-{:02}{:02}{:02}",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// The files below `dir` as (path, `/`-separated name below `dir`).
fn files_below(dir: &Path) -> Vec<(PathBuf, String)> {
    melon_base::shaderpack::walk(dir)
        .into_iter()
        .map(|name| (dir.join(&name), name))
        .collect()
}

/// Writes `pack` to `dest` and returns how many files went in.
pub fn write(pack: &Pack, dest: &Path) -> Result<usize, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", dest.display());
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let part = dest.with_extension("part");
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    let mut listed = Vec::new();
    for entry in &pack.mods {
        listed.push(list(Kind::Mods, entry, &mut files));
    }
    let state = pack.game_dir.join(super::mods::STATE_FILE);
    if state.is_file() {
        files.push((state, super::mods::STATE_FILE.to_owned()));
    }
    let plugin_dir = pack.game_dir.join(Kind::Plugins.folder());
    if pack.parts.contains(Parts::PLUGINS) {
        for entry in pack
            .plugins
            .iter()
            .filter(|e| e.from_mod.is_none() && !e.paid)
        {
            listed.push(list(Kind::Plugins, entry, &mut files));
        }
        let record = plugin_dir.join(sources::FILE);
        if record.is_file() {
            files.push((record, format!("plugins/{}", sources::FILE)));
        }
    }
    if pack.parts.contains(Parts::PLUGIN_DATA) {
        let data = plugin_dir.join(plugins::DATA);
        files.extend(
            files_below(&data)
                .into_iter()
                .map(|(path, below)| (path, format!("plugins/{}/{below}", plugins::DATA))),
        );
    }
    if pack.parts.contains(Parts::SHADERS) {
        let shader_dir = pack.game_dir.join(Kind::Shaders.folder());
        for entry in &pack.shaders {
            listed.push(list(Kind::Shaders, entry, &mut files));
            let settings = shaders::settings_file(&shader_dir, &entry.file);
            if settings.is_file() {
                files.push((settings, format!("shaderpacks/{}.txt", entry.file)));
            }
        }
        let record = shader_dir.join(sources::FILE);
        if record.is_file() {
            files.push((record, format!("shaderpacks/{}", sources::FILE)));
        }
    }
    if pack.parts.contains(Parts::CONFIGS) {
        let config = pack.game_dir.join("config");
        files.extend(
            files_below(&config)
                .into_iter()
                .map(|(path, below)| (path, format!("config/{below}"))),
        );
    }
    if pack.parts.contains(Parts::OPTIONS)
        && let Some(options) = pack.options.as_ref().filter(|o| o.is_file())
    {
        files.push((options.clone(), "options.txt".to_owned()));
    }
    let manifest = Manifest {
        format: FORMAT,
        name: &pack.name,
        launcher: env!("CARGO_PKG_VERSION"),
        game: &pack.game,
        engine: &pack.engine,
        entries: listed,
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let result = write_zip(&part, &json, &files);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, dest).map_err(fail)?;
    Ok(files.len() + 1)
}

/// Lists `entry` in the manifest and queues its file, or a folder pack's files.
fn list<'a>(kind: Kind, entry: &'a Entry, files: &mut Vec<(PathBuf, String)>) -> Listed<'a> {
    let name = format!("{}/{}", kind.folder(), file_name(&entry.path));
    if entry.path.is_dir() {
        files.extend(
            files_below(&entry.path)
                .into_iter()
                .map(|(path, below)| (path, format!("{name}/{below}"))),
        );
    } else {
        files.push((entry.path.clone(), name.clone()));
    }
    Listed {
        kind: match kind {
            Kind::Mods => "mod",
            Kind::Plugins => "plugin",
            Kind::Shaders => "shader",
        },
        file: name,
        name: &entry.name,
        version: &entry.version,
        id: entry.id.as_deref(),
        api: entry.api.as_deref(),
        enabled: entry.enabled,
        sha256: entry
            .path
            .is_file()
            .then(|| crate::cdn::sha256_file(&entry.path))
            .flatten(),
        source: entry.source.as_ref(),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn write_zip(path: &Path, manifest: &[u8], files: &[(PathBuf, String)]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = std::fs::File::create(path).map_err(fail)?;
    let mut zip = zip::ZipWriter::new(file);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file(MANIFEST, deflated)
        .map_err(|e| e.to_string())?;
    zip.write_all(manifest).map_err(fail)?;
    for (source, name) in files {
        let packed = [".zip", ".png", ".jar"]
            .iter()
            .any(|ext| name.to_ascii_lowercase().ends_with(ext));
        zip.start_file(name.as_str(), if packed { stored } else { deflated })
            .map_err(|e| e.to_string())?;
        let mut from =
            std::fs::File::open(source).map_err(|e| format!("{}: {e}", source.display()))?;
        std::io::copy(&mut from, &mut zip).map_err(fail)?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn the_list_names_versions_and_marks_switched_off_mods() {
        let on = Entry {
            name: "Hello".into(),
            version: "1.0".into(),
            id: Some("hello".into()),
            enabled: Some(true),
            ..Entry::default()
        };
        let off = Entry {
            name: "Bye".into(),
            version: "2".into(),
            enabled: Some(false),
            ..Entry::default()
        };
        let text = list_text(&[on, off], |e| (e.name == "Hello").then(|| "ab".to_owned()));
        assert_eq!(text, "Hello 1.0 (hello) sha256:ab\nBye 2 [off]");
    }

    #[test]
    fn dates_are_civil() {
        assert_eq!(stamp(0), "1970-01-01-000000");
        assert_eq!(stamp(1_764_964_861), "2025-12-05-200101");
    }

    #[test]
    fn a_modpack_leaves_out_caches_mod_copies_and_paid_plugins() {
        let dir = crate::store::scratch("export");
        for sub in [
            "mods/.cache/x",
            "plugins/data/Free",
            "config/hello",
            "shaderpacks/BSL/shaders",
        ] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(dir.join("mods/hello.zip"), b"zip").unwrap();
        std::fs::write(dir.join("mods/.cache/x/big.bin"), b"cache").unwrap();
        std::fs::write(dir.join("plugins/hello.wasm"), b"copy").unwrap();
        std::fs::write(dir.join("plugins/Free.wasm"), b"free").unwrap();
        std::fs::write(dir.join("plugins/Paid.wasm"), b"paid").unwrap();
        std::fs::write(dir.join("plugins/data/Free/config.toml"), b"a = 1").unwrap();
        std::fs::write(dir.join("config/hello/settings.toml"), b"b = 2").unwrap();
        std::fs::write(dir.join("shaderpacks/BSL/shaders/final.fsh"), b"").unwrap();
        std::fs::write(dir.join("shaderpacks/BSL.txt"), b"SHADOWS=false").unwrap();
        let entry = |path: &str, name: &str| Entry {
            path: dir.join(path),
            file: name.into(),
            name: name.into(),
            ..Entry::default()
        };
        let pack = Pack {
            name: "Test".into(),
            game: "0.9.7".into(),
            engine: "melon".into(),
            game_dir: dir.clone(),
            options: None,
            mods: vec![Entry {
                id: Some("hello".into()),
                ..entry("mods/hello.zip", "hello.zip")
            }],
            plugins: vec![
                Entry {
                    from_mod: Some("Hello".into()),
                    ..entry("plugins/hello.wasm", "hello.wasm")
                },
                entry("plugins/Free.wasm", "Free.wasm"),
                Entry {
                    paid: true,
                    ..entry("plugins/Paid.wasm", "Paid.wasm")
                },
            ],
            shaders: vec![entry("shaderpacks/BSL", "BSL")],
            parts: Parts::default(),
        };
        let dest = dest(&dir, "My Pack");
        assert!(file_name(&dest).starts_with("My_Pack-"));
        write(&pack, &dest).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&dest).unwrap()).unwrap();
        let mut names: Vec<String> = zip
            .file_names()
            .filter_map(Result::ok)
            .map(std::borrow::Cow::into_owned)
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "config/hello/settings.toml",
                "melon-pack.json",
                "mods/hello.zip",
                "plugins/Free.wasm",
                "plugins/data/Free/config.toml",
                "shaderpacks/BSL.txt",
                "shaderpacks/BSL/shaders/final.fsh",
            ]
        );
        let mut manifest = String::new();
        zip.by_name(MANIFEST)
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
        let manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
        assert_eq!(manifest["entries"].as_array().unwrap().len(), 3);
        assert_eq!(manifest["entries"][0]["sha256"].as_str().unwrap().len(), 64);
        let _ = std::fs::remove_dir_all(dir);
    }
}
