//! The left half: instances as tiles, row by row, in groups.

use super::kit::Rect;
use super::kit::icons;
use super::kit::theme;
use super::kit::{Btn, Cx, SMALL};
use super::shell::{Action, Purpose, Shell, Status};
use super::textures;
use crate::play::{Blocked, PlayState};
use crate::store::instances::{self, Instance};

const TILE_W: f32 = 74.0;
const TILE_H: f32 = 56.0;
const ICON: f32 = 28.0;
const GROUP_H: f32 = 16.0;
const HEADER_H: f32 = 22.0;
/// An empty group's row, where instances can be dropped.
const EMPTY_H: f32 = 22.0;
/// The line with the plus that makes a group.
const ADD_GROUP_H: f32 = 18.0;
/// How far a held tile has to move before it is dragged.
const DRAG_START: f32 = 5.0;

/// An instance tile or a group's header held down: dragged once the pointer moved
/// [`DRAG_START`]. A header let go before that folds or unfolds its group.
pub struct Drag {
    /// The instance's id, or the group's name.
    id: String,
    group: bool,
    start: (f32, f32),
    active: bool,
}

/// What a tile's corner says, most pressing first.
enum Badge {
    Running,
    /// The exit code of the last game.
    Crashed(String),
    Update,
    Download,
    Blocked(Blocked),
}

/// The texture key of an instance's icon.
pub fn icon_key(instance: &Instance) -> String {
    format!("instance:{}", instance.id)
}

impl Shell {
    /// An instance's icon: its `icon.png`, else its initial; Java ones carry an orange foot.
    pub fn instance_icon(&mut self, cx: &mut Cx, instance: &Instance, rect: Rect) {
        let path = instance.icon_path();
        let texture = self
            .textures
            .get(&icon_key(instance), || textures::png_file(&path));
        match texture {
            Some(texture) => cx.image(texture, rect),
            None => cx.initial(rect, &instance.id, &instance.name),
        }
        if instance.is_java() {
            cx.fill(
                Rect::new(rect.x, rect.bottom() - 3.0, rect.w, 3.0),
                theme::JAVA,
            );
        }
    }

    pub(super) fn instance_grid(
        &mut self,
        cx: &mut Cx,
        area: Rect,
        status: &Status,
        out: &mut Vec<Action>,
    ) {
        cx.frame(area, theme::PANEL, theme::EDGE);
        cx.small(
            &cx.t("instances.title").to_uppercase(),
            area.x + 8.0,
            area.y + 8.0,
            theme::DIM,
        );
        let add = Rect::new(area.right() - 62.0, area.y + 3.0, 58.0, 16.0);
        if cx.button(add, cx.t("instances.new"), Btn::GHOST.icon(icons::PLUS)) {
            self.open_prompt(cx, Purpose::NewInstance, "");
        }
        cx.fill(
            Rect::new(area.x + 1.0, area.y + HEADER_H - 1.0, area.w - 2.0, 1.0),
            theme::EDGE,
        );

        let list = Rect::new(
            area.x + 1.0,
            area.y + HEADER_H,
            area.w - 2.0,
            area.h - HEADER_H - 1.0,
        );
        if self.instances.is_empty() {
            let y = list.y + 20.0;
            cx.paragraph(
                cx.t("instances.empty"),
                list.x + 10.0,
                y,
                list.w - 20.0,
                theme::DIM,
            );
            return;
        }

        let groups = sections(
            &self.instances,
            &self.settings.groups,
            &self.settings.instance_order,
        );
        let last_group = groups.len() == 1;
        let columns = ((list.w - 8.0) / TILE_W).floor().max(1.0) as usize;
        let folded =
            |shell: &Shell, group: &String| shell.settings.collapsed_groups.contains(group);
        let content_h: f32 = groups
            .iter()
            .map(|(group, members)| {
                let header = GROUP_H;
                let body = if folded(self, group) {
                    0.0
                } else if members.is_empty() {
                    EMPTY_H
                } else {
                    members.len().div_ceil(columns) as f32 * TILE_H
                };
                header + body + 4.0
            })
            .sum::<f32>()
            + ADD_GROUP_H
            + 4.0;

        self.follow_drag(cx);
        let dragging = self
            .grid_drag
            .as_ref()
            .filter(|d| d.active && !d.group)
            .map(|d| d.id.clone());
        let moving_group = self
            .grid_drag
            .as_ref()
            .filter(|d| d.active && d.group)
            .map(|d| d.id.clone());
        let held = dragging.is_some() || moving_group.is_some();
        let mut tops: Vec<f32> = Vec::new();
        let mut target: Option<(String, usize)> = None;
        let mut marker: Option<Rect> = None;
        let mut scroll = std::mem::take(&mut self.grid_scroll);
        let mut y = scroll.begin(cx, list, content_h) + 4.0;
        let state = self.play_state(status);
        for (group, members) in &groups {
            let is_folded = folded(self, group);
            let top = y;
            tops.push(top);
            let header = Rect::new(list.x + 2.0, y, list.w - 6.0, GROUP_H);
            if moving_group.as_ref() == Some(group) {
                cx.fill(header, theme::HOVER);
            }
            let playing = members
                .iter()
                .any(|i| status.running == Some(i.id.as_str()));
            self.group_header(
                cx,
                header,
                group,
                members.len(),
                (is_folded, last_group, playing),
                held,
            );
            y += GROUP_H;
            let body_top = y;
            if is_folded {
                // Nothing shown: a drop lands at the end.
            } else if members.is_empty() {
                cx.small(
                    cx.t("instances.drop_here"),
                    list.x + 22.0,
                    y + 7.0,
                    theme::FAINT,
                );
                y += EMPTY_H;
            } else {
                for (i, instance) in members.iter().enumerate() {
                    let tile = Rect::new(
                        list.x + 4.0 + (i % columns) as f32 * TILE_W,
                        y + (i / columns) as f32 * TILE_H,
                        TILE_W - 2.0,
                        TILE_H - 2.0,
                    );
                    let lifted = dragging.as_deref() == Some(instance.id.as_str());
                    self.tile(cx, tile, instance, lifted, &state, status, out);
                }
                y += members.len().div_ceil(columns) as f32 * TILE_H;
            }
            let section = Rect::new(list.x, top, list.w, y + 4.0 - top);
            if dragging.is_some() && cx.hot(section) {
                let index = if is_folded || members.is_empty() {
                    members.len()
                } else {
                    slot(
                        cx.input.mouse,
                        list.x + 4.0,
                        body_top,
                        columns,
                        members.len(),
                    )
                };
                marker = Some(if is_folded || members.is_empty() {
                    Rect::new(list.x + 4.0, y.max(body_top), list.w - 10.0, 2.0)
                } else {
                    slot_marker(index, list.x + 4.0, body_top, columns)
                });
                target = Some((group.clone(), index));
            }
            y += 4.0;
        }
        if moving_group.is_some() {
            tops.push(y);
            let index = group_slot(&tops, cx.input.mouse.1);
            marker = Some(Rect::new(
                list.x + 4.0,
                tops[index] - 3.0,
                list.w - 10.0,
                2.0,
            ));
            target = Some((String::new(), index));
        }
        let line = Rect::new(list.x + 2.0, y, list.w - 6.0, ADD_GROUP_H);
        self.add_group_line(cx, line);
        if let Some(marker) = marker {
            let color = match self.dragged_instance() {
                Some(instance) if instance.is_java() => theme::JAVA,
                _ => theme::ACCENT,
            };
            cx.fill(marker, color);
        }
        scroll.end(cx, list, content_h);
        self.grid_scroll = scroll;
        if dragging.is_some() {
            self.draw_lifted(cx);
        }
        if let Some(group) = &moving_group {
            let name = cx.fit(group, list.w - 40.0).into_owned();
            let (mx, my) = cx.input.mouse;
            let plate = Rect::new(mx + 8.0, my - 9.0, cx.text_width(&name) + 12.0, 18.0);
            cx.frame(plate, theme::RAISED, theme::FAINT);
            cx.text(&name, plate.x + 6.0, plate.y + 5.0, theme::TEXT);
        }
        self.end_drag(cx, &groups, target);
    }

    /// A group's header: a click folds it, dragging it moves the group, the pencil renames it
    /// and the cross removes it (not the last one). A group with instances asks a second click
    /// and deletes them; not while one of them is played.
    fn group_header(
        &mut self,
        cx: &mut Cx,
        header: Rect,
        group: &String,
        count: usize,
        (is_folded, last_group, playing): (bool, bool, bool),
        dragging: bool,
    ) {
        let hot = cx.hot(header);
        if hot && !dragging {
            cx.pointer();
        }
        let color = if hot { theme::TEXT } else { theme::DIM };
        let icon = if is_folded {
            icons::CHEVRON_RIGHT
        } else {
            icons::CHEVRON_DOWN
        };
        cx.icon(
            icon,
            header.x + 5.0,
            header.y + if is_folded { 4.0 } else { 6.0 },
            color,
        );
        let name = cx.fit(group, (header.w - 60.0).max(20.0)).into_owned();
        let w = cx.text(&name, header.x + 16.0, header.y + 4.0, color);
        cx.small(
            &count.to_string(),
            header.x + 16.0 + w + 5.0,
            header.y + 5.0,
            theme::FAINT,
        );
        let what = format!("group:{group}");
        let mut buttons = Rect::new(header.right(), header.y, 0.0, header.h);
        if (hot || self.confirming(&what)) && !dragging {
            let mut right = header.right() - 16.0;
            if !last_group {
                let remove = Rect::new(right, header.y + 1.0, 14.0, 14.0);
                let armed = self.confirming(&what);
                let look = if armed { Btn::DANGER } else { Btn::GHOST };
                if cx.button(remove, "", look.icon(icons::CROSS).enabled(!playing))
                    && (count == 0 || self.confirmed(&what))
                {
                    self.remove_group(group);
                    return;
                }
                let tip = if playing {
                    cx.t("instances.remove_group_running").to_owned()
                } else if self.confirming(&what) {
                    cx.tf("instances.remove_group_confirm", &[&count.to_string()])
                } else if count > 0 {
                    cx.tf("instances.remove_group_with", &[&count.to_string()])
                } else {
                    cx.t("instances.remove_group").to_owned()
                };
                cx.tooltip(remove, &tip);
                right -= 16.0;
            }
            let rename = Rect::new(right, header.y + 1.0, 14.0, 14.0);
            if cx.button(rename, "", Btn::GHOST.icon(icons::PENCIL)) {
                self.open_prompt(cx, Purpose::RenameGroup, group);
                return;
            }
            cx.tooltip(rename, cx.t("instances.rename_group"));
            buttons = Rect::new(right, header.y, header.right() - right, header.h);
        }
        let on_buttons = cx.input.click.is_some_and(|(x, y)| buttons.contains(x, y));
        if !dragging && !on_buttons && cx.clicked(header) {
            self.grid_drag = Some(Drag {
                id: group.clone(),
                group: true,
                start: cx.input.mouse,
                active: false,
            });
        }
    }

    /// Removes `group` and deletes its instances with their folders, as the panel's Delete
    /// does. The last group stays; if an instance can't be deleted, its group stays too.
    pub(super) fn remove_group(&mut self, group: &str) {
        if self.settings.groups.len() <= 1 {
            return;
        }
        let members: Vec<String> = self
            .instances
            .iter()
            .filter(|i| i.group.as_deref() == Some(group))
            .map(|i| i.id.clone())
            .collect();
        for id in members {
            if let Err(e) = instances::delete(&self.home, &id) {
                self.report::<()>(Err(e));
                self.reload();
                return;
            }
        }
        self.settings.groups.retain(|g| g != group);
        self.settings.collapsed_groups.retain(|g| g != group);
        self.settings.save(&self.home);
        self.reload();
    }

    /// The line under the groups with a plus at its left: a new, empty group.
    fn add_group_line(&mut self, cx: &mut Cx, line: Rect) {
        let plus = Rect::new(line.x + 2.0, line.y + 2.0, 14.0, 14.0);
        let hot = cx.hot(Rect::new(line.x, line.y, line.w, line.h));
        let color = if hot { theme::TEXT } else { theme::FAINT };
        cx.frame(plus, if hot { theme::HOVER } else { theme::PANEL }, color);
        cx.icon_centered(icons::PLUS, plus, color);
        cx.fill(
            Rect::new(
                plus.right() + 4.0,
                line.y + line.h / 2.0,
                line.right() - plus.right() - 4.0,
                1.0,
            ),
            if hot { theme::FAINT } else { theme::EDGE },
        );
        if hot {
            cx.pointer();
            cx.tooltip(line, cx.t("instances.new_group"));
        }
        if cx.clicked(line) {
            self.open_prompt(cx, Purpose::NewGroup, "");
        }
    }

    fn toggle_fold(&mut self, group: &str) {
        if self.settings.collapsed_groups.iter().any(|g| g == group) {
            self.settings.collapsed_groups.retain(|g| g != group);
        } else {
            self.settings.collapsed_groups.push(group.to_owned());
        }
        self.settings.save(&self.home);
    }

    fn dragged_instance(&self) -> Option<&Instance> {
        let id = &self.grid_drag.as_ref().filter(|d| !d.group)?.id;
        self.instances.iter().find(|i| &i.id == id)
    }

    /// A held tile starts moving once the pointer went a few pixels.
    fn follow_drag(&mut self, cx: &Cx) {
        let Some(drag) = &mut self.grid_drag else {
            return;
        };
        let (dx, dy) = (
            cx.input.mouse.0 - drag.start.0,
            cx.input.mouse.1 - drag.start.1,
        );
        if cx.input.held && dx * dx + dy * dy > DRAG_START * DRAG_START {
            drag.active = true;
        }
    }

    /// The dragged instance's icon under the pointer.
    fn draw_lifted(&mut self, cx: &mut Cx) {
        let Some(instance) = self.dragged_instance().cloned() else {
            return;
        };
        let (mx, my) = cx.input.mouse;
        let plate = Rect::new(
            mx - ICON / 2.0 - 3.0,
            my - ICON / 2.0 - 3.0,
            ICON + 6.0,
            ICON + 6.0,
        );
        let edge = if instance.is_java() {
            theme::JAVA
        } else {
            theme::ACCENT
        };
        cx.frame(plate, theme::RAISED, edge);
        self.instance_icon(
            cx,
            &instance,
            Rect::new(plate.x + 3.0, plate.y + 3.0, ICON, ICON),
        );
    }

    /// The button came up: a dragged instance goes where it was dropped.
    fn end_drag(
        &mut self,
        cx: &Cx,
        groups: &[(String, Vec<Instance>)],
        target: Option<(String, usize)>,
    ) {
        if cx.input.held {
            return;
        }
        let Some(drag) = self.grid_drag.take() else {
            return;
        };
        if drag.group {
            match (drag.active, target) {
                (false, _) => self.toggle_fold(&drag.id),
                (true, Some((_, index))) => {
                    let names: Vec<String> = groups.iter().map(|(g, _)| g.clone()).collect();
                    self.settings.groups = reordered(&names, &drag.id, index);
                    self.settings.save(&self.home);
                }
                (true, None) => {}
            }
            return;
        }
        let (true, Some((group, index))) = (drag.active, target) else {
            return;
        };
        let Some(instance) = self.instances.iter().find(|i| i.id == drag.id) else {
            return;
        };
        if instance.group.as_ref() != Some(&group) {
            let set = instances::set_group(&self.home, &drag.id, &group);
            self.report(set);
        }
        self.settings.instance_order = moved(groups, &drag.id, &group, index);
        self.settings.save(&self.home);
        self.reload();
    }

    fn badge(&self, instance: &Instance, status: &Status) -> Option<Badge> {
        if status.running == Some(instance.id.as_str()) {
            return Some(Badge::Running);
        }
        if let Some(code) = &instance.crashed {
            return Some(Badge::Crashed(code.clone()));
        }
        match self.disk.states.get(&instance.id)? {
            PlayState::Update => Some(Badge::Update),
            PlayState::Download => Some(Badge::Download),
            PlayState::Locked(why) => Some(Badge::Blocked(*why)),
            PlayState::Start => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(
        &mut self,
        cx: &mut Cx,
        tile: Rect,
        instance: &Instance,
        lifted: bool,
        state: &PlayState,
        status: &Status,
        out: &mut Vec<Action>,
    ) {
        let selected = self.settings.instance.as_deref() == Some(instance.id.as_str());
        let dragging = self.grid_drag.as_ref().is_some_and(|d| d.active);
        let hot = cx.hot(tile) && !dragging;
        if hot {
            cx.pointer();
        }
        // Java instances are picked out in their orange, Melon ones in green.
        let (soft, edge) = if instance.is_java() {
            (theme::JAVA_SOFT, theme::JAVA)
        } else {
            (theme::ACCENT_SOFT, theme::ACCENT)
        };
        if lifted {
            cx.frame(tile, theme::PANEL, theme::alpha(edge, 0.5));
            return;
        }
        if selected {
            cx.frame(tile, soft, edge);
        } else if hot {
            cx.frame(tile, theme::HOVER, theme::EDGE);
        }
        let icon = Rect::new(
            tile.x + ((tile.w - ICON) / 2.0).floor(),
            tile.y + 6.0,
            ICON,
            ICON,
        );
        self.instance_icon(cx, instance, icon);
        let name = cx.fit(&instance.name, (tile.w - 4.0) / SMALL);
        let w = cx.text_width(&name) * SMALL;
        let color = if selected || hot {
            theme::TEXT
        } else {
            theme::DIM
        };
        cx.small(
            &name,
            tile.x + (tile.w - w) / 2.0,
            icon.bottom() + 6.0,
            color,
        );
        if name != instance.name {
            cx.tooltip(tile, &instance.name);
        }
        if let Some(badge) = self.badge(instance, status) {
            draw_badge(cx, tile, &badge);
        }
        if cx.clicked(tile) {
            let again = selected && cx.input.double_click;
            if !again {
                self.grid_drag = Some(Drag {
                    id: instance.id.clone(),
                    group: false,
                    start: cx.input.mouse,
                    active: false,
                });
            }
            self.select(&instance.id);
            if again {
                self.press_play(state, None, status, out);
            }
        }
    }
}

/// A badge's icon on a small plate in the tile's top right, and what it means on hover.
fn draw_badge(cx: &mut Cx, tile: Rect, badge: &Badge) {
    let (icon, color) = match badge {
        Badge::Running => (icons::BADGE_RUNNING, theme::ACCENT),
        Badge::Crashed(_) => (icons::BADGE_CRASHED, theme::DANGER),
        Badge::Update => (icons::BADGE_UPDATE, theme::ACCENT),
        Badge::Download => (icons::BADGE_DOWNLOAD, theme::DIM),
        Badge::Blocked(_) => (icons::BADGE_BLOCKED, theme::WARN),
    };
    let plate = Rect::new(tile.right() - 13.0, tile.y + 2.0, 11.0, 11.0);
    cx.frame(plate, theme::BG, theme::alpha(color, 0.55));
    cx.icon(icon, plate.x + 2.0, plate.y + 2.0, color);
    let text = match badge {
        Badge::Running => cx.t("badge.running").to_owned(),
        Badge::Crashed(code) => cx.tf("badge.crashed", &[code]),
        Badge::Update => cx.tf(
            "badge.update",
            &[&crate::catalog::latest_game().unwrap_or_default()],
        ),
        Badge::Download => cx.t("badge.download").to_owned(),
        Badge::Blocked(why) => cx.t(why.key()).to_owned(),
    };
    cx.tooltip(plate, &text);
}

/// The group there always is when there is no other.
pub const DEFAULT_GROUP: &str = "Default";

/// The groups in the list's order: `saved` (each once), then any other group an instance is in,
/// by name; [`DEFAULT_GROUP`] when that leaves none.
pub fn group_list(saved: &[String], instances: &[Instance]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for name in saved {
        if !name.trim().is_empty() && !groups.contains(name) {
            groups.push(name.clone());
        }
    }
    let mut others: Vec<String> = instances
        .iter()
        .filter_map(|i| i.group.clone())
        .filter(|g| !groups.contains(g))
        .collect();
    others.sort_by_key(|g| g.to_lowercase());
    others.dedup();
    groups.extend(others);
    if groups.is_empty() {
        groups.push(DEFAULT_GROUP.to_owned());
    }
    groups
}

/// The list's sections: each group of [`group_list`] with its instances, those in `order`
/// first in that order, the others after them as they came. An instance without a group is
/// shown in the first.
pub fn sections(
    instances: &[Instance],
    groups: &[String],
    order: &[String],
) -> Vec<(String, Vec<Instance>)> {
    let names = group_list(groups, instances);
    let rank = |i: &Instance| {
        order
            .iter()
            .position(|id| *id == i.id)
            .unwrap_or(usize::MAX)
    };
    names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let mut list: Vec<Instance> = instances
                .iter()
                .filter(|i| match &i.group {
                    Some(group) => group == name,
                    None => n == 0,
                })
                .cloned()
                .collect();
            list.sort_by_key(rank);
            (name.clone(), list)
        })
        .collect()
}

/// Every instance id in list order once `id` is moved into `group` at `index`, an index among
/// that section's instances as shown (the moved one among them).
pub fn moved(
    sections: &[(String, Vec<Instance>)],
    id: &str,
    group: &str,
    index: usize,
) -> Vec<String> {
    let mut order: Vec<(&str, Vec<String>)> = sections
        .iter()
        .map(|(g, members)| (g.as_str(), members.iter().map(|i| i.id.clone()).collect()))
        .collect();
    let mut index = index;
    for (g, ids) in &mut order {
        if let Some(at) = ids.iter().position(|i| i == id) {
            ids.remove(at);
            if *g == group && at < index {
                index -= 1;
            }
        }
    }
    if let Some((_, ids)) = order.iter_mut().find(|(g, _)| *g == group) {
        let index = index.min(ids.len());
        ids.insert(index, id.to_owned());
    }
    order.into_iter().flat_map(|(_, ids)| ids).collect()
}

/// The gap between groups the pointer is at: before the group whose header is under or below
/// it, after the last past its end. `tops` holds each group's top, then the end of the last.
fn group_slot(tops: &[f32], y: f32) -> usize {
    let groups = tops.len().saturating_sub(1);
    (0..groups)
        .find(|&i| y < (tops[i] + tops[i + 1]) / 2.0)
        .unwrap_or(groups)
}

/// `groups` with `group` moved to the gap `index` (counted with it still in place).
pub fn reordered(groups: &[String], group: &str, index: usize) -> Vec<String> {
    let mut out: Vec<String> = groups.to_vec();
    let Some(at) = out.iter().position(|g| g == group) else {
        return out;
    };
    let moving = out.remove(at);
    let index = if at < index { index - 1 } else { index };
    out.insert(index.min(out.len()), moving);
    out
}

/// The slot the pointer is at among `len` tiles in `columns` columns from (`x`, `y`): before
/// the tile under it, or after it past its middle.
fn slot(mouse: (f32, f32), x: f32, y: f32, columns: usize, len: usize) -> usize {
    let col_f = ((mouse.0 - x) / TILE_W).max(0.0);
    let col = (col_f.floor() as usize).min(columns - 1);
    let row = ((mouse.1 - y) / TILE_H).max(0.0).floor() as usize;
    let after = usize::from(col_f - col as f32 > 0.5 || col_f >= columns as f32);
    (row * columns + col + after).min(len)
}

/// A thin upright bar where slot `index` is.
fn slot_marker(index: usize, x: f32, y: f32, columns: usize) -> Rect {
    let (row, col) = if index > 0 && index.is_multiple_of(columns) {
        // The end of a full row, not the start of the next.
        ((index - 1) / columns, columns)
    } else {
        (index / columns, index % columns)
    };
    Rect::new(
        x + col as f32 * TILE_W - 2.0,
        y + row as f32 * TILE_H + 4.0,
        2.0,
        TILE_H - 10.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(id: &str, group: Option<&str>) -> Instance {
        let mut instance = crate::store::instances::tests_instance(std::path::Path::new(id));
        instance.id = id.into();
        instance.group = group.map(str::to_owned);
        instance
    }

    fn ids(section: &(String, Vec<Instance>)) -> Vec<&str> {
        section.1.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn there_is_always_a_group() {
        assert_eq!(group_list(&[], &[]), [DEFAULT_GROUP]);
        assert_eq!(group_list(&[], &[instance("a", None)]), [DEFAULT_GROUP]);
        // Groups edited by hand: blanks and doubles go, an instance's group comes in.
        let saved = ["B".to_owned(), " ".to_owned(), "B".to_owned()];
        assert_eq!(group_list(&saved, &[instance("a", Some("A"))]), ["B", "A"]);
    }

    #[test]
    fn groups_keep_their_order_and_empty_ones_stay() {
        let all = [
            instance("a", None),
            instance("b", Some("Zoo")),
            instance("c", Some("Friends")),
            instance("d", Some("Friends")),
        ];
        let groups = ["Zoo".to_owned(), "Empty".to_owned()];
        let order = ["d".to_owned()];
        let s = sections(&all, &groups, &order);
        let names: Vec<&str> = s.iter().map(|(g, _)| g.as_str()).collect();
        assert_eq!(names, ["Zoo", "Empty", "Friends"]);
        // Without a group: in the first.
        assert_eq!(ids(&s[0]), ["a", "b"]);
        assert!(s[1].1.is_empty());
        assert_eq!(ids(&s[2]), ["d", "c"]);
    }

    #[test]
    fn a_dropped_instance_lands_where_it_was_let_go() {
        let all = [
            instance("a", Some("D")),
            instance("b", Some("D")),
            instance("c", Some("D")),
            instance("x", Some("G")),
        ];
        let s = sections(&all, &["D".to_owned(), "G".to_owned()], &[]);
        // a after c: slot 3 counts a itself.
        assert_eq!(moved(&s, "a", "D", 3), ["b", "c", "a", "x"]);
        // c to the front.
        assert_eq!(moved(&s, "c", "D", 0), ["c", "a", "b", "x"]);
        // b into G, after x.
        assert_eq!(moved(&s, "b", "G", 1), ["a", "c", "x", "b"]);
        // An index past the end is the end.
        assert_eq!(moved(&s, "a", "G", 9), ["b", "c", "x", "a"]);
    }

    #[test]
    fn groups_move_to_the_gap_they_are_dropped_in() {
        let groups: Vec<String> = ["A", "B", "C"].map(String::from).to_vec();
        assert_eq!(reordered(&groups, "A", 3), ["B", "C", "A"]);
        assert_eq!(reordered(&groups, "C", 0), ["C", "A", "B"]);
        assert_eq!(reordered(&groups, "B", 1), ["A", "B", "C"]);
        assert_eq!(reordered(&groups, "B", 2), ["A", "B", "C"]);
        // Tops of three groups and the end: the gap follows the middles.
        let tops = [0.0, 40.0, 100.0, 120.0];
        assert_eq!(group_slot(&tops, 5.0), 0);
        assert_eq!(group_slot(&tops, 30.0), 1);
        assert_eq!(group_slot(&tops, 75.0), 2);
        assert_eq!(group_slot(&tops, 200.0), 3);
    }

    #[test]
    fn the_slot_follows_the_pointer() {
        let (x, y) = (0.0, 0.0);
        // Left half of the first tile: before it; right half: after it.
        assert_eq!(slot((10.0, 10.0), x, y, 3, 5), 0);
        assert_eq!(slot((TILE_W - 5.0, 10.0), x, y, 3, 5), 1);
        // Second row, middle column.
        assert_eq!(slot((TILE_W + 5.0, TILE_H + 5.0), x, y, 3, 5), 4);
        // Past the last tile: the end.
        assert_eq!(slot((3.0 * TILE_W + 20.0, 2.0 * TILE_H), x, y, 3, 5), 5);
        // The marker of a slot at a row's end stays on that row.
        let marker = slot_marker(3, x, y, 3);
        assert_eq!((marker.x, marker.y), (3.0 * TILE_W - 2.0, 4.0));
    }
}
