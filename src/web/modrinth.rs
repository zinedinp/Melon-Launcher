//! Modrinth (`api.modrinth.com/v2`): shader packs for OptiFine and Iris, and mods for a Java
//! instance's loader and Minecraft version, searched and downloaded with their SHA-512 checked.

use super::{Job, get_json, post_json, safe_file_name};
use crate::content::sources::{Record, Site, Sources};
use crate::download::file_digest;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const API: &str = "https://api.modrinth.com/v2";
/// The shader search on the website.
pub const SITE: &str = "https://modrinth.com/discover/shaders";
/// The mod search on the website.
pub const MOD_SITE: &str = "https://modrinth.com/discover/mods";
/// The site, followed by a project's type and slug.
const PAGES: &str = "https://modrinth.com";
/// How deep required mods of required mods are followed.
const DEPTH: usize = 4;
/// Results per page.
pub const PAGE: usize = 24;
/// The pack formats Melon reads, as Modrinth's loaders.
const LOADERS: [&str; 2] = ["iris", "optifine"];

/// The orders a search can be sorted by: Modrinth's index and its text key.
pub const SORTS: [(&str, &str); 5] = [
    ("relevance", "browse.sort.relevance"),
    ("downloads", "browse.sort.downloads"),
    ("follows", "browse.sort.follows"),
    ("newest", "browse.sort.newest"),
    ("updated", "browse.sort.updated"),
];

/// A search hit.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Hit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub project_type: String,
}

/// A project's page: `/mod/sodium`, `/shader/bsl-shaders`.
fn page(project_type: &str, slug: &str) -> String {
    let kind = if project_type.is_empty() {
        "project"
    } else {
        project_type
    };
    format!("{PAGES}/{kind}/{slug}")
}

impl Hit {
    /// The project's page.
    pub fn page(&self) -> String {
        page(&self.project_type, &self.slug)
    }

    /// The pack formats it is made for, as shown: "iris, optifine".
    pub fn loaders(&self) -> String {
        self.tags(&LOADERS)
    }

    /// Which of `of` it is tagged with, in their order.
    pub fn tagged<'a>(&self, of: &[&'a str]) -> Vec<&'a str> {
        of.iter()
            .copied()
            .filter(|tag| self.categories.iter().any(|c| c == tag))
            .collect()
    }

    fn tags(&self, of: &[&str]) -> String {
        let tags: Vec<&str> = self
            .categories
            .iter()
            .map(String::as_str)
            .filter(|c| of.contains(c))
            .collect();
        tags.join(", ")
    }
}

#[derive(Debug, Deserialize)]
pub struct Results {
    pub hits: Vec<Hit>,
    #[serde(default)]
    pub total_hits: usize,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Hashes {
    #[serde(default)]
    pub sha512: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct File {
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub hashes: Hashes,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Dependency {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub dependency_type: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Version {
    pub id: String,
    pub version_number: String,
    #[serde(default)]
    pub version_type: String,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    pub files: Vec<File>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
}

/// Shader packs matching `text`, sorted by `index`, from `offset`; with `game`, only those made
/// for that Minecraft version.
pub fn search(
    text: &str,
    index: &str,
    offset: usize,
    game: Option<&str>,
) -> Result<Results, String> {
    let facets = vec![
        vec!["project_type:shader".to_owned()],
        LOADERS.iter().map(|l| format!("categories:{l}")).collect(),
    ];
    query(text, index, offset, facets, game)
}

/// Mods matching `text` for one of `loaders`, sorted by `index`, from `offset`; with `game`,
/// only those made for that Minecraft version.
pub fn search_mods(
    text: &str,
    index: &str,
    offset: usize,
    game: Option<&str>,
    loaders: &[&str],
) -> Result<Results, String> {
    query(text, index, offset, mod_facets(loaders), game)
}

/// A mod search's facets: mods, for any one of `loaders`.
fn mod_facets(loaders: &[&str]) -> Vec<Vec<String>> {
    vec![
        vec!["project_type:mod".to_owned()],
        loaders.iter().map(|l| format!("categories:{l}")).collect(),
    ]
}

/// A search with `facets` (each a list of which one must hold) and the game's version.
fn query(
    text: &str,
    index: &str,
    offset: usize,
    mut facets: Vec<Vec<String>>,
    game: Option<&str>,
) -> Result<Results, String> {
    if let Some(game) = game {
        facets.push(vec![format!("versions:{game}")]);
    }
    let facets = serde_json::to_string(&facets).map_err(|e| e.to_string())?;
    let (offset, limit) = (offset.to_string(), PAGE.to_string());
    get_json(
        &format!("{API}/search"),
        &[
            ("query", text),
            ("facets", &facets),
            ("index", index),
            ("offset", &offset),
            ("limit", &limit),
        ],
    )
}

/// The newest version for `game` (else the newest at all) and its primary file.
fn pick(versions: &[Version], game: &str) -> Option<(Version, File)> {
    let version = versions
        .iter()
        .find(|v| v.game_versions.iter().any(|g| g == game))
        .or(versions.first())?;
    let file = version
        .files
        .iter()
        .find(|f| f.primary)
        .or(version.files.first())?;
    Some((version.clone(), file.clone()))
}

/// Downloads the newest fitting version of `hit` into `dir` (an instance's `shaderpacks/`) and
/// records where it came from.
pub fn install(dir: PathBuf, hit: Hit, game: String) -> Job<PathBuf> {
    Job::spawn(move |progress| {
        let loaders = serde_json::to_string(&LOADERS).map_err(|e| e.to_string())?;
        let versions: Vec<Version> = get_json(
            &format!("{API}/project/{}/version", hit.project_id),
            &[("loaders", &loaders), ("include_changelog", "false")],
        )?;
        let (version, file) = pick(&versions, &game).ok_or("no download for this pack")?;
        let name = safe_file_name(&file.filename);
        let dest = dir.join(&name);
        super::download(&file.url, &dest, file.hashes.sha512.as_deref(), progress)?;
        let record = Record {
            site: Site::Modrinth,
            project: hit.project_id.clone(),
            title: hit.title.clone(),
            description: hit.description.clone(),
            version: version.version_number,
            api: Some(version.loaders.join(", ")),
            icon_url: hit.icon_url.clone(),
            page: Some(hit.page()),
        };
        Sources::add(&dir, &name, record).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(dest)
    })
}

/// The version of a mod to install for `game` and `loaders`, from its versions, newest first:
/// the newest release, else the newest beta or alpha. Its primary file with it.
fn pick_mod(versions: &[Version], game: &str, loaders: &[String]) -> Option<(Version, File)> {
    let fits: Vec<&Version> = versions
        .iter()
        .filter(|v| v.game_versions.iter().any(|g| g == game))
        .filter(|v| v.loaders.iter().any(|l| loaders.contains(l)))
        .collect();
    let version = fits
        .iter()
        .find(|v| v.version_type == "release")
        .or(fits.first())?;
    let file = version
        .files
        .iter()
        .find(|f| f.primary)
        .or(version.files.first())?;
    Some(((*version).clone(), file.clone()))
}

/// Downloads the version of `hit` for `game` and `loaders` into `dir` (a Java instance's
/// `mods/`) with the mods it requires that are not there, replacing older files of each.
pub fn install_mod(dir: PathBuf, hit: Hit, game: String, loaders: Vec<String>) -> Job<PathBuf> {
    Job::spawn(move |progress| {
        let mut done = HashSet::new();
        let project = Project {
            id: hit.project_id.clone(),
            slug: hit.slug.clone(),
            title: hit.title.clone(),
            description: hit.description.clone(),
            icon_url: hit.icon_url.clone(),
            project_type: hit.project_type.clone(),
        };
        let wanted = (game.as_str(), loaders.as_slice());
        install_project(&dir, &project, wanted, progress, &mut done, 0)
    })
}

/// [`install_mod`] for one project, then the projects its version requires.
fn install_project(
    dir: &Path,
    project: &Project,
    (game, loaders): (&str, &[String]),
    progress: &dyn Fn(super::Progress),
    done: &mut HashSet<String>,
    depth: usize,
) -> Result<PathBuf, String> {
    done.insert(project.id.clone());
    let filters = (
        serde_json::to_string(loaders).map_err(|e| e.to_string())?,
        serde_json::to_string(&[game]).map_err(|e| e.to_string())?,
    );
    let versions: Vec<Version> = get_json(
        &format!("{API}/project/{}/version", project.id),
        &[
            ("loaders", &filters.0),
            ("game_versions", &filters.1),
            ("include_changelog", "false"),
        ],
    )?;
    let (version, file) = pick_mod(&versions, game, loaders).ok_or_else(|| {
        format!(
            "{} has no version for Minecraft {game} with {}",
            project.title,
            loaders.join("/")
        )
    })?;
    let name = safe_file_name(&file.filename);
    let dest = dir.join(&name);
    super::download(&file.url, &dest, file.hashes.sha512.as_deref(), progress)?;
    // An older file of the mod goes, switched off or not.
    let sources = Sources::load(dir);
    for (old, record) in &sources.files {
        if record.site == Site::Modrinth && record.project == project.id && *old != name {
            let _ = std::fs::remove_file(dir.join(old));
            let _ = std::fs::remove_file(dir.join(format!("{old}.disabled")));
            Sources::forget(dir, old).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    let record = Record {
        site: Site::Modrinth,
        project: project.id.clone(),
        title: project.title.clone(),
        description: project.description.clone(),
        version: version.version_number.clone(),
        api: Some(version.loaders.join(", ")),
        icon_url: project.icon_url.clone(),
        page: Some(page(&project.project_type, &project.slug)),
    };
    Sources::add(dir, &name, record).map_err(|e| format!("{}: {e}", dir.display()))?;
    if depth < DEPTH {
        for needed in required(&version, &Sources::load(dir), done) {
            let project: Project = get_json(&format!("{API}/project/{needed}"), &[])?;
            install_project(dir, &project, (game, loaders), progress, done, depth + 1)?;
        }
    }
    Ok(dest)
}

/// The projects `version` requires that are neither in `installed` nor done already.
fn required(version: &Version, installed: &Sources, done: &HashSet<String>) -> Vec<String> {
    version
        .dependencies
        .iter()
        .filter(|d| d.dependency_type == "required")
        .filter_map(|d| d.project_id.clone())
        .filter(|id| !done.contains(id))
        .filter(|id| {
            !installed
                .files
                .values()
                .any(|r| r.site == Site::Modrinth && r.project == *id)
        })
        .collect()
}

/// A version as a lookup by hash gives it.
#[derive(Debug, Deserialize)]
struct Owner {
    project_id: String,
    version_number: String,
    #[serde(default)]
    loaders: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Project {
    id: String,
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    project_type: String,
}

/// The records of those of `packs` (file name and path) that Modrinth knows by their SHA-512.
pub fn identify(packs: &[(String, PathBuf)]) -> Result<Vec<(String, Record)>, String> {
    let hashes: Vec<(&str, String)> = packs
        .iter()
        .filter_map(|(file, path)| Some((file.as_str(), file_digest::<sha2::Sha512>(path).ok()?)))
        .collect();
    let sums: Vec<&str> = hashes.iter().map(|(_, sum)| sum.as_str()).collect();
    let owners: HashMap<String, Owner> = post_json(
        &format!("{API}/version_files"),
        &serde_json::json!({ "hashes": sums, "algorithm": "sha512" }),
    )?;
    if owners.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = owners.values().map(|o| o.project_id.as_str()).collect();
    let ids = serde_json::to_string(&ids).map_err(|e| e.to_string())?;
    let projects: Vec<Project> = get_json(&format!("{API}/projects"), &[("ids", &ids)])?;
    Ok(hashes
        .iter()
        .filter_map(|(file, sum)| {
            let owner = owners.get(sum)?;
            let project = projects.iter().find(|p| p.id == owner.project_id)?;
            let record = Record {
                site: Site::Modrinth,
                project: project.id.clone(),
                title: project.title.clone(),
                description: project.description.clone(),
                version: owner.version_number.clone(),
                api: Some(owner.loaders.join(", ")),
                icon_url: project.icon_url.clone(),
                page: Some(page(&project.project_type, &project.slug)),
            };
            Some(((*file).to_owned(), record))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_answer_is_read() {
        let results: Results =
            serde_json::from_str(include_str!("fixtures/modrinth_search.json")).unwrap();
        let hit = &results.hits[0];
        assert_eq!(hit.slug, "complementary-reimagined");
        assert_eq!(hit.loaders(), "iris, optifine");
        assert_eq!(
            hit.page(),
            "https://modrinth.com/shader/complementary-reimagined"
        );
        assert!(results.total_hits > 1);
    }

    #[test]
    fn the_version_for_the_game_and_its_primary_file_are_picked() {
        let versions: Vec<Version> =
            serde_json::from_str(include_str!("fixtures/modrinth_versions.json")).unwrap();
        let (version, file) = pick(&versions, "26.2").unwrap();
        assert_eq!(version.version_number, "r5.10.1");
        assert!(file.primary);
        assert_eq!(file.hashes.sha512.as_deref().map(str::len), Some(128));
        assert!(pick(&versions, "1.8").is_some(), "else the newest");
        assert!(pick(&[], "26.3").is_none());
    }

    /// Mod Menu for Fabric on 26.4.1 is found and installed with the mods it requires: needs
    /// the network.
    #[test]
    #[ignore = "asks Modrinth"]
    fn a_mod_is_found_for_the_loader_and_installed_with_what_it_needs() {
        let results = search_mods("mod menu", "relevance", 0, Some("26.4.1"), &["fabric"]).unwrap();
        let hit = results
            .hits
            .into_iter()
            .find(|h| h.slug == "modmenu")
            .expect("Mod Menu for Fabric 26.4.1");
        assert_eq!(hit.page(), "https://modrinth.com/mod/modmenu");
        let dir = crate::store::scratch("modrinth-mod");
        let job = install_mod(dir.clone(), hit, "26.4.1".into(), vec!["fabric".into()]);
        let path = loop {
            if let Some(done) = job.poll() {
                break done.unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(path.is_file());
        let sources = Sources::load(&dir);
        let titles: Vec<&str> = sources.files.values().map(|r| r.title.as_str()).collect();
        eprintln!("{titles:?}");
        // Every file in the folder is recorded, the required mods among them.
        let files = std::fs::read_dir(&dir).unwrap().flatten().count();
        assert_eq!(files, sources.files.len() + 1, "{titles:?}");
        assert!(titles.contains(&"Fabric API"), "{titles:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_mod_search_asks_for_the_loader_and_shows_only_it() {
        use crate::loaders::Loader;
        assert_eq!(
            mod_facets(Loader::NeoForge.runs()),
            [vec!["project_type:mod"], vec!["categories:neoforge"]]
        );
        // Quilt runs Fabric's mods: either will do.
        assert_eq!(
            mod_facets(Loader::Quilt.runs())[1],
            ["categories:quilt", "categories:fabric"]
        );
        let hit: Hit = serde_json::from_value(serde_json::json!({
            "project_id": "AANobbMI", "slug": "sodium", "title": "Sodium",
            "categories": ["fabric", "neoforge", "optimization", "quilt"]
        }))
        .unwrap();
        assert_eq!(hit.tagged(Loader::Quilt.runs()), ["quilt", "fabric"]);
        assert_eq!(hit.tagged(Loader::Forge.runs()), Vec::<&str>::new());
        assert_eq!(Loader::of_modrinth("neoforge"), Some(Loader::NeoForge));
    }

    #[test]
    fn a_mod_release_for_the_game_and_loader_is_picked_with_what_it_needs() {
        let version = |number: &str, kind: &str, loaders: &[&str], game: &str| Version {
            id: number.into(),
            version_number: number.into(),
            version_type: kind.into(),
            loaders: loaders.iter().map(|l| (*l).to_owned()).collect(),
            game_versions: vec![game.into()],
            files: vec![File {
                url: format!("https://cdn/{number}.jar"),
                filename: format!("{number}.jar"),
                hashes: Hashes::default(),
                primary: true,
            }],
            dependencies: vec![
                Dependency {
                    project_id: Some("P7dR8mSH".into()),
                    dependency_type: "required".into(),
                },
                Dependency {
                    project_id: Some("modmenu".into()),
                    dependency_type: "optional".into(),
                },
                Dependency {
                    project_id: Some("cloth".into()),
                    dependency_type: "required".into(),
                },
            ],
        };
        let versions = [
            version("3.0-beta", "beta", &["fabric"], "26.4.1"),
            version("2.9-neo", "release", &["neoforge"], "26.4.1"),
            version("2.9", "release", &["fabric", "quilt"], "26.4.1"),
            version("2.8", "release", &["fabric"], "26.3"),
        ];
        let fabric = vec!["fabric".to_owned()];
        let (picked, file) = pick_mod(&versions, "26.4.1", &fabric).unwrap();
        assert_eq!(
            (picked.version_number.as_str(), file.filename.as_str()),
            ("2.9", "2.9.jar")
        );
        let neo = vec!["neoforge".to_owned()];
        assert_eq!(
            pick_mod(&versions, "26.4.1", &neo)
                .unwrap()
                .0
                .version_number,
            "2.9-neo"
        );
        // Only a beta fits: that one, not one for another game.
        assert_eq!(
            pick_mod(&versions[..1], "26.4.1", &fabric)
                .unwrap()
                .0
                .version_number,
            "3.0-beta"
        );
        assert!(pick_mod(&versions, "26.2", &fabric).is_none());

        let mut installed = Sources::default();
        installed.files.insert(
            "cloth.jar".into(),
            Record {
                site: Site::Modrinth,
                project: "cloth".into(),
                title: "Cloth".into(),
                description: String::new(),
                version: "1".into(),
                api: None,
                icon_url: None,
                page: None,
            },
        );
        let done = HashSet::new();
        assert_eq!(required(&picked, &installed, &done), ["P7dR8mSH"]);
        let done: HashSet<String> = ["P7dR8mSH".to_owned()].into();
        assert!(required(&picked, &installed, &done).is_empty());
    }
}
