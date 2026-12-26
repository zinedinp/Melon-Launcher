//! The content menu of an instance: its mods, plugins and shader packs on three tabs, each
//! with what is installed, what can be downloaded, and for mods an export.

mod browse;
mod export;
mod mod_page;
mod rows;
mod tabs;

use super::kit::icons;
use super::kit::theme;
use super::kit::{BUTTON_H, Btn, Cx, Rect, Scroll};
use super::shell::Shell;
use super::textures::{self, Textures};
use crate::content::hashes::{Hash, Hashes};
use crate::content::{Contents, Icon, JavaGame, Kind};
use crate::web::Icons;
use crate::web::identify::Identify;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tabs::Segment;

/// How long a note under the tabs stays.
const NOTE: Duration = Duration::from_secs(4);
/// How long a second press confirms a delete.
const CONFIRM: Duration = Duration::from_secs(3);
/// How often the instance's folders are looked at for changes from outside.
const WATCH: Duration = Duration::from_secs(1);

/// What a tab shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Installed,
    Browse,
    Export,
}

/// What the menu needs of the instance it is open for.
pub struct Instance {
    pub name: String,
    pub game: String,
    pub engine: String,
    pub home: PathBuf,
}

pub struct ContentMenu {
    pub contents: Contents,
    kind: Kind,
    view: View,
    scroll: Scroll,
    hashes: Hashes,
    icons: Icons,
    browse: browse::Browse,
    identify: Identify,
    watched_at: Instant,
    export: export::ExportView,
    /// A short message: copied, installed, failed.
    note: Option<(String, bool, Instant)>,
    /// The mod page open over the installed mods.
    page: Option<mod_page::ModPage>,
    /// The file a first press on its delete button armed, and when.
    confirm: Option<(PathBuf, Instant)>,
}

impl ContentMenu {
    pub fn new(home: &Path) -> Self {
        Self {
            contents: Contents::default(),
            kind: Kind::Mods,
            view: View::Installed,
            scroll: Scroll::default(),
            hashes: Hashes::default(),
            icons: Icons::new(home),
            browse: browse::Browse::default(),
            identify: Identify::default(),
            watched_at: Instant::now(),
            export: export::ExportView::default(),
            note: None,
            page: None,
            confirm: None,
        }
    }

    /// Another instance was selected: its folder, the `options.txt` its game reads, and for a
    /// Java instance its game.
    pub fn set_instance(&mut self, target: Option<(PathBuf, PathBuf, Option<JavaGame>)>) {
        let Some((game_dir, options, java)) = target else {
            self.contents = Contents::default();
            return;
        };
        if self.contents.game_dir.as_ref() != Some(&game_dir) {
            self.scroll.reset();
            self.page = None;
        }
        if self.contents.java != java {
            // Searches for another game's mods and packs.
            self.browse.forget_game();
        }
        if !Kind::of(java.is_some()).contains(&self.kind) {
            self.kind = Kind::Mods;
        }
        if java.is_some() && self.view == View::Export {
            self.view = View::Installed;
        }
        self.contents = Contents::load(game_dir, options, java);
    }

    /// Opens on `kind`'s installed list.
    pub fn open(&mut self, kind: Kind) {
        if self.kind != kind {
            self.scroll.reset();
        }
        self.kind = kind;
        self.view = View::Installed;
        self.page = None;
        self.contents.reload();
    }

    /// Takes in what was put into or taken out of the folders by hand.
    pub fn watch(&mut self) {
        if self.watched_at.elapsed() >= WATCH {
            self.contents.reload_changed();
            self.watched_at = Instant::now();
        }
    }

    pub fn count(&self, kind: Kind) -> usize {
        self.contents.entries(kind).len()
    }

    /// Switched-on mods shipped as source code, which the game builds with Rust.
    pub fn source_mods(&self) -> usize {
        self.contents.source_mods()
    }

    fn say(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), false, Instant::now()));
    }

    fn warn(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), true, Instant::now()));
    }

    /// Whether a delete of `path` waits for its second press.
    fn confirming(&self, path: &Path) -> bool {
        self.confirm
            .as_ref()
            .is_some_and(|(armed, at)| armed == path && at.elapsed() < CONFIRM)
    }

    /// True on the second press within [`CONFIRM`]; the first press arms it.
    fn confirmed(&mut self, path: &Path) -> bool {
        if self.confirming(path) {
            self.confirm = None;
            return true;
        }
        self.confirm = Some((path.to_path_buf(), Instant::now()));
        false
    }

    /// Deletes row `index` of `kind` and says so.
    fn delete(&mut self, cx: &Cx, kind: Kind, index: usize) {
        let name = self
            .contents
            .entries(kind)
            .get(index)
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        match self.contents.delete(kind, index) {
            Ok(()) => self.say(cx.tf("content.deleted", &[&name])),
            Err(error) => self.warn(error),
        }
    }

    /// Why a mod written for mod API `api` stays off.
    fn foreign_note(cx: &Cx, api: u32) -> String {
        let game = crate::content::mods::game_api().to_string();
        cx.tf("content.foreign_api", &[&api.to_string(), &game])
    }

    /// The SHA-256 of a file, once it is worked out.
    fn sha(&mut self, path: &Path, stamp: Option<crate::content::hashes::Stamp>) -> Hash<'_> {
        match stamp {
            Some(stamp) => self.hashes.get(path, stamp),
            None => Hash::Failed,
        }
    }
}

/// An entry's or a hit's icon: a mod zip's `icon.png`, a cached web picture, else its initial.
fn draw_icon(
    cx: &mut Cx,
    textures: &mut Textures,
    web: &mut Icons,
    icon: &Icon,
    name: &str,
    rect: Rect,
) {
    let texture = match icon {
        Icon::Zip(zip, name) => textures.get(&format!("mod:{}:{name}", zip.display()), || {
            textures::png_in_zip(zip, name)
        }),
        Icon::Url(url) => web
            .file(url)
            .and_then(|path| textures.get(&format!("web:{url}"), || textures::image_file(&path))),
        Icon::None => None,
    };
    match texture {
        Some(texture) => cx.image(texture, rect),
        None => cx.initial(rect, name, name),
    }
}

/// The tab label of `kind`.
fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Mods => "content.mods",
        Kind::Plugins => "content.plugins",
        Kind::Shaders => "content.shaders",
    }
}

impl Shell {
    /// The content menu over the window.
    pub(super) fn content_menu(&mut self, cx: &mut Cx, sheet: Rect) {
        let Some(instance) = self.selected().cloned() else {
            self.page = super::shell::Page::Main;
            return;
        };
        let rust_missing = self.rust_missing();
        let no_toolchain =
            rust_missing && matches!(self.rust.get(), Some(crate::toolchain::Rust::NoToolchain));
        let title = cx.tf("content.title", &[&instance.name]);
        let body = self.sheet(cx, sheet, &title);
        let info = Instance {
            name: instance.name.clone(),
            game: match instance.is_java() {
                true => instance
                    .java_version
                    .clone()
                    .unwrap_or_else(|| melon_base::home::VERSION.to_owned()),
                false => instance
                    .version
                    .clone()
                    .unwrap_or_else(|| "latest".to_owned()),
            },
            engine: if instance.is_java() { "java" } else { "melon" }.to_owned(),
            home: self.home.clone(),
        };
        let menu = &mut self.content;
        menu.hashes.poll();
        menu.icons.poll();
        menu.poll_jobs(cx);

        let x = body.x + 8.0;
        let mut y = body.y + 8.0;
        let right = body.right() - 8.0;
        let side = 2.0 * BUTTON_H + 10.0;
        let java = menu.contents.java.is_some();
        let shown = Kind::of(java);
        let kinds: Vec<Segment> = shown
            .iter()
            .copied()
            .map(|kind| Segment {
                label: cx.t(kind_key(kind)),
                count: Some(menu.count(kind)),
                selected: menu.kind == kind,
            })
            .collect();
        let row = Rect::new(x + side, y, right - x - 2.0 * side, tabs::KIND_H);
        if let Some(i) = tabs::kind_bar(cx, row, &kinds) {
            menu.kind = shown[i];
            menu.scroll.reset();
            menu.page = None;
            if menu.view == View::Export && menu.kind != Kind::Mods {
                menu.view = View::Installed;
            }
        }
        let button_y = y + (tabs::KIND_H - BUTTON_H) / 2.0;
        let open = Rect::new(right - BUTTON_H, button_y, BUTTON_H, BUTTON_H);
        if cx.button(open, "", Btn::NORMAL.icon(icons::FOLDER))
            && let Some(dir) = &menu.contents.game_dir
        {
            let folder = dir.join(menu.kind.folder());
            let _ = std::fs::create_dir_all(&folder);
            melon_base::platform::open_dir(&folder);
        }
        cx.tooltip(open, cx.t("content.open_folder"));
        let reload = Rect::new(open.x - 2.0 - BUTTON_H, button_y, BUTTON_H, BUTTON_H);
        if cx.button(reload, "", Btn::GHOST.icon(icons::UPDATE)) {
            menu.contents.reload();
            menu.identify.forget();
            menu.page = None;
        }
        cx.tooltip(reload, cx.t("content.reload"));

        y += tabs::KIND_H + 6.0;
        let mut views = vec![
            (View::Installed, "content.installed"),
            (View::Browse, "content.browse"),
        ];
        // A Melon mod list to share; a Java instance's jars are no such list.
        if menu.kind == Kind::Mods && !java {
            views.push((View::Export, "content.export"));
        }
        let segments: Vec<Segment> = views
            .iter()
            .map(|(view, key)| Segment {
                label: cx.t(key),
                count: None,
                selected: menu.view == *view,
            })
            .collect();
        let (picked, start) =
            tabs::view_bar(cx, Rect::new(x, y, right - x, tabs::VIEW_H), &segments);
        if let Some(i) = picked {
            menu.view = views[i].0;
            menu.page = None;
        }
        if let Some((text, warn, at)) = &menu.note {
            if at.elapsed() < NOTE {
                let color = if *warn { theme::DANGER } else { theme::ACCENT };
                cx.small_label(text, x, y + 5.0, start - x - 8.0, color);
            } else {
                menu.note = None;
            }
        }
        y += tabs::VIEW_H + 2.0;
        cx.fill(Rect::new(body.x + 1.0, y, body.w - 2.0, 1.0), theme::EDGE);
        y += 8.0;
        let area = Rect::new(x, y, right - x, body.bottom() - 8.0 - y);

        let mut guide = false;
        match menu.view {
            View::Installed => {
                let mut top = area.y;
                if rust_missing && menu.kind == Kind::Mods {
                    let strip = Rect::new(area.x, top, area.w, 28.0);
                    guide = rust_strip(cx, strip, no_toolchain);
                    top = strip.bottom() + 4.0;
                }
                let list = Rect::new(area.x, top, area.w, area.bottom() - top);
                if menu.page.is_some() {
                    menu.page_view(cx, &mut self.textures, list);
                } else {
                    menu.installed(cx, &mut self.textures, list);
                }
            }
            View::Browse => menu.browse_view(cx, &mut self.textures, area),
            View::Export => menu.export_view(cx, area, &info),
        }
        if guide {
            self.rust_guide = true;
        }
    }
}

/// The warning that source-code mods need Rust. True when its guide button was pressed.
fn rust_strip(cx: &mut Cx, strip: Rect, no_toolchain: bool) -> bool {
    cx.frame(
        strip,
        theme::alpha(theme::WARN, 0.08),
        theme::alpha(theme::WARN, 0.5),
    );
    let guide_w = 76.0;
    let text_w = strip.w - guide_w - 14.0;
    cx.small_label(
        cx.t("content.rust_needed"),
        strip.x + 6.0,
        strip.y + 6.0,
        text_w,
        theme::WARN,
    );
    let why = if no_toolchain {
        "content.rust_no_toolchain"
    } else {
        "content.rust_missing"
    };
    cx.small_label(cx.t(why), strip.x + 6.0, strip.y + 16.0, text_w, theme::DIM);
    let guide = Rect::new(
        strip.right() - guide_w - 5.0,
        strip.y + 5.0,
        guide_w,
        BUTTON_H,
    );
    cx.button(guide, cx.t("content.rust_guide"), Btn::NORMAL.small())
}
