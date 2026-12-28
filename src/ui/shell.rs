//! The launcher window: the quick bar on top, instances on the left, the selected instance on
//! the right, and the account and settings menus over them.

use super::asked::{Asked, Known};
use super::content::ContentMenu;
use super::heads::Heads;
use super::kit::Rect;
use super::kit::TextField;
use super::kit::icons;
use super::kit::theme;
use super::kit::{self, BUTTON_H, Btn, Cx, GAP, Scroll};
use super::login::Outcome;
use super::picker::{Pick, Picker};
use super::provider_login::{self, ProviderDialog};
use super::rust_guide::RustCheck;
use super::settings_menu::SettingsMenu;
use super::textures::Textures;
use super::welcome::Welcome;
use crate::assets;
use crate::catalog;
use crate::cdn;
use crate::java_play;
use crate::loaders::{self, Loader, Release};
use crate::play::{self, Facts, Install, PlayState};
use crate::self_update;
use crate::store::instances::{self, Engine, Instance};
use crate::store::settings::Settings;
use crate::store::{java, shared};
use melon_base::auth::accounts::{Account, Accounts};
use melon_base::prepare::Found;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub const TOPBAR_H: f32 = 36.0;
pub const PAD: f32 = 6.0;
const PLAY_W: f32 = 112.0;
/// The program's icon at the left end of the quick bar.
const LOGO: f32 = 24.0;
const ACCOUNT_W: f32 = 172.0;
/// The selected instance's column on the right.
const PANEL_W: f32 = 264.0;
/// How long a second click confirms a delete.
const CONFIRM: Duration = Duration::from_secs(3);
/// How long a notice stays in the quick bar.
const NOTICE: Duration = Duration::from_secs(8);
/// How often what is on disk is looked at again.
const RECHECK: Duration = Duration::from_secs(2);
const RELEASES_URL: &str = "https://github.com/zinedinp/Melon-Launcher/releases";

/// What starting the game needs to know.
pub struct PlayRequest {
    pub instance: String,
    /// A server to join straight away.
    pub join: Option<String>,
    /// The account playing, to count its play time.
    pub account_key: Option<String>,
}

pub enum Action {
    Play(PlayRequest),
    /// End the running game.
    Stop,
    /// Fetch assets and/or a client; `Found` is a jar the user chose for the assets.
    Install(Install, Option<Found>),
    /// Put launcher `version` in place of this one and restart into it.
    UpdateLauncher(String),
    /// Start the Microsoft device-code login.
    SignIn,
    LanguageChanged,
}

/// What the launcher's loop tells the window each frame.
pub struct Status<'a> {
    /// A login, download or mod build is in flight.
    pub busy: bool,
    /// The instance whose game is running.
    pub running: Option<&'a str>,
    /// The selected account's session is being checked.
    pub restoring: bool,
    /// The CDN was asked for the release list in this run.
    pub catalog_checked: bool,
    pub heads: &'a Heads,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Main,
    Accounts,
    Settings,
    /// The selected instance's mods, plugins and shader packs.
    Content,
}

/// What the launcher knows of a Microsoft account's saved session.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Session {
    Checking,
    Valid,
    Expired,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    NewInstance,
    RenameInstance,
    CopyInstance,
    GroupInstance,
    NewGroup,
    RenameGroup,
    AddOffline,
    RenameOffline,
    NewShared,
    RenameShared,
}

/// The dialog that asks for a name.
pub struct Prompt {
    purpose: Purpose,
    edit: TextField,
    error: bool,
    /// A new instance for Java Edition.
    java: bool,
    /// The group a new instance goes into.
    group: String,
    /// The shared folder being renamed.
    subject: String,
}

/// What is on disk for the selected instance, looked at every [`RECHECK`].
#[derive(Default)]
pub struct Disk {
    pub installed: Vec<String>,
    pub local_binary: bool,
    /// The Minecraft release whose assets the selected instance's build reads
    /// ([`play::minecraft`]); `melon_base::home::VERSION` for a Java instance or none.
    pub minecraft: String,
    /// That release's tree is prepared.
    pub assets_ready: bool,
    /// Every sound and panorama is there (`prepare::is_complete`): a
    /// download that stopped half way leaves the game mostly silent.
    pub assets_complete: bool,
    pub java_jar: bool,
    pub java_runtime: bool,
    pub last_server: Option<String>,
    /// The shared folders, `global` first.
    pub shared: Vec<String>,
    /// What Play would be for each Melon instance, for the tiles' badges.
    pub states: HashMap<String, PlayState>,
    /// Minecraft versions newer than the newest prepared one that a build reads or whose jar is
    /// here, newest first: the warning beside the settings button.
    pub offers: Vec<assets::Offer>,
}

pub struct Shell {
    pub home: PathBuf,
    pub settings: Settings,
    pub instances: Vec<Instance>,
    pub accounts: Accounts,
    pub sessions: HashMap<String, Session>,
    pub page: Page,
    pub disk: Disk,
    checked_at: Instant,
    pub prompt: Option<Prompt>,
    confirm: Option<(String, Instant)>,
    notice: Option<(String, Instant)>,
    pub copied_at: Option<Instant>,
    pub grid_scroll: Scroll,
    /// An instance tile held down, and dragged once the pointer moved.
    pub grid_drag: Option<super::instance_grid::Drag>,
    pub side_scroll: Scroll,
    pub content: ContentMenu,
    pub textures: Textures,
    pub settings_menu: SettingsMenu,
    pub account_scroll: Scroll,
    /// Java runtimes found on this machine; looked for when first needed.
    javas: Option<Vec<java::Runtime>>,
    /// The first-run setup, shown instead of the instances until it is done or skipped.
    pub welcome: Option<Welcome>,
    /// Signing in with a service other than Microsoft.
    pub provider_dialog: Option<ProviderDialog>,
    /// The Rust toolchain source-code mods are built with.
    pub rust: RustCheck,
    /// The Rust install guide is open.
    pub rust_guide: bool,
    /// The native file dialog, open on its own thread.
    pub picker: Picker,
    /// The settings, instances or assets being moved to another folder.
    pub(super) moving: Option<super::move_folder::Moving>,
    /// The Minecraft releases whose client jar is on this computer
    /// ([`melon_base::prepare::local_releases`]), newest first.
    local_releases: Vec<String>,
    /// The search for them, on its own thread.
    local_rx: Option<Receiver<Vec<String>>>,
    /// Mojang's releases, newest first: a Java instance may pick any, the client is fetched
    /// on Play. Empty while offline.
    pub mojang_releases: Vec<String>,
    mojang_rx: Option<Receiver<Vec<String>>>,
    /// Each loader's versions per Minecraft version, newest first; none when it doesn't run
    /// that version.
    loader_releases: Asked<(Loader, String), Vec<Release>>,
    /// The Minecraft versions each loader runs.
    loader_games: Asked<Loader, Vec<String>>,
}

/// What a line in the quick bar opens when clicked.
#[derive(Clone, Copy)]
enum Link {
    RustGuide,
    UpdateLauncher,
}

/// A line in the quick bar.
struct InfoLine {
    text: String,
    color: theme::Color,
    link: Option<Link>,
    tip: Option<String>,
}

impl InfoLine {
    fn new(text: String, color: theme::Color) -> Self {
        Self {
            text,
            color,
            link: None,
            tip: None,
        }
    }

    fn link(mut self, link: Link) -> Self {
        self.link = Some(link);
        self
    }

    fn tip(mut self, tip: String) -> Self {
        self.tip = Some(tip);
        self
    }
}

/// Updates the launcher in place; a build from source opens the releases page instead.
pub(super) fn update_launcher(out: &mut Vec<Action>) {
    match catalog::launcher_update() {
        Some(version) if self_update::binary().is_some() => {
            out.push(Action::UpdateLauncher(version))
        }
        _ => melon_base::platform::open_url(RELEASES_URL),
    }
}

/// The newest launcher: an update to click, or that this one is it.
fn launcher_line(cx: &Cx) -> InfoLine {
    let installed = env!("CARGO_PKG_VERSION");
    if let Some(version) = catalog::launcher_update() {
        let tip = if self_update::binary().is_some() {
            cx.tf("info.launcher_update_tip", &[installed])
        } else {
            cx.t("info.launcher_source_tip").to_owned()
        };
        let line = InfoLine::new(
            cx.tf("info.launcher_update_now", &[&version]),
            theme::ACCENT,
        );
        return line.link(Link::UpdateLauncher).tip(tip);
    }
    let key = match catalog::latest_launcher() {
        Some(latest) if latest == installed => "info.launcher_latest",
        _ => "info.version",
    };
    InfoLine::new(cx.tf(key, &[installed]), theme::DIM)
}

impl Shell {
    pub fn new(home: &Path) -> Self {
        let folders = melon_base::folders::Folders::load(home);
        let fresh = !folders.instances(home).exists()
            && !folders.settings(home).join("launcher.json").exists();
        instances::init(home);
        if shared::ensure(home) {
            instances::relink_all(home);
        }
        let mut settings = Settings::load(home);
        settings.welcome |= fresh;
        let welcome = settings.welcome.then(Welcome::new);
        let mut shell = Self {
            home: home.to_path_buf(),
            settings_menu: SettingsMenu::new(home, &settings),
            settings,
            instances: Vec::new(),
            accounts: Accounts::load(home),
            sessions: HashMap::new(),
            page: Page::Main,
            disk: Disk::default(),
            checked_at: Instant::now(),
            prompt: None,
            confirm: None,
            notice: None,
            copied_at: None,
            grid_scroll: Scroll::default(),
            grid_drag: None,
            side_scroll: Scroll::default(),
            content: ContentMenu::new(home),
            textures: Textures::default(),
            account_scroll: Scroll::default(),
            javas: None,
            welcome,
            provider_dialog: None,
            rust: RustCheck::default(),
            rust_guide: false,
            picker: Picker::default(),
            moving: None,
            local_releases: Vec::new(),
            local_rx: None,
            mojang_releases: Vec::new(),
            mojang_rx: None,
            loader_releases: Asked::default(),
            loader_games: Asked::default(),
        };
        shell.scan_local();
        shell.list_mojang_releases();
        shell.reload();
        shell
    }

    /// Looks for Minecraft clients on this computer again, off the window's thread: at the
    /// start, and after a download (which may have fetched one).
    pub fn scan_local(&mut self) {
        let (tx, rx) = mpsc::channel();
        let home = self.home.clone();
        let spawned = std::thread::Builder::new()
            .name("local-releases".to_owned())
            .spawn(move || {
                let _ = tx.send(melon_base::prepare::local_releases(&home));
            });
        match spawned {
            Ok(_) => self.local_rx = Some(rx),
            Err(e) => melon_base::warn!("no thread to look for Minecraft clients: {e}"),
        }
    }

    /// Asks Mojang for its releases, off the window's thread.
    fn list_mojang_releases(&mut self) {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("mojang-releases".to_owned())
            .spawn(move || {
                let releases = java_play::mojang_versions()
                    .map(|all| {
                        all.into_iter()
                            .filter(|v| v.release)
                            .map(|v| v.id)
                            .collect()
                    })
                    .unwrap_or_default();
                let _ = tx.send(releases);
            });
        if spawned.is_ok() {
            self.mojang_rx = Some(rx);
        }
    }

    /// `loader`'s versions for `minecraft`, newest first; asked for the first time they are
    /// wanted.
    pub(super) fn loader_releases(
        &mut self,
        loader: Loader,
        minecraft: &str,
    ) -> Known<Vec<Release>> {
        self.loader_releases
            .get((loader, minecraft.to_owned()), |(loader, minecraft)| {
                loaders::versions(*loader, minecraft)
            })
    }

    /// The Minecraft versions `loader` runs, asked for the first time they are wanted.
    pub(super) fn loader_games(&mut self, loader: Loader) -> Known<Vec<String>> {
        self.loader_games
            .get(loader, |loader| loaders::games(*loader))
    }

    /// Whether `loader` runs `minecraft`; while that is not known (offline, say), it may.
    pub(super) fn loader_runs(&mut self, loader: Loader, minecraft: &str) -> bool {
        match self.loader_games(loader) {
            Known::Got(games) => games.iter().any(|g| g == minecraft),
            Known::Asking | Known::Failed => true,
        }
    }

    /// The loaders a Java instance of `minecraft` can pick: those that run it.
    pub(super) fn offered_loaders(&mut self, minecraft: &str) -> Vec<Loader> {
        Loader::ALL
            .into_iter()
            .filter(|l| self.loader_runs(*l, minecraft))
            .collect()
    }

    /// The Minecraft versions a Java instance with `loader` can be set to: with a mod loader,
    /// only those it runs.
    pub(super) fn java_versions_for(&mut self, loader: Option<Loader>) -> Vec<String> {
        let mut versions = self.java_versions();
        if let Some(loader) = loader
            && let Known::Got(games) = self.loader_games(loader)
        {
            versions.retain(|v| games.contains(v));
        }
        versions
    }

    /// Seeds the loaders' answers, as if their servers had given them.
    #[cfg(test)]
    pub(super) fn answer_loader_games(&mut self, loader: Loader, games: &[&str]) {
        let games = games.iter().map(|g| (*g).to_owned()).collect();
        self.loader_games.answer(loader, games);
    }

    /// The versions a Java instance can be set to: those found here, then Mojang's.
    pub fn java_versions(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .local_releases
            .iter()
            .filter(|v| !self.mojang_releases.contains(v))
            .cloned()
            .collect();
        all.extend(self.mojang_releases.iter().cloned());
        all
    }

    /// Takes in the search's result once it ended.
    fn poll_local(&mut self) {
        self.loader_releases.poll();
        self.loader_games.poll();
        if let Some(rx) = &self.mojang_rx
            && let Ok(releases) = rx.try_recv()
        {
            self.mojang_rx = None;
            self.mojang_releases = releases;
            self.recheck();
        }
        let Some(rx) = &self.local_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(releases) => {
                self.local_rx = None;
                self.local_releases = releases;
                self.recheck();
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.local_rx = None,
        }
    }

    /// Reads the instances again and keeps a valid selection.
    pub fn reload(&mut self) {
        self.instances = instances::list(&self.home);
        self.settle_groups();
        let selected = self
            .settings
            .instance
            .as_deref()
            .and_then(|id| {
                self.instances
                    .iter()
                    .find(|i| i.id == id || i.name.eq_ignore_ascii_case(id))
            })
            .or(self.instances.first())
            .map(|i| i.id.clone());
        if selected != self.settings.instance {
            self.settings.instance = selected;
            self.settings.save(&self.home);
        }
        self.refresh_content();
        self.recheck();
    }

    /// Points the content column at the selected instance and reads its folders again.
    pub(super) fn refresh_content(&mut self) {
        let target = self.selected().map(|i| {
            let java = i.is_java().then(|| crate::content::JavaGame {
                minecraft: i
                    .java_version
                    .clone()
                    .unwrap_or_else(|| melon_base::home::VERSION.to_owned()),
                loader: i.java_loader,
            });
            (
                i.path.clone(),
                crate::store::shared::options_file(&self.home, i),
                java,
            )
        });
        self.content.set_instance(target);
    }

    pub fn selected(&self) -> Option<&Instance> {
        let id = self.settings.instance.as_deref()?;
        self.instances.iter().find(|i| i.id == id)
    }

    pub fn select(&mut self, id: &str) {
        if self.settings.instance.as_deref() == Some(id) {
            return;
        }
        self.settings.instance = Some(id.to_owned());
        self.settings.save(&self.home);
        self.side_scroll.reset();
        self.refresh_content();
        self.recheck();
    }

    /// Looks at what is on disk for the selected instance.
    pub fn recheck(&mut self) {
        self.checked_at = Instant::now();
        let selected = self.selected().cloned();
        let java = selected.as_ref().filter(|i| i.is_java());
        let latest = catalog::latest_game();
        let installed = cdn::installed_versions(&self.home);
        let local_binary = self.settings.local_binary(&self.home).is_some();
        let facts_of = |instance| disk_facts(instance, latest.as_deref(), &installed, local_binary);
        // Each version's tree once: whether it is there, and whole.
        let mut trees: HashMap<String, (bool, bool)> = HashMap::new();
        let mut tree = |minecraft: &str| {
            *trees.entry(minecraft.to_owned()).or_insert_with(|| {
                let assets = self.settings.melon_play_assets(&self.home, minecraft);
                (
                    melon_base::home::is_prepared_at(&assets),
                    melon_base::prepare::is_complete(&assets),
                )
            })
        };
        let minecraft = play::minecraft(&facts_of(selected.as_ref()))
            .unwrap_or_else(|| melon_base::home::VERSION.to_owned());
        let (assets_ready, assets_complete) = tree(&minecraft);
        let states = self
            .instances
            .iter()
            .filter(|instance| !instance.is_java())
            .map(|instance| {
                let mut facts = facts_of(Some(instance));
                let version = play::minecraft(&facts).unwrap_or_default();
                let (ready, complete) = tree(&version);
                facts.assets_ready = ready && complete;
                (instance.id.clone(), play::play_state(&facts))
            })
            .collect();
        let offers = self.offers(&facts_of(selected.as_ref()), latest.as_deref());
        self.disk = Disk {
            local_binary,
            minecraft,
            assets_ready,
            assets_complete,
            // A release Mojang lists is fetched on Play.
            java_jar: java.is_some_and(|i| {
                java_play::locate(&self.home, i).is_some()
                    || i.java_version
                        .as_ref()
                        .is_some_and(|v| self.mojang_releases.contains(v))
            }),
            // Mojang's runtime is fetched on Play where none is installed.
            java_runtime: java.is_some_and(|i| {
                crate::java_runtime::platform().is_some()
                    || java::resolve(&self.settings, i).is_some()
            }),
            last_server: selected
                .as_ref()
                .and_then(|i| instances::last_server(&i.path)),
            shared: shared::list(&self.home),
            states,
            offers,
            installed,
        };
    }

    /// The Minecraft versions newer than the newest prepared one: read by an installed build,
    /// the selected instance's, the newest published one or the local binary, or with a client
    /// jar on this computer.
    fn offers(&self, selected: &Facts, latest: Option<&str>) -> Vec<assets::Offer> {
        use assets::Reason;
        let build = |name: &str| {
            let client = play::Client::Version(name.to_owned());
            (
                assets::minecraft_of(&client).to_owned(),
                Reason::Build(name.to_owned()),
            )
        };
        let mut wanted: Vec<(String, Reason)> = Vec::new();
        if let Some(play::Client::Version(name)) = play::target(selected) {
            wanted.push(build(&name));
        }
        wanted.extend(
            latest
                .into_iter()
                .chain(selected.installed.iter().map(String::as_str))
                .map(build),
        );
        if selected.local_binary {
            wanted.push((melon_base::home::VERSION.to_owned(), Reason::LocalBuild));
        }
        wanted.extend(
            self.local_releases
                .iter()
                .map(|version| (version.clone(), Reason::FoundHere)),
        );
        let prepared = assets::prepared_releases(&self.settings.assets_dir(&self.home));
        assets::newer_offers(&prepared, wanted)
    }

    pub fn javas(&mut self) -> &[java::Runtime] {
        self.javas.get_or_insert_with(java::detect)
    }

    pub fn rescan_javas(&mut self) {
        self.javas = Some(java::detect());
    }

    /// A line for the quick bar's info area, for a while.
    pub fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }

    /// Reports a failed action in the quick bar.
    pub fn report<T>(&mut self, result: std::io::Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.notify(error.to_string());
                None
            }
        }
    }

    /// True on the second press within [`CONFIRM`]; the first press arms it.
    pub fn confirmed(&mut self, what: &str) -> bool {
        if self.confirming(what) {
            self.confirm = None;
            return true;
        }
        self.confirm = Some((what.to_owned(), Instant::now()));
        false
    }

    pub fn confirming(&self, what: &str) -> bool {
        self.confirm
            .as_ref()
            .is_some_and(|(armed, at)| armed == what && at.elapsed() < CONFIRM)
    }

    pub fn selected_account(&self) -> Option<&Account> {
        self.accounts.selected()
    }

    pub fn account_locked(&self) -> bool {
        self.selected_account()
            .is_some_and(|account| self.accounts.meta(account).locked)
    }

    /// The selected signed-in account's session has not been looked at.
    pub fn needs_check(&self) -> bool {
        self.selected_account()
            .is_some_and(|a| a.is_online() && !self.sessions.contains_key(&a.key()))
    }

    /// A login or session check ended.
    pub fn finished(&mut self, outcome: Outcome) {
        let session = match outcome {
            Outcome::SignedIn => {
                self.accounts = Accounts::load(&self.home);
                Session::Valid
            }
            Outcome::Expired => Session::Expired,
        };
        if let Some(account) = self.accounts.selected() {
            self.sessions.insert(account.key(), session);
        }
    }

    /// The game ended after `secs`.
    pub fn record_play(&mut self, account_key: Option<&str>, instance: &str, secs: u64) {
        if let Some(key) = account_key {
            melon_base::auth::accounts::record_play(&self.home, key, secs);
            self.accounts = Accounts::load(&self.home);
        }
        instances::record_play(&self.home, instance, secs);
        self.reload();
    }

    /// Takes the accounts from disk again, after something else wrote them.
    pub fn reload_accounts(&mut self) {
        self.accounts = Accounts::load(&self.home);
    }

    pub fn save_accounts(&mut self) {
        if let Err(e) = self.accounts.save(&self.home) {
            self.notify(format!("accounts.json: {e}"));
        }
    }

    pub fn session_of(&self, account: &Account, status: &Status) -> Option<Session> {
        let key = account.key();
        self.sessions.get(&key).copied().or_else(|| {
            let selected = self.selected_account().is_some_and(|a| a.key() == key);
            (status.restoring && selected).then_some(Session::Checking)
        })
    }

    /// The text and colour of an account's status line, naming its sign-in service.
    pub fn account_status(
        &self,
        cx: &Cx,
        account: &Account,
        status: &Status,
    ) -> (String, theme::Color) {
        if self.accounts.meta(account).locked {
            return (cx.t("account.locked").to_owned(), theme::DANGER);
        }
        let service = match account {
            Account::Offline { .. } => return (cx.t("account.offline").to_owned(), theme::DIM),
            Account::Microsoft(_) => "Microsoft",
            Account::Alternative(stored) => stored.provider.name.as_str(),
        };
        let (key, color) = match self.session_of(account, status) {
            Some(Session::Checking) => ("account.checking", theme::DIM),
            Some(Session::Valid) => ("account.valid", theme::ACCENT),
            Some(Session::Expired) => ("account.expired", theme::DANGER),
            None => ("account.service", theme::DIM),
        };
        (cx.tf(key, &[service]), color)
    }

    pub fn facts<'a>(&'a self, status: &Status) -> Facts<'a> {
        Facts {
            instance: self.selected(),
            busy: status.busy,
            running: status.running.is_some(),
            account_locked: self.account_locked(),
            // Play prepares again first: only the missing objects download.
            assets_ready: self.disk.assets_ready && self.disk.assets_complete,
            latest: None,
            installed: &self.disk.installed,
            local_binary: self.disk.local_binary,
            java_jar: self.disk.java_jar,
            java_runtime: self.disk.java_runtime,
        }
    }

    pub fn play_state(&self, status: &Status) -> PlayState {
        let latest = catalog::latest_game();
        let mut facts = self.facts(status);
        facts.latest = latest.as_deref();
        play::play_state(&facts)
    }

    /// The Play button, or a tile's double click, was pressed in `state`.
    pub fn press_play(
        &mut self,
        state: &PlayState,
        join: Option<String>,
        status: &Status,
        out: &mut Vec<Action>,
    ) {
        let Some(instance) = self.selected() else {
            return;
        };
        match state {
            PlayState::Start => out.push(Action::Play(PlayRequest {
                instance: instance.id.clone(),
                join,
                account_key: self.selected_account().map(Account::key),
            })),
            PlayState::Download | PlayState::Update => {
                let latest = catalog::latest_game();
                let mut facts = self.facts(status);
                facts.latest = latest.as_deref();
                // Sounds missing from an earlier prepare: the same jar again,
                // whose index then fetches only what is missing.
                let found = self
                    .disk
                    .assets_ready
                    .then(|| {
                        prepare_jar(
                            &self
                                .settings
                                .melon_play_assets(&self.home, &self.disk.minecraft),
                        )
                    })
                    .flatten();
                out.push(Action::Install(play::install(&facts), found));
            }
            PlayState::Locked(_) => {}
        }
    }

    /// Escape: closes the innermost thing that is open.
    pub fn cancel(&mut self, popup: &mut kit::Popup) {
        if popup.is_open() {
            popup.close();
        } else if self.provider_dialog.is_some() {
            self.provider_dialog = None;
        } else if self.prompt.is_some() {
            self.prompt = None;
        } else if self.rust_guide {
            self.rust_guide = false;
        } else {
            self.page = Page::Main;
        }
    }

    /// One frame: draws the window and returns what the launcher should do.
    pub fn frame(&mut self, cx: &mut Cx, status: &Status, modal: bool) -> Vec<Action> {
        self.poll_local();
        self.content.watch();
        if self.checked_at.elapsed() >= RECHECK {
            self.recheck();
        }
        if let Some((pick, path)) = self.picker.poll() {
            self.picked(pick, &path);
        }
        self.poll_move(cx);
        let mut out = Vec::new();
        let free = !modal && !cx.popup.is_open() && !self.picker.is_open() && self.moving.is_none();
        // What opens in this frame reacts from the next one on: the press that opened it is
        // not its own.
        let (page_was_open, prompt_was_open) = (self.page != Page::Main, self.prompt.is_some());
        let dialog_was_open = self.provider_dialog.is_some();
        let guide_was_open = self.rust_guide;
        let all = Rect::new(0.0, 0.0, cx.width(), cx.height());
        cx.fill(all, theme::BG);

        if self.welcome.is_some() {
            cx.active = free && self.prompt.is_none() && self.provider_dialog.is_none();
            self.welcome_page(cx, status, &mut out);
            if self.prompt.is_some() {
                cx.active = free && prompt_was_open;
                cx.shade();
                self.prompt_dialog(cx);
            }
            self.provider_frame(cx, free && dialog_was_open);
            self.picker_shade(cx);
            return out;
        }

        cx.active = free
            && self.page == Page::Main
            && self.prompt.is_none()
            && self.provider_dialog.is_none()
            && !self.rust_guide;
        self.topbar(cx, status, &mut out);
        let body_y = TOPBAR_H + PAD;
        let body_h = (cx.height() - body_y - PAD).max(40.0);
        let grid_w = (cx.width() - PANEL_W - 3.0 * PAD).max(190.0).floor();
        let grid = Rect::new(PAD, body_y, grid_w, body_h);
        let panel_x = grid.right() + PAD;
        let panel = Rect::new(
            panel_x,
            body_y,
            (cx.width() - panel_x - PAD).max(40.0),
            body_h,
        );
        self.instance_grid(cx, grid, status, &mut out);
        self.instance_panel(cx, panel, status, &mut out);

        if self.page != Page::Main {
            cx.active =
                free && page_was_open && self.prompt.is_none() && self.provider_dialog.is_none();
            cx.shade();
            let sheet = Rect::new(
                24.0,
                TOPBAR_H + 4.0,
                (cx.width() - 48.0).max(40.0),
                (cx.height() - TOPBAR_H - 16.0).max(40.0),
            );
            match self.page {
                Page::Accounts => self.account_menu(cx, sheet, status, &mut out),
                Page::Settings => self.settings_page(cx, sheet, status, &mut out),
                Page::Content => self.content_menu(cx, sheet),
                Page::Main => {}
            }
        }
        if self.rust_guide {
            cx.active = free && guide_was_open && self.prompt.is_none();
            cx.shade();
            self.rust_guide_dialog(cx);
        }
        if self.prompt.is_some() {
            cx.active = free && prompt_was_open;
            cx.shade();
            self.prompt_dialog(cx);
        }
        self.provider_frame(cx, free && dialog_was_open);
        self.picker_shade(cx);
        out
    }

    /// Uses what a file dialog picked.
    fn picked(&mut self, pick: Pick, path: &Path) {
        match pick {
            Pick::InstanceIcon(id) => self.set_instance_icon(&id, path),
            Pick::InstanceJava(id) => {
                let set =
                    instances::set_java_path(&self.home, &id, Some(path.display().to_string()));
                self.report(set);
                self.reload();
            }
            Pick::DefaultJava => self.set_default_java(path),
            Pick::AssetsJar => self
                .settings_menu
                .jar
                .set(Some(melon_base::prepare::from_jar(path.to_path_buf()))),
            Pick::AssetsFolder => self.set_assets_folder(path),
            Pick::MoveFolder(part) => self.start_move(part, path),
        }
    }

    /// Dims the window while a file dialog is open or a folder moves, saying what it waits for.
    fn picker_shade(&self, cx: &mut Cx) {
        if !self.picker.is_open() {
            return self.move_shade(cx);
        }
        cx.shade();
        let all = Rect::new(0.0, 0.0, cx.width(), cx.height());
        cx.centered(cx.t("picker.waiting"), all, theme::TEXT);
    }

    /// Opens the sign-in for another service; with `again`, for an account whose session ran out.
    pub fn open_provider_dialog(
        &mut self,
        cx: &Cx,
        again: Option<&melon_base::auth::accounts::AltAccount>,
    ) {
        let dialog = match again {
            Some(account) => ProviderDialog::again(cx, self.home.clone(), account),
            None => ProviderDialog::new(cx, self.home.clone()),
        };
        self.provider_dialog = Some(dialog);
    }

    fn provider_frame(&mut self, cx: &mut Cx, active: bool) {
        let Some(dialog) = &mut self.provider_dialog else {
            return;
        };
        cx.active = active;
        match dialog.frame(cx) {
            provider_login::Outcome::Open => {}
            provider_login::Outcome::Cancelled => self.provider_dialog = None,
            provider_login::Outcome::SignedIn => {
                self.provider_dialog = None;
                self.accounts = Accounts::load(&self.home);
                if let Some(account) = self.accounts.selected() {
                    self.sessions.insert(account.key(), Session::Valid);
                }
            }
        }
    }

    /// A menu's frame: title bar with a close button. Returns the area under the title.
    pub fn sheet(&mut self, cx: &mut Cx, sheet: Rect, title: &str) -> Rect {
        cx.frame(sheet, theme::PANEL, theme::FAINT);
        cx.fill(
            Rect::new(sheet.x + 1.0, sheet.y + 1.0, sheet.w - 2.0, 22.0),
            theme::BAR,
        );
        cx.fill(
            Rect::new(sheet.x + 1.0, sheet.y + 23.0, sheet.w - 2.0, 1.0),
            theme::EDGE,
        );
        cx.text(title, sheet.x + 10.0, sheet.y + 8.0, theme::TEXT);
        let close = Rect::new(sheet.right() - 21.0, sheet.y + 3.0, 18.0, 18.0);
        if cx.button(close, "", Btn::GHOST.icon(icons::CROSS)) {
            self.page = Page::Main;
        }
        Rect::new(sheet.x + 1.0, sheet.y + 24.0, sheet.w - 2.0, sheet.h - 25.0)
    }

    fn topbar(&mut self, cx: &mut Cx, status: &Status, out: &mut Vec<Action>) {
        let width = cx.width();
        cx.fill(Rect::new(0.0, 0.0, width, TOPBAR_H), theme::BAR);
        cx.fill(Rect::new(0.0, TOPBAR_H - 1.0, width, 1.0), theme::EDGE);

        // The one Play button: Stop while the selected instance's game runs.
        let play = Rect::new(width - PAD - PLAY_W, 6.0, PLAY_W, 24.0);
        let running = self
            .selected()
            .is_some_and(|i| status.running == Some(i.id.as_str()));
        if running {
            if cx.button(play, cx.t("play.stop"), Btn::DANGER.icon(icons::STOP)) {
                out.push(Action::Stop);
            }
        } else {
            let state = self.play_state(status);
            let (label, btn) = match &state {
                PlayState::Start => ("play.start", Btn::PRIMARY.icon(icons::PLAY)),
                PlayState::Download => ("play.download", Btn::PRIMARY.icon(icons::DOWNLOAD)),
                PlayState::Update => ("play.update", Btn::PRIMARY.icon(icons::UPDATE)),
                PlayState::Locked(_) => {
                    ("play.locked", Btn::NORMAL.icon(icons::LOCK).enabled(false))
                }
            };
            if cx.button(play, cx.t(label), btn) {
                self.press_play(&state, None, status, out);
            }
            if let PlayState::Locked(why) = &state {
                cx.tooltip(play, cx.t(why.key()));
            }
        }

        let gear = Rect::new(play.x - GAP - 24.0, 6.0, 24.0, 24.0);
        if cx.button(gear, "", Btn::NORMAL.icon(icons::GEAR)) {
            self.page = Page::Settings;
        }
        cx.tooltip(gear, cx.t("settings.title"));
        let left = self.assets_warning(cx, gear.x, status, out);

        let account_x = ((width - ACCOUNT_W) / 2.0)
            .floor()
            .min(left - GAP - ACCOUNT_W)
            .max(PAD);
        let account = Rect::new(account_x, 5.0, ACCOUNT_W, 26.0);
        self.account_switcher(cx, account, status);

        let logo = Rect::new(PAD, 6.0, LOGO, LOGO);
        if let Some(texture) = self.textures.logo() {
            cx.image(texture, logo);
        }
        let info_x = logo.right() + PAD;
        let info = Rect::new(info_x, 0.0, (account.x - PAD - info_x).max(0.0), TOPBAR_H);
        self.info(cx, info, status, out);
    }

    /// The warning left of the settings button (whose left edge is `right`) while a newer
    /// Minecraft version's assets can be prepared: a click prepares the newest into its own
    /// folder beside the others, as Download does. Returns the left edge of what it drew.
    fn assets_warning(
        &mut self,
        cx: &mut Cx,
        right: f32,
        status: &Status,
        out: &mut Vec<Action>,
    ) -> f32 {
        let Some(newest) = self.disk.offers.first() else {
            return right;
        };
        let rect = Rect::new(right - GAP - 24.0, 6.0, 24.0, 24.0);
        let free = !status.busy;
        if cx.button(rect, "", Btn::NORMAL.enabled(free)) {
            let install = Install {
                assets: true,
                version: None,
                minecraft: Some(newest.version.clone()),
            };
            // No jar handed over: the prepare looks for that version's own, else Mojang's.
            out.push(Action::Install(install, None));
        }
        let color = if free { theme::WARN } else { theme::FAINT };
        cx.icon_centered(icons::WARNING, rect, color);
        let lines: Vec<String> = self
            .disk
            .offers
            .iter()
            .flat_map(|offer| {
                offer
                    .reasons
                    .iter()
                    .map(|reason| offer_line(cx, &offer.version, reason))
            })
            .chain([cx.tf("assets.new_click", &[&newest.version])])
            .collect();
        cx.tooltip(rect, &lines.join("\n"));
        rect.x
    }

    /// The selected account, with the list of accounts and the way into the account menu.
    fn account_switcher(&mut self, cx: &mut Cx, rect: Rect, status: &Status) {
        let hot = cx.hot(rect);
        let open = cx.dropdown_open("account");
        let edge = if open {
            theme::ACCENT
        } else if hot {
            theme::FAINT
        } else {
            theme::EDGE
        };
        cx.frame(rect, if hot { theme::HOVER } else { theme::RAISED }, edge);
        let face = Rect::new(rect.x + 4.0, rect.y + 4.0, 18.0, 18.0);
        let text_x = face.right() + 6.0;
        let text_w = rect.right() - 16.0 - text_x;
        match self.selected_account().cloned() {
            Some(account) => {
                match status.heads.get(&account.key()) {
                    Some(head) => cx.image(head, face),
                    None => cx.initial(face, &account.key(), account.username()),
                }
                cx.label(
                    account.username(),
                    text_x,
                    rect.y + 4.0,
                    text_w,
                    theme::TEXT,
                );
                let (text, color) = self.account_status(cx, &account, status);
                cx.small_label(&text, text_x, rect.y + 15.0, text_w, color);
            }
            None => {
                cx.fill(face, theme::FIELD);
                cx.label(
                    cx.t("account.none"),
                    text_x,
                    rect.y + 4.0,
                    text_w,
                    theme::DIM,
                );
                cx.small_label(
                    cx.t("account.add_hint"),
                    text_x,
                    rect.y + 15.0,
                    text_w,
                    theme::FAINT,
                );
            }
        }
        cx.icon(
            icons::CHEVRON_DOWN,
            rect.right() - 12.0,
            rect.y + 11.0,
            theme::DIM,
        );

        let count = self.accounts.list().len();
        let current = self.accounts.selected_index();
        let manage = cx.t("account.manage");
        let accounts = &self.accounts;
        // The names are read when the list opens, not every frame.
        let picked = cx.dropdown_over("account", rect, true, || {
            let names = accounts.list().iter().map(|a| a.username().to_owned());
            (names.chain([manage.to_owned()]).collect(), current)
        });
        match picked {
            Some(index) if index < count => {
                if status.busy {
                    self.notify(cx.t("play.blocked.busy"));
                } else {
                    self.accounts.select(index);
                    self.save_accounts();
                }
            }
            Some(_) => self.page = Page::Accounts,
            None => {}
        }
    }

    /// The quick bar's left: the newest launcher, the newest Melon client below it, then the
    /// most important of what is new or wrong.
    fn info(&mut self, cx: &mut Cx, rect: Rect, status: &Status, out: &mut Vec<Action>) {
        let mut lines = vec![launcher_line(cx)];
        lines.extend(self.client_line(cx));
        lines.extend(self.notes(cx, status).into_iter().take(1));
        let top = rect.y + (rect.h - lines.len() as f32 * 11.0) / 2.0 + 1.0;
        for (i, line) in lines.iter().enumerate() {
            let y = top + i as f32 * 11.0;
            let row = Rect::new(rect.x, y - 1.0, rect.w, 11.0);
            let hot = line.link.is_some() && cx.hot(row);
            if hot {
                cx.pointer();
            }
            let color = if hot { theme::TEXT } else { line.color };
            if i == 0 && cx.text_width(&line.text) <= rect.w {
                cx.label(&line.text, rect.x, y, rect.w, color);
            } else {
                cx.small_label(&line.text, rect.x, y + 1.0, rect.w, color);
            }
            if let Some(tip) = &line.tip {
                cx.tooltip(row, tip);
            }
            if let Some(link) = line.link
                && cx.clicked(row)
            {
                match link {
                    Link::RustGuide => self.rust_guide = true,
                    Link::UpdateLauncher => update_launcher(out),
                }
            }
        }
    }

    /// The newest Melon client, and whether it is downloaded; `None` while no catalog is known.
    fn client_line(&self, cx: &Cx) -> Option<InfoLine> {
        let latest = catalog::latest_game()?;
        let short = latest.split('+').next().unwrap_or(&latest);
        let (key, color) = if self.disk.installed.contains(&latest) {
            ("info.up_to_date", theme::FAINT)
        } else if self.disk.installed.is_empty() {
            ("info.game_latest", theme::FAINT)
        } else {
            ("info.game_update", theme::ACCENT)
        };
        Some(InfoLine::new(cx.tf(key, &[short]), color).tip(cx.tf("info.game_tip", &[&latest])))
    }

    /// What is new or wrong, most important first.
    fn notes(&mut self, cx: &Cx, status: &Status) -> Vec<InfoLine> {
        let mut lines = Vec::new();
        if let Some((text, at)) = &self.notice {
            if at.elapsed() < NOTICE {
                lines.push(InfoLine::new(text.clone(), theme::WARN));
            } else {
                self.notice = None;
            }
        }
        if let Some(id) = status.running {
            let name = self
                .instances
                .iter()
                .find(|i| i.id == id)
                .map_or(id, |i| i.name.as_str());
            lines.push(InfoLine::new(cx.tf("info.running", &[name]), theme::ACCENT));
        }
        if status.catalog_checked && catalog::source() != catalog::Source::Online {
            let key = match catalog::source() {
                catalog::Source::None => "info.offline",
                _ => "info.offline_cached",
            };
            lines.push(InfoLine::new(cx.t(key).to_owned(), theme::WARN));
        }
        if self.selected().is_some_and(|i| !i.is_java()) {
            let key = if !self.disk.assets_ready {
                Some("info.assets_missing")
            } else if !self.disk.assets_complete {
                Some("info.assets_incomplete")
            } else {
                None
            };
            if let Some(key) = key {
                lines.push(InfoLine::new(cx.t(key).to_owned(), theme::WARN));
            }
        }
        if self.rust_missing() {
            let line = InfoLine::new(cx.t("info.rust_missing").to_owned(), theme::WARN);
            lines.push(line.link(Link::RustGuide));
        }
        lines
    }

    pub fn open_prompt(&mut self, cx: &Cx, purpose: Purpose, value: &str) {
        let hint = match purpose {
            Purpose::AddOffline | Purpose::RenameOffline => "prompt.hint.profile",
            Purpose::GroupInstance | Purpose::NewGroup | Purpose::RenameGroup => {
                "prompt.hint.group"
            }
            Purpose::NewShared | Purpose::RenameShared => "prompt.hint.shared",
            _ => "prompt.hint.instance",
        };
        let mut edit = TextField::new(cx.t(hint).to_owned());
        let max = match purpose {
            Purpose::AddOffline | Purpose::RenameOffline => {
                melon_base::auth::accounts::MAX_NAME_LEN
            }
            _ => instances::MAX_NAME_LEN,
        };
        edit.set_max_length(max);
        edit.set_value(value);
        edit.set_focused(true);
        self.prompt = Some(Prompt {
            purpose,
            edit,
            error: false,
            java: false,
            group: self.new_instance_group(),
            subject: value.to_owned(),
        });
    }

    fn prompt_dialog(&mut self, cx: &mut Cx) {
        let Some(mut prompt) = self.prompt.take() else {
            return;
        };
        let new_instance = prompt.purpose == Purpose::NewInstance;
        let w = 236f32.min(cx.width() - 16.0);
        let inner = w - 20.0;
        let note = if prompt.error {
            Some(("prompt.invalid", theme::DANGER))
        } else {
            match prompt.purpose {
                Purpose::RenameOffline => Some(("prompt.rename_warning", theme::WARN)),
                Purpose::GroupInstance => Some(("prompt.group_note", theme::DIM)),
                _ => None,
            }
        };
        // The note wraps, and the dialog grows with it.
        let note_h = note.map_or(0.0, |(key, _)| cx.paragraph_height(cx.t(key), inner) + 4.0);
        let h = 26.0
            + 22.0
            + if new_instance {
                2.0 * (BUTTON_H + 6.0)
            } else {
                0.0
            }
            + note_h
            + 10.0
            + BUTTON_H
            + 10.0;
        let panel = Rect::new(
            ((cx.width() - w) / 2.0).round(),
            ((cx.height() - h) / 2.0).round(),
            w,
            h,
        );
        cx.frame(panel, theme::PANEL, theme::FAINT);
        let title = match prompt.purpose {
            Purpose::NewInstance => "prompt.new_instance",
            Purpose::RenameInstance => "prompt.rename_instance",
            Purpose::CopyInstance => "prompt.copy_instance",
            Purpose::GroupInstance => "prompt.group_instance",
            Purpose::NewGroup => "prompt.new_group",
            Purpose::RenameGroup => "prompt.rename_group",
            Purpose::AddOffline => "prompt.add_offline",
            Purpose::RenameOffline => "prompt.rename_offline",
            Purpose::NewShared => "prompt.new_shared",
            Purpose::RenameShared => "prompt.rename_shared",
        };
        let x = panel.x + 10.0;
        cx.label(cx.t(title), x, panel.y + 10.0, inner, theme::TEXT);
        let mut y = panel.y + 26.0;
        let event = cx.field(&mut prompt.edit, Rect::new(x, y, inner, 16.0));
        if event.changed {
            prompt.error = false;
        }
        y += 22.0;
        if new_instance {
            let half = ((inner - GAP) / 2.0).floor();
            if cx.button(
                Rect::new(x, y, half, BUTTON_H),
                cx.t("engine.melon"),
                Btn::NORMAL.selected(!prompt.java),
            ) {
                prompt.java = false;
            }
            if cx.button(
                Rect::new(x + half + GAP, y, half, BUTTON_H),
                cx.t("engine.java"),
                Btn::NORMAL.selected(prompt.java),
            ) {
                prompt.java = true;
            }
            y += BUTTON_H + 6.0;
            let groups = self.settings.groups.clone();
            let current = groups.iter().position(|g| *g == prompt.group);
            let label = cx.tf("prompt.group_pick", &[&prompt.group]);
            let shown = groups.clone();
            let picked = cx.dropdown(
                "new-instance-group",
                Rect::new(x, y, inner, BUTTON_H),
                &label,
                true,
                move || (shown, current),
            );
            if let Some(index) = picked {
                prompt.group = groups[index].clone();
            }
            y += BUTTON_H + 6.0;
        }
        if let Some((key, color)) = note {
            cx.paragraph(cx.t(key), x, y, inner, color);
        }
        let [cancel, ok] = cx.buttons_right(
            panel.right() - 10.0,
            panel.bottom() - 10.0 - BUTTON_H,
            inner,
            70.0,
            [cx.t("common.cancel"), cx.t("common.ok")],
        );
        let submit = cx.button(ok, cx.t("common.ok"), Btn::PRIMARY) || event.submitted;
        if cx.button(cancel, cx.t("common.cancel"), Btn::NORMAL) {
            return;
        }
        if submit {
            if self.submit_prompt(&prompt) {
                return;
            }
            prompt.error = true;
        }
        self.prompt = Some(prompt);
    }

    /// Keeps the groups whole: every instance's group in the list, never none (then `Default`),
    /// and an instance without a group (made before groups, or by hand) in the first.
    fn settle_groups(&mut self) {
        let groups = super::instance_grid::group_list(&self.settings.groups, &self.instances);
        if groups != self.settings.groups {
            self.settings.groups = groups;
            self.settings.save(&self.home);
        }
        let first = self.settings.groups[0].clone();
        let loose: Vec<String> = self
            .instances
            .iter()
            .filter(|i| i.group.is_none())
            .map(|i| i.id.clone())
            .collect();
        for id in &loose {
            if let Err(e) = instances::set_group(&self.home, id, &first) {
                melon_base::warn!("instance {id} not put into {first}: {e}");
            }
        }
        if !loose.is_empty() {
            self.instances = instances::list(&self.home);
        }
    }

    /// The group a new instance goes into first: the selected instance's, else the first.
    fn new_instance_group(&self) -> String {
        self.selected()
            .and_then(|i| i.group.clone())
            .filter(|g| self.settings.groups.contains(g))
            .or_else(|| self.settings.groups.first().cloned())
            .unwrap_or_else(|| super::instance_grid::DEFAULT_GROUP.to_owned())
    }

    /// Whether `name` is a group's already, `except` aside.
    fn group_taken(&self, name: &str, except: Option<&str>) -> bool {
        self.settings
            .groups
            .iter()
            .chain(self.instances.iter().filter_map(|i| i.group.as_ref()))
            .filter(|g| except.is_none_or(|e| !g.eq_ignore_ascii_case(e)))
            .any(|g| g.eq_ignore_ascii_case(name))
    }

    /// Gives group `old` the name `new`, its instances with it. False for a name that can't
    /// be one or is another group's.
    pub(super) fn rename_group(&mut self, old: &str, new: &str) -> bool {
        if !instances::valid_name(new) || self.group_taken(new, Some(old)) {
            return false;
        }
        let members: Vec<(String, String)> = self
            .instances
            .iter()
            .filter(|i| i.group.as_deref() == Some(old))
            .map(|i| (i.id.clone(), i.name.clone()))
            .collect();
        for (id, name) in members {
            if let Err(e) = instances::set_group(&self.home, &id, new) {
                self.notify(format!("{name}: {e}"));
                return false;
            }
        }
        for group in self
            .settings
            .groups
            .iter_mut()
            .chain(self.settings.collapsed_groups.iter_mut())
            .filter(|g| *g == old)
        {
            *group = new.to_owned();
        }
        self.settings.save(&self.home);
        self.reload();
        true
    }

    /// A new, empty instance group at the end of the list. False for a name that can't be one
    /// or is taken.
    fn add_group(&mut self, name: &str) -> bool {
        if self.group_taken(name, None) || !instances::valid_name(name) {
            return false;
        }
        self.settings.groups.push(name.to_owned());
        self.settings.save(&self.home);
        true
    }

    /// A shared folder was made or renamed. False when that failed.
    fn shared_changed(&mut self, result: std::io::Result<()>) -> bool {
        let done = result.is_ok();
        if done {
            self.reload();
        }
        done
    }

    /// Does what the dialog asked for. False when the name cannot be used.
    fn submit_prompt(&mut self, prompt: &Prompt) -> bool {
        let value = prompt.edit.value();
        let name = value.trim();
        let home = self.home.clone();
        let selected = self.settings.instance.clone().unwrap_or_default();
        let made = match prompt.purpose {
            Purpose::NewInstance => {
                let engine = if prompt.java {
                    Engine::Java
                } else {
                    Engine::Melon
                };
                instances::create(&home, name, engine)
                    .and_then(|made| instances::set_group(&home, &made.id, &prompt.group))
                    .ok()
            }
            Purpose::CopyInstance => instances::copy(&home, &selected, name).ok(),
            Purpose::RenameInstance => instances::rename(&home, &selected, name).ok(),
            Purpose::GroupInstance => instances::set_group(&home, &selected, name).ok(),
            Purpose::NewGroup => return self.add_group(name),
            Purpose::RenameGroup => return self.rename_group(&prompt.subject, name),
            Purpose::AddOffline => {
                if !self.accounts.add_offline(name) {
                    return false;
                }
                self.save_accounts();
                return true;
            }
            Purpose::RenameOffline => {
                let renamed = self
                    .accounts
                    .selected_index()
                    .is_some_and(|index| self.accounts.rename_offline(index, name));
                if renamed {
                    self.save_accounts();
                }
                return renamed;
            }
            Purpose::NewShared => return self.shared_changed(shared::create(&home, name)),
            Purpose::RenameShared => {
                let renamed = instances::rename_shared_folder(&home, &prompt.subject, name);
                return self.shared_changed(renamed);
            }
        };
        let Some(instance) = made else {
            return false;
        };
        self.settings.instance = Some(instance.id);
        self.settings.save(&home);
        self.reload();
        true
    }
}

/// What Play looks at for `instance`, from what is on disk alone.
fn disk_facts<'a>(
    instance: Option<&'a Instance>,
    latest: Option<&'a str>,
    installed: &'a [String],
    local_binary: bool,
) -> Facts<'a> {
    Facts {
        instance,
        busy: false,
        running: false,
        account_locked: false,
        assets_ready: true,
        latest,
        installed,
        local_binary,
        java_jar: false,
        java_runtime: false,
    }
}

/// One line of the assets warning's tooltip: a version and why it is offered.
fn offer_line(cx: &Cx, version: &str, reason: &assets::Reason) -> String {
    match reason {
        assets::Reason::Build(build) => cx.tf("assets.new_build", &[version, build]),
        assets::Reason::LocalBuild => cx.tf("assets.new_local_build", &[version]),
        assets::Reason::FoundHere => cx.tf("assets.new_found", &[version]),
    }
}

/// The jar the assets in `assets` were prepared from, when it is still there.
fn prepare_jar(assets: &std::path::Path) -> Option<melon_base::prepare::Found> {
    melon_base::prepare::prepared_jar(assets).map(melon_base::prepare::from_jar)
}
