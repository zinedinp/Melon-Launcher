//! Java runtimes on this machine, for Java instances.

use super::instances::Instance;
use super::settings::Settings;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runtime {
    /// The `java` executable.
    pub path: PathBuf,
    /// `JAVA_VERSION` of the runtime's `release` file.
    pub version: Option<String>,
}

impl Runtime {
    /// The major version: 8 for `1.8.0_392`, 21 for `21.0.3`.
    pub fn major(&self) -> Option<u32> {
        self.version.as_deref().and_then(major_of)
    }

    /// "Java 21.0.3  C:\...\bin\java.exe"
    pub fn label(&self) -> String {
        match &self.version {
            Some(version) => format!("Java {version}  {}", self.path.display()),
            None => self.path.display().to_string(),
        }
    }
}

fn exe() -> &'static str {
    if cfg!(windows) { "java.exe" } else { "java" }
}

fn subdirs(dir: PathBuf) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}

/// Java homes in the places installers and other launchers put them: the system's, Prism's,
/// XMCL's, the Modrinth App's and the official launcher's.
fn candidate_homes() -> Vec<PathBuf> {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut homes = Vec::new();
    homes.extend(env("JAVA_HOME"));
    let mut roots = Vec::new();
    if cfg!(windows) {
        for base in ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(|n| env(n))
        {
            for vendor in [
                "Java",
                "Eclipse Adoptium",
                "Microsoft",
                "Zulu",
                "BellSoft",
                "Amazon Corretto",
            ] {
                roots.push(base.join(vendor));
            }
        }
        if let Some(appdata) = env("APPDATA") {
            roots.push(appdata.join("PrismLauncher").join("java"));
            roots.push(appdata.join(".minecraftx").join("jre"));
            roots.push(
                appdata
                    .join("ModrinthApp")
                    .join("meta")
                    .join("java_versions"),
            );
            roots.extend(mojang_runtimes(appdata.join(".minecraft").join("runtime")));
        }
        if let Some(local) = env("LOCALAPPDATA") {
            roots.extend(mojang_runtimes(
                local
                    .join("Packages")
                    .join("Microsoft.4297127D64EC6_8wekyb3d8bbwe")
                    .join("LocalCache")
                    .join("Local")
                    .join("runtime"),
            ));
        }
    } else if cfg!(target_os = "macos") {
        for jvm in subdirs("/Library/Java/JavaVirtualMachines".into()) {
            homes.push(jvm.join("Contents").join("Home"));
        }
    } else {
        roots.push("/usr/lib/jvm".into());
        if let Some(home) = env("HOME") {
            roots.push(home.join(".local/share/PrismLauncher/java"));
            // XMCL and the Modrinth App keep Mojang's runtimes, one folder each.
            roots.push(home.join(".minecraftx/jre"));
            roots.push(home.join(".local/share/ModrinthApp/meta/java_versions"));
            roots.extend(mojang_runtimes(home.join(".minecraft/runtime")));
        }
    }
    for root in roots {
        homes.extend(subdirs(root));
    }
    homes
}

/// Mojang's layout: `runtime/<component>/<platform>/<component>/bin/java`.
fn mojang_runtimes(runtime: PathBuf) -> Vec<PathBuf> {
    subdirs(runtime).into_iter().flat_map(subdirs).collect()
}

fn version_of(home: &Path) -> Option<String> {
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("JAVA_VERSION="))?;
    Some(line.trim().trim_matches('"').to_string())
}

/// Every Java runtime found, each once.
pub fn detect() -> Vec<Runtime> {
    let mut found: Vec<Runtime> = Vec::new();
    let mut add = |bin: PathBuf| {
        if !bin.is_file() {
            return;
        }
        let bin = std::fs::canonicalize(&bin)
            .map(strip_verbatim)
            .unwrap_or(bin);
        if found.iter().any(|r| r.path == bin) {
            return;
        }
        let version = bin.parent().and_then(Path::parent).and_then(version_of);
        found.push(Runtime { path: bin, version });
    };
    for home in candidate_homes() {
        add(home.join("bin").join(exe()));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            add(dir.join(exe()));
        }
    }
    found
}

/// `\\?\C:\...` as `C:\...`.
fn strip_verbatim(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(plain) if !plain.starts_with("UNC") => PathBuf::from(plain),
        _ => path,
    }
}

/// `java` from `JAVA_HOME`, else from `PATH`.
fn default_java() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let bin = PathBuf::from(home).join("bin").join(exe());
        if bin.is_file() {
            return Some(bin);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(exe()))
        .find(|p| p.is_file())
}

/// The major version of a `JAVA_VERSION`: `1.8.0_392` is 8, `21.0.3` is 21.
pub fn major_of(version: &str) -> Option<u32> {
    let mut parts = version.split(['.', '_', '-', '+']);
    match parts.next()?.parse().ok()? {
        1 => parts.next()?.parse().ok(),
        major => Some(major),
    }
}

/// The major version of the runtime whose `java` is `bin`, from its `release` file.
pub fn major_at(bin: &Path) -> Option<u32> {
    let home = bin.parent()?.parent()?;
    version_of(home).as_deref().and_then(major_of)
}

/// Where the runtime a Java instance starts with comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// The instance's or the launcher's own setting.
    Set(PathBuf),
    /// A runtime of the wanted major version: Mojang's fetched one or one installed here.
    Found(PathBuf),
    /// None of the wanted version: Mojang's has to be fetched.
    Missing,
}

/// The runtime a client asking for Java `major` starts with: the instance's own setting, the
/// launcher's when it is that version (or of unknown version), Mojang's runtime fetched
/// before, then one installed here of that version.
pub fn choose(
    settings: &Settings,
    instance: &Instance,
    major: u32,
    fetched: Option<PathBuf>,
    runtimes: &[Runtime],
) -> Choice {
    let file = |path: &Option<String>| path.as_deref().map(PathBuf::from).filter(|p| p.is_file());
    if let Some(own) = file(&instance.java_path) {
        return Choice::Set(own);
    }
    if let Some(set) = file(&settings.java_path)
        && major_at(&set).is_none_or(|m| m == major)
    {
        return Choice::Set(set);
    }
    fetched
        .or_else(|| {
            runtimes
                .iter()
                .find(|r| r.major() == Some(major))
                .map(|r| r.path.clone())
        })
        .map_or(Choice::Missing, Choice::Found)
}

/// The runtime an instance starts with when no matching one can be had: the launcher's, else
/// the newest installed that is not older than `major`, else the system's.
pub fn fallback(settings: &Settings, major: u32, runtimes: &[Runtime]) -> Option<PathBuf> {
    settings
        .java_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| {
            runtimes
                .iter()
                .filter(|r| r.major().is_some_and(|m| m >= major))
                .min_by_key(|r| r.major())
                .map(|r| r.path.clone())
        })
        .or_else(default_java)
}

/// The runtime an instance starts with: its own, the launcher's, then the system's.
pub fn resolve(settings: &Settings, instance: &Instance) -> Option<PathBuf> {
    [instance.java_path.as_deref(), settings.java_path.as_deref()]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .or_else(default_java)
}

/// JVM arguments for an instance: heap first, then the launcher's extra arguments.
pub fn jvm_args(settings: &Settings, instance: &Instance) -> Vec<String> {
    let extra: Vec<String> = settings
        .jvm_args
        .iter()
        .flat_map(|extra| extra.split_whitespace().map(String::from))
        .collect();
    let memory = instance.memory_mb.unwrap_or_else(|| settings.memory_mb());
    // A heap in the launcher's own arguments is the user's: one -Xmx only.
    let mut args = if extra.iter().any(|a| a.starts_with("-Xmx")) {
        Vec::new()
    } else {
        vec![format!("-Xmx{memory}M")]
    };
    args.extend(extra);
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn majors_read_both_numberings() {
        assert_eq!(major_of("1.8.0_392"), Some(8));
        assert_eq!(major_of("21.0.3"), Some(21));
        assert_eq!(major_of("25"), Some(25));
        assert_eq!(major_of("17-ea"), Some(17));
        assert_eq!(major_of("x"), None);
    }

    #[test]
    fn the_wanted_major_is_picked() {
        let dir = crate::store::scratch("java-choose");
        let java = |name: &str, version: &str| {
            let home = dir.join(name);
            std::fs::create_dir_all(home.join("bin")).unwrap();
            std::fs::write(home.join("release"), format!("JAVA_VERSION=\"{version}\"")).unwrap();
            let bin = home.join("bin").join(exe());
            std::fs::write(&bin, "").unwrap();
            Runtime {
                path: bin,
                version: Some(version.into()),
            }
        };
        let (old, new) = (java("21", "21.0.3"), java("25", "25.0.1"));
        let runtimes = [old.clone(), new.clone()];
        let mut settings = Settings::default();
        let instance = crate::store::instances::tests_instance(&dir);
        assert_eq!(
            choose(&settings, &instance, 25, None, &runtimes),
            Choice::Found(new.path.clone())
        );
        assert_eq!(
            choose(&settings, &instance, 17, None, &runtimes),
            Choice::Missing
        );
        let fetched = dir.join("fetched");
        assert_eq!(
            choose(&settings, &instance, 25, Some(fetched.clone()), &runtimes),
            Choice::Found(fetched)
        );
        // The launcher's runtime of another version yields to one of the wanted version.
        settings.java_path = Some(old.path.to_string_lossy().into_owned());
        assert_eq!(
            choose(&settings, &instance, 25, None, &runtimes),
            Choice::Found(new.path.clone())
        );
        assert_eq!(
            choose(&settings, &instance, 21, None, &runtimes),
            Choice::Set(old.path.clone())
        );
        assert_eq!(
            fallback(&Settings::default(), 17, &runtimes),
            Some(old.path.clone())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_heap_in_the_extra_arguments_wins() {
        let dir = crate::store::scratch("java-heap");
        let instance = crate::store::instances::tests_instance(&dir);
        let mut settings = Settings {
            jvm_args: Some("-XX:+UseG1GC".into()),
            ..Settings::default()
        };
        let args = jvm_args(&settings, &instance);
        assert!(args[0].starts_with("-Xmx"));
        settings.jvm_args = Some("-Xmx6G -XX:+UseG1GC".into());
        let args = jvm_args(&settings, &instance);
        assert_eq!(args.iter().filter(|a| a.starts_with("-Xmx")).count(), 1);
        assert!(args.contains(&"-Xmx6G".to_owned()));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What this machine has, for a look by hand.
    #[test]
    #[ignore = "lists the runtimes installed here"]
    fn list_the_runtimes_here() {
        for runtime in detect() {
            eprintln!("{:?}  {}", runtime.major(), runtime.path.display());
        }
    }
}
