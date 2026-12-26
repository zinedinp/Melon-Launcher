//! Start a Java Edition instance from a client jar and its version JSON.

use crate::java_runtime;
use crate::loaders::{self, Loader};
use crate::store::instances::Instance;
use crate::store::java;
use crate::store::settings::Settings;
use melon_base::auth::accounts::{Account, Accounts};
use melon_base::auth::alt_sessions::Provider;
use melon_base::home;
use melon_base::prepare;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Player {
    pub name: String,
    pub uuid: String,
    pub token: String,
    /// `msa` for Microsoft, `mojang` for other services, as launchers fill `${user_type}`.
    pub user_type: &'static str,
    /// Another sign-in service: the game starts with authlib-injector pointed at it.
    pub provider: Option<Provider>,
}

impl Player {
    pub fn from_account(account: Option<&Account>) -> Self {
        match account {
            Some(Account::Microsoft(stored)) => Self {
                name: stored.username.clone(),
                uuid: stored.uuid.clone(),
                token: stored.access_token.clone(),
                user_type: "msa",
                provider: None,
            },
            Some(Account::Alternative(stored)) => Self {
                name: stored.username.clone(),
                uuid: stored.uuid.clone(),
                token: stored.access_token.clone(),
                user_type: "mojang",
                provider: Some(stored.provider.clone()),
            },
            Some(Account::Offline { username }) => {
                let uuid = melon_base::auth::accounts::offline_uuid(username).to_string();
                Self {
                    name: username.clone(),
                    uuid,
                    token: "0".into(),
                    user_type: "msa",
                    provider: None,
                }
            }
            None => Self {
                name: "Player".into(),
                uuid: "00000000-0000-0000-0000-000000000000".into(),
                token: "0".into(),
                user_type: "msa",
                provider: None,
            },
        }
    }
}

/// Mojang's list of every version, with each version file's URL and SHA-1.
const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
/// Where asset objects are served: `<CDN>/<first two hex digits>/<sha1>`.
const ASSET_CDN: &str = "https://resources.download.minecraft.net";

/// A version in Mojang's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub release: bool,
    url: String,
    sha1: String,
}

fn listed(manifest: &Value) -> Vec<Listed> {
    manifest["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            Some(Listed {
                id: v["id"]
                    .as_str()
                    .filter(|id| home::version_folder(id).is_some())?
                    .to_owned(),
                release: v["type"] == "release",
                url: v["url"].as_str()?.to_owned(),
                sha1: v["sha1"].as_str()?.to_owned(),
            })
        })
        .collect()
}

/// Mojang's versions, newest first.
pub fn mojang_versions() -> Result<Vec<Listed>, String> {
    let manifest: Value = crate::web::get_json(MANIFEST, &[])?;
    Ok(listed(&manifest))
}

/// Fetches the client the instance names from Mojang into the launcher's cache, its version
/// file and jar each checked against their SHA-1, when no folder here has it.
pub fn prepare_client(
    home: &Path,
    instance: &Instance,
    log: &dyn Fn(String),
) -> Result<(), String> {
    if locate(home, instance).is_some() {
        return Ok(());
    }
    let version = instance.java_version.as_deref().unwrap_or(home::VERSION);
    let id = home::version_folder(version).ok_or_else(|| format!("{version} is no version"))?;
    log(format!("Looking up Minecraft {id}..."));
    let listed = mojang_versions()?
        .into_iter()
        .find(|v| v.id == id)
        .ok_or_else(|| format!("Mojang has no Minecraft {id}"))?;
    let dir = home::minecraft_cache(home).join("versions").join(id);
    let json = dir.join(format!("{id}.json"));
    crate::java_runtime::download_all(&[(json.clone(), listed.url, Some(listed.sha1))], &|_| {})?;
    let file = read_json(&json)?;
    let client = &file["downloads"]["client"];
    let (Some(url), Some(sha1)) = (client["url"].as_str(), client["sha1"].as_str()) else {
        return Err(format!("the version file of {id} names no client"));
    };
    log(format!("Downloading Minecraft {id}..."));
    let jar = (
        dir.join(format!("{id}.jar")),
        url.to_owned(),
        Some(sha1.to_owned()),
    );
    crate::java_runtime::download_all(&[jar], &|_| {})
}

/// Fetches the asset index and the objects it lists that are missing, for a client in the
/// launcher's own cache: the game reads its sounds and languages from there. Another
/// launcher's folder is left as it is.
pub fn prepare_objects(
    home: &Path,
    instance: &Instance,
    log: &dyn Fn(String),
) -> Result<(), String> {
    let Some(ready) = locate(home, instance) else {
        return Ok(());
    };
    let cache = home::minecraft_cache(home);
    if ready.minecraft != cache || instance.mojang_java {
        return Ok(());
    }
    let version = version_file(home, instance, &ready)?;
    let index = &version["assetIndex"];
    let (Some(id), Some(url), Some(sha1)) = (
        index["id"].as_str().and_then(home::version_folder),
        index["url"].as_str(),
        index["sha1"].as_str(),
    ) else {
        return Ok(());
    };
    let assets = cache.join("assets");
    let file = assets.join("indexes").join(format!("{id}.json"));
    let have = melon_base::util::crypto::hash::sha1_file(&file);
    if have.is_none_or(|have| !have.eq_ignore_ascii_case(sha1)) {
        let fetch = (file.clone(), url.to_owned(), Some(sha1.to_owned()));
        crate::java_runtime::download_all(&[fetch], &|_| {})?;
    }
    let missing = missing_objects(&read_json(&file)?, &assets.join("objects"));
    if missing.is_empty() {
        return Ok(());
    }
    log(format!(
        "Downloading {} sounds and languages...",
        missing.len()
    ));
    crate::java_runtime::download_all(&missing, log)
}

/// The objects of an asset index that `objects` lacks, with where each is fetched from.
fn missing_objects(index: &Value, objects: &Path) -> Vec<crate::java_runtime::Fetch> {
    let mut out: Vec<crate::java_runtime::Fetch> = Vec::new();
    for object in index["objects"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, o)| o)
    {
        let Some(hash) = object["hash"]
            .as_str()
            .filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        let path = objects.join(&hash[..2]).join(hash);
        if path.is_file() || out.iter().any(|(p, _, _)| *p == path) {
            continue;
        }
        out.push((
            path,
            format!("{ASSET_CDN}/{}/{hash}", &hash[..2]),
            Some(hash.to_owned()),
        ));
    }
    out
}

/// The session the game starts with: the selected account's is refreshed when it runs out
/// within the hour (the token goes to the game on its command line, which can't refresh it),
/// then checked. An account of another service is refreshed the same way.
pub fn prepare_session(home: &Path, key: &str, log: &dyn Fn(String)) -> Result<(), String> {
    let selected = Accounts::load(home).selected().map(Account::key);
    if selected.as_deref() == Some(key) {
        let _ = melon_base::auth::load_or_refresh(home);
    }
    let accounts = Accounts::load(home);
    let account = accounts.list().iter().find(|a| a.key() == key);
    check_session(account, unix_now())?;
    if let Some(account) = account {
        log(format!("Playing as {}", account.username()));
    }
    Ok(())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Why `account` can't play online now, if it can't: no token (the keyring was not read) or
/// a Microsoft token that ran out and was not refreshed.
fn check_session(account: Option<&Account>, now: u64) -> Result<(), String> {
    match account {
        Some(Account::Microsoft(stored)) if stored.access_token.is_empty() => Err(format!(
            "The session of {} can't be read (is the keyring locked?): sign in again",
            stored.username
        )),
        Some(Account::Microsoft(stored)) if stored.expires_at.is_some_and(|at| at <= now) => {
            Err(format!(
                "The session of {} ran out and could not be refreshed: sign in again",
                stored.username
            ))
        }
        Some(Account::Alternative(stored)) if stored.access_token.is_empty() => Err(format!(
            "The {} session of {} can't be read: sign in again",
            stored.provider.name, stored.username
        )),
        _ => Ok(()),
    }
}

/// A jar plus version JSON the launcher can start.
pub struct Ready {
    pub jar: PathBuf,
    pub json: PathBuf,
    pub minecraft: PathBuf,
}

/// The version file is `version`'s own, or a loader profile on top of it.
fn is_version(json: &Path, version: &str) -> bool {
    read_json(json).is_ok_and(|file| file["id"] == version || file["inheritsFrom"] == version)
}

/// The instance's client jar with its version file, here or in another launcher's folder.
pub fn locate(home: &Path, instance: &Instance) -> Option<Ready> {
    let version = instance.java_version.as_deref().unwrap_or(home::VERSION);
    let cache = home::minecraft_cache(home);
    let mut candidates = vec![
        cache
            .join("versions")
            .join(version)
            .join(format!("{version}.jar")),
        instance.path.join(format!("{version}.jar")),
        instance.path.join("client.jar"),
    ];
    // Forge's and NeoForge's installers patched the client in the cache, and their libraries
    // are under its folder: they start from there.
    if instance.java_loader.is_some_and(Loader::installs) {
        candidates.truncate(1);
    } else if let Some(found) = prepare::scan_for(home, version) {
        candidates.insert(0, found.jar);
    }
    for jar in candidates {
        if !jar.is_file() {
            continue;
        }
        let json = jar.with_extension("json");
        let json = if json.is_file() {
            json
        } else {
            jar.parent()?.join(format!("{version}.json"))
        };
        // Another launcher's newest client is no stand-in for the version the instance names.
        if !json.is_file() || !is_version(&json, version) {
            continue;
        }
        let minecraft = jar
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .filter(|p| p.join("libraries").is_dir())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| cache.clone());
        return Some(Ready {
            jar,
            json,
            minecraft,
        });
    }
    None
}

/// The Mojang `assets` folder beside the client, when it holds the version's index: the
/// game finds its sounds and languages there.
fn mojang_assets(ready: &Ready, version: &Value) -> Option<PathBuf> {
    let index = version["assetIndex"]["id"].as_str()?;
    let assets = ready.minecraft.join("assets");
    assets
        .join("indexes")
        .join(format!("{index}.json"))
        .is_file()
        .then_some(assets)
}

/// Extracts this version's assets from the jar into `assets_dir` before launch, unless the
/// client's own Mojang assets are there.
pub fn prepare_assets(
    home: &Path,
    instance: &Instance,
    assets_dir: &Path,
    log: &dyn Fn(String),
) -> Result<(), String> {
    let version = instance.java_version.as_deref().unwrap_or(home::VERSION);
    let dest = assets_dir.join(version);
    if instance.mojang_java {
        log(format!("Using Mojang assets for {version}."));
        return Ok(());
    }
    let marker = dest.join(".melon-extracted");
    if marker.is_file() {
        log(format!("Assets for {version} already extracted."));
        return Ok(());
    }
    let found = locate(home, instance).ok_or_else(|| {
        format!(
            "No Java {version} jar for this instance. Put {version}.jar in the instance folder."
        )
    })?;
    let file = resolve(read_json(&found.json)?, &found.minecraft)?;
    if let Some(assets) = mojang_assets(&found, &file) {
        log(format!("Using the Mojang assets in {}", assets.display()));
        return Ok(());
    }
    log(format!(
        "Extracting {} into {}",
        found.jar.display(),
        dest.display()
    ));
    melon_base::prepare::extract_jar_assets(&found.jar, &dest.join("minecraft"), &|p| {
        log(p.message);
    })?;
    fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    fs::write(&marker, version).map_err(|e| format!("{}: {e}", marker.display()))?;
    Ok(())
}

/// The `java` command for this instance.
pub fn command(
    home: &Path,
    settings: &Settings,
    instance: &Instance,
    assets_dir: &Path,
    player: &Player,
    join: Option<&str>,
) -> Result<Command, String> {
    let ready =
        locate(home, instance).ok_or("No Java client jar / version JSON on this machine.")?;
    let version = version_file(home, instance, &ready)?;
    let java = runtime(home, settings, instance, &version)
        .ok_or("No Java runtime: set one in the settings, or install Java.")?;
    let os = os_name();
    let dirs = library_dirs(home, &ready);
    let natives = instance.path.join("natives");
    unpack_natives(&version, &dirs, os, &natives)?;
    let id = version["id"].as_str().unwrap_or(home::VERSION);
    let main = version["mainClass"]
        .as_str()
        .ok_or("The version file has no mainClass")?;
    let separator = if cfg!(windows) { ";" } else { ":" };
    let classpath = classpath(&version, &ready, &dirs, os)?;
    let missing: Vec<String> = classpath
        .iter()
        .filter(|p| !p.is_file())
        .map(|p| p.display().to_string())
        .collect();
    if let Some(first) = missing.first() {
        return Err(format!(
            "{} of the client's libraries are missing, {first} among them",
            missing.len()
        ));
    }
    let assets = if instance.mojang_java {
        ready.minecraft.join("assets")
    } else {
        // Where [`prepare_assets`] extracts them: by the Minecraft version, which a loader
        // profile's id is not.
        let minecraft = instance.java_version.as_deref().unwrap_or(home::VERSION);
        mojang_assets(&ready, &version).unwrap_or_else(|| assets_dir.join(minecraft))
    };
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let vars: HashMap<&str, String> = HashMap::from([
        ("auth_player_name", player.name.clone()),
        ("auth_uuid", player.uuid.clone()),
        ("auth_access_token", player.token.clone()),
        (
            "auth_session",
            format!("token:{}:{}", player.token, player.uuid),
        ),
        ("auth_xuid", String::new()),
        ("clientid", String::new()),
        ("user_type", player.user_type.into()),
        ("user_properties", "{}".into()),
        ("version_name", id.to_string()),
        (
            "version_type",
            version["type"].as_str().unwrap_or("release").into(),
        ),
        ("game_directory", path(&instance.path)),
        ("assets_root", path(&assets)),
        ("game_assets", path(&assets)),
        (
            "assets_index_name",
            version["assetIndex"]["id"]
                .as_str()
                .unwrap_or("legacy")
                .into(),
        ),
        ("natives_directory", path(&natives)),
        ("library_directory", path(&dirs[0])),
        ("classpath_separator", separator.into()),
        (
            "classpath",
            classpath
                .iter()
                .map(|c| path(c))
                .collect::<Vec<_>>()
                .join(separator),
        ),
        ("launcher_name", "melon".into()),
        ("launcher_version", env!("CARGO_PKG_VERSION").into()),
        ("resolution_width", String::new()),
        ("resolution_height", String::new()),
        ("quickPlayMultiplayer", join.unwrap_or_default().to_string()),
    ]);
    let mut jvm = java::jvm_args(settings, instance);
    jvm.push("-Dlog4j2.formatMsgNoLookups=true".into());
    if let Some(provider) = &player.provider {
        let agent = crate::authlib::jvm_args(home, provider)
            .ok_or("authlib-injector is missing: it is downloaded when the game starts, check the connection")?;
        jvm.extend(agent);
    }
    let arguments = &version["arguments"];
    let mut jvm_list = Vec::new();
    let mut game = Vec::new();
    if let Some(line) = version["minecraftArguments"].as_str() {
        jvm_list.extend(
            [
                "-Djava.library.path=${natives_directory}",
                "-cp",
                "${classpath}",
            ]
            .map(String::from),
        );
        game.extend(line.split_whitespace().map(String::from));
    }
    let features = Features {
        quick_play_multiplayer: join.is_some(),
    };
    jvm_list.extend(list(&arguments["jvm"], os, features));
    game.extend(list(&arguments["game"], os, features));
    if let Some(server) = join
        && !game
            .iter()
            .any(|a| a == "--server" || a.contains("quickPlayMultiplayer"))
    {
        let (host, port) = host_and_port(server);
        game.extend([
            "--server".into(),
            host.into(),
            "--port".into(),
            port.to_string(),
        ]);
    }
    jvm.extend(jvm_list.iter().map(|a| fill(a, &vars)));
    if !jvm.iter().any(|a| a == "-cp" || a.starts_with("-cp")) {
        jvm.extend(["-cp".into(), fill("${classpath}", &vars)]);
    }
    let mut cmd = Command::new(java);
    cmd.current_dir(&instance.path)
        .args(&jvm)
        .arg(main)
        .args(game.iter().map(|a| fill(a, &vars)));
    Ok(cmd)
}

fn os_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "osx"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

fn host_and_port(address: &str) -> (&str, u16) {
    match address.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => match port.parse() {
            Ok(port) => (host.trim_matches(['[', ']']), port),
            Err(_) => (address, 25565),
        },
        _ => (address, 25565),
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn safe_rel(rel: &str) -> Result<&str, String> {
    if rel.is_empty() || rel.contains("..") || rel.starts_with('/') || rel.contains('\0') {
        return Err(format!("bad path {rel}"));
    }
    Ok(rel)
}

/// The launcher features a version file's rules ask about. Only joining a server is ever on:
/// no demo, no custom window size, no quick play other than multiplayer.
#[derive(Clone, Copy, Default)]
struct Features {
    quick_play_multiplayer: bool,
}

impl Features {
    fn has(self, name: &str) -> bool {
        name == "is_quick_play_multiplayer" && self.quick_play_multiplayer
    }
}

/// `os.arch` of a rule: Mojang's `x86` means a 32-bit x86 runtime.
fn arch_matches(arch: &str) -> bool {
    match arch {
        "x86" => cfg!(target_arch = "x86"),
        "x86_64" => cfg!(target_arch = "x86_64"),
        "arm64" | "aarch64" => cfg!(target_arch = "aarch64"),
        _ => false,
    }
}

/// A version file's `rules`: the last rule whose OS name, CPU and features all match decides;
/// none matching disallows. `os.version` patterns are taken as matching.
fn allowed(rules: &Value, os: &str, features: Features) -> bool {
    let Some(rules) = rules.as_array() else {
        return true;
    };
    let mut allow = false;
    for rule in rules {
        let system = &rule["os"];
        let os_matches = system["name"].as_str().is_none_or(|name| name == os)
            && system["arch"].as_str().is_none_or(arch_matches);
        let features_match = rule["features"].as_object().is_none_or(|wanted| {
            wanted
                .iter()
                .all(|(name, on)| on.as_bool() == Some(features.has(name)))
        });
        if os_matches && features_match {
            allow = rule["action"] == "allow";
        }
    }
    allow
}

fn library_key(library: &Value) -> String {
    let mut parts = library["name"].as_str().unwrap_or_default().split(':');
    let (group, artifact) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    match parts.nth(1) {
        Some(classifier) => format!("{group}:{artifact}:{classifier}"),
        None => format!("{group}:{artifact}"),
    }
}

fn resolve(version: Value, minecraft: &Path) -> Result<Value, String> {
    resolve_from(version, minecraft, &mut Vec::new())
}

fn resolve_from(version: Value, minecraft: &Path, seen: &mut Vec<String>) -> Result<Value, String> {
    let Some(parent) = version["inheritsFrom"].as_str() else {
        return Ok(version);
    };
    let parent = parent.to_string();
    let id = version["id"].as_str().unwrap_or_default().to_string();
    seen.push(id.clone());
    if seen.iter().any(|s| s == &parent) {
        return Err(format!("{id}: inheritsFrom loops"));
    }
    let file = minecraft
        .join("versions")
        .join(safe_rel(&parent)?)
        .join(format!("{parent}.json"));
    let parent_file = resolve_from(read_json(&file)?, minecraft, seen)?;
    Ok(merge(&version, parent_file))
}

/// `version` on top of its resolved parent: its libraries replace the parent's of the same
/// name and come first, its arguments follow the parent's, every other key overrides.
fn merge(version: &Value, mut merged: Value) -> Value {
    let jar = version["jar"]
        .as_str()
        .or(merged["jar"].as_str())
        .or(merged["id"].as_str())
        .unwrap_or_default()
        .to_string();
    let own: Vec<Value> = version["libraries"].as_array().cloned().unwrap_or_default();
    let named: std::collections::HashSet<String> = own.iter().map(library_key).collect();
    let mut libraries = own;
    libraries.extend(
        merged["libraries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|l| !named.contains(&library_key(l)))
            .cloned(),
    );
    for side in ["game", "jvm"] {
        let mut list = merged["arguments"][side]
            .as_array()
            .cloned()
            .unwrap_or_default();
        list.extend(
            version["arguments"][side]
                .as_array()
                .into_iter()
                .flatten()
                .cloned(),
        );
        if !list.is_empty() {
            merged["arguments"][side] = Value::Array(list);
        }
    }
    for (key, value) in version.as_object().into_iter().flatten() {
        if !matches!(key.as_str(), "libraries" | "arguments" | "inheritsFrom") {
            merged[key] = value.clone();
        }
    }
    merged["libraries"] = Value::Array(libraries);
    merged["jar"] = jar.into();
    merged
}

/// The instance's version file: the client's, resolved, with the loader profile the instance
/// starts with on top of it.
fn version_file(home: &Path, instance: &Instance, ready: &Ready) -> Result<Value, String> {
    let vanilla = resolve(read_json(&ready.json)?, &ready.minecraft)?;
    let Some(loader) = instance.java_loader else {
        return Ok(vanilla);
    };
    let minecraft = instance.java_version.as_deref().unwrap_or(home::VERSION);
    let version = instance
        .java_loader_version
        .as_deref()
        .ok_or_else(|| format!("No {} version chosen for this instance", loader.name()))?;
    let path = loaders::profile_path(home, &loader.profile_id(minecraft, version));
    let profile = read_json(&path)
        .map_err(|e| format!("The {} {version} profile is missing: {e}", loader.name()))?;
    Ok(merge(&profile, vanilla))
}

/// Fetches the loader profile the instance starts with, or runs the loader's installer; with
/// no version chosen yet, the newest stable one is picked and kept on the instance.
pub fn prepare_loader(
    home: &Path,
    settings: &Settings,
    instance: &Instance,
    log: &dyn Fn(String),
) -> Result<Instance, String> {
    let Some(loader) = instance.java_loader else {
        return Ok(instance.clone());
    };
    let minecraft = instance.java_version.as_deref().unwrap_or(home::VERSION);
    // A version picked before, or one from another loader's list, may not run it: Quilt's
    // would stop at the client's classes. Offline the profile kept before is tried.
    if let Ok(false) = loaders::supports(loader, minecraft) {
        return Err(format!(
            "{} does not run Minecraft {minecraft} yet: pick another loader or Minecraft version",
            loader.name()
        ));
    }
    let mut instance = instance.clone();
    let version = match instance.java_loader_version.clone() {
        Some(version) => version,
        None => {
            log(format!("Looking up {} for {minecraft}...", loader.name()));
            let list = loaders::versions(loader, minecraft)?;
            let newest = loaders::newest(&list).ok_or_else(|| {
                format!("{} has no version for Minecraft {minecraft}", loader.name())
            })?;
            let version = newest.version.clone();
            instance = crate::store::instances::set_java_loader(
                home,
                &instance.id,
                Some(loader),
                Some(version.clone()),
            )
            .map_err(|e| format!("{}: {e}", instance.id))?;
            version
        }
    };
    if loaders::profile_path(home, &loader.profile_id(minecraft, &version)).is_file() {
        return Ok(instance);
    }
    // The installer runs on the Java the game will.
    let java = match locate(home, &instance) {
        Some(ready) if loader.installs() => {
            let vanilla = resolve(read_json(&ready.json)?, &ready.minecraft)?;
            runtime(home, settings, &instance, &vanilla)
        }
        _ => None,
    };
    if !loader.installs() {
        log(format!("Loading {} {version}...", loader.name()));
    }
    loaders::ensure_profile(home, loader, minecraft, &version, java.as_deref(), log)?;
    Ok(instance)
}

/// Where a library comes from: its path under a `libraries` folder, its URL, its SHA-1.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Artifact {
    rel: String,
    url: Option<String>,
    sha1: Option<String>,
}

/// `group:artifact:version[:classifier][@extension]` as a Maven repository's path.
fn maven_path(name: &str, classifier: Option<&str>) -> Option<String> {
    let (coords, extension) = name.split_once('@').unwrap_or((name, "jar"));
    let mut parts = coords.split(':');
    let (group, artifact, version) = (parts.next()?, parts.next()?, parts.next()?);
    let classifier = classifier.or(parts.next());
    if [group, artifact, version].iter().any(|p| p.is_empty()) {
        return None;
    }
    let file = match classifier {
        Some(c) => format!("{artifact}-{version}-{c}.{extension}"),
        None => format!("{artifact}-{version}.{extension}"),
    };
    Some(format!(
        "{}/{artifact}/{version}/{file}",
        group.replace('.', "/")
    ))
}

/// A Maven library's download: the library's repository (Mojang's by default) plus its path.
fn maven(library: &Value, classifier: Option<&str>) -> Option<Artifact> {
    let rel = maven_path(library["name"].as_str()?, classifier)?;
    let base = library["url"]
        .as_str()
        .unwrap_or("https://libraries.minecraft.net/");
    let url = (!base.is_empty()).then(|| format!("{}/{rel}", base.trim_end_matches('/')));
    Some(Artifact {
        rel,
        url,
        sha1: library["sha1"].as_str().map(str::to_owned),
    })
}

fn download(entry: &Value) -> Option<Artifact> {
    Some(Artifact {
        rel: entry["path"].as_str()?.to_owned(),
        url: entry["url"]
            .as_str()
            .filter(|u| !u.is_empty())
            .map(str::to_owned),
        sha1: entry["sha1"].as_str().map(str::to_owned),
    })
}

/// A library's jar on the classpath: as the version file names it, else by its Maven name.
/// Libraries of old versions that are only natives have none.
fn artifact(library: &Value) -> Option<Artifact> {
    let downloads = &library["downloads"];
    if downloads.is_object() {
        return download(&downloads["artifact"]);
    }
    if library["natives"].is_object() {
        return None;
    }
    maven(library, None)
}

/// An old version's natives jar for `os`.
fn natives_of(library: &Value, os: &str) -> Option<Artifact> {
    let key = library["natives"][os].as_str()?.replace(
        "${arch}",
        if cfg!(target_pointer_width = "64") {
            "64"
        } else {
            "32"
        },
    );
    match &library["downloads"]["classifiers"][&key] {
        Value::Null => maven(library, Some(&key)),
        entry => download(entry),
    }
}

/// Every library file this version needs on this machine: classpath jars and natives jars.
fn needed(version: &Value, os: &str) -> Vec<Artifact> {
    let mut out: Vec<Artifact> = Vec::new();
    for library in version["libraries"].as_array().into_iter().flatten() {
        if !allowed(&library["rules"], os, Features::default()) {
            continue;
        }
        for found in [artifact(library), natives_of(library, os)]
            .into_iter()
            .flatten()
        {
            if !out.iter().any(|a| a.rel == found.rel) {
                out.push(found);
            }
        }
    }
    out
}

/// The `libraries` folders a client's files are looked up in: the client's own, then the
/// launcher's cache, where missing ones are fetched to.
fn library_dirs(home: &Path, ready: &Ready) -> Vec<PathBuf> {
    let own = ready.minecraft.join("libraries");
    let cache = home::minecraft_cache(home).join("libraries");
    if own == cache {
        vec![own]
    } else {
        vec![own, cache]
    }
}

/// `rel` in the first of `dirs` that has it, else where it would be fetched to.
fn library_file(dirs: &[PathBuf], rel: &str) -> Result<PathBuf, String> {
    let rel = safe_rel(rel)?;
    let paths: Vec<PathBuf> = dirs.iter().map(|d| d.join(rel)).collect();
    Ok(paths
        .iter()
        .find(|p| p.is_file())
        .or(paths.last())
        .cloned()
        .unwrap_or_else(|| PathBuf::from(rel)))
}

fn classpath(
    version: &Value,
    ready: &Ready,
    dirs: &[PathBuf],
    os: &str,
) -> Result<Vec<PathBuf>, String> {
    let id = version["id"].as_str().ok_or("The version file has no id")?;
    let jar = version["jar"].as_str().unwrap_or(id);
    let mut paths: Vec<PathBuf> = Vec::new();
    for library in version["libraries"].as_array().into_iter().flatten() {
        if !allowed(&library["rules"], os, Features::default()) {
            continue;
        }
        if let Some(found) = artifact(library) {
            let path = library_file(dirs, &found.rel)?;
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    // The client jar the version names, else the one that was found for it (an instance's own
    // `client.jar`, say).
    let named = ready
        .minecraft
        .join("versions")
        .join(safe_rel(jar)?)
        .join(format!("{jar}.jar"));
    paths.push(if named.is_file() {
        named
    } else {
        ready.jar.clone()
    });
    Ok(paths)
}

/// Unpacks an old version's natives into `to`, emptied first: natives of a version played
/// before must not be loaded instead.
fn unpack_natives(version: &Value, dirs: &[PathBuf], os: &str, to: &Path) -> Result<(), String> {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for library in version["libraries"].as_array().into_iter().flatten() {
        if !allowed(&library["rules"], os, Features::default()) {
            continue;
        }
        let Some(found) = natives_of(library, os) else {
            continue;
        };
        let jar = library_file(dirs, &found.rel)?;
        if !jar.is_file() {
            continue;
        }
        let file = fs::File::open(&jar).map_err(|e| format!("{}: {e}", jar.display()))?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", jar.display()))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = entry.name().map_err(|e| e.to_string())?.replace('\\', "/");
            if name.ends_with('/') || name.contains("..") || name.starts_with("META-INF/") {
                continue;
            }
            let out = to.join(&name);
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut dest = fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
            std::io::copy(&mut entry, &mut dest).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Fetches the libraries the instance's client needs and no folder here has, into the
/// launcher's cache, each checked against its SHA-1 when the version file names one.
pub fn prepare_libraries(
    home: &Path,
    instance: &Instance,
    log: &dyn Fn(String),
) -> Result<(), String> {
    match locate(home, instance) {
        Some(ready) => fetch_libraries(home, &version_file(home, instance, &ready)?, &ready, log),
        None => Ok(()),
    }
}

/// [`prepare_libraries`] for the client `ready`.
fn fetch_libraries(
    home: &Path,
    version: &Value,
    ready: &Ready,
    log: &dyn Fn(String),
) -> Result<(), String> {
    let dirs = library_dirs(home, ready);
    let mut fetch = Vec::new();
    let mut unreachable = Vec::new();
    for found in needed(version, os_name()) {
        let path = library_file(&dirs, &found.rel)?;
        if path.is_file() {
            continue;
        }
        match found.url {
            Some(url) => fetch.push((path, url, found.sha1)),
            None => unreachable.push(found.rel),
        }
    }
    if let Some(first) = unreachable.first() {
        log(format!(
            "{} libraries have no download, {first} among them",
            unreachable.len()
        ));
    }
    if fetch.is_empty() {
        return Ok(());
    }
    log(format!("Downloading {} missing libraries...", fetch.len()));
    crate::java_runtime::download_all(&fetch, log)
}

/// The runtime this client starts with, fetched from Mojang when none here is the major
/// version it asks for.
pub fn prepare_runtime(
    home: &Path,
    settings: &Settings,
    instance: &Instance,
    log: &dyn Fn(String),
) -> Result<(), String> {
    let Some(ready) = locate(home, instance) else {
        return Ok(());
    };
    // The client says which Java it needs; a loader profile, maybe not installed yet, doesn't.
    let version = resolve(read_json(&ready.json)?, &ready.minecraft)?;
    let wanted = java_runtime::Wanted::of(&version);
    let fetched = java_runtime::installed(home, &wanted.component);
    match java::choose(settings, instance, wanted.major, fetched, &java::detect()) {
        java::Choice::Set(path) => {
            if let Some(major) = java::major_at(&path).filter(|m| *m != wanted.major) {
                log(format!(
                    "The Java set for this instance is {major}, the client asks for {}",
                    wanted.major
                ));
            }
            Ok(())
        }
        java::Choice::Found(_) => Ok(()),
        java::Choice::Missing => match java_runtime::ensure(home, &wanted, log) {
            Ok(_) => Ok(()),
            // An older or newer runtime may still start it.
            Err(e) if java::fallback(settings, wanted.major, &java::detect()).is_some() => {
                log(format!("{e}; starting with another Java"));
                Ok(())
            }
            Err(e) => Err(e),
        },
    }
}

/// The `java` for a client of `version`: as [`java::choose`] picks it, else a fallback.
fn runtime(
    home: &Path,
    settings: &Settings,
    instance: &Instance,
    version: &Value,
) -> Option<PathBuf> {
    let wanted = java_runtime::Wanted::of(version);
    let fetched = java_runtime::installed(home, &wanted.component);
    let runtimes = java::detect();
    match java::choose(settings, instance, wanted.major, fetched, &runtimes) {
        java::Choice::Set(path) | java::Choice::Found(path) => Some(path),
        java::Choice::Missing => java::fallback(settings, wanted.major, &runtimes),
    }
}

fn list(args: &Value, os: &str, features: Features) -> Vec<String> {
    let mut out = Vec::new();
    for arg in args.as_array().into_iter().flatten() {
        match arg {
            Value::String(s) => out.push(s.clone()),
            Value::Object(o) if allowed(&o["rules"], os, features) => match &o["value"] {
                Value::String(s) => out.push(s.clone()),
                Value::Array(values) => {
                    out.extend(values.iter().filter_map(Value::as_str).map(String::from))
                }
                _ => {}
            },
            _ => {}
        }
    }
    out
}

fn fill(arg: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = String::new();
    let mut rest = arg;
    while let Some(start) = rest.find("${") {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        out.push_str(&rest[..start]);
        let key = &rest[start + 2..start + len];
        match vars.get(key) {
            Some(value) => out.push_str(value),
            None => out.push_str(&rest[start..start + len + 1]),
        }
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule-bound arguments of a current version file (26.2).
    fn arguments() -> Value {
        serde_json::json!({
            "game": [
                "--username", "${auth_player_name}",
                {"rules": [{"action": "allow", "features": {"is_demo_user": true}}], "value": "--demo"},
                {"rules": [{"action": "allow", "features": {"has_custom_resolution": true}}],
                 "value": ["--width", "${resolution_width}", "--height", "${resolution_height}"]},
                {"rules": [{"action": "allow", "features": {"has_quick_plays_support": true}}],
                 "value": ["--quickPlayPath", "${quickPlayPath}"]},
                {"rules": [{"action": "allow", "features": {"is_quick_play_singleplayer": true}}],
                 "value": ["--quickPlaySingleplayer", "${quickPlaySingleplayer}"]},
                {"rules": [{"action": "allow", "features": {"is_quick_play_multiplayer": true}}],
                 "value": ["--quickPlayMultiplayer", "${quickPlayMultiplayer}"]},
                {"rules": [{"action": "allow", "features": {"is_quick_play_realms": true}}],
                 "value": ["--quickPlayRealms", "${quickPlayRealms}"]}
            ],
            "jvm": [
                {"rules": [{"action": "allow", "os": {"name": "osx"}}], "value": ["-XstartOnFirstThread"]},
                {"rules": [{"action": "allow", "os": {"name": "windows"}}], "value": "-XX:HeapDumpPath=dump"},
                {"rules": [{"action": "allow", "os": {"arch": "x86"}}], "value": "-Xss1M"},
                "-cp", "${classpath}"
            ]
        })
    }

    #[test]
    fn feature_rules_stay_off_unless_joining_a_server() {
        let args = arguments();
        let off = Features::default();
        assert_eq!(
            list(&args["game"], "windows", off),
            ["--username", "${auth_player_name}"]
        );
        let joining = Features {
            quick_play_multiplayer: true,
        };
        assert_eq!(
            list(&args["game"], "windows", joining),
            [
                "--username",
                "${auth_player_name}",
                "--quickPlayMultiplayer",
                "${quickPlayMultiplayer}"
            ]
        );
    }

    #[test]
    fn os_and_cpu_rules_pick_the_jvm_arguments() {
        let jvm = list(&arguments()["jvm"], "windows", Features::default());
        assert!(jvm.contains(&"-XX:HeapDumpPath=dump".to_owned()));
        assert!(!jvm.contains(&"-XstartOnFirstThread".to_owned()));
        assert_eq!(
            jvm.contains(&"-Xss1M".to_owned()),
            cfg!(target_arch = "x86")
        );
        let osx = list(&arguments()["jvm"], "osx", Features::default());
        assert!(osx.contains(&"-XstartOnFirstThread".to_owned()));
    }

    #[test]
    fn only_the_named_version_or_a_profile_on_it_is_taken() {
        let dir = crate::store::scratch("java-version");
        let write = |name: &str, json: Value| {
            let path = dir.join(name);
            std::fs::write(&path, json.to_string()).unwrap();
            path
        };
        assert!(is_version(
            &write("a.json", serde_json::json!({"id": "26.2"})),
            "26.2"
        ));
        assert!(!is_version(
            &write("b.json", serde_json::json!({"id": "26.3"})),
            "26.2"
        ));
        let profile = serde_json::json!({"id": "fabric-loader-0.17-26.2", "inheritsFrom": "26.2"});
        assert!(is_version(&write("c.json", profile), "26.2"));
        assert!(!is_version(&dir.join("missing.json"), "26.2"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mojang_assets_are_used_when_they_hold_the_index() {
        let minecraft = crate::store::scratch("java-assets");
        let ready = Ready {
            jar: minecraft.join("versions/26.3/26.3.jar"),
            json: minecraft.join("versions/26.3/26.3.json"),
            minecraft: minecraft.clone(),
        };
        let version = serde_json::json!({"assetIndex": {"id": "34"}});
        assert_eq!(mojang_assets(&ready, &version), None);
        std::fs::create_dir_all(minecraft.join("assets/indexes")).unwrap();
        std::fs::write(minecraft.join("assets/indexes/34.json"), "{}").unwrap();
        assert_eq!(
            mojang_assets(&ready, &version),
            Some(minecraft.join("assets"))
        );
        let _ = std::fs::remove_dir_all(minecraft);
    }

    #[test]
    fn maven_names_are_repository_paths() {
        assert_eq!(
            maven_path("net.fabricmc:fabric-loader:0.17.2", None).as_deref(),
            Some("net/fabricmc/fabric-loader/0.17.2/fabric-loader-0.17.2.jar")
        );
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.3:natives-linux", None).as_deref(),
            Some("org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar")
        );
        assert_eq!(
            maven_path("a.b:c:1@zip", Some("x")).as_deref(),
            Some("a/b/c/1/c-1-x.zip")
        );
        assert_eq!(maven_path("a.b:c", None), None);
    }

    #[test]
    fn a_loader_library_without_downloads_is_on_the_classpath() {
        let fabric = serde_json::json!({
            "name": "net.fabricmc:intermediary:26.2",
            "url": "https://maven.fabricmc.net/",
            "sha1": "abc"
        });
        assert_eq!(
            artifact(&fabric),
            Some(Artifact {
                rel: "net/fabricmc/intermediary/26.2/intermediary-26.2.jar".into(),
                url: Some(
                    "https://maven.fabricmc.net/net/fabricmc/intermediary/26.2/intermediary-26.2.jar"
                        .into()
                ),
                sha1: Some("abc".into()),
            })
        );
        let mojang = serde_json::json!({
            "name": "com.mojang:brigadier:1.3.10",
            "downloads": {"artifact": {
                "path": "com/mojang/brigadier/1.3.10/brigadier-1.3.10.jar",
                "url": "https://libraries.minecraft.net/com/mojang/brigadier/1.3.10/brigadier-1.3.10.jar",
                "sha1": "d15b53a14cf20fdcaa98f731af5dda654452c010"
            }}
        });
        let found = artifact(&mojang).unwrap();
        assert_eq!(
            found.rel,
            "com/mojang/brigadier/1.3.10/brigadier-1.3.10.jar"
        );
        assert!(found.sha1.is_some());
        // Natives-only libraries of old versions: no jar on the classpath, a natives jar.
        let natives = serde_json::json!({
            "name": "org.lwjgl.lwjgl:lwjgl-platform:2.9.4",
            "natives": {"linux": "natives-linux", "windows": "natives-windows-${arch}"},
            "downloads": {"classifiers": {"natives-linux": {
                "path": "org/lwjgl/lwjgl/lwjgl-platform/2.9.4/lwjgl-platform-2.9.4-natives-linux.jar",
                "url": "https://libraries.minecraft.net/x.jar", "sha1": "s"
            }}}
        });
        assert_eq!(artifact(&natives), None);
        assert_eq!(
            natives_of(&natives, "linux").map(|a| a.rel),
            Some(
                "org/lwjgl/lwjgl/lwjgl-platform/2.9.4/lwjgl-platform-2.9.4-natives-linux.jar"
                    .into()
            )
        );
        assert_eq!(natives_of(&natives, "osx"), None);
        let version = serde_json::json!({"libraries": [fabric, mojang, natives]});
        assert_eq!(needed(&version, "linux").len(), 3);
        assert_eq!(needed(&version, "osx").len(), 2);
    }

    #[test]
    fn libraries_are_found_in_either_folder_and_the_found_jar_stands_in() {
        let root = crate::store::scratch("java-libraries");
        let (own, cache) = (root.join("own/libraries"), root.join("cache/libraries"));
        let dirs = [own.clone(), cache.clone()];
        let rel = "a/b/1/b-1.jar";
        assert_eq!(library_file(&dirs, rel).unwrap(), cache.join(rel));
        std::fs::create_dir_all(own.join("a/b/1")).unwrap();
        std::fs::write(own.join(rel), "").unwrap();
        assert_eq!(library_file(&dirs, rel).unwrap(), own.join(rel));
        assert!(library_file(&dirs, "../x.jar").is_err());

        let ready = Ready {
            jar: root.join("instance/client.jar"),
            json: root.join("instance/26.2.json"),
            minecraft: root.join("own"),
        };
        let version = serde_json::json!({"id": "26.2", "libraries": [{"name": "a:b:1"}]});
        let path = classpath(&version, &ready, &dirs, "linux").unwrap();
        assert_eq!(path, [own.join(rel), ready.jar.clone()]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn natives_of_a_version_played_before_are_cleared() {
        let root = crate::store::scratch("java-natives");
        let natives = root.join("natives");
        std::fs::create_dir_all(&natives).unwrap();
        std::fs::write(natives.join("liblwjgl-old.so"), "").unwrap();
        unpack_natives(
            &serde_json::json!({"libraries": []}),
            &[root.join("libraries")],
            "linux",
            &natives,
        )
        .unwrap();
        assert!(natives.is_dir());
        assert!(!natives.join("liblwjgl-old.so").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_session_that_ran_out_or_was_not_read_is_refused() {
        let microsoft = |token: &str, expires_at| {
            Account::Microsoft(melon_base::auth::StoredAccount {
                username: "Alex".into(),
                uuid: "u".into(),
                access_token: token.into(),
                refresh_token: None,
                in_keyring: true,
                expires_at,
            })
        };
        assert!(check_session(Some(&microsoft("t", Some(200))), 100).is_ok());
        assert!(check_session(Some(&microsoft("t", None)), 100).is_ok());
        assert!(check_session(Some(&microsoft("t", Some(50))), 100).is_err());
        assert!(check_session(Some(&microsoft("", Some(200))), 100).is_err());
        let offline = Account::Offline {
            username: "Steve".into(),
        };
        assert!(check_session(Some(&offline), 100).is_ok());
        assert!(check_session(None, 100).is_ok());
    }

    #[test]
    fn mojangs_list_names_releases_and_their_files() {
        let manifest = serde_json::json!({"versions": [
            {"id": "26.4.1", "type": "release", "url": "https://x/26.4.1.json", "sha1": "a"},
            {"id": "26w51a", "type": "snapshot", "url": "https://x/s.json", "sha1": "b"},
            {"id": "../x", "type": "release", "url": "https://x/y.json", "sha1": "c"}
        ]});
        let listed = listed(&manifest);
        assert_eq!(listed.len(), 2);
        assert_eq!((listed[0].id.as_str(), listed[0].release), ("26.4.1", true));
        assert!(!listed[1].release);
    }

    #[test]
    fn only_missing_objects_are_fetched() {
        let root = crate::store::scratch("java-objects");
        let objects = root.join("objects");
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let index = serde_json::json!({"objects": {
            "minecraft/sounds/a.ogg": {"hash": a, "size": 1},
            "minecraft/sounds/same.ogg": {"hash": a, "size": 1},
            "minecraft/lang/de_de.json": {"hash": b, "size": 1},
            "bad": {"hash": "../../x", "size": 1}
        }});
        std::fs::create_dir_all(objects.join("bb")).unwrap();
        std::fs::write(objects.join("bb").join(&b), "").unwrap();
        let missing = missing_objects(&index, &objects);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].0, objects.join("aa").join(&a));
        assert_eq!(
            missing[0].1,
            format!("https://resources.download.minecraft.net/aa/{a}")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_loader_profile_goes_on_top_of_the_client() {
        let home = crate::store::scratch("java-loader-profile");
        let cache = home::minecraft_cache(&home);
        let dir = cache.join("versions").join("26.4.1");
        std::fs::create_dir_all(&dir).unwrap();
        let vanilla = serde_json::json!({
            "id": "26.4.1",
            "mainClass": "net.minecraft.client.main.Main",
            "arguments": {"game": ["--username", "${auth_player_name}"], "jvm": ["-Xss1M"]},
            "libraries": [{"name": "org.ow2.asm:asm:9.0", "downloads": {"artifact": {
                "path": "org/ow2/asm/asm/9.0/asm-9.0.jar",
                "url": "https://libraries.minecraft.net/org/ow2/asm/asm/9.0/asm-9.0.jar"
            }}}]
        });
        std::fs::write(dir.join("26.4.1.json"), vanilla.to_string()).unwrap();
        let ready = Ready {
            jar: dir.join("26.4.1.jar"),
            json: dir.join("26.4.1.json"),
            minecraft: cache.clone(),
        };
        let mut instance = crate::store::instances::tests_instance(&home.join("instance"));
        instance.java_version = Some("26.4.1".into());
        // Without a loader the client's own file.
        let plain = version_file(&home, &instance, &ready).unwrap();
        assert_eq!(plain["mainClass"], "net.minecraft.client.main.Main");

        let id = loaders::Loader::Fabric.profile_id("26.4.1", "0.20.1");
        let profile = serde_json::json!({
            "id": id,
            "inheritsFrom": "26.4.1",
            "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
            "arguments": {"game": [], "jvm": ["-DFabricMcEmu= net.minecraft.client.main.Main "]},
            "libraries": [
                {"name": "org.ow2.asm:asm:9.9", "url": "https://maven.fabricmc.net/"},
                {"name": "net.fabricmc:fabric-loader:0.20.1", "url": "https://maven.fabricmc.net/"}
            ]
        });
        let path = loaders::profile_path(&home, &id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, profile.to_string()).unwrap();
        instance.java_loader = Some(loaders::Loader::Fabric);
        // A loader with no version yet is picked on Play, not guessed here.
        assert!(version_file(&home, &instance, &ready).is_err());
        instance.java_loader_version = Some("0.20.1".into());
        let file = version_file(&home, &instance, &ready).unwrap();
        assert_eq!(
            file["mainClass"],
            "net.fabricmc.loader.impl.launch.knot.KnotClient"
        );
        assert_eq!(file["jar"], "26.4.1");
        assert_eq!(file["arguments"]["jvm"].as_array().unwrap().len(), 2);
        assert_eq!(file["arguments"]["game"].as_array().unwrap().len(), 2);
        // The loader's asm replaces the client's, its own libraries come from its Maven.
        let wanted = needed(&file, "linux");
        let rels: Vec<&str> = wanted.iter().map(|a| a.rel.as_str()).collect();
        assert_eq!(
            rels,
            [
                "org/ow2/asm/asm/9.9/asm-9.9.jar",
                "net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar"
            ]
        );
        assert_eq!(
            wanted[1].url.as_deref(),
            Some(
                "https://maven.fabricmc.net/net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar"
            )
        );
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_disallow_rule_after_an_allow_wins() {
        let rules = serde_json::json!([
            {"action": "allow"},
            {"action": "disallow", "os": {"name": "osx"}}
        ]);
        assert!(allowed(&rules, "windows", Features::default()));
        assert!(!allowed(&rules, "osx", Features::default()));
        assert!(allowed(&Value::Null, "linux", Features::default()));
    }

    /// A 26.4.1 client from nothing but its version file: the jar, the libraries and Java 25
    /// are fetched, and its main class loads. Needs the network and the cached version file.
    #[test]
    #[ignore = "downloads a client, its libraries and a runtime from Mojang"]
    fn a_client_from_its_version_file_starts() {
        let json =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("minecraft/versions/26.4.1/26.4.1.json");
        let home = crate::store::scratch("java-e2e");
        let minecraft = home::minecraft_cache(&home);
        let versions = minecraft.join("versions/26.4.1");
        std::fs::create_dir_all(&versions).unwrap();
        std::fs::copy(&json, versions.join("26.4.1.json")).unwrap();
        let file = read_json(&json).unwrap();
        let client = &file["downloads"]["client"];
        crate::download::download_checked::<sha1::Sha1>(
            client["url"].as_str().unwrap(),
            "melon-test",
            &versions.join("26.4.1.jar"),
            client["sha1"].as_str(),
            &|_| {},
        )
        .unwrap();
        // This client and no other launcher's copy of it.
        let ready = Ready {
            jar: versions.join("26.4.1.jar"),
            json: versions.join("26.4.1.json"),
            minecraft: minecraft.clone(),
        };
        let log = |line: String| eprintln!("{line}");
        let version = resolve(file, &minecraft).unwrap();
        fetch_libraries(&home, &version, &ready, &log).unwrap();
        let dirs = library_dirs(&home, &ready);
        let cp = classpath(&version, &ready, &dirs, os_name()).unwrap();
        assert!(cp.len() > 50);
        assert!(cp.iter().all(|p| p.starts_with(&minecraft) && p.is_file()));

        let mut instance = crate::store::instances::tests_instance(&home.join("instance"));
        instance.java_version = Some("26.4.1".into());
        let settings = Settings::default();
        prepare_runtime(&home, &settings, &instance, &log).unwrap();
        let java = runtime(&home, &settings, &instance, &version).unwrap();
        assert_eq!(java::major_at(&java), Some(25), "{}", java.display());
        let separator = if cfg!(windows) { ";" } else { ":" };
        let cp: Vec<String> = cp.iter().map(|p| p.display().to_string()).collect();
        let out = std::process::Command::new(&java)
            .args(["-cp", &cp.join(separator), "net.minecraft.client.main.Main"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(text.contains("Missing required option"), "{text}");
        // Fetched once: a second prepare has nothing to do.
        let again = std::cell::Cell::new(0);
        fetch_libraries(&home, &version, &ready, &|_| again.set(again.get() + 1)).unwrap();
        assert_eq!(again.get(), 0);

        // The same client with Fabric on top: its profile and libraries are fetched, and its
        // loader starts the game.
        let list = loaders::versions(loaders::Loader::Fabric, "26.4.1").unwrap();
        instance.java_loader = Some(loaders::Loader::Fabric);
        instance.java_loader_version = Some(loaders::newest(&list).unwrap().version.clone());
        prepare_loader(&home, &settings, &instance, &log).unwrap();
        let version = version_file(&home, &instance, &ready).unwrap();
        fetch_libraries(&home, &version, &ready, &log).unwrap();
        let cp = classpath(&version, &ready, &dirs, os_name()).unwrap();
        assert!(cp.iter().all(|p| p.is_file()));
        let cp: Vec<String> = cp.iter().map(|p| p.display().to_string()).collect();
        let main = version["mainClass"].as_str().unwrap();
        // Fabric would go on to open the game: it is stopped once its loader said it runs.
        let mut game = std::process::Command::new(&java)
            .current_dir(&home)
            .args(["-cp", &cp.join(separator), main])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let lines = std::io::BufRead::lines(std::io::BufReader::new(game.stdout.take().unwrap()));
        let loading = lines
            .map_while(Result::ok)
            .take(200)
            .find(|line| line.contains("Loading Minecraft 26.4.1 with Fabric Loader"));
        let _ = game.kill();
        let _ = game.wait();
        assert!(loading.is_some(), "Fabric did not start");
        let _ = std::fs::remove_dir_all(home);
    }

    /// NeoForge and Forge for 26.4.1, Quilt for 26.3, from nothing: the client, its Java, the
    /// installer run and the libraries are fetched, and the real command gets the game as far
    /// as its window, which a test without a display has none for. Quilt, which doesn't run
    /// 26.4.1, is refused for it. Needs the network.
    #[test]
    #[ignore = "downloads clients, Forge, NeoForge, Quilt and a runtime"]
    fn loaders_start_the_versions_they_run() {
        let home = crate::store::scratch("java-installers");
        let mut instance = crate::store::instances::tests_instance(&home.join("instance"));
        // NeoForge's own loading window would stop it before the game's.
        std::fs::create_dir_all(instance.path.join("config")).unwrap();
        std::fs::write(
            instance.path.join("config/fml.toml"),
            "earlyWindowControl = false\n",
        )
        .unwrap();
        let settings = Settings::default();
        let log = |line: String| eprintln!("{line}");
        let player = Player::from_account(Some(&Account::Offline {
            username: "Steve".into(),
        }));
        // Quilt's meta server answers for 26.4.1 too, with loaders that can't read its classes.
        assert!(
            loaders::versions(Loader::Quilt, "26.4.1")
                .unwrap()
                .is_empty()
        );
        instance.java_version = Some("26.4.1".into());
        instance.java_loader = Some(Loader::Quilt);
        instance.java_loader_version = Some("0.24.0".into());
        let refused = prepare_loader(&home, &settings, &instance, &log).unwrap_err();
        assert!(
            refused.contains("does not run Minecraft 26.4.1"),
            "{refused}"
        );
        for (loader, minecraft) in [
            (Loader::Quilt, "26.3"),
            (Loader::NeoForge, "26.4.1"),
            (Loader::Forge, "26.4.1"),
        ] {
            instance.java_version = Some(minecraft.into());
            instance.java_loader = Some(loader);
            let list = loaders::versions(loader, minecraft).unwrap();
            instance.java_loader_version = Some(loaders::newest(&list).unwrap().version.clone());
            prepare_client(&home, &instance, &log).unwrap();
            prepare_runtime(&home, &settings, &instance, &log).unwrap();
            prepare_loader(&home, &settings, &instance, &log).unwrap();
            prepare_libraries(&home, &instance, &log).unwrap();
            let assets = home.join("assets");
            prepare_assets(&home, &instance, &assets, &log).unwrap();
            let mut cmd = command(&home, &settings, &instance, &assets, &player, None).unwrap();
            let out = cmd
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
            assert!(
                text.contains("Backend library: LWJGL"),
                "{loader:?}: {text}"
            );
        }
        let _ = std::fs::remove_dir_all(home);
    }

    /// Every sound and language file of 26.4.1, thousands of small files, arrives in one go:
    /// needs the network.
    #[test]
    #[ignore = "downloads a client's assets from Mojang"]
    fn a_clients_objects_are_all_fetched() {
        let home = crate::store::scratch("java-objects-live");
        let mut instance = crate::store::instances::tests_instance(&home.join("instance"));
        // NeoForge keeps the client in the launcher's cache, where the objects go.
        instance.java_loader = Some(Loader::NeoForge);
        let list = loaders::versions(Loader::NeoForge, "26.4.1").unwrap();
        instance.java_loader_version = Some(loaders::newest(&list).unwrap().version.clone());
        instance.java_version = Some("26.4.1".into());
        let settings = Settings::default();
        let log = |line: String| eprintln!("{line}");
        prepare_client(&home, &instance, &log).unwrap();
        prepare_runtime(&home, &settings, &instance, &log).unwrap();
        prepare_loader(&home, &settings, &instance, &log).unwrap();
        prepare_objects(&home, &instance, &log).unwrap();
        let index =
            read_json(&home::minecraft_cache(&home).join("assets/indexes/36.json")).unwrap();
        let objects = home::minecraft_cache(&home).join("assets/objects");
        assert!(missing_objects(&index, &objects).is_empty());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    #[ignore = "asks Mojang for its version list"]
    fn mojang_lists_the_current_release() {
        let all = mojang_versions().unwrap();
        assert!(all.iter().any(|v| v.id == "26.4.1" && v.release));
    }
}
