//! Settings → Controllers: every pad found with its picture, what it is
//! and can do, its input live on its own button glyphs, rumble and light
//! tests, and what to set up outside the game. The input hub runs only
//! while the page is open.

use std::collections::HashMap;
use std::time::Duration;

use image::RgbaImage;
use melon_base::gfx::{Renderer2d, TextureId};
use melon_base::glyphs::{self, Catalog, Size};

use automatix::{
    Automatix, Axis, Button, Caps, CommandError, Connection, Controls, Delivery, Device, DeviceId,
    Event, Family, Kind, Origin, Power, Requirement, Severity, State,
};

use super::kit::theme;
use super::kit::{Btn, Cx, Rect, SMALL, Scroll};

const LIST_W: f32 = 190.0;
const ROW_H: f32 = 34.0;
const STICK: f32 = 52.0;
const PAD_W: f32 = 120.0;
const PAD_H: f32 = 60.0;
/// The least room the facts keep beside the controller's picture.
const FACTS_MIN_W: f32 = 120.0;
/// Light bar colours the LED test cycles through.
const COLOURS: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 80, 255], [255, 255, 255]];
/// Glyphs and pictures drawn at twice their pixels.
const GLYPH_SCALE: f32 = 2.0;

/// Controller glyphs and pictures, uploaded as they are first shown and
/// kept: there are few.
#[derive(Default)]
pub struct Glyphs {
    loaded: HashMap<&'static str, Option<(TextureId, [f32; 2])>>,
    waiting: Vec<(&'static str, RgbaImage)>,
}

impl Glyphs {
    /// `path`'s texture and size; `None` until the next frame uploaded it.
    fn get(&mut self, path: &'static str) -> Option<(TextureId, [f32; 2])> {
        if let Some(known) = self.loaded.get(path) {
            return *known;
        }
        if let Some(image) = Catalog::get().bytes(path).and_then(glyphs::decode) {
            self.waiting.push((path, image));
        }
        self.loaded.insert(path, None);
        None
    }

    /// Uploads the glyphs asked for since the last frame.
    pub fn update(&mut self, renderer: &mut Renderer2d) {
        for (path, image) in self.waiting.drain(..) {
            let pixels = |v: u32| f32::from(u16::try_from(v).unwrap_or(u16::MAX));
            let size = [pixels(image.width()), pixels(image.height())];
            let texture = renderer.load_texture(&image).ok();
            self.loaded.insert(path, texture.map(|t| (t, size)));
        }
    }
}

/// The glyph set of `pad`'s controller.
fn glyph_set(pad: &Device) -> &'static str {
    pad.family.unwrap_or(Family::Generic).glyph_set()
}

/// The open page's input hub and choices.
pub struct PadTest {
    hub: Option<Automatix>,
    error: Option<String>,
    selected: Option<DeviceId>,
    colour: usize,
    /// Why the last test command was refused.
    refused: Option<String>,
    /// The selected pad's details scroll when the window is too short for them.
    scroll: Scroll,
    /// Their height in the last frame.
    content_h: f32,
    /// The same for the list of pads.
    list_scroll: Scroll,
    list_h: f32,
}

impl PadTest {
    pub fn start() -> Self {
        let built = Automatix::builder()
            .delivery(Delivery::Thread { waker: None })
            .sensors(true)
            .build();
        let (hub, error) = match built {
            Ok(hub) => (Some(hub), None),
            Err(e) => (None, Some(e.to_string())),
        };
        Self {
            hub,
            error,
            selected: None,
            colour: 0,
            refused: None,
            scroll: Scroll::default(),
            content_h: 0.0,
            list_scroll: Scroll::default(),
            list_h: 0.0,
        }
    }

    /// Takes the queued events; a new pad is selected when none is.
    fn poll(&mut self) {
        let Some(hub) = &mut self.hub else { return };
        for event in hub.drain() {
            match event {
                Event::Removed(id) if self.selected == Some(id) => self.selected = None,
                Event::UnclaimedActivity(id) => self.selected = Some(id),
                _ => {}
            }
        }
        let pads: Vec<DeviceId> = gamepads(hub).iter().map(|d| d.id).collect();
        if self.selected.is_none_or(|id| !pads.contains(&id)) {
            self.selected = pads.first().copied();
        }
    }
}

fn gamepads(hub: &Automatix) -> Vec<Device> {
    hub.devices()
        .into_iter()
        .filter(|d| d.kind == Kind::Gamepad)
        .collect()
}

/// A face button's name on this family's pads.
fn label(family: Option<Family>, button: Button) -> &'static str {
    let playstation = matches!(family, Some(Family::Ps3 | Family::Ps4 | Family::Ps5));
    let nintendo = family.is_some_and(Family::nintendo_layout);
    match (button, playstation, nintendo) {
        (Button::South, true, _) => "Cross",
        (Button::East, true, _) => "Circle",
        (Button::West, true, _) => "Square",
        (Button::North, true, _) => "Triangle",
        (Button::South, _, true) => "B",
        (Button::East, _, true) => "A",
        (Button::West, _, true) => "Y",
        (Button::North, _, true) => "X",
        (Button::South, ..) => "A",
        (Button::East, ..) => "B",
        (Button::West, ..) => "X",
        (Button::North, ..) => "Y",
        (Button::LeftShoulder, true, _) => "L1",
        (Button::RightShoulder, true, _) => "R1",
        (Button::LeftShoulder, ..) => "LB",
        (Button::RightShoulder, ..) => "RB",
        (Button::LeftTrigger, true, _) => "L2",
        (Button::RightTrigger, true, _) => "R2",
        (Button::LeftTrigger, _, true) => "ZL",
        (Button::RightTrigger, _, true) => "ZR",
        (Button::LeftTrigger, ..) => "LT",
        (Button::RightTrigger, ..) => "RT",
        (Button::Back, ..) => "Back",
        (Button::Start, ..) => "Start",
        (Button::Guide, ..) => "Home",
        (Button::LeftStick, ..) => "L3",
        (Button::RightStick, ..) => "R3",
        (Button::DpadUp, ..) => "Up",
        (Button::DpadDown, ..) => "Down",
        (Button::DpadLeft, ..) => "Left",
        (Button::DpadRight, ..) => "Right",
        (Button::Touchpad, ..) => "Pad",
        (Button::LeftPaddle1, ..) => "P1",
        (Button::RightPaddle1, ..) => "P2",
        (Button::LeftPaddle2, ..) => "P3",
        (Button::RightPaddle2, ..) => "P4",
        (Button::Misc1, ..) => "M1",
        (Button::Misc2, ..) => "M2",
        (Button::Misc3, ..) => "M3",
        (Button::Misc4, ..) => "M4",
        (Button::Misc5, ..) => "M5",
        (Button::Misc6, ..) => "M6",
    }
}

fn connection(cx: &Cx, device: &Device) -> String {
    let link = match device.connection {
        Connection::Wired => cx.t("controllers.wired"),
        Connection::Wireless => cx.t("controllers.wireless"),
        Connection::Unknown => "",
    };
    let power = match device.power {
        Power::Battery(Some(p)) | Power::Charging(Some(p)) => format!("{p}%"),
        Power::Charged => "100%".to_owned(),
        _ => String::new(),
    };
    [link, power.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ")
}

fn origin_key(origin: Origin) -> Option<&'static str> {
    match origin {
        Origin::Physical => None,
        Origin::Steam => Some("controllers.origin.steam"),
        Origin::Remapper => Some("controllers.origin.remapper"),
        Origin::SdlVirtual => Some("controllers.origin.virtual"),
    }
}

/// The page: the pads on the left, the selected one's details on the right. Both columns
/// scroll when the window is too short for them, and nothing is wider than its column.
pub fn page(cx: &mut Cx, page: Rect, test: &mut PadTest, glyphs: &mut Glyphs) {
    test.poll();
    let Some(hub) = &test.hub else {
        let error = test.error.clone().unwrap_or_default();
        cx.paragraph(
            &cx.tf("controllers.error", &[&error]),
            page.x,
            page.y,
            page.w,
            theme::DANGER,
        );
        return;
    };
    let pads = gamepads(hub);
    let list_w = (page.w * 0.36).clamp(120.0, LIST_W).floor();
    let list = Rect::new(page.x, page.y, list_w, page.h);

    let mut scroll = std::mem::take(&mut test.list_scroll);
    let top = scroll.begin(cx, list, test.list_h);
    // Room for the scroll bar on the right.
    let (x, w) = (list.x, list.w - 6.0);
    let mut y = cx.section(cx.t("controllers.title"), x, top, w);
    if pads.is_empty() {
        let status = match hub.last_error() {
            Some(error) => cx.tf("controllers.error", &[&error]),
            None => cx.t("controllers.none").to_owned(),
        };
        y += cx.paragraph(&status, x, y, w, theme::DIM) + 8.0;
    }
    for pad in &pads {
        let rect = Rect::new(x, y, w, ROW_H - 4.0);
        let selected = test.selected == Some(pad.id);
        if cx.button(rect, "", Btn::GHOST.selected(selected)) {
            test.selected = Some(pad.id);
        }
        if cx.text_width(&pad.name) > w - 12.0 {
            cx.tooltip(rect, &pad.name);
        }
        cx.label(&pad.name, x + 6.0, y + 4.0, w - 12.0, theme::TEXT);
        let family = format!("{:?}", pad.family.unwrap_or(Family::Generic));
        let line = [family, connection(cx, pad)].join(" · ");
        cx.small_label(&line, x + 6.0, y + 16.0, w - 12.0, theme::DIM);
        y += ROW_H;
    }
    y += 4.0;
    // Worst first: what keeps a pad from working, and how to fix it.
    for diagnostic in hub.diagnostics() {
        let color = match diagnostic.severity {
            Severity::Broken => theme::DANGER,
            Severity::Degraded => theme::WARN,
        };
        y += cx.paragraph(&diagnostic.to_string(), x, y, w, color) + 6.0;
    }
    test.list_h = y - top;
    scroll.end(cx, list, test.list_h);
    test.list_scroll = scroll;

    let detail_x = list.right() + 12.0;
    let detail = Rect::new(detail_x, page.y, page.right() - detail_x, page.h);
    let Some(pad) = test
        .selected
        .and_then(|id| pads.iter().find(|d| d.id == id))
    else {
        return;
    };
    let state = hub.state(pad.id).unwrap_or_default();
    let mut scroll = std::mem::take(&mut test.scroll);
    let top = scroll.begin(cx, detail, test.content_h);
    let inner = Rect::new(detail.x, top, detail.w - 6.0, detail.h);
    let (colour, refused, mut bottom) = details(cx, inner, pad, &state, hub, test.colour, glyphs);
    test.colour = colour;
    if let Some(refused) = refused {
        test.refused = Some(refused.to_string());
    }
    if let Some(refused) = &test.refused {
        bottom += 6.0 + cx.paragraph(refused, inner.x, bottom + 6.0, inner.w, theme::WARN);
    }
    test.content_h = bottom - top;
    scroll.end(cx, detail, test.content_h);
    test.scroll = scroll;
}

/// Places boxes of the given widths left to right from `x`, a line further down when the
/// next does not fit in `w`; each box's x and its line's y.
struct Flow {
    x: f32,
    w: f32,
    at: f32,
    y: f32,
    /// The tallest box on the line so far.
    line_h: f32,
    gap: f32,
}

impl Flow {
    fn new(x: f32, y: f32, w: f32, gap: f32) -> Self {
        Self {
            x,
            w,
            at: x,
            y,
            line_h: 0.0,
            gap,
        }
    }

    /// Where a box `w` by `h` goes.
    fn place(&mut self, w: f32, h: f32) -> Rect {
        if self.at > self.x && self.at + w > self.x + self.w {
            self.y += self.line_h + self.gap;
            self.at = self.x;
            self.line_h = 0.0;
        }
        let rect = Rect::new(self.at, self.y, w.min(self.w), h);
        self.at += w + self.gap;
        self.line_h = self.line_h.max(h);
        rect
    }

    /// The y below the last line.
    fn bottom(&self) -> f32 {
        self.y + self.line_h
    }
}

/// One pad's picture, facts, live input and tests; the LED colour index after, why a test
/// was refused, and the y below them.
fn details(
    cx: &mut Cx,
    area: Rect,
    pad: &Device,
    state: &State,
    hub: &Automatix,
    colour: usize,
    glyphs: &mut Glyphs,
) -> (usize, Option<CommandError>, f32) {
    let (x, w) = (area.x, area.w);
    let set = glyph_set(pad);
    let mut y = cx.section(&pad.name, x, area.y, w);

    // The controller's picture to the right of its facts, at twice its pixels where there
    // is room, else at its own, else not at all.
    let picture = Catalog::get().preview(set).and_then(|p| glyphs.get(p));
    let picture = picture.and_then(|(texture, [pw, ph])| {
        [GLYPH_SCALE, 1.0]
            .into_iter()
            .find(|scale| pw * scale + 8.0 + FACTS_MIN_W <= w)
            .map(|scale| (texture, pw * scale, ph * scale))
    });
    let text_w = picture.map_or(w, |(_, pw, _)| w - pw - 8.0);
    let facts_top = y;
    let mut facts = format!(
        "{:?} · {:04x}:{:04x}",
        pad.family.unwrap_or(Family::Generic),
        pad.vendor,
        pad.product
    );
    if let Some(key) = origin_key(pad.origin) {
        facts.push_str(" · ");
        facts.push_str(cx.t(key));
    }
    if pad.mirror_of.is_some() {
        facts.push_str(" · ");
        facts.push_str(cx.t("controllers.mirror"));
    }
    y += cx.paragraph(&facts, x, y, text_w, theme::DIM) + 5.0;
    for (requirement, key) in [
        (Requirement::FULL_3D, "controllers.fit.full"),
        (Requirement::CLASSIC_2D, "controllers.fit.classic"),
        (Requirement::POINTER, "controllers.fit.pointer"),
    ] {
        let (mark, color) = if pad.meets(requirement) {
            ("+", theme::ACCENT)
        } else {
            ("-", theme::FAINT)
        };
        // The mark stands out to the left; the text wraps under itself.
        cx.small(mark, x, y, color);
        y += cx.paragraph(cx.t(key), x + 7.0, y, text_w - 7.0, color) + 3.0;
    }
    if let Some((texture, pw, ph)) = picture {
        cx.image(texture, Rect::new(x + w - pw, facts_top, pw, ph));
        y = y.max(facts_top + ph);
    }
    y += 8.0;

    // Sticks, triggers and the touchpad, on as many lines as the width takes.
    let mut flow = Flow::new(x, y, w, 12.0);
    let sticks = flow.place(2.0 * STICK + 12.0, STICK);
    for (i, (ax, ay)) in [(Axis::LeftX, Axis::LeftY), (Axis::RightX, Axis::RightY)]
        .into_iter()
        .enumerate()
    {
        let left = sticks.x + i as f32 * (STICK + 12.0);
        cx.frame(
            Rect::new(left, sticks.y, STICK, STICK),
            theme::FIELD,
            theme::EDGE,
        );
        let dot_x = left + (state.axis(ax) + 1.0) / 2.0 * (STICK - 6.0);
        let dot_y = sticks.y + (state.axis(ay) + 1.0) / 2.0 * (STICK - 6.0);
        cx.fill(Rect::new(dot_x, dot_y, 6.0, 6.0), theme::ACCENT);
    }
    let triggers = flow.place(28.0, STICK);
    for (i, axis) in [Axis::LeftTrigger, Axis::RightTrigger]
        .into_iter()
        .enumerate()
    {
        let left = triggers.x + i as f32 * 18.0;
        cx.frame(
            Rect::new(left, triggers.y, 10.0, STICK),
            theme::FIELD,
            theme::EDGE,
        );
        let h = state.axis(axis) * STICK;
        cx.fill(
            Rect::new(left, triggers.y + STICK - h, 10.0, h),
            theme::ACCENT,
        );
    }
    if pad.controls.contains(Controls::TOUCHPAD) {
        // Narrower windows get a narrower pad, never one wider than the column.
        let pad_w = PAD_W.min(w);
        let touch = flow.place(pad_w, PAD_H);
        cx.frame(touch, theme::FIELD, theme::EDGE);
        for finger in state.fingers.iter().filter(|f| f.down) {
            let fx = touch.x + finger.x * (touch.w - 6.0);
            let fy = touch.y + finger.y * (PAD_H - 6.0);
            cx.fill(Rect::new(fx, fy, 6.0, 6.0), theme::WARN);
        }
    }
    y = flow.bottom() + 10.0;

    // Buttons the pad has, on their glyphs (else named), lit while held.
    let cell_h = 16.0 * GLYPH_SCALE + 2.0;
    let mut flow = Flow::new(x, y, w, 4.0);
    for button in Button::ALL {
        if !pad.controls.contains(Controls::button(button)) {
            continue;
        }
        let glyph = Catalog::get()
            .button(set, button.name(), Size::Large)
            .and_then(|path| glyphs.get(path));
        let text = label(pad.family, button);
        let bw = glyph.map_or(cx.text_width(text) * SMALL + 10.0, |(_, [gw, _])| {
            gw * GLYPH_SCALE + 6.0
        });
        let cell = flow.place(bw, cell_h);
        let fill = if state.held(button) {
            theme::ACCENT_FILL
        } else {
            theme::RAISED
        };
        cx.frame(cell, fill, theme::EDGE);
        match glyph {
            Some((texture, [gw, gh])) => {
                let (gw, gh) = (gw * GLYPH_SCALE, gh * GLYPH_SCALE);
                let gy = cell.y + ((cell.h - gh) / 2.0).floor();
                cx.image(texture, Rect::new(cell.x + 3.0, gy, gw, gh));
            }
            None => {
                let ty = cell.y + ((cell.h - 6.0) / 2.0).floor();
                cx.small(text, cell.x + 5.0, ty, theme::TEXT);
            }
        }
    }
    y = flow.bottom() + 8.0;

    if pad
        .controls
        .intersects(Controls::GYRO.with(Controls::ACCEL))
    {
        let [gx, gy, gz] = state.gyro;
        let [ax, ay, az] = state.accel;
        let text = format!("gyro {gx:+.2} {gy:+.2} {gz:+.2}   accel {ax:+.1} {ay:+.1} {az:+.1}");
        y += cx.paragraph(&text, x, y, w, theme::DIM) + 8.0;
    }

    // Tests, on as many lines as their labels need.
    let mut colour = colour;
    let ([rumble, trigger, led], used) = cx.buttons_flow(
        x,
        y,
        w,
        [
            cx.t("controllers.rumble"),
            cx.t("controllers.trigger_rumble"),
            cx.t("controllers.led"),
        ],
    );
    let test = |cx: &mut Cx, rect: Rect, key: &'static str, enabled: bool| {
        cx.button(rect, cx.t(key), Btn::NORMAL.enabled(enabled))
    };
    let second = Duration::from_millis(600);
    let mut result = Ok(());
    if test(
        cx,
        rumble,
        "controllers.rumble",
        pad.caps.contains(Caps::RUMBLE),
    ) {
        result = hub.rumble(pad.id, 0.8, 0.8, second);
    }
    if test(
        cx,
        trigger,
        "controllers.trigger_rumble",
        pad.caps.contains(Caps::TRIGGER_RUMBLE),
    ) {
        result = hub.trigger_rumble(pad.id, 0.8, 0.8, second);
    }
    if test(cx, led, "controllers.led", pad.caps.contains(Caps::RGB_LED)) {
        colour = (colour + 1) % COLOURS.len();
        result = hub.set_led(pad.id, COLOURS[colour]);
    }
    (colour, result.err(), y + used)
}
