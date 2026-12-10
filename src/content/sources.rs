//! Where downloaded mods, plugins and shader packs came from, kept next to them in
//! `.melon-sources.json`: what the files themselves don't say (title, description, icon).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const FILE: &str = ".melon-sources.json";

/// The site a file was downloaded from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Site {
    /// The MelonMC mod portal.
    Melon,
    Pumpkin,
    Modrinth,
}

impl Site {
    /// Its name as shown.
    pub fn label(self) -> &'static str {
        match self {
            Site::Melon => "MelonMC",
            Site::Pumpkin => "Pumpkin Market",
            Site::Modrinth => "Modrinth",
        }
    }
}

/// One downloaded file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub site: Site,
    /// The project's id on the site.
    pub project: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub api: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub page: Option<String>,
}

/// A folder's records, by file name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sources {
    #[serde(default)]
    pub files: BTreeMap<String, Record>,
}

impl Sources {
    pub fn load(dir: &Path) -> Self {
        melon_base::json_file::load(&dir.join(FILE)).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        melon_base::json_file::save(&dir.join(FILE), self)
    }

    /// Records `file` in `dir`'s list.
    pub fn add(dir: &Path, file: &str, record: Record) -> std::io::Result<()> {
        let mut sources = Self::load(dir);
        sources.files.insert(file.to_owned(), record);
        sources.save(dir)
    }

    /// Drops `file` from `dir`'s list, when it is there.
    pub fn forget(dir: &Path, file: &str) -> std::io::Result<()> {
        let mut sources = Self::load(dir);
        if sources.files.remove(file).is_none() {
            return Ok(());
        }
        sources.save(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_are_kept_by_file() {
        let dir = crate::store::scratch("sources");
        let record = Record {
            site: Site::Modrinth,
            project: "HVnmMxH1".into(),
            title: "Complementary".into(),
            description: "Shaders".into(),
            version: "r5.10.1".into(),
            api: None,
            icon_url: None,
            page: None,
        };
        Sources::add(&dir, "Complementary.zip", record.clone()).unwrap();
        let sources = Sources::load(&dir);
        assert_eq!(sources.files.get("Complementary.zip"), Some(&record));
        let _ = std::fs::remove_dir_all(dir);
    }
}
