//! The MelonMC mod portal (`elbengeist.moe/melonmc`): its catalog of reviewed mods and their
//! zips. A zip is only installed with a valid minisign signature by the portal's own key whose
//! trusted comment names the mod, the version and the SHA-256 that came down.

use super::{Job, get_json};
use crate::content::sources::{Record, Site, Sources};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The website, for "Website" and a mod's page.
pub const SITE: &str = "https://elbengeist.moe/melonmc/mods.html";
/// A mod's own page, followed by its id.
const PAGE: &str = "https://elbengeist.moe/melonmc/mod.html?id=";
/// Where the portal's paths (`api/...`) start.
const BASE: &str = "https://elbengeist.moe/melonmc/";
/// The portal's key for mod zips (`api/mods/key`), not the CDN's release key.
pub const MODS_KEY: &str = "RWTMfm36QWs86q1yniesn934IMW4okf2PLc1M+a2SHyJYuHj2gEDN7jf";
/// The portal's categories as its catalog names them, with their text keys.
pub const CATEGORIES: [(&str, &str); 6] = [
    ("adventure", "browse.category.adventure"),
    ("decor", "browse.category.decor"),
    ("library", "browse.category.library"),
    ("tech", "browse.category.tech"),
    ("tools", "browse.category.tools"),
    ("world", "browse.category.world"),
];

/// A listed mod with its newest version, as the catalog gives it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Mod {
    pub id: String,
    pub name: String,
    /// The uploader's account.
    #[serde(default)]
    pub author: String,
    pub version: String,
    pub api: u32,
    #[serde(default)]
    pub side: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub downloads: u64,
    /// Of the zip, in bytes.
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Checked by a moderator; later versions go live unchecked.
    #[serde(default)]
    pub verified: bool,
    /// `data`, `wasm` or `native`.
    #[serde(default)]
    pub code: String,
    /// Relative to the portal, like every path it sends.
    #[serde(default)]
    pub icon: Option<String>,
    pub sha256: String,
    #[serde(default)]
    pub signature: Option<String>,
    pub download: String,
}

impl Mod {
    pub fn icon_url(&self) -> Option<String> {
        self.icon.as_deref().map(absolute)
    }

    pub fn page(&self) -> String {
        format!("{PAGE}{}", self.id)
    }

    /// The text keys for where it runs and what code it brings.
    pub fn kind_keys(&self) -> (&'static str, &'static str) {
        let side = match self.side.as_str() {
            "client" => "browse.side.client",
            "server" => "browse.side.server",
            _ => "browse.side.both",
        };
        let code = match self.code.as_str() {
            "native" => "browse.code.native",
            "wasm" => "browse.code.wasm",
            _ => "browse.code.data",
        };
        (side, code)
    }

    /// The file it is saved as in `mods/`.
    pub fn file_name(&self) -> String {
        format!("{}.zip", self.id)
    }

    fn matches(&self, text: &str, category: Option<&str>) -> bool {
        let text = text.to_lowercase();
        let found = text.is_empty()
            || [&self.name, &self.id, &self.description, &self.author]
                .into_iter()
                .chain(&self.tags)
                .any(|s| s.to_lowercase().contains(&text));
        found && category.is_none_or(|c| self.categories.iter().any(|own| own == c))
    }
}

/// A portal path (`api/...`) as a full address.
fn absolute(path: &str) -> String {
    if path.starts_with("https://") {
        path.to_owned()
    } else {
        format!("{BASE}{}", path.trim_start_matches('/'))
    }
}

#[derive(Deserialize)]
struct Catalog {
    mods: Vec<Mod>,
}

/// The listed mods matching `text` and `category`, most downloaded first. The catalog is
/// small, so it comes whole and is filtered here.
pub fn search(text: &str, category: Option<&str>) -> Result<Vec<Mod>, String> {
    let catalog: Catalog = get_json(&absolute("api/mods"), &[])?;
    let mut mods: Vec<Mod> = catalog
        .mods
        .into_iter()
        .filter(|m| m.matches(text.trim(), category))
        .collect();
    mods.sort_by(|a, b| {
        b.downloads
            .cmp(&a.downloads)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(mods)
}

/// What the portal's signature has to say about a zip, in its trusted comment.
fn trusted_comment(m: &Mod) -> String {
    format!("melon-mod {} {} sha256:{}", m.id, m.version, m.sha256)
}

/// Checks that `signature` signs `zip` with `key` and names exactly this mod, version and hash.
fn check_signature(key: &str, m: &Mod, zip: &[u8]) -> Result<(), String> {
    let text = m
        .signature
        .as_deref()
        .ok_or("the portal sent no signature")?;
    let key =
        minisign_verify::PublicKey::from_base64(key).map_err(|e| format!("portal key: {e}"))?;
    let signature =
        minisign_verify::Signature::decode(text).map_err(|e| format!("signature: {e}"))?;
    key.verify(zip, &signature, false)
        .map_err(|e| format!("signature: {e}"))?;
    if signature.trusted_comment() != trusted_comment(m) {
        return Err(format!(
            "the signature is for {}",
            signature.trusted_comment()
        ));
    }
    Ok(())
}

/// Downloads `m` into `dir` (an instance's `mods/`), checks hash and signature before it
/// counts as a mod, and records where it came from. `replace` is an older zip of the same mod,
/// removed once the new one is in place.
pub fn install(dir: PathBuf, m: Mod, replace: Option<PathBuf>) -> Job<PathBuf> {
    Job::spawn(move |progress| {
        // Not a `.zip` until checked, so the game never sees it half-done or unsigned.
        let unchecked = dir.join(format!(".{}.unchecked", m.id));
        super::download_sha256(&absolute(&m.download), &unchecked, &m.sha256, progress)?;
        let verified = std::fs::read(&unchecked)
            .map_err(|e| format!("{}: {e}", unchecked.display()))
            .and_then(|zip| check_signature(MODS_KEY, &m, &zip));
        if let Err(error) = verified {
            let _ = std::fs::remove_file(&unchecked);
            return Err(error);
        }
        let file = m.file_name();
        let dest = dir.join(&file);
        std::fs::rename(&unchecked, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        if let Some(old) = replace.filter(|old| *old != dest) {
            remove_old(&dir, &old);
        }
        let record = Record {
            site: Site::Melon,
            project: m.id.clone(),
            title: m.name.clone(),
            description: m.description.clone(),
            version: m.version.clone(),
            api: Some(format!("API {}", m.api)),
            icon_url: m.icon_url(),
            page: Some(m.page()),
        };
        Sources::add(&dir, &file, record).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(dest)
    })
}

/// Removes the zip an update replaced, and its record.
fn remove_old(dir: &Path, old: &Path) {
    if std::fs::remove_file(old).is_err() {
        return;
    }
    let name = old.file_name().unwrap_or_default().to_string_lossy();
    let mut sources = Sources::load(dir);
    if sources.files.remove(name.as_ref()).is_some() {
        let _ = sources.save(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<Mod> {
        serde_json::from_str::<Catalog>(include_str!("fixtures/melon_catalog.json"))
            .unwrap()
            .mods
    }

    #[test]
    fn the_catalog_is_read_and_searched() {
        let mods = catalog();
        assert_eq!(mods.len(), 2);
        let lanterns = &mods[0];
        assert_eq!(
            lanterns.icon_url().as_deref(),
            Some("https://elbengeist.moe/melonmc/api/mods/icons/d6bf")
        );
        assert_eq!(
            absolute(&lanterns.download),
            "https://elbengeist.moe/melonmc/api/mods/lanterns/download"
        );
        assert_eq!(
            lanterns.page(),
            "https://elbengeist.moe/melonmc/mod.html?id=lanterns"
        );
        assert_eq!(
            (lanterns.size, lanterns.kind_keys()),
            (472, ("browse.side.both", "browse.code.data"))
        );
        assert!(lanterns.matches("LIGHT", None) && lanterns.matches("", Some("decor")));
        assert!(!lanterns.matches("", Some("tech")) && !lanterns.matches("orchard", None));
    }

    #[test]
    fn only_a_signature_naming_this_mod_passes() {
        let pair = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
            .unwrap();
        let key = pair.pk.to_base64();
        let zip = b"zip bytes".to_vec();
        let mut m = catalog().remove(0);
        let sign = |comment: &str| {
            let sig = minisign::sign(
                None,
                &pair.sk,
                std::io::Cursor::new(&zip),
                Some(comment),
                None,
            )
            .unwrap();
            Some(sig.into_string())
        };
        m.signature = sign(&trusted_comment(&m));
        assert!(check_signature(&key, &m, &zip).is_ok());
        assert!(check_signature(&key, &m, b"other bytes").is_err());
        assert!(check_signature(MODS_KEY, &m, &zip).is_err(), "another key");
        // A real signature, but for another mod: a swapped catalog entry must not pass.
        m.signature = sign("melon-mod orchard 1.0.0 sha256:abc");
        assert!(
            check_signature(&key, &m, &zip)
                .unwrap_err()
                .contains("orchard")
        );
        m.signature = None;
        assert!(check_signature(&key, &m, &zip).is_err());
    }
}
