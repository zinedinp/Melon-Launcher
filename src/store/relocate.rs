//! Moving a part of the data folder (the settings, the instances, the assets) to a folder
//! the user picks. A failed move leaves everything where it was.

use super::settings::Settings;
use super::{instances, shared};
use melon_base::folders::{Folders, SETTINGS_FILES};
use melon_base::home;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A part of the data folder with a folder of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// `launcher.json`, the accounts and the instances' list.
    Settings,
    /// The instances' game folders.
    Instances,
    /// The extracted assets, one folder per Minecraft version.
    Assets,
}

impl Part {
    /// Where the part is now.
    pub fn dir(self, main: &Path, settings: &Settings) -> PathBuf {
        match self {
            Self::Settings => Folders::load(main).settings(main),
            Self::Instances => Folders::load(main).instances(main),
            Self::Assets => settings.assets_dir(main),
        }
    }
}

/// Why a part stayed where it was.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The picked folder is the part's folder already.
    Same,
    /// The picked folder is inside the part's folder.
    Inside,
    /// Instances and assets only go into an empty folder: everything in theirs is one of them.
    NotEmpty,
    /// The picked folder has a settings file of this name.
    Taken(String),
    Io(String),
}

/// One entry brought to the new folder: from, to, and whether it was copied, not renamed.
type Moved = (PathBuf, PathBuf, bool);

/// `path` without links and `..`, or as it is while it does not exist.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn names_in(dir: &Path) -> std::io::Result<Vec<OsString>> {
    match std::fs::read_dir(dir) {
        Ok(entries) => entries.map(|e| e.map(|e| e.file_name())).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Copies a file or a folder with everything in it. A link is made again, not followed: an
/// instance's links into its shared folder stay links.
fn copy_entry(from: &Path, to: &Path) -> std::io::Result<()> {
    if shared::is_link(from) {
        #[cfg(windows)]
        return junction::create(junction::get_target(from)?, to);
        #[cfg(unix)]
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
        #[cfg(not(any(windows, unix)))]
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for name in names_in(from)? {
            copy_entry(&from.join(&name), &to.join(&name))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

fn remove_entry(path: &Path) -> std::io::Result<()> {
    if path.is_dir() && !shared::is_link(path) {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
    }
}

/// Puts back what a failed move already brought over.
fn undo(moved: &[Moved]) {
    for (from, to, copied) in moved.iter().rev() {
        let back = if *copied {
            remove_entry(to)
        } else {
            std::fs::rename(to, from)
        };
        if let Err(e) = back {
            eprintln!("{} not put back: {e}", to.display());
        }
    }
}

/// Remembers the part's new folder; the default folder is remembered as none.
fn remember(main: &Path, part: Part, to: &Path) -> std::io::Result<()> {
    let own = |default: PathBuf| (to != default).then(|| to.to_path_buf());
    match part {
        Part::Settings => {
            let mut folders = Folders::load(main);
            folders.settings = own(main.to_path_buf());
            folders.save(main)
        }
        Part::Instances => {
            let mut folders = Folders::load(main);
            folders.instances = own(Folders::default().instances(main));
            folders.save(main)
        }
        Part::Assets => {
            let mut settings = Settings::load(main);
            settings.assets_dir = own(home::default_assets_dir()).map(|p| p.display().to_string());
            settings.try_save(main)
        }
    }
}

/// Moves `part` of the data folder `main` into the folder `to` and remembers it there.
/// Renames where the disk allows it, else copies and then removes the old files.
pub fn relocate(main: &Path, part: Part, to: &Path) -> Result<(), Refused> {
    let io = |e: std::io::Error| Refused::Io(e.to_string());
    let from = part.dir(main, &Settings::load(main));
    std::fs::create_dir_all(to).map_err(io)?;
    let (from_real, to_real) = (real(&from), real(to));
    if from_real == to_real {
        return Err(Refused::Same);
    }
    let names: Vec<OsString> = match part {
        Part::Settings => SETTINGS_FILES
            .iter()
            .filter(|name| from.join(name).exists())
            .map(OsString::from)
            .collect(),
        Part::Instances | Part::Assets => {
            if to_real.starts_with(&from_real) {
                return Err(Refused::Inside);
            }
            if !names_in(to).map_err(io)?.is_empty() {
                return Err(Refused::NotEmpty);
            }
            names_in(&from).map_err(io)?
        }
    };
    if let Some(name) = names.iter().find(|name| to.join(name).exists()) {
        return Err(Refused::Taken(name.to_string_lossy().into_owned()));
    }

    let mut moved: Vec<Moved> = Vec::with_capacity(names.len());
    for name in &names {
        let (source, dest) = (from.join(name), to.join(name));
        let copied = match std::fs::rename(&source, &dest) {
            Ok(()) => Ok(false),
            // Another disk: copy now, remove the old one once everything is over.
            Err(_) => copy_entry(&source, &dest).map(|()| true),
        };
        match copied {
            Ok(copied) => moved.push((source, dest, copied)),
            Err(e) => {
                if dest.exists()
                    && let Err(e) = remove_entry(&dest)
                {
                    eprintln!("{} not removed: {e}", dest.display());
                }
                undo(&moved);
                return Err(Refused::Io(format!("{}: {e}", source.display())));
            }
        }
    }
    if let Err(e) = remember(main, part, to) {
        undo(&moved);
        return Err(io(e));
    }
    for (source, _, copied) in &moved {
        if *copied && let Err(e) = remove_entry(source) {
            eprintln!("{} not removed: {e}", source.display());
        }
    }
    if part != Part::Settings {
        // The emptied folder goes; one that still holds something stays.
        let _ = std::fs::remove_dir(&from);
    }
    if part == Part::Instances {
        instances::relink_all(main);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::scratch;

    #[test]
    fn instances_move_into_an_empty_folder_and_are_found_there() {
        let main = scratch("relocate-instances");
        instances::init(&main);
        let world = instances::dir(&main, instances::MELON).join("saves/world.dat");
        std::fs::write(&world, "w").unwrap();
        let to = main.join("elsewhere");

        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("other.txt"), "x").unwrap();
        assert_eq!(
            relocate(&main, Part::Instances, &to),
            Err(Refused::NotEmpty)
        );
        assert!(world.is_file(), "a refused move leaves everything");
        std::fs::remove_file(to.join("other.txt")).unwrap();

        assert_eq!(relocate(&main, Part::Instances, &to), Ok(()));
        assert!(!main.join("instances").exists());
        assert_eq!(instances::dir(&main, instances::MELON), to.join("melon"));
        assert!(to.join("melon/saves/world.dat").is_file());
        assert_eq!(instances::list(&main).len(), 1);
        assert_eq!(relocate(&main, Part::Instances, &to), Err(Refused::Same));
        assert_eq!(
            relocate(&main, Part::Instances, &to.join("melon/saves/in")),
            Err(Refused::Inside)
        );

        // Back to where they are by default: nothing is remembered any more.
        assert_eq!(
            relocate(&main, Part::Instances, &main.join("instances")),
            Ok(())
        );
        assert_eq!(Folders::load(&main), Folders::default());
        assert!(world.is_file());
        std::fs::remove_dir_all(main).unwrap();
    }

    #[test]
    fn settings_move_as_their_files_and_never_over_others() {
        let main = scratch("relocate-settings");
        instances::init(&main);
        let settings = Settings {
            keep_open: true,
            ..Settings::default()
        };
        settings.save(&main);
        std::fs::create_dir_all(main.join("cache")).unwrap();
        let to = main.join("config");

        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("launcher.json"), "{}").unwrap();
        assert_eq!(
            relocate(&main, Part::Settings, &to),
            Err(Refused::Taken("launcher.json".into()))
        );
        assert!(main.join("launcher.json").is_file());
        std::fs::remove_file(to.join("launcher.json")).unwrap();

        assert_eq!(relocate(&main, Part::Settings, &to), Ok(()));
        assert!(to.join("launcher.json").is_file());
        assert!(to.join("instances.json").is_file());
        assert!(!main.join("launcher.json").exists());
        assert!(main.join("cache").is_dir(), "only the settings' files move");
        assert!(Settings::load(&main).keep_open);
        assert_eq!(instances::list(&main).len(), 1);
        std::fs::remove_dir_all(main).unwrap();
    }

    #[test]
    fn assets_move_and_the_settings_name_their_folder() {
        let main = scratch("relocate-assets");
        let base = main.join("assets");
        let settings = Settings {
            assets_dir: Some(base.display().to_string()),
            ..Settings::default()
        };
        settings.save(&main);
        std::fs::create_dir_all(base.join("26.4.1/minecraft")).unwrap();
        std::fs::write(base.join("26.4.1/minecraft/a.png"), "a").unwrap();
        let to = main.join("moved");

        assert_eq!(relocate(&main, Part::Assets, &to), Ok(()));
        assert!(to.join("26.4.1/minecraft/a.png").is_file());
        assert!(!base.exists());
        assert_eq!(Settings::load(&main).assets_dir(&main), to);
        std::fs::remove_dir_all(main).unwrap();
    }

    #[test]
    fn a_copied_folder_keeps_its_links_as_links() {
        let main = scratch("relocate-copy");
        let (from, to) = (main.join("from"), main.join("to"));
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::create_dir_all(main.join("target")).unwrap();
        std::fs::write(main.join("target/big.bin"), "b").unwrap();
        std::fs::write(from.join("sub/file.txt"), "f").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(main.join("target"), from.join("link")).unwrap();
        copy_entry(&from, &to).unwrap();
        assert_eq!(
            std::fs::read_to_string(to.join("sub/file.txt")).unwrap(),
            "f"
        );
        #[cfg(unix)]
        assert!(shared::is_link(&to.join("link")));
        remove_entry(&to).unwrap();
        assert!(
            main.join("target/big.bin").is_file(),
            "a link's target stays"
        );
        std::fs::remove_dir_all(main).unwrap();
    }
}
