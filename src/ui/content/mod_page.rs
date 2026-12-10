//! A mod's page, after Mod Menu: what it is, who made it, where it comes from and what it may
//! do, with its config drawn from its `config.toml` as the game draws it.
//! Option images are not shown here; the game shows them.

use super::tabs::{self, Segment};
use super::{ContentMenu, draw_icon};
use crate::content::{Entry, Kind as ContentKind, mods};
use crate::ui::kit::icons;
use crate::ui::kit::theme;
use crate::ui::kit::{BUTTON_H, Btn, Cx, LINE, Rect, SMALL, Scroll, TextField};
use crate::ui::textures::Textures;
use pumpkin_mod::config::{Apply, ConfigSchema, Kind, OptionSpec, Value, Values};
use pumpkin_mod::{Ai, InstalledMod, Manifest, OriginKind, Side};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

const ICON: f32 = 48.0;
const VALUE_W: f32 = 150.0;
const STEP_W: f32 = 18.0;
const GROUP_H: f32 = 18.0;
const FACT_W: f32 = 90.0;
/// Slider-free floats move by this share of their range per press.
const FREE_STEPS: f64 = 100.0;

/// A group header of the config.
struct GroupRow {
    category: usize,
    name: String,
    description: Option<String>,
    collapsed: bool,
}

/// A mod's config being edited.
struct Editor {
    schema: ConfigSchema,
    /// Every option in screen order, with its category and group.
    options: Vec<OptionSpec>,
    places: Vec<(usize, Option<usize>)>,
    groups: Vec<GroupRow>,
    categories: Vec<String>,
    category: usize,
    work: Values,
    saved: Values,
    fields: HashMap<usize, TextField>,
    /// Options whose box holds something they do not take.
    invalid: HashSet<usize>,
}

impl Editor {
    fn new(schema: ConfigSchema, saved: Values) -> Self {
        let mut options = Vec::new();
        let mut places = Vec::new();
        let mut groups = Vec::new();
        for (category, c) in schema.categories.iter().enumerate() {
            for option in &c.options {
                options.push(option.clone());
                places.push((category, None));
            }
            for g in &c.groups {
                groups.push(GroupRow {
                    category,
                    name: g.name.clone(),
                    description: g.description.clone(),
                    collapsed: g.collapsed,
                });
                for option in &g.options {
                    options.push(option.clone());
                    places.push((category, Some(groups.len() - 1)));
                }
            }
        }
        let categories = schema.categories.iter().map(|c| c.name.clone()).collect();
        let mut editor = Self {
            schema,
            options,
            places,
            groups,
            categories,
            category: 0,
            work: saved.clone(),
            saved,
            fields: HashMap::new(),
            invalid: HashSet::new(),
        };
        editor.make_fields();
        editor
    }

    /// Text boxes for the options typed in, filled from [`Self::work`].
    fn make_fields(&mut self) {
        self.fields.clear();
        self.invalid.clear();
        for (index, option) in self.options.iter().enumerate() {
            let boxed = matches!(
                option.kind,
                Kind::Int { .. }
                    | Kind::Float { .. }
                    | Kind::Text { .. }
                    | Kind::Color { .. }
                    | Kind::Key { .. }
                    | Kind::List { .. }
            );
            let Some(value) = self.work.get(&option.id).filter(|_| boxed) else {
                continue;
            };
            let mut field = TextField::new("");
            match option.kind {
                Kind::Text {
                    max_length: Some(max),
                    ..
                } => field.set_max_length(max as usize),
                Kind::Color { alpha, .. } => field.set_max_length(if alpha { 9 } else { 7 }),
                _ => {}
            }
            field.set_value(&value.to_text());
            self.fields.insert(index, field);
        }
    }

    /// Off while its `enabled_if` option is off.
    fn editable(&self, index: usize) -> bool {
        self.options[index]
            .enabled_if
            .as_ref()
            .is_none_or(|other| self.work.get(other) != Some(&Value::Bool(false)))
    }

    /// Sets a value the option takes, and its box with it.
    fn set(&mut self, index: usize, value: &Value) {
        let option = &self.options[index];
        if let Ok(value) = option.check_value(value) {
            if let Some(field) = self.fields.get_mut(&index) {
                field.set_value(&value.to_text());
            }
            self.invalid.remove(&index);
            self.work.insert(option.id.clone(), value);
        }
    }

    /// A box changed: its value if the option takes it, marked otherwise.
    fn edited(&mut self, index: usize) {
        let option = &self.options[index];
        let text = self
            .fields
            .get(&index)
            .map(TextField::value)
            .unwrap_or_default();
        match Value::from_text(&option.kind, &text).and_then(|v| option.check_value(&v).ok()) {
            Some(value) => {
                self.invalid.remove(&index);
                self.work.insert(option.id.clone(), value);
            }
            None => {
                self.invalid.insert(index);
            }
        }
    }

    /// One step up or down of a number.
    fn step(&mut self, index: usize, up: bool) {
        let next = match (
            &self.options[index].kind,
            self.work.get(&self.options[index].id),
        ) {
            (Kind::Int { min, max, step, .. }, Some(Value::Int(v))) => {
                let step = (*step).max(1);
                Value::Int(
                    if up {
                        v.saturating_add(step)
                    } else {
                        v.saturating_sub(step)
                    }
                    .clamp(*min, *max),
                )
            }
            (Kind::Float { min, max, step, .. }, Some(Value::Float(v))) => {
                let step = if *step > 0.0 {
                    *step
                } else {
                    (max - min) / FREE_STEPS
                };
                let next = if up { v + step } else { v - step };
                Value::Float(next.clamp(*min, *max))
            }
            _ => return,
        };
        self.set(index, &next);
    }

    fn reset(&mut self) {
        self.work = self.schema.defaults();
        self.make_fields();
    }

    fn revert(&mut self) {
        self.work = self.saved.clone();
        self.make_fields();
    }
}

/// A mod's page, open over the list.
pub(super) struct ModPage {
    manifest: Manifest,
    entry: Entry,
    game_dir: PathBuf,
    scroll: Scroll,
    /// Height of the content last frame, for the scroll bar.
    content_h: f32,
    /// The mod's own texts, for the names in its config.
    texts: HashMap<String, String>,
    config: Option<Result<Editor, String>>,
}

/// What the page asks of the menu.
pub(super) enum PageAsk {
    Back,
    Note(String, bool),
    /// Switch the mod on or off.
    Switch,
    /// Delete the mod (the button was pressed; the menu wants a second press).
    Delete,
}

impl ModPage {
    pub(super) fn new(
        entry: &Entry,
        installed: &InstalledMod,
        game_dir: PathBuf,
        language: &str,
    ) -> Option<Self> {
        let manifest = installed.manifest.as_ref().ok()?.clone();
        let config = installed.config_schema().map(|schema| {
            schema.map_err(|e| e.to_string()).map(|schema| {
                let (saved, problems) = schema.load(&game_dir, manifest.id());
                for problem in problems {
                    eprintln!("config/{}.toml: {problem}", manifest.id());
                }
                Editor::new(schema, saved)
            })
        });
        Some(Self {
            manifest,
            texts: mods::texts(&installed.zip_path, language),
            entry: entry.clone(),
            game_dir,
            scroll: Scroll::default(),
            content_h: 0.0,
            config,
        })
    }

    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub(super) fn frame(
        &mut self,
        cx: &mut Cx,
        textures: &mut Textures,
        menu_icons: &mut crate::web::Icons,
        area: Rect,
        deleting: bool,
    ) -> Option<PageAsk> {
        let mut ask = None;
        let footer_h = if matches!(self.config, Some(Ok(_))) {
            BUTTON_H + 8.0
        } else {
            0.0
        };
        let back = Rect::new(area.x, area.y, 70.0, BUTTON_H);
        if cx.button(back, cx.t("mod.page.back"), Btn::GHOST.small()) {
            ask = Some(PageAsk::Back);
        }
        let on = self.entry.enabled == Some(true);
        let switch = Rect::new(back.right() + 6.0, area.y, 96.0, BUTTON_H);
        let label = if on {
            "mod.page.disable"
        } else {
            "mod.page.enable"
        };
        if cx.button(switch, cx.t(label), Btn::NORMAL.small()) {
            ask = Some(PageAsk::Switch);
        }
        let delete = Rect::new(switch.right() + 4.0, area.y, 80.0, BUTTON_H);
        let label = if deleting {
            "manage.delete_sure"
        } else {
            "content.delete"
        };
        if cx.button(delete, cx.t(label), Btn::DANGER.small().icon(icons::TRASH)) {
            ask = Some(PageAsk::Delete);
        }
        cx.tooltip(delete, cx.t("mod.page.delete_tip"));
        let mut link_x = area.right();
        let links = [
            (self.manifest().info.source.clone(), "mod.page.source"),
            (self.manifest().origin.original.clone(), "mod.page.original"),
        ];
        for (url, key) in links {
            let Some(url) = url else {
                continue;
            };
            let w = cx.text_width(cx.t(key)) * SMALL + 26.0;
            link_x -= w;
            let rect = Rect::new(link_x, area.y, w, BUTTON_H);
            if cx.button(rect, cx.t(key), Btn::NORMAL.small().icon(icons::LINK))
                && let Err(error) = open::that_detached(&url)
            {
                ask = Some(PageAsk::Note(format!("{url}: {error}"), true));
            }
            cx.tooltip(rect, &url);
            link_x -= 4.0;
        }

        let top = area.y + BUTTON_H + 6.0;
        let view = Rect::new(area.x, top, area.w, area.bottom() - top - footer_h);
        cx.frame(view, theme::FIELD, theme::EDGE);
        let inner = Rect::new(view.x + 1.0, view.y + 1.0, view.w - 2.0, view.h - 2.0);
        let mut scroll = std::mem::take(&mut self.scroll);
        let start = scroll.begin(cx, inner, self.content_h);
        let x = inner.x + 10.0;
        let w = inner.w - 23.0;
        let mut y = start + 10.0;
        y = self.header(cx, textures, menu_icons, x, y, w);
        y = self.facts(cx, x, y + 8.0, w);
        if self.config.is_some() {
            y = cx.section(cx.t("mod.page.config"), x, y + 8.0, w) + 2.0;
            y = self.config_rows(cx, inner, x, y, w);
        }
        self.content_h = y + 10.0 - start;
        scroll.end(cx, inner, self.content_h);
        self.scroll = scroll;

        if footer_h > 0.0
            && let Some(note) = self.footer(
                cx,
                Rect::new(area.x, area.bottom() - BUTTON_H, area.w, BUTTON_H),
            )
        {
            ask = Some(note);
        }
        ask
    }

    /// Icon, name, version, authors and description. Returns the y below.
    fn header(
        &self,
        cx: &mut Cx,
        textures: &mut Textures,
        menu_icons: &mut crate::web::Icons,
        x: f32,
        y: f32,
        w: f32,
    ) -> f32 {
        let manifest = self.manifest();
        draw_icon(
            cx,
            textures,
            menu_icons,
            &self.entry.icon,
            &self.entry.name,
            Rect::new(x, y, ICON, ICON),
        );
        let text_x = x + ICON + 10.0;
        let text_w = w - ICON - 10.0;
        cx.label(
            manifest.display_name(),
            text_x,
            y + 4.0,
            text_w,
            theme::TEXT,
        );
        let version = cx.tf("mod.page.version", &[&manifest.info.version.to_string()]);
        cx.small_label(&version, text_x, y + 17.0, text_w, theme::DIM);
        if !manifest.info.authors.is_empty() {
            let by = cx.tf("mod.page.authors", &[&manifest.info.authors.join(", ")]);
            cx.small_label(&by, text_x, y + 27.0, text_w, theme::DIM);
        }
        let mut below = y + ICON + 8.0;
        if let Some(description) = &manifest.info.description {
            below += cx.paragraph(description, x, below, w, theme::TEXT);
        }
        below
    }

    /// The facts of the manifest, one per line. Returns the y below.
    fn facts(&self, cx: &mut Cx, x: f32, y: f32, w: f32) -> f32 {
        let manifest = self.manifest();
        let mut y = cx.section(cx.t("mod.page.details"), x, y, w) + 2.0;
        let side = match manifest.info.side {
            Side::Client => "mod.side.client",
            Side::Server => "mod.side.server",
            Side::Both => "mod.side.both",
        };
        let origin = match manifest.origin.kind {
            OriginKind::Original => "mod.page.origin.original",
            OriginKind::Port => "mod.page.origin.port",
            OriginKind::Cleanroom => "mod.page.origin.cleanroom",
        };
        let ai = match manifest.origin.ai {
            Ai::None => "mod.page.ai.none",
            Ai::Assisted => "mod.page.ai.assisted",
            Ai::Generated => "mod.page.ai.generated",
        };
        let provides = provides(cx, manifest);
        let permissions = if manifest.info.permissions.is_empty() {
            cx.t("mod.page.permissions.none").to_owned()
        } else {
            manifest
                .info
                .permissions
                .iter()
                .map(pumpkin_mod::Permission::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let dependencies = manifest
            .dependencies
            .iter()
            .map(|(id, dependency)| {
                let optional = if dependency.optional() {
                    cx.t("mod.page.optional")
                } else {
                    ""
                };
                format!("{id} {}{optional}", dependency.req())
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut facts = vec![
            ("mod.page.id", manifest.id().to_owned()),
            ("mod.page.side", cx.t(side).to_owned()),
            ("mod.page.api", manifest.info.api.to_string()),
            ("mod.page.origin", cx.t(origin).to_owned()),
            ("mod.page.ai", cx.t(ai).to_owned()),
            ("mod.page.provides", provides),
            ("mod.page.permissions", permissions),
        ];
        if let Some(license) = &manifest.info.license {
            facts.insert(2, ("mod.page.license", license.clone()));
        }
        if !dependencies.is_empty() {
            facts.push(("mod.page.dependencies", dependencies));
        }
        for (key, value) in facts {
            cx.small_label(cx.t(key), x, y, FACT_W, theme::DIM);
            y += cx.paragraph(&value, x + FACT_W, y, w - FACT_W, theme::TEXT) + 2.0;
        }
        y
    }

    /// The config's tabs, groups and options. Returns the y below.
    fn config_rows(&mut self, cx: &mut Cx, view: Rect, x: f32, mut y: f32, w: f32) -> f32 {
        let editor = match &mut self.config {
            Some(Ok(editor)) => editor,
            Some(Err(error)) => {
                let text = cx.tf("mod.page.config_broken", &[error.as_str()]);
                return y + cx.paragraph(&text, x, y, w, theme::DANGER);
            }
            None => return y,
        };
        let texts = &self.texts;
        let tr = |key: &str| texts.get(key).cloned().unwrap_or_else(|| key.to_owned());
        if editor.categories.len() > 1 {
            let labels: Vec<String> = editor.categories.iter().map(|c| tr(c)).collect();
            let segments: Vec<Segment> = labels
                .iter()
                .enumerate()
                .map(|(i, label)| Segment {
                    label: label.as_str(),
                    count: None,
                    selected: i == editor.category,
                })
                .collect();
            if let (Some(i), _) = tabs::view_bar(cx, Rect::new(x, y, w, tabs::VIEW_H), &segments) {
                editor.category = i;
            }
            y += tabs::VIEW_H + 6.0;
        }
        let mut group = None;
        for index in 0..editor.options.len() {
            let (category, place) = editor.places[index];
            if category != editor.category {
                continue;
            }
            if place != group {
                group = place;
                if let Some(g) = group {
                    y = group_row(cx, &mut editor.groups[g], &tr, x, y, w);
                }
            }
            if place.is_some_and(|g| editor.groups[g].collapsed) {
                continue;
            }
            y = option_row(cx, editor, index, &tr, view, Rect::new(x, y, w, 0.0));
        }
        // Groups without options still show.
        for g in 0..editor.groups.len() {
            let row = &editor.groups[g];
            if row.category == editor.category && !editor.places.iter().any(|p| p.1 == Some(g)) {
                y = group_row(cx, &mut editor.groups[g], &tr, x, y, w);
            }
        }
        y
    }

    /// Reset, revert and save under the page.
    fn footer(&mut self, cx: &mut Cx, row: Rect) -> Option<PageAsk> {
        let id = self.manifest().id().to_owned();
        let Some(Ok(editor)) = &mut self.config else {
            return None;
        };
        let changed = editor.work != editor.saved;
        let valid = editor.invalid.is_empty();
        let save = Rect::new(row.right() - 90.0, row.y, 90.0, BUTTON_H);
        let revert = Rect::new(save.x - 6.0 - 90.0, row.y, 90.0, BUTTON_H);
        let reset = Rect::new(row.x, row.y, 110.0, BUTTON_H);
        if cx.button(reset, cx.t("mod.page.reset"), Btn::NORMAL) {
            editor.reset();
        }
        cx.tooltip(reset, cx.t("mod.page.reset_tip"));
        if cx.button(
            revert,
            cx.t("mod.page.revert"),
            Btn::NORMAL.enabled(changed),
        ) {
            editor.revert();
        }
        if cx.button(
            save,
            cx.t("mod.page.save"),
            Btn::PRIMARY.enabled(changed && valid),
        ) {
            return Some(
                match editor.schema.save(&self.game_dir, &id, &editor.work) {
                    Ok(()) => {
                        editor.saved = editor.work.clone();
                        PageAsk::Note(cx.t("mod.page.saved").to_owned(), false)
                    }
                    Err(error) => PageAsk::Note(format!("config/{id}.toml: {error}"), true),
                },
            );
        }
        if !valid {
            cx.tooltip(save, cx.t("mod.page.invalid"));
        }
        None
    }
}

/// What the mod brings, in words.
pub(super) fn provides(cx: &Cx, manifest: &Manifest) -> String {
    let p = &manifest.provides;
    // A module runs as WASM unless `[provides.native]` lists it.
    let native = p
        .modules
        .iter()
        .filter(|&(side, name)| p.is_native(side, name))
        .count();
    let parts = [
        (p.assets, "mod.page.provides.assets"),
        (p.datapack, "mod.page.provides.datapack"),
        (p.config, "mod.page.provides.config"),
        (p.modules.iter().count() > native, "mod.page.provides.wasm"),
        (native > 0, "mod.page.provides.native"),
    ];
    let named: Vec<&str> = parts
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, key)| cx.t(key))
        .collect();
    if named.is_empty() {
        "-".to_owned()
    } else {
        named.join(", ")
    }
}

/// A group's header: folds it on a press. Returns the y below.
fn group_row(
    cx: &mut Cx,
    group: &mut GroupRow,
    tr: &dyn Fn(&str) -> String,
    x: f32,
    y: f32,
    w: f32,
) -> f32 {
    let rect = Rect::new(x, y, w, GROUP_H);
    if cx.hot(rect) {
        cx.pointer();
        cx.fill(rect, theme::alpha(theme::HOVER, 0.5));
    }
    let chevron = if group.collapsed {
        icons::CHEVRON_RIGHT
    } else {
        icons::CHEVRON_DOWN
    };
    let (cw, ch) = icons::size(chevron);
    cx.icon(chevron, x + 4.0, y + (GROUP_H - ch) / 2.0, theme::DIM);
    cx.label(
        &tr(&group.name),
        x + 10.0 + cw,
        y + 5.0,
        w - 20.0,
        theme::ACCENT,
    );
    if let Some(description) = &group.description {
        cx.tooltip(rect, &tr(description));
    }
    if cx.clicked(rect) {
        group.collapsed = !group.collapsed;
    }
    y + GROUP_H + 2.0
}

/// One option at `at`'s top left and width: name, description and when a change applies on the
/// left, its control on the right. Returns the y below.
fn option_row(
    cx: &mut Cx,
    editor: &mut Editor,
    index: usize,
    tr: &dyn Fn(&str) -> String,
    view: Rect,
    at: Rect,
) -> f32 {
    let (x, y, w) = (at.x, at.y, at.w);
    let option = editor.options[index].clone();
    let text_w = w - VALUE_W - 12.0;
    if matches!(option.kind, Kind::Label) {
        return y + cx.paragraph(&tr(&option.name), x + 4.0, y + 2.0, w - 4.0, theme::DIM) + 6.0;
    }
    let editable = editor.editable(index);
    let mut lines = Vec::new();
    if let Some(description) = &option.description {
        lines.extend(cx.ui.wrap(&tr(description), text_w / SMALL));
    }
    let apply = match option.apply {
        Apply::Instant => None,
        Apply::Chunks => Some("mod.page.apply.chunks"),
        Apply::Assets => Some("mod.page.apply.assets"),
        Apply::World => Some("mod.page.apply.world"),
        Apply::Restart => Some("mod.page.apply.restart"),
    };
    let height = (14.0 + (lines.len() + usize::from(apply.is_some())) as f32 * LINE * SMALL)
        .max(BUTTON_H + 4.0);
    // Off screen: only its height counts.
    if y + height < view.y || y > view.bottom() {
        return y + height + 4.0;
    }
    let name_color = if editable { theme::TEXT } else { theme::FAINT };
    cx.label(&tr(&option.name), x + 4.0, y + 4.0, text_w, name_color);
    let mut line_y = y + 15.0;
    for line in &lines {
        cx.small(line, x + 4.0, line_y, theme::DIM);
        line_y += LINE * SMALL;
    }
    if let Some(key) = apply {
        cx.small_label(cx.t(key), x + 4.0, line_y, text_w, theme::WARN);
    }
    if let Some(default) = option.default_value() {
        let tip = cx.tf("mod.page.default", &[&default.to_text()]);
        cx.tooltip(Rect::new(x, y, text_w, height), &tip);
    }

    let control = Rect::new(x + w - VALUE_W, y + 2.0, VALUE_W, BUTTON_H);
    let current = editor.work.get(&option.id).cloned();
    match (&option.kind, current) {
        (Kind::Bool { .. }, Some(Value::Bool(on))) => {
            let toggle = Rect::new(control.right() - 20.0, control.y, 20.0, BUTTON_H);
            if cx.toggle(toggle, on, editable) {
                editor.set(index, &Value::Bool(!on));
            }
        }
        (Kind::Choice { values, .. }, Some(Value::Text(now))) => {
            let labels: Vec<String> = values.iter().map(|v| tr(v)).collect();
            let at = values.iter().position(|v| *v == now);
            let label = at.map_or(now.clone(), |i| labels[i].clone());
            let name = format!("mod-config:{}:{}", option.id, index);
            if let Some(picked) = cx.dropdown(&name, control, &label, editable, || (labels, at)) {
                editor.set(index, &Value::Text(values[picked].clone()));
            }
        }
        (Kind::Int { .. } | Kind::Float { .. }, Some(_)) => {
            let minus = Rect::new(control.x, control.y, STEP_W, BUTTON_H);
            let plus = Rect::new(control.right() - STEP_W, control.y, STEP_W, BUTTON_H);
            if cx.button(minus, "-", Btn::NORMAL.enabled(editable)) {
                editor.step(index, false);
            }
            if cx.button(plus, "+", Btn::NORMAL.enabled(editable)) {
                editor.step(index, true);
            }
            let rect = Rect::new(
                minus.right() + 3.0,
                control.y,
                VALUE_W - 2.0 * STEP_W - 6.0,
                BUTTON_H,
            );
            boxed(cx, editor, index, rect, editable);
        }
        (Kind::Color { .. }, Some(Value::Text(_))) => {
            let swatch = Rect::new(control.x, control.y, BUTTON_H, BUTTON_H);
            let text = editor
                .fields
                .get(&index)
                .map(TextField::value)
                .unwrap_or_default();
            cx.frame(swatch, color_of(&text).unwrap_or(theme::FIELD), theme::EDGE);
            let rect = Rect::new(
                swatch.right() + 4.0,
                control.y,
                VALUE_W - BUTTON_H - 4.0,
                BUTTON_H,
            );
            boxed(cx, editor, index, rect, editable);
        }
        (Kind::Text { .. } | Kind::Key { .. } | Kind::List { .. }, Some(_)) => {
            boxed(cx, editor, index, control, editable);
        }
        _ => {}
    }
    y + height + 4.0
}

/// An option's text box, outlined red while it holds something the option does not take.
fn boxed(cx: &mut Cx, editor: &mut Editor, index: usize, rect: Rect, editable: bool) {
    let Some(field) = editor.fields.get_mut(&index) else {
        return;
    };
    if !editable {
        field.set_focused(false);
        cx.frame(rect, theme::PANEL, theme::EDGE);
        cx.small_label(
            &field.value(),
            rect.x + 4.0,
            rect.y + 6.0,
            rect.w - 8.0,
            theme::FAINT,
        );
        return;
    }
    if cx.field(field, rect).changed {
        editor.edited(index);
    }
    if editor.invalid.contains(&index) {
        let edge = Rect::new(rect.x - 1.0, rect.y - 1.0, rect.w + 2.0, rect.h + 2.0);
        for side in [
            Rect::new(edge.x, edge.y, edge.w, 1.0),
            Rect::new(edge.x, edge.bottom() - 1.0, edge.w, 1.0),
            Rect::new(edge.x, edge.y, 1.0, edge.h),
            Rect::new(edge.right() - 1.0, edge.y, 1.0, edge.h),
        ] {
            cx.fill(side, theme::DANGER);
        }
    }
}

/// `#rrggbb` / `#aarrggbb` as a colour to fill with.
fn color_of(text: &str) -> Option<theme::Color> {
    let hex = text.strip_prefix('#')?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let channel = |shift: u32| ((value >> shift) & 0xff) as f32 / 255.0;
    match hex.len() {
        6 => Some([channel(16), channel(8), channel(0), 1.0]),
        8 => Some([channel(16), channel(8), channel(0), channel(24)]),
        _ => None,
    }
}

impl ContentMenu {
    /// The open mod page in `area`, in place of the list.
    pub(super) fn page_view(&mut self, cx: &mut Cx, textures: &mut Textures, area: Rect) {
        let Some(path) = self.page.as_ref().map(|page| page.entry.path.clone()) else {
            return;
        };
        let deleting = self.confirming(&path);
        let Some(page) = &mut self.page else {
            return;
        };
        let index = self.contents.mods.iter().position(|m| m.path == path);
        match page.frame(cx, textures, &mut self.icons, area, deleting) {
            Some(PageAsk::Back) => self.page = None,
            Some(PageAsk::Note(text, true)) => self.warn(text),
            Some(PageAsk::Note(text, false)) => self.say(text),
            Some(PageAsk::Switch) => {
                let Some(index) = index else {
                    self.page = None;
                    return;
                };
                match self.contents.switch(ContentKind::Mods, index) {
                    Ok(()) => {
                        let now = self.contents.mods.iter().find(|m| m.path == path);
                        if let (Some(page), Some(now)) = (&mut self.page, now) {
                            page.entry.enabled = now.enabled;
                        }
                    }
                    Err(error) => self.warn(error),
                }
            }
            Some(PageAsk::Delete) if self.confirmed(&path) => {
                self.page = None;
                if let Some(index) = index {
                    self.delete(cx, ContentKind::Mods, index);
                }
            }
            Some(PageAsk::Delete) | None => {}
        }
    }

    /// Opens the page of mod row `index`.
    pub(super) fn open_page(&mut self, index: usize, language: &str) {
        let (Some(entry), Some(game_dir)) = (
            self.contents.mods.get(index),
            self.contents.game_dir.clone(),
        ) else {
            return;
        };
        let Some(installed) = entry.installed.clone() else {
            return;
        };
        self.page = ModPage::new(entry, &installed, game_dir, language);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> Editor {
        let schema = ConfigSchema::parse(text).unwrap();
        let saved = schema.defaults();
        Editor::new(schema, saved)
    }

    const SCHEMA: &str = r##"
[[category]]
id = "general"
name = "General"

[[category.option]]
id = "on"
type = "bool"
default = true

[[category.group]]
id = "frame"
name = "Frame"

[[category.group.option]]
id = "hardness"
type = "float"
min = 0.5
max = 50
default = 5
step = 0.5
enabled_if = "on"

[[category.group.option]]
id = "count"
type = "int"
min = 0
max = 10
default = 9
step = 2
"##;

    #[test]
    fn steps_stay_inside_the_limits() {
        let mut editor = editor(SCHEMA);
        let count = editor.options.iter().position(|o| o.id == "count").unwrap();
        editor.step(count, true);
        assert_eq!(editor.work.get("count"), Some(&Value::Int(10)));
        assert_eq!(editor.fields[&count].value(), "10");
        let hardness = editor
            .options
            .iter()
            .position(|o| o.id == "hardness")
            .unwrap();
        editor.step(hardness, false);
        assert_eq!(editor.work.get("hardness"), Some(&Value::Float(4.5)));
    }

    #[test]
    fn a_box_takes_only_what_its_option_takes() {
        let mut editor = editor(SCHEMA);
        let hardness = editor
            .options
            .iter()
            .position(|o| o.id == "hardness")
            .unwrap();
        editor.fields.get_mut(&hardness).unwrap().set_value("99");
        editor.edited(hardness);
        assert!(editor.invalid.contains(&hardness));
        assert_eq!(editor.work.get("hardness"), Some(&Value::Float(5.0)));
        editor.fields.get_mut(&hardness).unwrap().set_value("7.5");
        editor.edited(hardness);
        assert!(editor.invalid.is_empty());
        assert_eq!(editor.work.get("hardness"), Some(&Value::Float(7.5)));
        editor.revert();
        assert_eq!(editor.fields[&hardness].value(), "5");
    }

    #[test]
    fn an_option_waits_for_its_switch() {
        let mut editor = editor(SCHEMA);
        let hardness = editor
            .options
            .iter()
            .position(|o| o.id == "hardness")
            .unwrap();
        assert!(editor.editable(hardness));
        editor.set(0, &Value::Bool(false));
        assert!(!editor.editable(hardness));
    }

    #[test]
    fn colours_fill_their_swatch() {
        assert_eq!(color_of("#ff0000"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(color_of("red"), None);
    }
}
