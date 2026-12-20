//! Modrinth (`api.modrinth.com/v2`): shader packs for OptiFine and Iris, searched and downloaded
//! with their SHA-512 checked.

use super::{Job, get_json, post_json, safe_file_name};
use crate::content::sources::{Record, Site, Sources};
use crate::download::file_digest;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;

const API: &str = "https://api.modrinth.com/v2";
/// The shader search on the website.
pub const SITE: &str = "https://modrinth.com/discover/shaders";
/// A pack's own page, followed by its slug.
const PAGES: &str = "https://modrinth.com/shader/";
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
}

impl Hit {
    /// The project's page.
    pub fn page(&self) -> String {
        format!("{PAGES}{}", self.slug)
    }

    /// The formats it is made for, as shown: "iris, optifine".
    pub fn loaders(&self) -> String {
        let loaders: Vec<&str> = self
            .categories
            .iter()
            .map(String::as_str)
            .filter(|c| LOADERS.contains(c))
            .collect();
        loaders.join(", ")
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
pub struct Version {
    pub id: String,
    pub version_number: String,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    pub files: Vec<File>,
}

/// Shader packs matching `text`, sorted by `index`, from `offset`; with `game`, only those made
/// for that Minecraft version.
pub fn search(
    text: &str,
    index: &str,
    offset: usize,
    game: Option<&str>,
) -> Result<Results, String> {
    let mut facets = vec![
        vec!["project_type:shader".to_owned()],
        LOADERS.iter().map(|l| format!("categories:{l}")).collect(),
    ];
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
                page: Some(format!("{PAGES}{}", project.slug)),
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
}
