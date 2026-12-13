//! Which Minecraft version's assets each Melon build reads, and which of them are prepared.
//! Every version has its own folder under the assets base (`<base>/26.3`, `<base>/26.4`): a
//! build reads only its own version's tree, never another version's in its place.

use crate::catalog;
use crate::play::Client;
use melon_base::home;
use std::path::Path;

/// The Minecraft release a Melon client reads the assets of: a published build's, by its build
/// metadata (`0.15.0+mc26.3`); a local binary is built from the source this launcher is, so it
/// reads `melon_base::home::VERSION`'s, as does a build that names no Minecraft version.
pub fn minecraft_of(client: &Client) -> &str {
    match client {
        Client::Version(build) => catalog::minecraft_of(build).unwrap_or(home::VERSION),
        Client::Local => home::VERSION,
    }
}

/// The releases with a prepared tree under the assets base `base`, newest first.
pub fn prepared_releases(base: &Path) -> Vec<String> {
    let mut releases: Vec<String> = std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| home::release_folder(name).is_some())
        .filter(|name| home::is_prepared_at(&home::version_assets(base, name)))
        .collect();
    releases.sort_by(|a, b| catalog::compare_versions(b, a));
    releases
}

/// Why a version's assets are wanted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A Melon build reads them: installed, chosen for an instance, or the newest published.
    Build(String),
    /// The local Melon client (a source build) reads them.
    LocalBuild,
    /// Its client jar is on this computer (another launcher's, or beside Melon).
    FoundHere,
}

/// A Minecraft version whose assets can be prepared, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    /// Each reason once, in the order they came.
    pub reasons: Vec<Reason>,
}

/// The versions newer than the newest one `prepared`, newest first, each with why it is
/// `wanted`. Nothing prepared: every wanted version. Versions are releases only (`26.4`).
pub fn newer_offers(
    prepared: &[String],
    wanted: impl IntoIterator<Item = (String, Reason)>,
) -> Vec<Offer> {
    let newest = prepared
        .iter()
        .max_by(|a, b| catalog::compare_versions(a, b));
    let mut offers: Vec<Offer> = Vec::new();
    for (version, reason) in wanted {
        let newer = newest.is_none_or(|newest| {
            catalog::compare_versions(&version, newest) == std::cmp::Ordering::Greater
        });
        if !newer || home::release_folder(&version).is_none() || prepared.contains(&version) {
            continue;
        }
        match offers.iter_mut().find(|offer| offer.version == version) {
            Some(offer) if !offer.reasons.contains(&reason) => offer.reasons.push(reason),
            Some(_) => {}
            None => offers.push(Offer {
                version,
                reasons: vec![reason],
            }),
        }
    }
    offers.sort_by(|a, b| catalog::compare_versions(&b.version, &a.version));
    offers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(name: &str) -> (String, Reason) {
        let client = Client::Version(name.into());
        (minecraft_of(&client).to_owned(), Reason::Build(name.into()))
    }

    fn found(version: &str) -> (String, Reason) {
        (version.into(), Reason::FoundHere)
    }

    fn versions(offers: &[Offer]) -> Vec<&str> {
        offers.iter().map(|o| o.version.as_str()).collect()
    }

    #[test]
    fn each_build_reads_its_own_version() {
        assert_eq!(
            minecraft_of(&Client::Version("0.15.0+mc26.3".into())),
            "26.3"
        );
        assert_eq!(
            minecraft_of(&Client::Version("0.16.0+mc26.4".into())),
            "26.4"
        );
        assert_eq!(minecraft_of(&Client::Local), home::VERSION);
        assert_eq!(
            minecraft_of(&Client::Version("0.7.5".into())),
            home::VERSION
        );
    }

    #[test]
    fn a_newer_build_than_the_prepared_assets_is_offered() {
        let prepared = ["26.3".to_string()];
        let offers = newer_offers(
            &prepared,
            [
                build("0.15.0+mc26.3"),
                build("0.16.0+mc26.4"),
                build("0.16.1+mc26.4"),
            ],
        );
        assert_eq!(versions(&offers), ["26.4"]);
        assert_eq!(
            offers[0].reasons,
            [
                Reason::Build("0.16.0+mc26.4".into()),
                Reason::Build("0.16.1+mc26.4".into())
            ]
        );
        // Everything prepared: nothing to say.
        let both = ["26.4".to_string(), "26.3".to_string()];
        assert!(newer_offers(&both, [build("0.16.0+mc26.4")]).is_empty());
        // An older build's version is Play's business, not news.
        let newest = ["26.4".to_string()];
        assert!(newer_offers(&newest, [build("0.15.0+mc26.3")]).is_empty());
        // The local source build reads this launcher's version, newer than 26.3.
        let offers = newer_offers(&prepared, [(home::VERSION.into(), Reason::LocalBuild)]);
        assert_eq!(versions(&offers), [home::VERSION]);
        assert_eq!(offers[0].reasons, [Reason::LocalBuild]);
    }

    #[test]
    fn a_newer_client_found_here_is_offered() {
        let prepared = ["26.3".to_string()];
        let offers = newer_offers(&prepared, [found("26.4")]);
        assert_eq!(versions(&offers), ["26.4"]);
        assert_eq!(offers[0].reasons, [Reason::FoundHere]);
        assert!(newer_offers(&prepared, [found("26.3")]).is_empty(), "same");
        assert!(newer_offers(&prepared, [found("26.2")]).is_empty(), "older");
        assert!(
            newer_offers(&prepared, [found("26w14a")]).is_empty(),
            "a snapshot is no release"
        );
        // `26.10` is newer than `26.4`; both reasons for one version are kept together.
        let offers = newer_offers(
            &prepared,
            [found("26.4"), found("26.10"), build("0.17.0+mc26.4")],
        );
        assert_eq!(versions(&offers), ["26.10", "26.4"]);
        assert_eq!(
            offers[1].reasons,
            [Reason::FoundHere, Reason::Build("0.17.0+mc26.4".into())]
        );
        assert_eq!(
            newer_offers(&prepared, [found("26.4"), found("26.4")])[0].reasons,
            [Reason::FoundHere]
        );
    }

    #[test]
    fn with_nothing_prepared_every_version_is_offered() {
        let offers = newer_offers(&[], [found("26.3"), build("0.16.0+mc26.4")]);
        assert_eq!(versions(&offers), ["26.4", "26.3"]);
    }

    #[test]
    fn only_prepared_release_folders_count() {
        let base = crate::store::scratch("prepared-releases");
        let prepare = |name: &str| {
            let dir = base.join(name);
            std::fs::create_dir_all(dir.join("minecraft/textures")).unwrap();
            std::fs::create_dir_all(dir.join("minecraft/lang")).unwrap();
            std::fs::write(dir.join("minecraft/lang/en_us.json"), "{}").unwrap();
            std::fs::write(home::prepared_marker(&dir), "{}").unwrap();
        };
        prepare("26.3");
        prepare("26.10");
        prepare("mine");
        std::fs::create_dir_all(base.join("26.4/minecraft")).unwrap();
        assert_eq!(prepared_releases(&base), ["26.10", "26.3"]);
        assert!(prepared_releases(&base.join("absent")).is_empty());
        let _ = std::fs::remove_dir_all(base);
    }
}
