//! The right column: the selected instance. Head and actions on top, then what is in it (buttons
//! that open the content menu) and what it is (version, folders, statistics, sharing).

use super::asked::Known;
use super::instance_grid::icon_key;
use super::kit::Rect;
use super::kit::icons;
use super::kit::theme;
use super::kit::{BUTTON_H, Btn, Cx, GAP};
use super::picker::Pick;
use super::shell::{Action, Page, Purpose, Shell, Status};
use crate::catalog;
use crate::content::Kind as ContentKind;
use crate::play::PlayState;
use crate::store::instances::{self, Instance, LOCAL_VERSION};
use crate::store::shared::{self, Kind};
use std::path::Path;

const HEAD_H: f32 = 48.0;
/// A content button's row.
const CONTENT_ROW: f32 = 24.0;
const ROW: f32 = 18.0;
const MEMORY_STEPS: [u32; 6] = [1024, 2048, 3072, 4096, 6144, 8192];
/// Folders an instance has buttons for: text key and path under the instance.
const FOLDERS: [(&str, &str); 8] = [
    ("folder.instance", ""),
    ("folder.worlds", "saves"),
    ("folder.mods", "mods"),
    ("folder.plugins", "plugins"),
    ("folder.resourcepacks", "resourcepacks"),
    ("folder.logs", "logs"),
    ("folder.screenshots", "screenshots"),
    ("folder.shaders", "shaderpacks"),
];

fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Saves => "folder.worlds",
        Kind::ResourcePacks => "folder.resourcepacks",
        Kind::Mods => "folder.mods",
        Kind::Plugins => "folder.plugins",
        Kind::ShaderPacks => "folder.shaders",
    }
}

impl Shell {
    pub(super) fn instance_panel(
        &mut self,
        cx: &mut Cx,
        area: Rect,
        status: &Status,
        out: &mut Vec<Action>,
    ) {
        cx.frame(area, theme::PANEL, theme::EDGE);
        let Some(instance) = self.selected().cloned() else {
            let rect = Rect::new(area.x + 16.0, area.y + 24.0, area.w - 32.0, 40.0);
            cx.text(cx.t("panel.none"), rect.x, rect.y, theme::TEXT);
            cx.paragraph(
                cx.t("panel.none_hint"),
                rect.x,
                rect.y + 14.0,
                rect.w,
                theme::DIM,
            );
            let create = Rect::new(rect.x, rect.y + 44.0, 110.0, BUTTON_H);
            if cx.button(
                create,
                cx.t("instances.new"),
                Btn::PRIMARY.icon(icons::PLUS),
            ) {
                self.open_prompt(cx, Purpose::NewInstance, "");
            }
            return;
        };
        self.panel_head(
            cx,
            Rect::new(area.x, area.y, area.w, HEAD_H),
            &instance,
            status,
            out,
        );
        cx.fill(
            Rect::new(area.x + 1.0, area.y + HEAD_H, area.w - 2.0, 1.0),
            theme::EDGE,
        );

        let top = area.y + HEAD_H + 7.0;
        let height = area.bottom() - 7.0 - top;
        let side = Rect::new(area.x + 8.0, top, area.w - 16.0, height);
        self.side_column(cx, side, &instance, status);
    }

    fn panel_head(
        &mut self,
        cx: &mut Cx,
        head: Rect,
        instance: &Instance,
        status: &Status,
        out: &mut Vec<Action>,
    ) {
        let icon = Rect::new(head.x + 8.0, head.y + 8.0, 32.0, 32.0);
        self.instance_icon(cx, instance, icon);
        if cx.hot(icon) {
            cx.pointer();
            cx.frame(icon, theme::alpha(theme::BG, 0.55), theme::ACCENT);
            cx.icon_centered(icons::FOLDER, icon, theme::TEXT);
        }
        cx.tooltip(icon, cx.t("panel.change_icon"));
        if cx.clicked(icon) {
            self.change_icon(cx, instance);
        }

        // Play and Stop are in the quick bar; the panel offers the last server.
        let running = status.running == Some(instance.id.as_str());
        let state = self.play_state(status);
        let mut right = head.right() - 8.0;
        if let Some(server) = self.disk.last_server.clone() {
            let label = cx.tf("panel.join", &[&server]);
            let w = (cx.text_width(&label) + 14.0).min(150.0);
            let join = Rect::new(right - w, head.y + 12.0, w, 24.0);
            if join.x > icon.right() + 90.0 {
                let enabled = state == PlayState::Start && !running;
                if cx.button(join, &label, Btn::NORMAL.enabled(enabled)) {
                    self.press_play(&state, Some(server.clone()), status, out);
                }
                cx.tooltip(join, &cx.tf("panel.join_tip", &[&server]));
                right = join.x - GAP;
            }
        }

        let text_x = icon.right() + 8.0;
        let text_w = right - text_x;
        // Name, version, then the group on a line of its own.
        let (name_y, line_y) = match instance.group {
            Some(_) => (head.y + 6.0, head.y + 19.0),
            None => (head.y + 11.0, head.y + 24.0),
        };
        cx.label(&instance.name, text_x, name_y, text_w, theme::TEXT);
        let (engine, color) = if instance.is_java() {
            let version = instance
                .java_version
                .as_deref()
                .unwrap_or(melon_base::home::VERSION);
            let line = match instance.java_loader {
                Some(loader) => cx.tf("panel.java_loader_line", &[version, loader.name()]),
                None => cx.tf("panel.java_line", &[version]),
            };
            (line, theme::JAVA)
        } else {
            (
                cx.tf("panel.melon_line", &[&self.version_label(cx, instance)]),
                theme::ACCENT,
            )
        };
        let engine = cx.fit(&engine, text_w / super::kit::SMALL);
        cx.small(&engine, text_x, line_y, color);
        if let Some(group) = &instance.group {
            let group = cx.tf("panel.group_line", &[group]);
            cx.small_label(&group, text_x, line_y + 10.0, text_w, theme::DIM);
        }
    }

    /// Asks for a PNG to make the instance's icon; [`Shell::picked`] takes the answer.
    fn change_icon(&mut self, cx: &Cx, instance: &Instance) {
        self.picker.file(
            Pick::InstanceIcon(instance.id.clone()),
            cx.t("panel.change_icon"),
            "png",
        );
    }

    /// Makes `png` the icon of the instance with this id.
    pub(super) fn set_instance_icon(&mut self, id: &str, png: &Path) {
        let Some(instance) = self.instances.iter().find(|i| i.id == id).cloned() else {
            melon_base::warn!("icon: no instance {id}");
            return;
        };
        let set = instances::set_icon(&instance, png);
        if let Err(error) = &set {
            melon_base::warn!(
                "icon: {} not set from {}: {error}",
                instance.icon_path().display(),
                png.display()
            );
        }
        if self.report(set).is_some() {
            melon_base::info!("icon: {} set", instance.icon_path().display());
            self.textures.forget(&icon_key(&instance));
        }
    }

    /// "Latest (0.9.7)", a pinned version, or the local binary.
    fn version_label(&self, cx: &Cx, instance: &Instance) -> String {
        match instance.version.as_deref() {
            Some(LOCAL_VERSION) => cx.t("version.local").to_owned(),
            Some(pinned) => pinned.to_owned(),
            None => match catalog::latest_game().or_else(|| self.disk.installed.first().cloned()) {
                Some(latest) => cx.tf("version.latest_is", &[&latest]),
                None => cx.t("version.latest").to_owned(),
            },
        }
    }

    /// The column: version or Java, content, folders, statistics, sharing, managing.
    fn side_column(&mut self, cx: &mut Cx, area: Rect, instance: &Instance, status: &Status) {
        let java_h = if instance.is_java() { 150.0 } else { 54.0 };
        let kinds = content_kinds(instance);
        let kinds_h = match kinds.len() {
            0 => 0.0,
            n => 11.0 + n as f32 * CONTENT_ROW + 8.0,
        };
        let content_h = java_h
            + 8.0
            + kinds_h
            + (11.0 + 4.0 * ROW + 8.0)
            + (11.0 + 36.0 + 8.0)
            + (11.0 + if instance.is_java() { 6.0 } else { 7.0 } * ROW + 8.0)
            + (11.0 + 3.0 * ROW + 4.0);
        let mut scroll = std::mem::take(&mut self.side_scroll);
        let mut y = scroll.begin(cx, area, content_h);
        let (x, w) = (area.x, area.w - 5.0);
        let locked = status.busy || status.running == Some(instance.id.as_str());

        y = if instance.is_java() {
            self.java_block(cx, x, y, w, instance, locked)
        } else {
            self.version_block(cx, x, y, w, instance, locked)
        };
        y += 8.0;
        if !kinds.is_empty() {
            y = self.content_block(cx, x, y, w, kinds);
            y += 8.0;
        }

        y = cx.section(cx.t("panel.folders"), x, y, w);
        let half = ((w - 4.0) / 2.0).floor();
        // A Java game has no Pumpkin plugins.
        let folders = FOLDERS
            .iter()
            .filter(|(_, folder)| !(instance.is_java() && *folder == "plugins"));
        for (i, (key, folder)) in folders.enumerate() {
            let rect = Rect::new(
                x + (i % 2) as f32 * (half + 4.0),
                y + (i / 2) as f32 * ROW,
                half,
                ROW - 2.0,
            );
            if cx.button(rect, cx.t(key), Btn::NORMAL.small()) {
                let path = instance.path.join(folder);
                let _ = std::fs::create_dir_all(&path);
                melon_base::platform::open_dir(&path);
            }
        }
        y += 4.0 * ROW + 8.0;

        y = cx.section(cx.t("panel.stats"), x, y, w);
        let played = match instance.played_secs {
            0 => cx.t("stats.never").to_owned(),
            secs => cx.tr.span(secs),
        };
        let last = match instance.last_played {
            Some(at) => cx.tr.ago(crate::store::now_secs().saturating_sub(at)),
            None => cx.t("stats.never").to_owned(),
        };
        let server = self
            .disk
            .last_server
            .clone()
            .unwrap_or_else(|| cx.t("stats.no_server").to_owned());
        for (i, (key, value)) in [
            ("stats.playtime", played),
            ("stats.last_played", last),
            ("stats.last_server", server),
        ]
        .iter()
        .enumerate()
        {
            let line_y = y + i as f32 * 12.0;
            let label_w = cx.small(cx.t(key), x, line_y, theme::DIM);
            let value = cx.fit(value, (w - label_w - 6.0) / super::kit::SMALL);
            let value_w = cx.text_width(&value) * super::kit::SMALL;
            cx.small(&value, x + w - value_w, line_y, theme::TEXT);
        }
        y += 36.0 + 8.0;

        y = self.sharing_block(cx, x, y, w, instance, locked);
        y += 8.0;

        y = cx.section(cx.t("panel.manage"), x, y, w);
        if cx.button(
            Rect::new(x, y, half, ROW - 2.0),
            cx.t("manage.rename"),
            Btn::NORMAL.small(),
        ) {
            self.open_prompt(cx, Purpose::RenameInstance, &instance.name);
        }
        if cx.button(
            Rect::new(x + half + 4.0, y, half, ROW - 2.0),
            cx.t("manage.group"),
            Btn::NORMAL.small(),
        ) {
            self.open_prompt(
                cx,
                Purpose::GroupInstance,
                instance.group.as_deref().unwrap_or(""),
            );
        }
        if cx.button(
            Rect::new(x, y + ROW, half, ROW - 2.0),
            cx.t("manage.duplicate"),
            Btn::NORMAL.small(),
        ) {
            self.open_prompt(cx, Purpose::CopyInstance, "");
        }
        let what = format!("delete:{}", instance.id);
        let label = if self.confirming(&what) {
            "manage.delete_sure"
        } else {
            "manage.delete"
        };
        let delete = Rect::new(x + half + 4.0, y + ROW, half, ROW - 2.0);
        if cx.button(delete, cx.t(label), Btn::DANGER.small().enabled(!locked))
            && self.confirmed(&what)
        {
            let deleted = instances::delete(&self.home, &instance.id);
            self.report(deleted);
            self.reload();
        }
        cx.tooltip(delete, cx.t("manage.delete_tip"));
        if cx.button(
            Rect::new(x, y + 2.0 * ROW, half, ROW - 2.0),
            cx.t("manage.icon"),
            Btn::NORMAL.small(),
        ) {
            self.change_icon(cx, instance);
        }
        let has_icon = instance.icon_path().is_file();
        let reset = Rect::new(x + half + 4.0, y + 2.0 * ROW, half, ROW - 2.0);
        if cx.button(
            reset,
            cx.t("manage.icon_reset"),
            Btn::NORMAL.small().enabled(has_icon),
        ) {
            let cleared = instances::clear_icon(instance);
            if self.report(cleared).is_some() {
                self.textures.forget(&icon_key(instance));
            }
        }
        cx.tooltip(reset, cx.t("manage.icon_reset_tip"));

        scroll.end(cx, area, content_h);
        self.side_scroll = scroll;
    }

    /// Buttons that open the content menu on `kinds` (mods, plugins, shader packs), with their
    /// counts.
    fn content_block(&mut self, cx: &mut Cx, x: f32, y: f32, w: f32, kinds: &[ContentKind]) -> f32 {
        let mut y = cx.section(cx.t("panel.content"), x, y, w);
        let rust_missing = self.rust_missing();
        for &kind in kinds {
            let key = match kind {
                ContentKind::Mods => "content.mods",
                ContentKind::Plugins => "content.plugins",
                ContentKind::Shaders => "content.shaders",
            };
            let rect = Rect::new(x, y, w, CONTENT_ROW - 3.0);
            if cx.button(rect, "", Btn::NORMAL) {
                self.content.open(kind);
                self.page = Page::Content;
            }
            let text_y = rect.y + (rect.h - 8.0) / 2.0;
            cx.label(cx.t(key), rect.x + 8.0, text_y, rect.w - 70.0, theme::TEXT);
            let (chevron_w, chevron_h) = icons::size(icons::CHEVRON_RIGHT);
            cx.icon(
                icons::CHEVRON_RIGHT,
                rect.right() - 8.0 - chevron_w,
                rect.y + (rect.h - chevron_h) / 2.0,
                theme::DIM,
            );
            let count = self.content.count(kind).to_string();
            let count_x = rect.right() - 14.0 - chevron_w - cx.text_width(&count);
            cx.text(&count, count_x, text_y, theme::DIM);
            if rust_missing && kind == ContentKind::Mods {
                cx.text("!", count_x - 12.0, text_y, theme::WARN);
                cx.tooltip(rect, cx.t("content.rust_needed"));
            }
            y += CONTENT_ROW;
        }
        y
    }

    /// A Melon instance's client version and engine.
    fn version_block(
        &mut self,
        cx: &mut Cx,
        x: f32,
        y: f32,
        w: f32,
        instance: &Instance,
        locked: bool,
    ) -> f32 {
        let y = cx.section(cx.t("panel.version"), x, y, w);
        let mut versions = catalog::game_versions();
        for installed in &self.disk.installed {
            if !versions.contains(installed) {
                versions.push(installed.clone());
            }
        }
        versions.sort_by(|a, b| catalog::compare_versions(b, a));
        let label = self.version_label(cx, instance);
        let installed = self.disk.installed.clone();
        let (latest, local, tag) = (
            cx.t("version.latest").to_owned(),
            cx.t("version.local").to_owned(),
            cx.t("version.installed").to_owned(),
        );
        let current = match instance.version.as_deref() {
            None => Some(0),
            Some(LOCAL_VERSION) => Some(versions.len() + 1),
            Some(pinned) => versions.iter().position(|v| v == pinned).map(|i| i + 1),
        };
        let listed = versions.clone();
        let picked = cx.dropdown(
            "version",
            Rect::new(x, y, w, ROW - 2.0),
            &label,
            !locked,
            move || {
                let mut items = vec![latest];
                items.extend(listed.iter().map(|v| match installed.contains(v) {
                    true => format!("{v}  {tag}"),
                    false => v.clone(),
                }));
                items.push(local);
                (items, current)
            },
        );
        if let Some(index) = picked {
            let version = match index {
                0 => None,
                i if i <= versions.len() => Some(versions[i - 1].clone()),
                _ => Some(LOCAL_VERSION.to_owned()),
            };
            let set = instances::set_version(&self.home, &instance.id, version);
            self.report(set);
            self.reload();
        }
        y + ROW + 2.0
    }

    /// The mod loader a Java instance starts with and its version: the newest stable one
    /// unless one is picked.
    fn loader_row(
        &mut self,
        cx: &mut Cx,
        row: Rect,
        instance: &Instance,
        minecraft: &str,
        locked: bool,
    ) {
        let loader = instance.java_loader;
        // Only the loaders that run this Minecraft version can be picked.
        let offered = self.offered_loaders(minecraft);
        let names: Vec<String> = std::iter::once(cx.t("java.vanilla").to_owned())
            .chain(offered.iter().map(|l| l.name().to_owned()))
            .collect();
        let current = match loader {
            None => Some(0),
            Some(l) => offered.iter().position(|a| *a == l).map(|i| i + 1),
        };
        let loader_w = if loader.is_some() {
            ((row.w - GAP) * 0.4).floor()
        } else {
            row.w
        };
        let loader_rect = Rect::new(row.x, row.y, loader_w, row.h);
        let label = loader.map_or_else(|| names[0].clone(), |l| l.name().to_owned());
        let picked = cx.dropdown("java-loader", loader_rect, &label, !locked, move || {
            (names, current)
        });
        // Picked before this check, or with another Minecraft version.
        if let Some(l) = loader
            && current.is_none()
        {
            cx.tooltip(
                loader_rect,
                &cx.tf("java.loader_none_tip", &[l.name(), minecraft]),
            );
        }
        if let Some(index) = picked.filter(|i| Some(*i) != current) {
            let loader = index.checked_sub(1).map(|i| offered[i]);
            let set = instances::set_java_loader(&self.home, &instance.id, loader, None);
            self.report(set);
            self.reload();
            return;
        }
        let Some(loader) = loader else {
            return;
        };
        let version_rect = Rect::new(row.x + loader_w + GAP, row.y, row.w - loader_w - GAP, row.h);
        let listed = self.loader_releases(loader, minecraft);
        let newest = cx.t("java.loader_newest").to_owned();
        let pinned = instance.java_loader_version.clone();
        // A loader that doesn't run this Minecraft version has nothing to offer.
        let none = listed == Known::Got(Vec::new());
        let label = match (&pinned, &listed) {
            (Some(version), _) => version.clone(),
            (None, Known::Asking) => cx.t("java.loader_loading").to_owned(),
            (None, _) if none => cx.tf("java.loader_none", &[minecraft]),
            (None, _) => newest.clone(),
        };
        if none {
            cx.tooltip(
                version_rect,
                &cx.tf("java.loader_none_tip", &[loader.name(), minecraft]),
            );
        }
        let releases = match listed {
            Known::Got(list) => list,
            Known::Asking | Known::Failed => Vec::new(),
        };
        let current = match &pinned {
            None => Some(0),
            Some(v) => releases.iter().position(|r| &r.version == v).map(|i| i + 1),
        };
        let items: Vec<String> = std::iter::once(newest)
            .chain(releases.iter().map(|r| {
                if r.stable {
                    r.version.clone()
                } else {
                    cx.tf("java.loader_beta", &[&r.version])
                }
            }))
            .collect();
        let picked = cx.dropdown(
            "java-loader-version",
            version_rect,
            &label,
            !locked && !none,
            move || (items, current),
        );
        if let Some(index) = picked.filter(|i| Some(*i) != current) {
            let version = index.checked_sub(1).map(|i| releases[i].version.clone());
            let set = instances::set_java_loader(&self.home, &instance.id, Some(loader), version);
            self.report(set);
            self.reload();
        }
    }

    /// A Java instance's block, set apart in orange: Minecraft version, runtime, memory.
    fn java_block(
        &mut self,
        cx: &mut Cx,
        x: f32,
        y: f32,
        w: f32,
        instance: &Instance,
        locked: bool,
    ) -> f32 {
        let (ix, iw) = (x + 8.0, w - 14.0);
        let version = instance
            .java_version
            .as_deref()
            .unwrap_or(melon_base::home::VERSION);
        let (key, color) = match (self.disk.java_jar, self.disk.java_runtime) {
            (false, _) => ("java.no_jar", theme::WARN),
            (true, false) => ("java.no_runtime", theme::WARN),
            (true, true) => ("java.ready", theme::DIM),
        };
        let mut text = if key == "java.no_jar" {
            cx.tf(key, &[version])
        } else {
            cx.t(key).to_owned()
        };
        if instance.java_loader.is_none() {
            text = format!("{text} {}", cx.t("java.loader_hint"));
        }
        // Title, four rows of dropdowns, then the state, however many lines it wraps to.
        let rows_h = 6.0 + 11.0 + 2.0 * ROW + 2.0 * (ROW + 2.0) + 1.0;
        let block = Rect::new(x, y, w, rows_h + cx.paragraph_height(&text, iw) + 6.0);
        cx.frame(block, theme::JAVA_SOFT, theme::alpha(theme::JAVA, 0.45));
        cx.fill(Rect::new(block.x, block.y, 2.0, block.h), theme::JAVA);
        let mut iy = y + 6.0;
        cx.small(&cx.t("java.title").to_uppercase(), ix, iy, theme::JAVA);
        iy += 11.0;
        let versions = self.java_versions_for(instance.java_loader);
        let current = versions.iter().position(|v| v == version);
        let labels: Vec<String> = versions
            .iter()
            .map(|v| cx.tf("java.minecraft", &[v]))
            .collect();
        let picked = cx.dropdown(
            "java-version",
            Rect::new(ix, iy, iw, ROW - 2.0),
            &cx.tf("java.minecraft", &[version]),
            !locked && !versions.is_empty(),
            move || (labels, current),
        );
        if let Some(index) = picked.filter(|i| Some(*i) != current) {
            let set = instances::set_java_version(&self.home, &instance.id, &versions[index]);
            self.report(set);
            self.reload();
        }
        iy += ROW;
        self.loader_row(
            cx,
            Rect::new(ix, iy, iw, ROW - 2.0),
            instance,
            version,
            locked,
        );
        iy += ROW;

        let runtimes = self.javas().to_vec();
        let current = match instance.java_path.as_deref() {
            None => Some(0),
            Some(path) => runtimes
                .iter()
                .position(|r| r.path.to_string_lossy() == path)
                .map(|i| i + 1),
        };
        let label = match (instance.java_path.as_deref(), current) {
            (None, _) => cx.t("java.default").to_owned(),
            (Some(_), Some(i)) => runtimes[i - 1].label(),
            (Some(path), None) => path.to_owned(),
        };
        let (default, browse) = (
            cx.t("java.default").to_owned(),
            cx.t("java.browse").to_owned(),
        );
        let labels: Vec<String> = runtimes.iter().map(|r| r.label()).collect();
        let picked = cx.dropdown(
            "java-runtime",
            Rect::new(ix, iy, iw, ROW - 2.0),
            &label,
            !locked,
            move || {
                let mut items = vec![default];
                items.extend(labels);
                items.push(browse);
                (items, current)
            },
        );
        if let Some(index) = picked {
            let path = match index {
                0 => Some(None),
                i if i <= runtimes.len() => Some(Some(runtimes[i - 1].path.display().to_string())),
                _ => {
                    self.picker.file(
                        Pick::InstanceJava(instance.id.clone()),
                        cx.t("java.browse"),
                        if cfg!(windows) { "exe" } else { "*" },
                    );
                    None
                }
            };
            if let Some(path) = path {
                let set = instances::set_java_path(&self.home, &instance.id, path);
                self.report(set);
                self.reload();
            }
        }
        iy += ROW + 2.0;

        let default_memory = cx.tf(
            "java.memory_default",
            &[&self.settings.memory_mb().to_string()],
        );
        let label = match instance.memory_mb {
            Some(mb) => cx.tf("java.memory", &[&mb.to_string()]),
            None => default_memory.clone(),
        };
        let current = match instance.memory_mb {
            None => Some(0),
            Some(mb) => MEMORY_STEPS.iter().position(|s| *s == mb).map(|i| i + 1),
        };
        let steps: Vec<String> = MEMORY_STEPS
            .iter()
            .map(|mb| cx.tf("java.memory", &[&mb.to_string()]))
            .collect();
        let picked = cx.dropdown(
            "java-memory",
            Rect::new(ix, iy, iw, ROW - 2.0),
            &label,
            !locked,
            move || {
                let mut items = vec![default_memory];
                items.extend(steps);
                (items, current)
            },
        );
        if let Some(index) = picked {
            let memory = index.checked_sub(1).map(|i| MEMORY_STEPS[i]);
            let set = instances::set_memory(&self.home, &instance.id, memory);
            self.report(set);
            self.reload();
        }
        iy += ROW + 2.0;

        iy += 1.0;

        cx.paragraph(&text, ix, iy, iw, color);
        block.bottom()
    }

    /// Which shared folder the instance uses, which of its folders are linked into it, and
    /// copying from it once.
    fn sharing_block(
        &mut self,
        cx: &mut Cx,
        x: f32,
        y: f32,
        w: f32,
        instance: &Instance,
        locked: bool,
    ) -> f32 {
        let mut y = cx.section(cx.t("panel.sharing"), x, y, w);
        let sets = self.disk.shared.clone();
        let current = sets.iter().position(|s| *s == instance.shared_folder);
        let label = cx.tf("shared.folder", &[&instance.shared_folder]);
        let manage = cx.t("shared.manage").to_owned();
        let items = sets.clone();
        let rect = Rect::new(x, y, w, ROW - 2.0);
        let picked = cx.dropdown("shared-folder", rect, &label, !locked, move || {
            let mut items = items;
            items.push(manage);
            (items, current)
        });
        cx.tooltip(rect, cx.t("shared.folder_tip"));
        match picked {
            Some(index) if index < sets.len() => {
                if sets[index] != instance.shared_folder {
                    let set = instances::set_shared_folder(&self.home, &instance.id, &sets[index]);
                    self.report(set);
                    self.reload();
                }
            }
            Some(_) => {
                self.settings_menu.show_shared();
                self.page = Page::Settings;
            }
            None => {}
        }
        y += ROW;
        let copy_w = 40.0;
        let row = |y: f32| {
            (
                Rect::new(x, y, w - copy_w - 30.0, ROW),
                Rect::new(x + w - copy_w - 24.0, y + 1.0, copy_w, ROW - 2.0),
                Rect::new(x + w - 20.0, y, 20.0, ROW),
            )
        };
        let kinds = Kind::ALL
            .into_iter()
            .filter(|kind| !(instance.is_java() && *kind == Kind::Plugins));
        for kind in kinds {
            let (label, copy, toggle) = row(y);
            let linked = instance.shared.get(kind);
            let color = if linked { theme::ACCENT } else { theme::TEXT };
            if linked {
                cx.icon(icons::LINK, label.x, label.y + 4.0, theme::ACCENT);
            }
            let indent = if linked { 12.0 } else { 0.0 };
            cx.label(
                cx.t(kind_key(kind)),
                label.x + indent,
                label.y + 5.0,
                label.w - indent,
                color,
            );
            if cx.button(
                copy,
                cx.t("share.copy"),
                Btn::GHOST.small().enabled(!linked && !locked),
            ) {
                let copied =
                    shared::copy_into(&self.home, &instance.shared_folder, &instance.path, kind);
                if self.report(copied).is_some() {
                    self.notify(cx.tf(
                        "share.copied",
                        &[cx.t(kind_key(kind)), &instance.shared_folder],
                    ));
                    self.refresh_content();
                }
            }
            cx.tooltip(copy, cx.t("share.copy_tip"));
            if cx.toggle(toggle, linked, !locked) {
                let set = instances::set_shared(&self.home, &instance.id, kind, !linked);
                self.report(set);
                self.reload();
            }
            cx.tooltip(toggle, cx.t("share.link_tip"));
            y += ROW;
        }
        let (label, copy, toggle) = row(y);
        let linked = instance.use_global_options;
        cx.label(
            cx.t("share.options"),
            label.x,
            label.y + 5.0,
            label.w,
            if linked { theme::ACCENT } else { theme::TEXT },
        );
        if cx.button(
            copy,
            cx.t("share.copy"),
            Btn::GHOST.small().enabled(!linked && !locked),
        ) {
            let copied =
                shared::copy_options_into(&self.home, &instance.shared_folder, &instance.path);
            if self.report(copied).is_some() {
                self.notify(cx.tf(
                    "share.copied",
                    &[cx.t("share.options"), &instance.shared_folder],
                ));
            }
        }
        cx.tooltip(copy, cx.t("share.copy_tip"));
        if cx.toggle(toggle, linked, !locked) {
            let set = instances::set_use_global_options(&self.home, &instance.id, !linked);
            self.report(set);
            self.reload();
        }
        cx.tooltip(toggle, cx.t("share.options_tip"));
        y + ROW
    }
}

/// The content an instance's panel offers: a Java game holds mods and shader packs once it has
/// a mod loader to run them, and never Pumpkin plugins.
fn content_kinds(instance: &Instance) -> &'static [ContentKind] {
    match (instance.is_java(), instance.java_loader) {
        (true, None) => &[],
        (java, _) => ContentKind::of(java),
    }
}
