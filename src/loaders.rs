//! Mod loaders for Java instances. Fabric's and Quilt's meta servers list the loader versions
//! for a Minecraft version and give a launcher profile, a version file that `inheritsFrom` the
//! vanilla one and adds the loader's libraries (by Maven name and repository) and main class.
//! Forge and NeoForge list theirs on their Maven; their installer, run headless into the
//! launcher's cache, patches the client and writes the profile and libraries the same way.

use melon_base::home;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A mod loader a Java instance can start with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Loader {
    Fabric,
    Quilt,
    Forge,
    #[serde(rename = "neoforge")]
    NeoForge,
}

impl Loader {
    pub const ALL: [Loader; 4] = [
        Loader::Fabric,
        Loader::Quilt,
        Loader::Forge,
        Loader::NeoForge,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Loader::Fabric => "Fabric",
            Loader::Quilt => "Quilt",
            Loader::Forge => "Forge",
            Loader::NeoForge => "NeoForge",
        }
    }

    /// The Modrinth loaders whose mods it runs: Quilt runs Fabric's too.
    pub fn runs(self) -> &'static [&'static str] {
        match self {
            Loader::Quilt => &["quilt", "fabric"],
            Loader::Fabric => &["fabric"],
            Loader::Forge => &["forge"],
            Loader::NeoForge => &["neoforge"],
        }
    }

    /// The loader Modrinth tags with `tag`.
    pub fn of_modrinth(tag: &str) -> Option<Loader> {
        Loader::ALL.into_iter().find(|l| l.runs()[0] == tag)
    }

    /// Whether its profile comes from running its installer rather than from a meta server.
    pub fn installs(self) -> bool {
        matches!(self, Loader::Forge | Loader::NeoForge)
    }

    /// The Minecraft versions the meta server knows: Quilt's lists every loader for any version
    /// asked for, whether it runs it or not.
    fn games(self) -> Option<&'static str> {
        match self {
            Loader::Fabric => Some("https://meta.fabricmc.net/v2/versions/game"),
            Loader::Quilt => Some("https://meta.quiltmc.org/v3/versions/game"),
            Loader::Forge | Loader::NeoForge => None,
        }
    }

    /// The meta server's loader endpoints.
    fn meta(self) -> &'static str {
        match self {
            Loader::Fabric => "https://meta.fabricmc.net/v2/versions/loader",
            Loader::Quilt => "https://meta.quiltmc.org/v3/versions/loader",
            Loader::Forge => {
                "https://files.minecraftforge.net/net/minecraftforge/forge/maven-metadata.json"
            }
            Loader::NeoForge => {
                "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge"
            }
        }
    }

    /// The id the profile for `minecraft` and loader `version` has.
    pub fn profile_id(self, minecraft: &str, version: &str) -> String {
        match self {
            Loader::Fabric => format!("fabric-loader-{version}-{minecraft}"),
            Loader::Quilt => format!("quilt-loader-{version}-{minecraft}"),
            Loader::Forge => format!("{minecraft}-forge-{version}"),
            Loader::NeoForge => format!("neoforge-{version}"),
        }
    }

    /// Where the installer of loader `version` for `minecraft` is downloaded from.
    fn installer(self, minecraft: &str, version: &str) -> Option<String> {
        match self {
            Loader::Forge => Some(format!(
                "https://maven.minecraftforge.net/net/minecraftforge/forge/{minecraft}-{version}/forge-{minecraft}-{version}-installer.jar"
            )),
            Loader::NeoForge => Some(format!(
                "https://maven.neoforged.net/releases/net/neoforged/neoforge/{version}/neoforge-{version}-installer.jar"
            )),
            Loader::Fabric | Loader::Quilt => None,
        }
    }
}

/// A loader version for one Minecraft version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub stable: bool,
}

/// The meta server's answer for a Minecraft version, newest first. Quilt marks no stable ones:
/// its betas and pre-releases say so in their name, and it lists them in no order.
fn releases(list: &Value) -> Vec<Release> {
    let mut list: Vec<Release> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let loader = &entry["loader"];
            let version = loader["version"].as_str().filter(|v| safe(v))?.to_owned();
            let stable = loader["stable"].as_bool().unwrap_or_else(|| {
                !["-beta", "-pre", "-rc", "-alpha"]
                    .iter()
                    .any(|tag| version.contains(tag))
            });
            Some(Release { version, stable })
        })
        .collect();
    newest_first(&mut list);
    list
}

/// Whether a meta server's list of Minecraft versions has `minecraft`.
fn knows(games: &Value, minecraft: &str) -> bool {
    games
        .as_array()
        .into_iter()
        .flatten()
        .any(|game| game["version"] == minecraft)
}

/// A version that can stand in a URL and a folder name.
fn safe(version: &str) -> bool {
    home::version_folder(version).is_some() && !version.contains('/')
}

/// Forge's versions for `minecraft` from its Maven's list of all of them: "26.4.1-68.0.2"
/// is 68.0.2. Forge names no betas.
fn forge_releases(all: &Value, minecraft: &str) -> Vec<Release> {
    let prefix = format!("{minecraft}-");
    let mut list: Vec<Release> = all[minecraft]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str()?.strip_prefix(&prefix))
        .filter(|v| safe(v))
        .map(|version| Release {
            version: version.to_owned(),
            stable: true,
        })
        .collect();
    newest_first(&mut list);
    list
}

/// What NeoForge's versions for `minecraft` start with: 26.4.1 has 26.4.1.x, 26.4 has
/// 26.4.0.x, and 1.21.1 had 21.1.x.
fn neoforge_prefix(minecraft: &str) -> Option<String> {
    let parts: Vec<&str> = minecraft.split('.').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    match parts.as_slice() {
        ["1", minor] => Some(format!("{minor}.0.")),
        ["1", minor, patch] => Some(format!("{minor}.{patch}.")),
        [year, drop] => Some(format!("{year}.{drop}.0.")),
        [year, drop, hotfix] => Some(format!("{year}.{drop}.{hotfix}.")),
        _ => None,
    }
}

/// The Minecraft version a NeoForge version is for, the other way round from
/// [`neoforge_prefix`]: 26.4.1.5-beta is for 26.4.1, 26.4.0.34 for 26.4, 21.1.77 for 1.21.1.
fn neoforge_minecraft(version: &str) -> Option<String> {
    let base = version.split('-').next()?;
    let parts: Vec<&str> = base.split('.').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    match parts.as_slice() {
        [year, drop, "0", _] => Some(format!("{year}.{drop}")),
        [year, drop, hotfix, _] => Some(format!("{year}.{drop}.{hotfix}")),
        [minor, "0", _] => Some(format!("1.{minor}")),
        [minor, patch, _] => Some(format!("1.{minor}.{patch}")),
        _ => None,
    }
}

/// The Minecraft versions in a list of all of a loader's: what each meta server or Maven names.
fn minecraft_versions(loader: Loader, all: &Value) -> Vec<String> {
    let mut out: Vec<String> = match loader {
        Loader::Fabric | Loader::Quilt => all
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|game| game["version"].as_str().map(str::to_owned))
            .collect(),
        Loader::Forge => all
            .as_object()
            .into_iter()
            .flatten()
            .map(|(minecraft, _)| minecraft.clone())
            .collect(),
        Loader::NeoForge => all["versions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| neoforge_minecraft(v.as_str()?))
            .collect(),
    };
    out.sort();
    out.dedup();
    out
}

/// Every Minecraft version `loader` runs, as its meta server or Maven lists them.
pub fn games(loader: Loader) -> Result<Vec<String>, String> {
    let url = loader.games().unwrap_or(loader.meta());
    Ok(minecraft_versions(loader, &crate::web::get_json(url, &[])?))
}

/// NeoForge's versions for `minecraft` from its Maven's list of all of them.
fn neoforge_releases(all: &Value, minecraft: &str) -> Vec<Release> {
    let Some(prefix) = neoforge_prefix(minecraft) else {
        return Vec::new();
    };
    let mut list: Vec<Release> = all["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|v| v.starts_with(&prefix) && safe(v))
        .map(|version| Release {
            version: version.to_owned(),
            stable: !version.contains("-beta") && !version.contains("-alpha"),
        })
        .collect();
    newest_first(&mut list);
    list
}

/// Sorts by the numbers in the version, highest first: 68.0.10 before 68.0.9, and a release
/// before its betas (0.20.2 before 0.20.2-beta.1).
fn newest_first(list: &mut [Release]) {
    let numbers = |text: &str| -> Vec<u64> {
        text.split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect()
    };
    let key = |r: &Release| {
        let (base, tag) = r.version.split_once('-').unwrap_or((&r.version, ""));
        (numbers(base), tag.is_empty(), numbers(tag))
    };
    list.sort_by_key(|r| std::cmp::Reverse(key(r)));
}

/// Whether `loader` runs Minecraft `minecraft`, as far as its meta server says; Forge's and
/// NeoForge's versions name the Minecraft version they are for.
pub fn supports(loader: Loader, minecraft: &str) -> Result<bool, String> {
    match loader.games() {
        Some(url) => Ok(knows(&crate::web::get_json(url, &[])?, minecraft)),
        None => Ok(true),
    }
}

/// `loader`'s versions for Minecraft `minecraft`, newest first; empty when it has none for it.
pub fn versions(loader: Loader, minecraft: &str) -> Result<Vec<Release>, String> {
    if !safe(minecraft) {
        return Err(format!("{minecraft} is no version"));
    }
    Ok(match loader {
        Loader::Fabric | Loader::Quilt => {
            if !supports(loader, minecraft)? {
                return Ok(Vec::new());
            }
            let list: Value = crate::web::get_json(&format!("{}/{minecraft}", loader.meta()), &[])?;
            releases(&list)
        }
        Loader::Forge => forge_releases(&crate::web::get_json(loader.meta(), &[])?, minecraft),
        Loader::NeoForge => {
            neoforge_releases(&crate::web::get_json(loader.meta(), &[])?, minecraft)
        }
    })
}

/// The newest stable release, else the newest.
pub fn newest(releases: &[Release]) -> Option<&Release> {
    releases
        .iter()
        .find(|r| r.stable)
        .or_else(|| releases.first())
}

/// Where the profile of `id` is kept: beside the vanilla versions in the launcher's cache.
pub fn profile_path(home: &Path, id: &str) -> PathBuf {
    home::minecraft_cache(home)
        .join("versions")
        .join(id)
        .join(format!("{id}.json"))
}

/// The profile for `minecraft` and loader `version`, fetched once and kept. Forge and NeoForge
/// are installed with `java`, which their installer runs on.
pub fn ensure_profile(
    home: &Path,
    loader: Loader,
    minecraft: &str,
    version: &str,
    java: Option<&Path>,
    log: &dyn Fn(String),
) -> Result<PathBuf, String> {
    if !safe(minecraft) || !safe(version) {
        return Err(format!("{minecraft} / {version} is no version"));
    }
    let id = loader.profile_id(minecraft, version);
    let path = profile_path(home, &id);
    if path.is_file() {
        return Ok(path);
    }
    if let Some(url) = loader.installer(minecraft, version) {
        let java = java.ok_or("No Java runtime to run the installer with")?;
        log(format!("Installing {} {version}...", loader.name()));
        install(home, &url, java)?;
        let profile: Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .ok_or_else(|| format!("the {} installer wrote no profile {id}", loader.name()))?;
        check_profile(&profile, minecraft)?;
        return Ok(path);
    }
    let url = format!("{}/{minecraft}/{version}/profile/json", loader.meta());
    let profile: Value = crate::web::get_json(&url, &[])?;
    check_profile(&profile, minecraft)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, profile.to_string()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Downloads an installer and runs it headless into the launcher's cache, where it finds the
/// vanilla client, puts the loader's libraries and patched client under `libraries/` and its
/// profile under `versions/`. It wants a launcher profile list there, which it adds to.
fn install(home: &Path, url: &str, java: &Path) -> Result<(), String> {
    let cache = home::minecraft_cache(home);
    let profiles = cache.join("launcher_profiles.json");
    if !profiles.is_file() {
        std::fs::create_dir_all(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
        std::fs::write(&profiles, r#"{"profiles":{}}"#)
            .map_err(|e| format!("{}: {e}", profiles.display()))?;
    }
    // Its own folder, as the installer writes its log beside itself and into where it runs.
    let work = cache.join("installers");
    let _ = std::fs::remove_dir_all(&work);
    let jar = work.join("installer.jar");
    crate::java_runtime::download_all(&[(jar.clone(), url.to_owned(), None)], &|_| {})?;
    let out = Command::new(java)
        .current_dir(&work)
        .arg("-jar")
        .arg(&jar)
        .arg("--installClient")
        .arg(&cache)
        .output()
        .map_err(|e| format!("{}: {e}", java.display()));
    let _ = std::fs::remove_dir_all(&work);
    let out = out?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = text.lines().rev().take(6).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    Err(format!(
        "the installer failed ({}): {}",
        out.status,
        tail.join(" | ")
    ))
}

/// A profile has to build on `minecraft` and name its main class.
fn check_profile(profile: &Value, minecraft: &str) -> Result<(), String> {
    if profile["inheritsFrom"] != minecraft {
        return Err(format!(
            "the loader profile is not for Minecraft {minecraft}"
        ));
    }
    if profile["mainClass"].as_str().is_none_or(str::is_empty) {
        return Err("the loader profile names no main class".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fabric_says_what_is_stable_and_quilt_names_it() {
        let fabric = serde_json::json!([
            {"loader": {"version": "0.20.2-beta.1", "stable": false}},
            {"loader": {"version": "0.20.1", "stable": true}}
        ]);
        let list = releases(&fabric);
        assert_eq!(newest(&list).unwrap().version, "0.20.1");
        // Quilt's order is none: 0.24.0 first is no newest.
        let quilt = serde_json::json!([
            {"loader": {"version": "0.20.0-beta.9"}},
            {"loader": {"version": "0.24.0"}},
            {"loader": {"version": "0.31.0-beta.9"}},
            {"loader": {"version": "0.30.2"}},
            {"loader": {"version": "0.30.2-beta.1"}},
            {"loader": {"version": "../x"}}
        ]);
        let list = releases(&quilt);
        let versions: Vec<&str> = list.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(
            versions,
            [
                "0.31.0-beta.9",
                "0.30.2",
                "0.30.2-beta.1",
                "0.24.0",
                "0.20.0-beta.9"
            ]
        );
        assert!(!list[0].stable);
        assert_eq!(newest(&list).unwrap().version, "0.30.2");
        // A Minecraft version the meta server doesn't list it runs on nothing.
        let games = serde_json::json!([{"version": "26.4-pre-1"}, {"version": "26.3"}]);
        assert!(knows(&games, "26.3"));
        assert!(!knows(&games, "26.4.1"));
        // Only betas: the newest of them.
        let betas = releases(&serde_json::json!([{"loader": {"version": "1.0-beta"}}]));
        assert_eq!(newest(&betas).unwrap().version, "1.0-beta");
    }

    #[test]
    fn profile_ids_follow_the_meta_servers() {
        assert_eq!(
            Loader::Fabric.profile_id("26.4.1", "0.20.1"),
            "fabric-loader-0.20.1-26.4.1"
        );
        assert_eq!(
            Loader::Quilt.profile_id("26.3", "0.29.2"),
            "quilt-loader-0.29.2-26.3"
        );
    }

    #[test]
    fn forge_and_neoforge_versions_are_found_for_the_minecraft_version() {
        let forge = serde_json::json!({
            "26.4.1": ["26.4.1-68.0.0", "26.4.1-68.0.10", "26.4.1-68.0.9"],
            "26.4": ["26.4-67.0.8"]
        });
        let list = forge_releases(&forge, "26.4.1");
        let versions: Vec<&str> = list.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["68.0.10", "68.0.9", "68.0.0"]);
        assert!(forge_releases(&forge, "26.3").is_empty());

        assert_eq!(neoforge_prefix("26.4.1").as_deref(), Some("26.4.1."));
        assert_eq!(neoforge_prefix("26.4").as_deref(), Some("26.4.0."));
        assert_eq!(neoforge_prefix("1.21.1").as_deref(), Some("21.1."));
        assert_eq!(neoforge_prefix("1.21").as_deref(), Some("21.0."));
        assert_eq!(neoforge_prefix("26w51a"), None);
        let neo = serde_json::json!({"versions": [
            "21.1.77", "26.4.0.34-beta", "26.4.1.4-beta", "26.4.1.10", "26.4.10.1-beta"
        ]});
        let list = neoforge_releases(&neo, "26.4.1");
        let versions: Vec<&str> = list.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["26.4.1.10", "26.4.1.4-beta"]);
        assert_eq!(newest(&list).unwrap().version, "26.4.1.10");
        assert!(!list[1].stable);
        assert_eq!(
            Loader::Forge.profile_id("26.4.1", "68.0.2"),
            "26.4.1-forge-68.0.2"
        );
        assert_eq!(
            Loader::NeoForge.profile_id("26.4.1", "26.4.1.5-beta"),
            "neoforge-26.4.1.5-beta"
        );
    }

    #[test]
    fn each_loader_says_which_minecraft_versions_it_runs() {
        for minecraft in ["26.4.1", "26.4", "1.21.1", "1.21"] {
            let version = format!("{}7", neoforge_prefix(minecraft).unwrap());
            assert_eq!(neoforge_minecraft(&version).as_deref(), Some(minecraft));
        }
        let neo = serde_json::json!({"versions": [
            "21.1.77", "26.4.0.34-beta", "26.4.1.5-beta", "26.4.1.4-beta", "0.1-x"
        ]});
        assert_eq!(
            minecraft_versions(Loader::NeoForge, &neo),
            ["1.21.1", "26.4", "26.4.1"]
        );
        let forge = serde_json::json!({"26.4.1": ["26.4.1-68.0.2"], "26.3": ["26.3-66.1.13"]});
        assert_eq!(
            minecraft_versions(Loader::Forge, &forge),
            ["26.3", "26.4.1"]
        );
        let quilt = serde_json::json!([{"version": "26.4-pre-1"}, {"version": "26.3"}]);
        assert_eq!(
            minecraft_versions(Loader::Quilt, &quilt),
            ["26.3", "26.4-pre-1"]
        );
    }

    #[test]
    fn a_profile_must_build_on_the_version() {
        let good = serde_json::json!({"inheritsFrom": "26.4.1", "mainClass": "x.Knot"});
        assert!(check_profile(&good, "26.4.1").is_ok());
        assert!(check_profile(&good, "26.3").is_err());
        let no_main = serde_json::json!({"inheritsFrom": "26.4.1"});
        assert!(check_profile(&no_main, "26.4.1").is_err());
    }

    /// What each loader's server says it runs: needs the network.
    #[test]
    #[ignore = "asks the loaders' servers"]
    fn every_loader_lists_the_minecraft_versions_it_runs() {
        for loader in Loader::ALL {
            let games = games(loader).unwrap();
            let runs = |v: &str| games.iter().any(|g| g == v);
            assert!(runs("26.3"), "{loader:?}");
            assert_eq!(runs("26.4.1"), loader != Loader::Quilt, "{loader:?}");
        }
    }

    /// The live profile for 26.4.1 loads: needs the network.
    #[test]
    #[ignore = "asks Fabric's meta server"]
    fn fabric_has_a_profile_for_the_current_release() {
        let home = crate::store::scratch("fabric-profile");
        let list = versions(Loader::Fabric, "26.4.1").unwrap();
        let release = newest(&list).unwrap();
        let path = ensure_profile(
            &home,
            Loader::Fabric,
            "26.4.1",
            &release.version,
            None,
            &|_| {},
        )
        .unwrap();
        let profile: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(profile["inheritsFrom"], "26.4.1");
        let _ = std::fs::remove_dir_all(home);
    }
}
