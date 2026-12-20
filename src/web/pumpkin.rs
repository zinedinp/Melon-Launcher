//! The Pumpkin plugin market (`market.pumpkinmc.org`): its public REST API for searching and
//! downloading free plugins.
// TODO: check the market's Ed25519 signature of a download (`/public-key`): each download is
// signed anew, so its hash differs every time and can't be compared.

use super::{Job, get_json, safe_file_name};
use crate::content::sources::{Record, Site, Sources};
use serde::Deserialize;
use std::path::PathBuf;

const REST: &str = "https://market.pumpkinmc.org/api/v1/rest";
/// The website's own API, undocumented: only used for descriptions, which REST lacks.
const SITE_API: &str = "https://market.pumpkinmc.org/api";
/// The market's search page.
pub const SITE: &str = "https://market.pumpkinmc.org/search";
/// The plugin API Melon's server loads (`0.1.*`).
pub const API_VERSION: &str = "0.1.0";
/// Results per page.
pub const PAGE: usize = 24;
/// The market's categories, as its search takes them.
pub const CATEGORIES: [&str; 7] = [
    "Admin Tools",
    "Economy",
    "Fun",
    "World Management",
    "Utilities",
    "Chat",
    "Other",
];

/// A plugin as the market lists it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Plugin {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub api_version: Option<String>,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub dev_name: String,
    #[serde(default)]
    pub preview_url: Option<String>,
    pub public_id: String,
}

impl Plugin {
    /// The file it is saved as.
    pub fn file_name(&self) -> String {
        safe_file_name(&format!("{}.wasm", self.name.replace(' ', "_")))
    }

    /// What is recorded of it once it is installed.
    fn record(&self) -> Record {
        Record {
            site: Site::Pumpkin,
            project: self.public_id.clone(),
            title: self.name.clone(),
            description: description(&self.public_id),
            version: self.version.clone(),
            api: self.api_version.clone(),
            icon_url: self.preview_url.clone(),
            page: None,
        }
    }
}

/// Free plugins for Melon's plugin API matching `text`, page `page` (from 1).
pub fn search(text: &str, category: Option<&str>, page: usize) -> Result<Vec<Plugin>, String> {
    let (page, limit) = (page.to_string(), PAGE.to_string());
    let mut query = vec![
        ("q", text),
        ("page", page.as_str()),
        ("limit", limit.as_str()),
        ("type", "free"),
        ("api_version", API_VERSION),
    ];
    if let Some(category) = category {
        query.push(("category", category));
    }
    get_json(&format!("{REST}/plugins"), &query)
}

/// The record of the market's plugin `id`, called `name`; none when it is no longer listed.
pub fn identify(id: i64, name: &str) -> Result<Option<Record>, String> {
    let found: Vec<Plugin> = get_json(&format!("{REST}/plugins"), &[("q", name)])?;
    Ok(found.iter().find(|p| p.id == id).map(Plugin::record))
}

#[derive(Deserialize)]
struct Details {
    #[serde(default)]
    translated_descriptions: std::collections::HashMap<String, String>,
}

/// A plugin's description in English, else any; empty when the site doesn't say.
fn description(public_id: &str) -> String {
    let Ok(details) = get_json::<Details>(&format!("{SITE_API}/plugins/{public_id}"), &[]) else {
        return String::new();
    };
    let text = details
        .translated_descriptions
        .get("en-US")
        .or_else(|| details.translated_descriptions.values().next())
        .cloned()
        .unwrap_or_default();
    first_paragraph(&text)
}

/// The first paragraph of a Markdown text that is no heading.
fn first_paragraph(text: &str) -> String {
    text.split("\n\n")
        .map(str::trim)
        .find(|part| !part.is_empty() && !part.starts_with('#'))
        .unwrap_or_default()
        .replace('\n', " ")
}

/// Downloads `plugin` into `dir` (an instance's `plugins/`) and records where it came from.
pub fn install(dir: PathBuf, plugin: Plugin) -> Job<PathBuf> {
    Job::spawn(move |progress| {
        let file = plugin.file_name();
        let dest = dir.join(&file);
        super::download(
            &format!("{REST}/plugins/{}/download", plugin.public_id),
            &dest,
            None,
            progress,
        )?;
        Sources::add(&dir, &file, plugin.record())
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(dest)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_answer_is_read() {
        let plugins: Vec<Plugin> =
            serde_json::from_str(include_str!("fixtures/market_search.json")).unwrap();
        assert_eq!(plugins.len(), 2);
        assert_eq!(plugins[0].name, "PumpkinEssentials");
        assert_eq!(plugins[0].api_version.as_deref(), Some("0.1.0"));
        assert!(
            plugins[0]
                .preview_url
                .as_deref()
                .is_some_and(|u| u.ends_with(".webp"))
        );
        assert_eq!(plugins[0].file_name(), "PumpkinEssentials.wasm");
    }

    #[test]
    fn a_description_starts_at_its_first_paragraph() {
        assert_eq!(
            first_paragraph("# Title\n\nSays hello\nto all.\n\nMore"),
            "Says hello to all."
        );
        assert_eq!(
            first_paragraph("\n\nSays hello\nto all."),
            "Says hello to all."
        );
    }
}
