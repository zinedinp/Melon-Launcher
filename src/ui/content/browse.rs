//! Downloading content: mods from the MelonMC portal, plugins from the Pumpkin market, shader
//! packs from Modrinth. A Java instance's mods come from Modrinth too, for its loader and
//! Minecraft version.

use super::rows::{ICON, ROW_H, title_line};
use super::{ContentMenu, draw_icon};
use crate::content::sources::Site;
use crate::content::{Icon, Kind};
use crate::loaders::Loader;
use crate::store::cleanup::human_size;
use crate::ui::kit::theme;
use crate::ui::kit::{BUTTON_H, Btn, Cx, Rect, Scroll, TextField};
use crate::ui::textures::Textures;
use crate::web::{Job, melon, modrinth, pumpkin};
use std::path::{Path, PathBuf};

const MORE_H: f32 = 28.0;
/// The line over "Load more" saying why that failed.
const FAILED_H: f32 = 12.0;

/// One search: its field, its choices and what came back.
struct Search<T> {
    field: Option<TextField>,
    /// The text the results are for.
    text: String,
    results: Vec<T>,
    job: Option<Job<(Vec<T>, bool)>>,
    /// The running search adds a page instead of starting over.
    appending: bool,
    more: bool,
    error: Option<String>,
    ran: bool,
    /// The category (mods and plugins; 0 is all) or the order (shaders).
    choice: usize,
    /// Shaders only for the game's Minecraft version.
    game_only: bool,
    scroll: Scroll,
}

impl<T> Default for Search<T> {
    fn default() -> Self {
        Self {
            field: None,
            text: String::new(),
            results: Vec::new(),
            job: None,
            appending: false,
            more: false,
            error: None,
            ran: false,
            choice: 0,
            game_only: true,
            scroll: Scroll::default(),
        }
    }
}

impl<T: Send + 'static> Search<T> {
    /// The text to search for: what the field holds now, or for `more` what it held before.
    fn text(&mut self, more: bool) -> String {
        if !more && let Some(field) = &self.field {
            self.text = field.value().trim().to_owned();
        }
        self.text.clone()
    }

    fn start(
        &mut self,
        more: bool,
        work: impl FnOnce() -> Result<(Vec<T>, bool), String> + Send + 'static,
    ) {
        self.appending = more;
        self.error = None;
        self.ran = true;
        if !more {
            self.scroll.reset();
        }
        self.job = Some(Job::spawn(move |_| work()));
    }

    fn poll(&mut self) {
        let Some(done) = self.job.as_ref().and_then(Job::poll) else {
            return;
        };
        self.job = None;
        if !std::mem::take(&mut self.appending) {
            self.results.clear();
        }
        match done {
            Ok((items, more)) => {
                self.results.extend(items);
                self.more = more;
            }
            Err(error) => self.error = Some(error),
        }
    }
}

/// A result as a row shows it.
struct Card {
    project: String,
    title: String,
    version: String,
    api: String,
    line: String,
    by: String,
    icon: Icon,
    page: Option<String>,
    installed: bool,
    /// An older version is installed.
    update: bool,
}

/// What the result list asks for.
enum Ask {
    Install(usize),
    Page(String),
    More,
}

#[derive(Default)]
pub(super) struct Browse {
    mods: Search<melon::Mod>,
    plugins: Search<pumpkin::Plugin>,
    shaders: Search<modrinth::Hit>,
    /// A Java instance's mods.
    java_mods: Search<modrinth::Hit>,
    /// Downloads under way: project id, title and job.
    installing: Vec<(String, String, Job<PathBuf>)>,
    /// Mod downloads that replace a zip switched off for its mod API: the new one is switched
    /// on again when it fits.
    revive: Vec<PathBuf>,
}

impl Browse {
    /// Another game is selected: the searches that depend on it start over.
    pub(super) fn forget_game(&mut self) {
        self.shaders = Search::default();
        self.java_mods = Search::default();
    }
}

impl ContentMenu {
    /// The Minecraft version content is looked for: a Java instance's, else Melon's.
    fn game(&self) -> String {
        match &self.contents.java {
            Some(java) => java.minecraft.clone(),
            None => melon_base::home::VERSION.to_owned(),
        }
    }

    /// Takes in finished searches and downloads.
    pub(super) fn poll_jobs(&mut self, cx: &Cx) {
        self.browse.mods.poll();
        self.browse.java_mods.poll();
        self.browse.plugins.poll();
        self.browse.shaders.poll();
        self.poll_export(cx);
        if self.identify.poll() {
            self.contents.reload();
        }
        self.identify.ask(&self.contents);
        let mut finished = Vec::new();
        self.browse
            .installing
            .retain(|(_, title, job)| match job.poll() {
                Some(done) => {
                    finished.push((title.clone(), done));
                    false
                }
                None => true,
            });
        for (title, done) in finished {
            match done {
                Ok(path) => {
                    self.contents.reload();
                    self.revive(&path);
                    self.say(cx.tf("browse.installed", &[&title]));
                }
                Err(error) => self.warn(format!("{title}: {error}")),
            }
        }
    }

    /// Switches the mod just installed at `path` on, when it replaced one switched off for its
    /// mod API and fits itself.
    fn revive(&mut self, path: &Path) {
        let Some(at) = self.browse.revive.iter().position(|p| p == path) else {
            return;
        };
        self.browse.revive.swap_remove(at);
        let index = self.contents.mods.iter().position(|entry| {
            entry.path == path
                && entry.error.is_none()
                && entry.foreign_api.is_none()
                && entry.enabled == Some(false)
        });
        if let Some(index) = index
            && let Err(error) = self.contents.switch(Kind::Mods, index)
        {
            self.warn(error);
        }
    }

    pub(super) fn browse_view(&mut self, cx: &mut Cx, textures: &mut Textures, area: Rect) {
        match self.kind {
            Kind::Mods if self.contents.java.is_some() => self.java_mod_browse(cx, textures, area),
            Kind::Mods => self.mod_browse(cx, textures, area),
            Kind::Plugins => self.plugin_browse(cx, textures, area),
            Kind::Shaders => self.shader_browse(cx, textures, area),
        }
    }

    fn mod_browse(&mut self, cx: &mut Cx, textures: &mut Textures, area: Rect) {
        let search = &mut self.browse.mods;
        let field = search
            .field
            .get_or_insert_with(|| TextField::new(cx.t("browse.search_hint")));
        let row = area.y;
        let field_w = (area.w - 320.0).max(120.0);
        let mut go = cx
            .field(
                field,
                Rect::new(area.x + 1.0, row + 1.0, field_w - 2.0, BUTTON_H - 2.0),
            )
            .submitted;
        let mut x = area.x + field_w + 6.0;
        let mut names = vec![cx.t("browse.all_categories").to_owned()];
        names.extend(
            melon::CATEGORIES
                .iter()
                .map(|(_, key)| cx.t(key).to_owned()),
        );
        let current = search.choice;
        let label = names[current].clone();
        let picked = cx.dropdown(
            "melon-category",
            Rect::new(x, row, 130.0, BUTTON_H),
            &label,
            true,
            move || (names, Some(current)),
        );
        if let Some(choice) = picked.filter(|c| *c != search.choice) {
            search.choice = choice;
            go = true;
        }
        x += 136.0;
        go |= cx.button(
            Rect::new(x, row, 70.0, BUTTON_H),
            cx.t("browse.search"),
            Btn::PRIMARY,
        );
        if cx.button(
            Rect::new(area.right() - 90.0, row, 90.0, BUTTON_H),
            cx.t("browse.website"),
            Btn::NORMAL,
        ) {
            melon_base::platform::open_url(melon::SITE);
        }
        if go || (!search.ran && search.job.is_none()) {
            start_mods(search);
        }
        cx.small_label(
            cx.t("browse.melon_note"),
            area.x,
            row + BUTTON_H + 5.0,
            area.w,
            theme::FAINT,
        );

        let entries = &self.contents.mods;
        let cards: Vec<Card> = self
            .browse
            .mods
            .results
            .iter()
            .map(|m| {
                let own = entries
                    .iter()
                    .filter_map(|e| e.installed.as_ref()?.manifest.as_ref().ok())
                    .find(|own| own.id() == m.id);
                // Up to date when the installed version is this one or newer.
                let current =
                    own.is_some_and(|own| m.version.parse().is_ok_and(|v| own.info.version >= v));
                let mut by = cx.tf("browse.by", &[&m.author, &m.downloads.to_string()]);
                let (side, code) = m.kind_keys();
                by = format!(
                    "{by} - {} - {} - {}",
                    human_size(m.size),
                    cx.t(code),
                    cx.t(side)
                );
                if !m.verified {
                    by = format!("{by} - {}", cx.t("browse.unverified"));
                }
                Card {
                    project: m.id.clone(),
                    title: m.name.clone(),
                    version: m.version.clone(),
                    api: format!("API {}", m.api),
                    line: m.description.clone(),
                    by,
                    icon: m.icon_url().map_or(Icon::None, Icon::Url),
                    page: Some(m.page()),
                    installed: current,
                    update: !current && entries.iter().any(|e| e.id.as_ref() == Some(&m.id)),
                }
            })
            .collect();
        let list = Rect::new(
            area.x,
            row + BUTTON_H + 18.0,
            area.w,
            area.bottom() - row - BUTTON_H - 18.0,
        );
        let search = &self.browse.mods;
        let state = (
            search.job.is_some(),
            search.appending,
            search.more,
            search.error.clone(),
            search.ran,
        );
        let mut scroll = std::mem::take(&mut self.browse.mods.scroll);
        let ask = self.cards(cx, textures, list, &cards, &mut scroll, state);
        self.browse.mods.scroll = scroll;
        match ask {
            Some(Ask::Install(i)) => {
                let m = self.browse.mods.results[i].clone();
                let old = self
                    .contents
                    .mods
                    .iter()
                    .find(|e| e.id.as_deref() == Some(m.id.as_str()));
                let replace = old.map(|e| e.path.clone());
                let foreign = old.is_some_and(|e| e.foreign_api.is_some());
                if let Some(dir) = self.folder(Kind::Mods) {
                    if foreign {
                        self.browse.revive.push(dir.join(m.file_name()));
                    }
                    let job = melon::install(dir, m.clone(), replace);
                    self.browse.installing.push((m.id, m.name, job));
                }
            }
            Some(Ask::More) => start_mods(&mut self.browse.mods),
            Some(Ask::Page(url)) => melon_base::platform::open_url(&url),
            None => {}
        }
    }

    fn plugin_browse(&mut self, cx: &mut Cx, textures: &mut Textures, area: Rect) {
        let search = &mut self.browse.plugins;
        let field = search
            .field
            .get_or_insert_with(|| TextField::new(cx.t("browse.search_hint")));
        let row = area.y;
        let field_w = (area.w - 320.0).max(120.0);
        let mut go = cx
            .field(
                field,
                Rect::new(area.x + 1.0, row + 1.0, field_w - 2.0, BUTTON_H - 2.0),
            )
            .submitted;
        let mut x = area.x + field_w + 6.0;
        let all = cx.t("browse.all_categories").to_owned();
        let label = match search.choice {
            0 => all.clone(),
            i => pumpkin::CATEGORIES[i - 1].to_owned(),
        };
        let current = search.choice;
        let picked = cx.dropdown(
            "market-category",
            Rect::new(x, row, 130.0, BUTTON_H),
            &label,
            true,
            move || {
                let mut items = vec![all];
                items.extend(pumpkin::CATEGORIES.iter().map(|c| (*c).to_owned()));
                (items, Some(current))
            },
        );
        if let Some(choice) = picked.filter(|c| *c != search.choice) {
            search.choice = choice;
            go = true;
        }
        x += 136.0;
        go |= cx.button(
            Rect::new(x, row, 70.0, BUTTON_H),
            cx.t("browse.search"),
            Btn::PRIMARY,
        );
        if cx.button(
            Rect::new(area.right() - 90.0, row, 90.0, BUTTON_H),
            cx.t("browse.website"),
            Btn::NORMAL,
        ) {
            melon_base::platform::open_url(pumpkin::SITE);
        }
        if go || (!search.ran && search.job.is_none()) {
            start_plugins(search, false);
        }
        cx.small_label(
            cx.t("browse.market_note"),
            area.x,
            row + BUTTON_H + 5.0,
            area.w,
            theme::FAINT,
        );

        let plugins = &self.contents.plugins;
        let cards: Vec<Card> = self
            .browse
            .plugins
            .results
            .iter()
            .map(|p| Card {
                project: p.public_id.clone(),
                title: p.name.clone(),
                version: p.version.clone(),
                api: p.api_version.clone().unwrap_or_default(),
                line: p.category.clone(),
                by: cx.tf("browse.by", &[&p.dev_name, &p.downloads.to_string()]),
                icon: p.preview_url.clone().map_or(Icon::None, Icon::Url),
                page: None,
                installed: plugins.iter().any(|e| {
                    e.market == Some(p.id)
                        || e.file == p.file_name()
                        || e.source
                            .as_ref()
                            .is_some_and(|r| r.site == Site::Pumpkin && r.project == p.public_id)
                }),
                update: false,
            })
            .collect();
        let list = Rect::new(
            area.x,
            row + BUTTON_H + 18.0,
            area.w,
            area.bottom() - row - BUTTON_H - 18.0,
        );
        let search = &self.browse.plugins;
        let state = (
            search.job.is_some(),
            search.appending,
            search.more,
            search.error.clone(),
            search.ran,
        );
        let mut scroll = std::mem::take(&mut self.browse.plugins.scroll);
        let ask = self.cards(cx, textures, list, &cards, &mut scroll, state);
        self.browse.plugins.scroll = scroll;
        match ask {
            Some(Ask::Install(i)) => {
                let plugin = self.browse.plugins.results[i].clone();
                if let Some(dir) = self.folder(Kind::Plugins) {
                    let job = pumpkin::install(dir, plugin.clone());
                    self.browse
                        .installing
                        .push((plugin.public_id, plugin.name, job));
                }
            }
            Some(Ask::More) => start_plugins(&mut self.browse.plugins, true),
            Some(Ask::Page(url)) => melon_base::platform::open_url(&url),
            None => {}
        }
    }

    /// Mods for a Java instance from Modrinth: only those for its loader and Minecraft version,
    /// as nothing else would start.
    fn java_mod_browse(&mut self, cx: &mut Cx, textures: &mut Textures, area: Rect) {
        let game = self.game();
        let Some(loader) = self.contents.java.as_ref().and_then(|j| j.loader) else {
            cx.paragraph(
                cx.t("browse.java_no_loader"),
                area.x + 8.0,
                area.y + 10.0,
                area.w - 16.0,
                theme::DIM,
            );
            return;
        };
        let search = &mut self.browse.java_mods;
        let field = search
            .field
            .get_or_insert_with(|| TextField::new(cx.t("browse.search_hint")));
        let row = area.y;
        let field_w = (area.w - 320.0).max(120.0);
        let mut go = cx
            .field(
                field,
                Rect::new(area.x + 1.0, row + 1.0, field_w - 2.0, BUTTON_H - 2.0),
            )
            .submitted;
        let mut x = area.x + field_w + 6.0;
        let sorts: Vec<String> = modrinth::SORTS
            .iter()
            .map(|(_, key)| cx.t(key).to_owned())
            .collect();
        let current = search.choice;
        let label = sorts[current].clone();
        let picked = cx.dropdown(
            "modrinth-mod-sort",
            Rect::new(x, row, 130.0, BUTTON_H),
            &label,
            true,
            move || (sorts, Some(current)),
        );
        if let Some(choice) = picked.filter(|c| *c != search.choice) {
            search.choice = choice;
            go = true;
        }
        x += 136.0;
        go |= cx.button(
            Rect::new(x, row, 70.0, BUTTON_H),
            cx.t("browse.search"),
            Btn::PRIMARY,
        );
        if cx.button(
            Rect::new(area.right() - 90.0, row, 90.0, BUTTON_H),
            cx.t("browse.website"),
            Btn::NORMAL,
        ) {
            melon_base::platform::open_url(modrinth::MOD_SITE);
        }
        if go || (!search.ran && search.job.is_none()) {
            start_java_mods(search, false, &game, loader);
        }
        // The filter the search runs with: the instance's loader (Quilt runs Fabric's mods
        // too) and Minecraft version.
        let line_y = row + BUTTON_H + 5.0;
        let mut x = area.x;
        x += cx.small(cx.t("browse.filter"), x, line_y, theme::DIM) + 5.0;
        for tag in loader.runs() {
            let name = Loader::of_modrinth(tag).map_or(*tag, Loader::name);
            x += filter_chip(cx, name, x, line_y) + 4.0;
        }
        x += filter_chip(cx, &game, x, line_y) + 6.0;
        let chips = Rect::new(area.x, line_y - 2.0, x - area.x, 11.0);
        cx.tooltip(chips, &cx.tf("browse.filter_tip", &[loader.name(), &game]));
        cx.small_label(
            cx.t("browse.java_mod_note"),
            x,
            line_y,
            area.right() - x,
            theme::FAINT,
        );

        let mods = &self.contents.mods;
        let cards: Vec<Card> = self
            .browse
            .java_mods
            .results
            .iter()
            .map(|hit| Card {
                project: hit.project_id.clone(),
                title: hit.title.clone(),
                version: String::new(),
                // The loaders searched for, not every one the project has.
                api: hit
                    .tagged(loader.runs())
                    .into_iter()
                    .map(|tag| Loader::of_modrinth(tag).map_or(tag, Loader::name))
                    .collect::<Vec<_>>()
                    .join(", "),
                line: hit.description.clone(),
                by: cx.tf("browse.by", &[&hit.author, &hit.downloads.to_string()]),
                icon: hit.icon_url.clone().map_or(Icon::None, Icon::Url),
                page: Some(hit.page()),
                installed: mods.iter().any(|e| {
                    e.source
                        .as_ref()
                        .is_some_and(|r| r.site == Site::Modrinth && r.project == hit.project_id)
                }),
                update: false,
            })
            .collect();
        let list = Rect::new(
            area.x,
            row + BUTTON_H + 18.0,
            area.w,
            area.bottom() - row - BUTTON_H - 18.0,
        );
        let search = &self.browse.java_mods;
        let state = (
            search.job.is_some(),
            search.appending,
            search.more,
            search.error.clone(),
            search.ran,
        );
        let mut scroll = std::mem::take(&mut self.browse.java_mods.scroll);
        let ask = self.cards(cx, textures, list, &cards, &mut scroll, state);
        self.browse.java_mods.scroll = scroll;
        match ask {
            Some(Ask::Install(i)) => {
                let hit = self.browse.java_mods.results[i].clone();
                if let Some(dir) = self.folder(Kind::Mods) {
                    let loaders = loader.runs().iter().map(|l| (*l).to_owned()).collect();
                    let job = modrinth::install_mod(dir, hit.clone(), game, loaders);
                    self.browse
                        .installing
                        .push((hit.project_id, hit.title, job));
                }
            }
            Some(Ask::More) => start_java_mods(&mut self.browse.java_mods, true, &game, loader),
            Some(Ask::Page(url)) => melon_base::platform::open_url(&url),
            None => {}
        }
    }

    fn shader_browse(&mut self, cx: &mut Cx, textures: &mut Textures, area: Rect) {
        let game = self.game();
        let game = game.as_str();
        let search = &mut self.browse.shaders;
        let field = search
            .field
            .get_or_insert_with(|| TextField::new(cx.t("browse.search_hint")));
        let row = area.y;
        let field_w = (area.w - 420.0).max(120.0);
        let mut go = cx
            .field(
                field,
                Rect::new(area.x + 1.0, row + 1.0, field_w - 2.0, BUTTON_H - 2.0),
            )
            .submitted;
        let mut x = area.x + field_w + 6.0;
        let sorts: Vec<String> = modrinth::SORTS
            .iter()
            .map(|(_, key)| cx.t(key).to_owned())
            .collect();
        let current = search.choice;
        let label = sorts[current].clone();
        let picked = cx.dropdown(
            "modrinth-sort",
            Rect::new(x, row, 120.0, BUTTON_H),
            &label,
            true,
            move || (sorts, Some(current)),
        );
        if let Some(choice) = picked.filter(|c| *c != search.choice) {
            search.choice = choice;
            go = true;
        }
        x += 126.0;
        let only = cx.tf("browse.only_version", &[game]);
        let toggle = Rect::new(x, row, 100.0, BUTTON_H);
        if cx.toggle_row(toggle, &only, search.game_only, true) {
            search.game_only = !search.game_only;
            go = true;
        }
        x += 106.0;
        go |= cx.button(
            Rect::new(x, row, 70.0, BUTTON_H),
            cx.t("browse.search"),
            Btn::PRIMARY,
        );
        if cx.button(
            Rect::new(area.right() - 90.0, row, 90.0, BUTTON_H),
            cx.t("browse.website"),
            Btn::NORMAL,
        ) {
            melon_base::platform::open_url(modrinth::SITE);
        }
        if go || (!search.ran && search.job.is_none()) {
            start_shaders(search, false, game);
        }
        cx.small_label(
            cx.t("browse.modrinth_note"),
            area.x,
            row + BUTTON_H + 5.0,
            area.w,
            theme::FAINT,
        );

        let shaders = &self.contents.shaders;
        let cards: Vec<Card> = self
            .browse
            .shaders
            .results
            .iter()
            .map(|hit| Card {
                project: hit.project_id.clone(),
                title: hit.title.clone(),
                version: String::new(),
                api: hit.loaders(),
                line: hit.description.clone(),
                by: cx.tf("browse.by", &[&hit.author, &hit.downloads.to_string()]),
                icon: hit.icon_url.clone().map_or(Icon::None, Icon::Url),
                page: Some(hit.page()),
                installed: shaders.iter().any(|e| {
                    e.source
                        .as_ref()
                        .is_some_and(|r| r.site == Site::Modrinth && r.project == hit.project_id)
                }),
                update: false,
            })
            .collect();
        let list = Rect::new(
            area.x,
            row + BUTTON_H + 18.0,
            area.w,
            area.bottom() - row - BUTTON_H - 18.0,
        );
        let search = &self.browse.shaders;
        let state = (
            search.job.is_some(),
            search.appending,
            search.more,
            search.error.clone(),
            search.ran,
        );
        let mut scroll = std::mem::take(&mut self.browse.shaders.scroll);
        let ask = self.cards(cx, textures, list, &cards, &mut scroll, state);
        self.browse.shaders.scroll = scroll;
        match ask {
            Some(Ask::Install(i)) => {
                let hit = self.browse.shaders.results[i].clone();
                if let Some(dir) = self.folder(Kind::Shaders) {
                    let job = modrinth::install(dir, hit.clone(), game.to_owned());
                    self.browse
                        .installing
                        .push((hit.project_id, hit.title, job));
                }
            }
            Some(Ask::More) => start_shaders(&mut self.browse.shaders, true, game),
            Some(Ask::Page(url)) => melon_base::platform::open_url(&url),
            None => {}
        }
    }

    /// The instance's folder for `kind`, made if missing.
    fn folder(&mut self, kind: Kind) -> Option<PathBuf> {
        let dir = self.contents.game_dir.as_ref()?.join(kind.folder());
        match std::fs::create_dir_all(&dir) {
            Ok(()) => Some(dir),
            Err(error) => {
                self.warn(format!("{}: {error}", dir.display()));
                None
            }
        }
    }

    /// The result list. `state` is (searching, adding a page, more to load, error, searched).
    fn cards(
        &mut self,
        cx: &mut Cx,
        textures: &mut Textures,
        list: Rect,
        cards: &[Card],
        scroll: &mut Scroll,
        state: (bool, bool, bool, Option<String>, bool),
    ) -> Option<Ask> {
        let (searching, appending, more, error, ran) = state;
        cx.frame(list, theme::FIELD, theme::EDGE);
        let inner = Rect::new(list.x + 1.0, list.y + 1.0, list.w - 2.0, list.h - 2.0);
        let failed = error.map(|error| cx.tf("browse.failed", &[&error]));
        if cards.is_empty() || (searching && !appending) {
            let (text, color) = match &failed {
                Some(failed) => (failed.as_str(), theme::DANGER),
                None if searching || !ran => (cx.t("browse.loading"), theme::DIM),
                None => (cx.t("browse.nothing"), theme::DIM),
            };
            cx.paragraph(text, inner.x + 8.0, inner.y + 10.0, inner.w - 16.0, color);
            return None;
        }
        let footer = match (&failed, more) {
            (Some(_), _) => MORE_H + FAILED_H,
            (None, true) => MORE_H,
            (None, false) => 0.0,
        };
        let content_h = cards.len() as f32 * ROW_H + footer;
        let top = scroll.begin(cx, inner, content_h);
        let mut ask = None;
        for (i, card) in cards.iter().enumerate() {
            let row = Rect::new(inner.x, top + i as f32 * ROW_H, inner.w - 3.0, ROW_H);
            if row.bottom() < inner.y || row.y > inner.bottom() {
                continue;
            }
            if cx.hot(row) {
                cx.fill(row, theme::alpha(theme::HOVER, 0.5));
            }
            cx.fill(
                Rect::new(row.x + 6.0, row.bottom() - 1.0, row.w - 12.0, 1.0),
                theme::alpha(theme::EDGE, 0.6),
            );
            let icon = Rect::new(row.x + 6.0, row.y + (ROW_H - ICON) / 2.0, ICON, ICON);
            draw_icon(cx, textures, &mut self.icons, &card.icon, &card.title, icon);
            let mid = row.y + (ROW_H - BUTTON_H) / 2.0;
            let install = Rect::new(row.right() - 84.0, mid, 78.0, BUTTON_H);
            let running = self
                .browse
                .installing
                .iter()
                .find(|(project, _, _)| *project == card.project);
            let label = match running {
                Some((_, _, job)) => job.fraction().map_or_else(
                    || cx.t("browse.downloading").to_owned(),
                    |f| format!("{:.0} %", f * 100.0),
                ),
                None if card.installed => cx.t("browse.installed_tag").to_owned(),
                None if card.update => cx.t("browse.update").to_owned(),
                None => cx.t("browse.install").to_owned(),
            };
            let btn = if card.installed || running.is_some() {
                Btn::NORMAL.enabled(false)
            } else {
                Btn::PRIMARY
            };
            if cx.button(install, &label, btn) {
                ask = Some(Ask::Install(i));
            }
            let mut text_right = install.x - 8.0;
            if let Some(page) = &card.page {
                let open = Rect::new(install.x - 6.0 - 50.0, mid, 50.0, BUTTON_H);
                if cx.button(open, cx.t("browse.page"), Btn::NORMAL.small()) {
                    ask = Some(Ask::Page(page.clone()));
                }
                text_right = open.x - 8.0;
            }
            let text_x = icon.right() + 8.0;
            let text_w = text_right - text_x;
            title_line(
                cx,
                (&card.title, &card.version, &card.api),
                text_x,
                row.y + 6.0,
                text_w,
                theme::TEXT,
            );
            cx.small_label(&card.line, text_x, row.y + 19.0, text_w, theme::DIM);
            cx.small_label(&card.by, text_x, row.y + 29.0, text_w, theme::FAINT);
        }
        if footer > 0.0 {
            let mut y = top + cards.len() as f32 * ROW_H + 5.0;
            if let Some(failed) = &failed {
                cx.small_label(failed, inner.x + 8.0, y, inner.w - 16.0, theme::DANGER);
                y += FAILED_H;
            }
            let rect = Rect::new(inner.x + (inner.w - 140.0) / 2.0, y, 140.0, BUTTON_H);
            let label = if appending {
                cx.t("browse.loading")
            } else {
                cx.t("browse.more")
            };
            if cx.button(rect, label, Btn::NORMAL.enabled(!searching)) {
                ask = Some(Ask::More);
            }
        }
        scroll.end(cx, inner, content_h);
        ask
    }
}

fn start_mods(search: &mut Search<melon::Mod>) {
    let text = search.text(false);
    let category = search.choice.checked_sub(1).map(|i| melon::CATEGORIES[i].0);
    search.start(false, move || Ok((melon::search(&text, category)?, false)));
}

fn start_plugins(search: &mut Search<pumpkin::Plugin>, more: bool) {
    let text = search.text(more);
    let category = search.choice.checked_sub(1).map(|i| pumpkin::CATEGORIES[i]);
    let page = if more {
        search.results.len() / pumpkin::PAGE + 1
    } else {
        1
    };
    search.start(more, move || {
        let plugins = pumpkin::search(&text, category, page)?;
        let more = plugins.len() == pumpkin::PAGE;
        Ok((plugins, more))
    });
}

fn start_shaders(search: &mut Search<modrinth::Hit>, more: bool, game: &str) {
    let text = search.text(more);
    let index = modrinth::SORTS[search.choice].0;
    let offset = if more { search.results.len() } else { 0 };
    let game = search.game_only.then(|| game.to_owned());
    search.start(more, move || {
        let results = modrinth::search(&text, index, offset, game.as_deref())?;
        let more = offset + results.hits.len() < results.total_hits;
        Ok((results.hits, more))
    });
}

#[cfg(test)]
impl ContentMenu {
    /// Shows the Java mod search with `hits` found, without asking Modrinth.
    pub(crate) fn show_java_mods_found(&mut self, hits: Vec<modrinth::Hit>) {
        self.kind = Kind::Mods;
        self.view = super::View::Browse;
        self.browse.java_mods.ran = true;
        self.browse.java_mods.results = hits;
    }
}

/// A filter as a small framed word on the line under the search; returns its width.
fn filter_chip(cx: &mut Cx, text: &str, x: f32, y: f32) -> f32 {
    let w = (cx.text_width(text) * crate::ui::kit::SMALL + 8.0).round();
    cx.frame(
        Rect::new(x, y - 2.0, w, 11.0),
        theme::ACCENT_SOFT,
        theme::alpha(theme::ACCENT, 0.6),
    );
    cx.small(text, x + 4.0, y, theme::TEXT);
    w
}

fn start_java_mods(search: &mut Search<modrinth::Hit>, more: bool, game: &str, loader: Loader) {
    let text = search.text(more);
    let index = modrinth::SORTS[search.choice].0;
    let offset = if more { search.results.len() } else { 0 };
    let game = game.to_owned();
    search.start(more, move || {
        let results = modrinth::search_mods(&text, index, offset, Some(&game), loader.runs())?;
        let more = offset + results.hits.len() < results.total_hits;
        Ok((results.hits, more))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish(search: &mut Search<u32>) {
        while search.job.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            search.poll();
        }
    }

    #[test]
    fn a_search_ends_after_its_last_page() {
        let mut search = Search::default();
        search.start(false, || Ok((vec![1, 2], true)));
        finish(&mut search);
        search.start(true, || Err("offline".to_owned()));
        assert!(search.appending);
        finish(&mut search);
        assert_eq!((search.results.len(), search.more), (2, true), "try again");
        search.start(true, || Ok((vec![3], false)));
        finish(&mut search);
        assert_eq!(search.results, [1, 2, 3]);
        assert!(!search.appending && !search.more && search.error.is_none());
    }
}
