//! The content menu's tab bars: the kinds as a centred segmented bar, the views as underlined
//! words under it.

use super::super::kit::theme;
use super::super::kit::{Cx, Rect, SMALL};

/// Height of the kind bar.
pub const KIND_H: f32 = 28.0;
/// Height of the view bar.
pub const VIEW_H: f32 = 18.0;
/// Widest a kind segment gets.
const KIND_W: f32 = 124.0;
/// Space either side of a view's word.
const VIEW_PAD: f32 = 12.0;
/// Height of the glyphs at full scale.
const GLYPH: f32 = 8.0;
/// Height of a count badge.
const BADGE_H: f32 = 11.0;

/// One tab: its word, an optional count, and whether it is the one shown.
pub struct Segment<'a> {
    pub label: &'a str,
    pub count: Option<usize>,
    pub selected: bool,
}

/// The kinds as one bar centred in `row`. Returns the segment clicked.
pub fn kind_bar(cx: &mut Cx, row: Rect, segments: &[Segment]) -> Option<usize> {
    let n = segments.len() as f32;
    let w = KIND_W.min((row.w - 4.0) / n).floor();
    let bar = Rect::new(
        (row.x + (row.w - w * n - 4.0) / 2.0).floor(),
        row.y,
        w * n + 4.0,
        KIND_H,
    );
    cx.frame(bar, theme::FIELD, theme::EDGE);
    let mut clicked = None;
    for (i, segment) in segments.iter().enumerate() {
        let rect = Rect::new(bar.x + 2.0 + i as f32 * w, bar.y + 2.0, w, KIND_H - 4.0);
        let hot = !segment.selected && cx.hot(rect);
        if hot {
            cx.pointer();
        }
        let (fill, text) = match (segment.selected, hot) {
            (true, _) => (theme::ACCENT_SOFT, theme::TEXT),
            (false, true) => (theme::HOVER, theme::TEXT),
            (false, false) => (theme::alpha(theme::HOVER, 0.0), theme::DIM),
        };
        cx.fill(rect, fill);
        if segment.selected {
            cx.fill(
                Rect::new(rect.x, rect.bottom() - 2.0, rect.w, 2.0),
                theme::ACCENT,
            );
        }
        let count = segment.count.map(|count| count.to_string());
        let badge_w = count
            .as_ref()
            .map_or(0.0, |count| (cx.text_width(count) * SMALL + 8.0).round());
        let gap = if count.is_some() { 5.0 } else { 0.0 };
        let label = cx.fit(segment.label, rect.w - badge_w - gap - 8.0);
        let label_w = cx.text_width(&label);
        let mut x = (rect.x + (rect.w - label_w - gap - badge_w) / 2.0).round();
        let middle = rect.y + (rect.h - 2.0) / 2.0;
        cx.text(&label, x, (middle - GLYPH / 2.0).round(), text);
        x += label_w + gap;
        if let Some(count) = &count {
            let badge = Rect::new(x, (middle - BADGE_H / 2.0).round(), badge_w, BADGE_H);
            let (fill, color) = match segment.selected {
                true => (theme::ACCENT_FILL, [1.0; 4]),
                false => (theme::RAISED, theme::DIM),
            };
            cx.fill(badge, fill);
            cx.small(
                count,
                badge.x + 4.0,
                badge.y + (BADGE_H - GLYPH * SMALL) / 2.0,
                color,
            );
        }
        if hot && cx.clicked(rect) {
            clicked = Some(i);
        }
    }
    clicked
}

/// The views as words centred in `row`, the shown one underlined. Returns the view clicked
/// and where the words start.
pub fn view_bar(cx: &mut Cx, row: Rect, segments: &[Segment]) -> (Option<usize>, f32) {
    let widths: Vec<f32> = segments
        .iter()
        .map(|s| (cx.text_width(s.label) + 2.0 * VIEW_PAD).round())
        .collect();
    let total: f32 = widths.iter().sum();
    let start = (row.x + (row.w - total) / 2.0).floor();
    let mut x = start;
    let mut clicked = None;
    for (i, (segment, w)) in segments.iter().zip(&widths).enumerate() {
        let rect = Rect::new(x, row.y, *w, VIEW_H);
        let hot = !segment.selected && cx.hot(rect);
        if hot {
            cx.pointer();
        }
        let color = match (segment.selected, hot) {
            (true, _) | (false, true) => theme::TEXT,
            (false, false) => theme::DIM,
        };
        cx.text(
            segment.label,
            x + VIEW_PAD,
            (row.y + (VIEW_H - 2.0 - GLYPH) / 2.0).round(),
            color,
        );
        let line = Rect::new(
            x + VIEW_PAD - 4.0,
            rect.bottom() - 2.0,
            w - 2.0 * VIEW_PAD + 8.0,
            2.0,
        );
        match (segment.selected, hot) {
            (true, _) => cx.fill(line, theme::ACCENT),
            (false, true) => cx.fill(line, theme::alpha(theme::ACCENT, 0.35)),
            (false, false) => {}
        }
        if hot && cx.clicked(rect) {
            clicked = Some(i);
        }
        x += w;
    }
    (clicked, start)
}
