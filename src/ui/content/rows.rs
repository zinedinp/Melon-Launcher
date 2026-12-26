//! The installed list: one row per mod, plugin or shader pack with icon, name, version, API,
//! description, SHA-256, copy, settings, delete and its switch.

use super::{ContentMenu, draw_icon};
use crate::content::hashes::Hash;
use crate::content::{Entry, Kind};
use crate::ui::kit::icons;
use crate::ui::kit::theme;
use crate::ui::kit::{Btn, Cx, Rect, SMALL};
use crate::ui::textures::Textures;

pub(super) const ROW_H: f32 = 44.0;
pub(super) const ICON: f32 = 32.0;
/// Hex digits the SHA field shows.
const SHA_SHOWN: usize = 8;
const SHA_W: f32 = 66.0;
const COPY_W: f32 = 44.0;
const SMALL_BTN: f32 = 18.0;

/// What a row asks for.
enum Ask {
    Switch(usize),
    Copy(String),
    CopySha(String),
    Config(std::path::PathBuf),
    /// A mod's page.
    Open(usize),
    /// Delete, on the second press.
    Delete(usize),
}

/// A small framed tag after a name: the API or the format.
pub(super) fn badge(cx: &mut Cx, text: &str, x: f32, y: f32, max: f32) -> f32 {
    if text.is_empty() || max < 20.0 {
        return 0.0;
    }
    let text = cx.fit(text, (max - 6.0) / SMALL);
    let w = cx.text_width(&text) * SMALL + 6.0;
    cx.frame(Rect::new(x, y - 2.0, w, 10.0), theme::RAISED, theme::EDGE);
    cx.small(&text, x + 3.0, y, theme::DIM);
    w
}

/// Name, version and badge on one line, cut to `w`.
pub(super) fn title_line(
    cx: &mut Cx,
    (name, version, badge_text): (&str, &str, &str),
    x: f32,
    y: f32,
    w: f32,
    color: theme::Color,
) {
    let name_w = (cx.text_width(name)).min(w * 0.6);
    cx.label(name, x, y, name_w + 1.0, color);
    let mut at = x + name_w + 6.0;
    if !version.is_empty() {
        let version = cx.fit(version, (x + w - at) * 0.5 / SMALL);
        let vw = cx.small(&version, at, y + 1.0, theme::DIM);
        at += vw + 6.0;
    }
    badge(cx, badge_text, at, y + 1.0, x + w - at);
}

impl ContentMenu {
    pub(super) fn installed(&mut self, cx: &mut Cx, textures: &mut Textures, list: Rect) {
        cx.frame(list, theme::FIELD, theme::EDGE);
        let inner = Rect::new(list.x + 1.0, list.y + 1.0, list.w - 2.0, list.h - 2.0);
        let kind = self.kind;
        let count = self.contents.entries(kind).len();
        if count == 0 {
            let key = match kind {
                Kind::Mods if self.contents.java.is_some() => "content.no_java_mods",
                Kind::Mods => "content.no_mods",
                Kind::Plugins => "content.no_plugins",
                Kind::Shaders => "content.no_shaders",
            };
            cx.paragraph(
                cx.t(key),
                inner.x + 8.0,
                inner.y + 10.0,
                inner.w - 16.0,
                theme::DIM,
            );
            return;
        }
        let content_h = count as f32 * ROW_H;
        let mut scroll = std::mem::take(&mut self.scroll);
        let top = scroll.begin(cx, inner, content_h);
        let mut ask = None;
        for i in 0..count {
            let row = Rect::new(inner.x, top + i as f32 * ROW_H, inner.w - 3.0, ROW_H);
            if row.bottom() < inner.y || row.y > inner.bottom() {
                continue;
            }
            let entry = self.contents.entries(kind)[i].clone();
            if let Some(wanted) = self.row(cx, textures, kind, i, &entry, row) {
                ask = Some(wanted);
            }
        }
        scroll.end(cx, inner, content_h);
        self.scroll = scroll;
        match ask {
            Some(Ask::Switch(i)) => {
                if let Err(error) = self.contents.switch(kind, i) {
                    self.warn(error);
                }
            }
            Some(Ask::Copy(line)) => {
                melon_base::platform::copy_to_clipboard(&line);
                self.say(cx.t("content.copied"));
            }
            Some(Ask::CopySha(sha)) => {
                melon_base::platform::copy_to_clipboard(&sha);
                self.say(cx.t("content.sha_copied"));
            }
            Some(Ask::Open(i)) => self.open_page(i, cx.tr.language().code()),
            Some(Ask::Delete(i)) => self.delete(cx, kind, i),
            Some(Ask::Config(path)) => {
                if path.is_dir() {
                    melon_base::platform::open_dir(&path);
                } else if let Err(error) = open::that(&path) {
                    self.warn(format!("{}: {error}", path.display()));
                }
            }
            None => {}
        }
    }

    fn row(
        &mut self,
        cx: &mut Cx,
        textures: &mut Textures,
        kind: Kind,
        index: usize,
        entry: &Entry,
        row: Rect,
    ) -> Option<Ask> {
        let mut ask = None;
        if cx.hot(row) {
            cx.fill(row, theme::alpha(theme::HOVER, 0.5));
        }
        cx.fill(
            Rect::new(row.x + 6.0, row.bottom() - 1.0, row.w - 12.0, 1.0),
            theme::alpha(theme::EDGE, 0.6),
        );
        let icon = Rect::new(row.x + 6.0, row.y + (ROW_H - ICON) / 2.0, ICON, ICON);
        draw_icon(
            cx,
            textures,
            &mut self.icons,
            &entry.icon,
            &entry.name,
            icon,
        );

        let mid = row.y + (ROW_H - SMALL_BTN) / 2.0;
        let toggle = Rect::new(row.right() - 26.0, row.y, 20.0, ROW_H);
        let delete = Rect::new(toggle.x - 6.0 - SMALL_BTN, mid, SMALL_BTN, SMALL_BTN);
        let config = Rect::new(delete.x - 4.0 - SMALL_BTN, mid, SMALL_BTN, SMALL_BTN);
        let copy = Rect::new(config.x - 4.0 - COPY_W, mid, COPY_W, SMALL_BTN);
        let sha_rect = Rect::new(copy.x - 4.0 - SHA_W, mid, SHA_W, SMALL_BTN);

        let foreign = entry
            .foreign_api
            .map(|api| ContentMenu::foreign_note(cx, api));
        if let Some(on) = entry.enabled {
            let follows = entry.from_mod.is_some();
            let switchable = entry.error.is_none() && !follows && foreign.is_none();
            if cx.toggle(toggle, on, switchable) {
                ask = Some(Ask::Switch(index));
            }
            let tip = match (kind, &foreign) {
                (_, Some(note)) => note.as_str(),
                _ if follows => cx.t("content.follows_mod"),
                (Kind::Shaders, _) => cx.t("content.shader_pick"),
                _ => cx.t("content.switch"),
            };
            cx.tooltip(toggle, tip);
        }
        let armed = self.confirming(&entry.path);
        let look = if armed { Btn::DANGER } else { Btn::GHOST };
        if cx.button(delete, "", look.icon(icons::TRASH)) && self.confirmed(&entry.path) {
            ask = Some(Ask::Delete(index));
        }
        cx.tooltip(
            delete,
            cx.t(if armed {
                "content.delete_sure"
            } else {
                "content.delete"
            }),
        );
        let manifest = entry
            .installed
            .as_ref()
            .and_then(|i| i.manifest.as_ref().ok());
        let mod_config = manifest.is_some_and(|m| m.provides.config);
        if cx.button(
            config,
            "",
            Btn::NORMAL
                .icon(icons::GEAR)
                .enabled(entry.config.is_some() || mod_config),
        ) {
            if mod_config {
                ask = Some(Ask::Open(index));
            } else if let Some(path) = &entry.config {
                ask = Some(Ask::Config(path.clone()));
            }
        }
        let has_config = entry.config.is_some() || mod_config;
        cx.tooltip(
            config,
            cx.t(if has_config {
                "content.config"
            } else {
                "content.no_config"
            }),
        );

        let sha = self.sha(&entry.path, entry.stamp);
        let (label, full) = match sha {
            Hash::Done(hash) => (
                hash[..SHA_SHOWN.min(hash.len())].to_owned(),
                Some(hash.to_owned()),
            ),
            Hash::Pending => ("...".to_owned(), None),
            Hash::Failed => ("-".to_owned(), None),
        };
        if cx.button(copy, cx.t("content.copy"), Btn::NORMAL.small()) {
            ask = Some(Ask::Copy(entry.info_line(full.as_deref())));
        }
        cx.tooltip(copy, cx.t("content.copy_tip"));
        if cx.button(sha_rect, &label, Btn::GHOST.small().enabled(full.is_some()))
            && let Some(full) = &full
        {
            ask = Some(Ask::CopySha(full.clone()));
        }
        let tip = match &full {
            Some(full) => cx.tf("content.sha_tip", &[full]),
            None if entry.stamp.is_none() => cx.t("content.sha_folder").to_owned(),
            None => cx.t("content.sha_pending").to_owned(),
        };
        cx.tooltip(sha_rect, &tip);

        let text_x = icon.right() + 8.0;
        let text_w = sha_rect.x - 8.0 - text_x;
        let color = match (&entry.error, entry.enabled) {
            (Some(_), _) => theme::DANGER,
            _ if foreign.is_some() => theme::FAINT,
            (None, Some(false)) => theme::FAINT,
            _ => theme::TEXT,
        };
        title_line(
            cx,
            (
                &entry.name,
                &entry.version,
                entry.api.as_deref().unwrap_or(""),
            ),
            text_x,
            row.y + 6.0,
            text_w,
            color,
        );
        let (description, tone) = match &foreign {
            Some(note) => (note.clone(), theme::WARN),
            None => (Self::description(cx, kind, entry), theme::DIM),
        };
        cx.small_label(&description, text_x, row.y + 19.0, text_w, tone);
        let mut detail = match (manifest, &entry.from_mod) {
            (Some(manifest), _) => {
                let side = match manifest.info.side {
                    pumpkin_mod::Side::Client => cx.t("mod.side.client"),
                    pumpkin_mod::Side::Server => cx.t("mod.side.server"),
                    pumpkin_mod::Side::Both => cx.t("mod.side.both"),
                };
                format!(
                    "{} - {} - {side}",
                    entry.file,
                    super::mod_page::provides(cx, manifest)
                )
            }
            (None, Some(name)) => cx.tf("content.from_mod", &[name]),
            (None, None) if entry.stamp.is_none() && kind == Kind::Shaders => {
                format!("{} - {}", entry.file, cx.t("content.shader_folder"))
            }
            (None, None) => entry.file.clone(),
        };
        if let Some(source) = &entry.source {
            detail = format!("{detail} - {}", source.site.label());
        }
        cx.small_label(&detail, text_x, row.y + 29.0, text_w, theme::FAINT);
        // A press on the rest of a mod's row opens its page.
        if ask.is_none()
            && manifest.is_some()
            && cx.clicked(Rect::new(row.x, row.y, sha_rect.x - row.x, ROW_H))
        {
            ask = Some(Ask::Open(index));
        }
        if manifest.is_some() {
            cx.tooltip(
                Rect::new(text_x, row.y, text_w, ROW_H),
                cx.t("content.mod_page"),
            );
        }
        ask
    }

    /// The line under a row's name: its error, a pack's state, else its description.
    fn description(cx: &Cx, kind: Kind, entry: &Entry) -> String {
        match (&entry.error, kind) {
            (Some(error), _) => error.clone(),
            (None, Kind::Shaders) if entry.description.is_empty() => cx
                .t(if entry.enabled == Some(true) {
                    "content.shader_active"
                } else {
                    "content.shader_off"
                })
                .to_owned(),
            (None, _) => entry.description.clone(),
        }
    }
}
