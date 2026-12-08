//! The mods tab's export: the mod list as text to copy, and a modpack zip with the files and,
//! as picked, configs, plugins, shader packs and options.

use super::{ContentMenu, Instance};
use crate::content::export::{self, Pack, Parts};
use crate::content::hashes::Hash;
use crate::ui::kit::theme;
use crate::ui::kit::{BUTTON_H, Btn, Cx, LINE, Rect, SMALL, Scroll};
use crate::web::Job;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct ExportView {
    parts: Parts,
    job: Option<Job<(PathBuf, usize)>>,
    scroll: Scroll,
}

impl ContentMenu {
    /// Takes in a finished export and opens its folder.
    pub(super) fn poll_export(&mut self, cx: &Cx) {
        let Some(done) = self.export.job.as_ref().and_then(Job::poll) else {
            return;
        };
        self.export.job = None;
        match done {
            Ok((path, files)) => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.say(cx.tf("export.done", &[&name, &files.to_string()]));
                if let Some(dir) = path.parent() {
                    melon_base::platform::open_dir(dir);
                }
            }
            Err(error) => self.warn(error),
        }
    }

    pub(super) fn export_view(&mut self, cx: &mut Cx, area: Rect, info: &Instance) {
        let half = ((area.w - 16.0) / 2.0).floor();
        let left = Rect::new(area.x, area.y, half, area.h);
        let right = Rect::new(area.x + half + 16.0, area.y, area.w - half - 16.0, area.h);

        let y = cx.section(cx.t("export.list"), left.x, left.y, left.w);
        let mods = self.contents.mods.clone();
        let mut known = HashMap::new();
        let mut pending = false;
        for entry in &mods {
            match self.sha(&entry.path, entry.stamp) {
                Hash::Done(hash) => {
                    known.insert(entry.path.clone(), hash.to_owned());
                }
                Hash::Pending => pending = true,
                Hash::Failed => {}
            }
        }
        let text = export::list_text(&mods, |entry| known.get(&entry.path).cloned());
        let copy = Rect::new(left.x, left.bottom() - BUTTON_H, 110.0, BUTTON_H);
        let box_rect = Rect::new(left.x, y + 2.0, left.w, copy.y - 6.0 - y - 2.0);
        cx.frame(box_rect, theme::FIELD, theme::EDGE);
        let inner = Rect::new(
            box_rect.x + 6.0,
            box_rect.y + 6.0,
            box_rect.w - 12.0,
            box_rect.h - 12.0,
        );
        let lines: Vec<&str> = if mods.is_empty() {
            Vec::new()
        } else {
            text.lines().collect()
        };
        let line_h = LINE * SMALL + 2.0;
        let content_h = lines.len() as f32 * line_h;
        let mut scroll = std::mem::take(&mut self.export.scroll);
        let top = scroll.begin(cx, inner, content_h);
        if lines.is_empty() {
            cx.paragraph(
                cx.t("content.no_mods"),
                inner.x,
                inner.y,
                inner.w,
                theme::DIM,
            );
        }
        for (i, line) in lines.iter().enumerate() {
            cx.small_label(
                line,
                inner.x,
                top + i as f32 * line_h,
                inner.w - 4.0,
                theme::TEXT,
            );
        }
        scroll.end(cx, inner, content_h);
        self.export.scroll = scroll;
        if cx.button(
            copy,
            cx.t("export.copy_list"),
            Btn::NORMAL.enabled(!mods.is_empty()),
        ) {
            melon_base::platform::copy_to_clipboard(&text);
            self.say(cx.t("content.copied"));
        }
        if pending {
            cx.small_label(
                cx.t("export.hashing"),
                copy.right() + 8.0,
                copy.y + 5.0,
                left.right() - copy.right() - 8.0,
                theme::FAINT,
            );
        }

        let mut y = cx.section(cx.t("export.modpack"), right.x, right.y, right.w);
        y += cx.paragraph(cx.t("export.modpack_hint"), right.x, y, right.w, theme::DIM) + 8.0;
        cx.small_label(
            cx.t("export.part.mods"),
            right.x,
            y + 5.0,
            right.w - 28.0,
            theme::FAINT,
        );
        y += 20.0;
        for (part, key) in Parts::ALL {
            if cx.toggle_row(
                Rect::new(right.x, y, right.w, 18.0),
                cx.t(key),
                self.export.parts.contains(part),
                true,
            ) {
                self.export.parts.toggle(part);
            }
            y += 20.0;
        }
        y += 8.0;
        let busy = self.export.job.is_some();
        let label = if busy {
            cx.t("export.running")
        } else {
            cx.t("export.start")
        };
        let start = Rect::new(right.x, y, 150.0, BUTTON_H);
        if cx.button(
            start,
            label,
            Btn::PRIMARY.enabled(!busy && self.contents.game_dir.is_some()),
        ) {
            self.start_export(info);
        }
        let dest_dir = info.home.join("exports");
        cx.small_label(
            &cx.tf("export.where", &[&dest_dir.display().to_string()]),
            right.x,
            start.bottom() + 6.0,
            right.w,
            theme::FAINT,
        );
    }

    fn start_export(&mut self, info: &Instance) {
        let Some(game_dir) = self.contents.game_dir.clone() else {
            return;
        };
        let pack = Pack {
            name: info.name.clone(),
            game: info.game.clone(),
            engine: info.engine.clone(),
            game_dir,
            options: self.contents.options.clone(),
            mods: self.contents.mods.clone(),
            plugins: self.contents.plugins.clone(),
            shaders: self.contents.shaders.clone(),
            parts: self.export.parts,
        };
        let dest = export::dest(&info.home, &info.name);
        self.export.job = Some(Job::spawn(move |_| {
            let files = export::write(&pack, &dest)?;
            Ok((dest, files))
        }));
    }
}
