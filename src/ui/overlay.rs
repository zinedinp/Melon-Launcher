//! The popups over the window: work in progress, mods that do not fit together, and a game
//! that ended with an error.

use super::kit::theme;
use super::kit::{BUTTON_H, Btn, Cx, GAP, LINE, Rect, SMALL};
use melon_base::diagnose::{self, Diagnosis, Environment};
use std::path::PathBuf;

const PANEL_W: f32 = 340.0;
const PAD: f32 = 10.0;
/// Log lines a progress popup keeps.
const KEPT: usize = 10;
/// How many of the game's last lines a crash popup quotes.
pub const TAIL_LINES: usize = 12;

/// A panel centred in the window, over a dimmed background.
fn panel(cx: &mut Cx, height: f32) -> Rect {
    cx.shade();
    let width = PANEL_W.min(cx.width() - 16.0);
    let rect = Rect::new(
        ((cx.width() - width) / 2.0).round(),
        ((cx.height() - height) / 2.0).round(),
        width,
        height,
    );
    cx.frame(rect, theme::PANEL, theme::FAINT);
    rect
}

/// Shown while something is downloaded or prepared: its last lines, a bar, and the error.
pub struct Progress {
    title: String,
    working: String,
    failed: String,
    lines: Vec<String>,
    /// Bytes done and in all, while a download reports them.
    bytes: Option<(u64, u64)>,
    error: Option<String>,
    /// What the error means and what to try, when it is a known one.
    diagnosis: Option<Diagnosis>,
}

impl Progress {
    pub fn new(title: &str, working: &str, failed: &str) -> Self {
        Self {
            title: title.to_owned(),
            working: working.to_owned(),
            failed: failed.to_owned(),
            lines: Vec::new(),
            bytes: None,
            error: None,
            diagnosis: None,
        }
    }

    pub fn push(&mut self, line: &str) {
        self.lines.push(line.to_owned());
        if self.lines.len() > KEPT {
            self.lines.remove(0);
        }
    }

    pub fn set_bytes(&mut self, bytes: (u64, u64)) {
        self.bytes = Some(bytes);
    }

    pub fn fail(&mut self, error: String) {
        self.diagnosis = diagnose::diagnose_text(&error, Environment::current());
        self.error = Some(error);
    }

    pub fn failed(&self) -> bool {
        self.error.is_some()
    }

    /// Draws the popup. True when its Close button was pressed.
    ///
    /// Long lines, URLs most of all, spill onto new rows. It grows with the error and shrinks
    /// to the window: the log gives up its oldest rows first, then the error is cut. Nothing
    /// is drawn outside it; Copy takes the whole text.
    pub fn frame(&self, cx: &mut Cx) -> bool {
        let w = PANEL_W.min(cx.width() - 16.0) - PAD * 2.0;
        let log: Vec<String> = self
            .lines
            .iter()
            .flat_map(|line| cx.ui.wrap_path(line, w / SMALL))
            .collect();
        // The advice first: when the room runs out, the raw error is cut before it.
        let advice = self
            .diagnosis
            .as_ref()
            .map(|d| d.text(cx.tr.language()).lines())
            .unwrap_or_default();
        let error_lines: Vec<String> = advice
            .iter()
            .chain(&self.error)
            .flat_map(|e| cx.ui.wrap(e, w / SMALL))
            .collect();
        let error_step = LINE * SMALL;
        let foot = |error_rows: usize| match self.error {
            Some(_) => LINE + 2.0 + error_rows as f32 * error_step + GAP + BUTTON_H,
            None => LINE + 10.0,
        };
        let room = (cx.height() - 16.0).max(80.0) - (PAD * 2.0 + LINE + GAP + GAP);
        let (mut log_rows, mut error_rows) = (KEPT, error_lines.len().max(1));
        while log_rows > 2 && log_rows as f32 * LINE + foot(error_rows) > room {
            log_rows -= 1;
        }
        while error_rows > 1 && log_rows as f32 * LINE + foot(error_rows) > room {
            error_rows -= 1;
        }
        let rect = panel(
            cx,
            PAD * 2.0 + LINE + GAP + log_rows as f32 * LINE + GAP + foot(error_rows),
        );
        let x = rect.x + PAD;
        let mut y = rect.y + PAD;
        cx.clip(rect);
        cx.label(&self.title, x, y, w, theme::TEXT);
        y += LINE + GAP;
        let shown = &log[log.len().saturating_sub(log_rows)..];
        for (i, line) in shown.iter().enumerate() {
            cx.small(line, x, y + i as f32 * LINE, theme::DIM);
        }
        y += log_rows as f32 * LINE + GAP;
        let Some(error) = &self.error else {
            cx.small_label(&self.working, x, y, w, theme::DIM);
            let bar = Rect::new(x, y + LINE, w, 5.0);
            cx.fill(bar, theme::FIELD);
            if let Some((done, total)) = self.bytes {
                let fraction = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                cx.fill(
                    Rect::new(bar.x, bar.y, (bar.w * fraction).round(), bar.h),
                    theme::ACCENT_FILL,
                );
            }
            cx.unclip();
            return false;
        };
        cx.label(&self.failed, x, y, w, theme::DANGER);
        y += LINE + 2.0;
        for (i, line) in error_lines.iter().take(error_rows).enumerate() {
            if i + 1 == error_rows && error_lines.len() > error_rows {
                let rest = error_lines[i..].join(" ");
                let line = cx.fit(&rest, w / SMALL).into_owned();
                cx.small(&line, x, y + i as f32 * error_step, theme::TEXT);
            } else {
                cx.small(line, x, y + i as f32 * error_step, theme::TEXT);
            }
        }
        let [copy, close] = cx.buttons_right(
            rect.right() - PAD,
            rect.bottom() - PAD - BUTTON_H,
            w,
            90.0,
            [cx.t("common.copy"), cx.t("common.close")],
        );
        if cx.button(copy, cx.t("common.copy"), Btn::NORMAL) {
            let mut text = format!("{}\n{}\n{error}\n", self.title, self.failed);
            for line in advice.iter().chain(&self.lines) {
                text.push_str(line);
                text.push('\n');
            }
            melon_base::platform::copy_to_clipboard(&text);
        }
        let closed = cx.button(close, cx.t("common.close"), Btn::NORMAL);
        cx.unclip();
        closed
    }
}

/// How the game ended.
pub struct CrashReport {
    /// The exit code, or what stands for none (a signal).
    pub code: String,
    /// What went wrong and what to try, when its output or exit says.
    pub diagnosis: Option<Diagnosis>,
    /// The last lines it wrote.
    pub lines: Vec<String>,
    pub log: PathBuf,
}

/// What the crash popup was asked to do.
pub enum Choice {
    None,
    Close,
    OpenLog,
}

impl CrashReport {
    pub fn frame(&self, cx: &mut Cx) -> Choice {
        let width = PANEL_W.min(cx.width() - 16.0) - PAD * 2.0;
        let language = cx.tr.language();
        let painter = &*cx.ui;
        let advice: Vec<String> = self
            .diagnosis
            .iter()
            .flat_map(|d| d.text(language).lines())
            .flat_map(|line| painter.wrap(&line, width / SMALL))
            .collect();
        // Each output line wrapped, its continuations marked to be indented.
        let wrapped: Vec<Vec<String>> = self
            .lines
            .iter()
            .map(|line| painter.wrap(line, (width - INDENT) / SMALL))
            .collect();
        let rows: usize = wrapped.iter().map(Vec::len).sum();
        let step = LINE * SMALL + 1.0;
        // The advice before the output; the window's height cuts the output's oldest lines
        // first, down to two, then the advice's last.
        let fixed = PAD * 2.0 + LINE + GAP + GAP + BUTTON_H;
        let fit = (((cx.height() - 16.0).max(80.0) - fixed) / step).max(3.0) as usize;
        let tail_rows = (TAIL_LINES + 4)
            .saturating_sub(advice.len())
            .max(2)
            .min(rows)
            .min(fit.saturating_sub(advice.len()).max(2));
        let advice = &advice[..advice.len().min(fit.saturating_sub(tail_rows))];
        let tail = whole_lines(&wrapped, tail_rows);
        let rect = panel(cx, fixed + (advice.len() + tail.len()) as f32 * step);
        let x = rect.x + PAD;
        let title = cx.tf("crash.title", &[&self.code]);
        cx.label(&title, x, rect.y + PAD, width, theme::DANGER);
        let top = rect.y + PAD + LINE + GAP;
        for (i, line) in advice.iter().enumerate() {
            cx.small(line, x, top + i as f32 * step, theme::TEXT);
        }
        let top = top + advice.len() as f32 * step;
        for (i, (line, continued)) in tail.iter().enumerate() {
            let color = if advice.is_empty() && i + 1 == tail.len() {
                theme::TEXT
            } else {
                theme::DIM
            };
            let indent = if *continued { INDENT } else { 0.0 };
            cx.small(line, x + indent, top + i as f32 * step, color);
        }
        let [open, ok] = cx.buttons_right(
            rect.right() - PAD,
            rect.bottom() - PAD - BUTTON_H,
            width,
            80.0,
            [cx.t("crash.open_log"), cx.t("common.ok")],
        );
        if cx.button(open, cx.t("crash.open_log"), Btn::NORMAL) {
            return Choice::OpenLog;
        }
        if cx.button(ok, cx.t("common.ok"), Btn::PRIMARY) {
            return Choice::Close;
        }
        Choice::None
    }
}

/// How far a wrapped output line's continuations are indented.
const INDENT: f32 = 8.0;

/// The last `rows` rows of `wrapped` output, in whole lines: an older line that would only
/// partly fit is left out, unless the newest alone is too long, which then keeps its end.
/// Each row says whether it continues the line above.
fn whole_lines(wrapped: &[Vec<String>], rows: usize) -> Vec<(&str, bool)> {
    let mut first = wrapped.len();
    let mut used = 0;
    while first > 0 && used + wrapped[first - 1].len() <= rows {
        first -= 1;
        used += wrapped[first].len();
    }
    if first == wrapped.len() {
        let Some(last) = wrapped.last() else {
            return Vec::new();
        };
        let skip = last.len().saturating_sub(rows);
        return last
            .iter()
            .enumerate()
            .skip(skip)
            .map(|(i, row)| (row.as_str(), i > 0))
            .collect();
    }
    wrapped[first..]
        .iter()
        .flat_map(|line| {
            line.iter()
                .enumerate()
                .map(|(i, row)| (row.as_str(), i > 0))
        })
        .collect()
}

/// Why the switched-on mods stop a start, shown before the game runs: it would refuse them too.
pub struct ModProblems {
    pub lines: Vec<String>,
}

/// What the mod problems popup was asked to do.
pub enum ProblemsChoice {
    None,
    Close,
    ShowMods,
}

impl ModProblems {
    pub fn new(tr: &crate::lang::Strings, problems: &[pumpkin_mod::Problem]) -> Self {
        use pumpkin_mod::Problem;
        let side = |side: pumpkin_mod::Side| match side {
            pumpkin_mod::Side::Client => tr.get("mod.side.client"),
            pumpkin_mod::Side::Server => tr.get("mod.side.server"),
            pumpkin_mod::Side::Both => tr.get("mod.side.both"),
        };
        let lines = problems
            .iter()
            .map(|problem| match problem {
                Problem::Duplicate { id } => tr.format("mods.problem.duplicate", &[id]),
                Problem::Missing {
                    id,
                    dependency,
                    req,
                } => tr.format("mods.problem.missing", &[id, dependency, &req.to_string()]),
                Problem::WrongVersion {
                    id,
                    dependency,
                    req,
                    found,
                } => tr.format(
                    "mods.problem.version",
                    &[id, dependency, &req.to_string(), &found.to_string()],
                ),
                Problem::WrongSide {
                    id,
                    dependency,
                    side: wanted,
                } => tr.format("mods.problem.side", &[id, dependency, side(*wanted)]),
                Problem::Incompatible {
                    id, other, found, ..
                } => tr.format(
                    "mods.problem.incompatible",
                    &[id, other, &found.to_string()],
                ),
            })
            .collect();
        Self { lines }
    }

    pub fn frame(&self, cx: &mut Cx) -> ProblemsChoice {
        let width = PANEL_W.min(cx.width() - 16.0) - PAD * 2.0;
        let intro = cx.ui.wrap(cx.t("mods.problems.intro"), width / SMALL);
        let lines: Vec<String> = self
            .lines
            .iter()
            .flat_map(|line| cx.ui.wrap(&format!("- {line}"), width / SMALL))
            .collect();
        let step = LINE * SMALL + 1.0;
        let text_h = (intro.len() + lines.len()) as f32 * step + GAP;
        let rect = panel(cx, PAD * 2.0 + LINE + GAP + text_h + GAP + BUTTON_H);
        let x = rect.x + PAD;
        cx.label(
            cx.t("mods.problems.title"),
            x,
            rect.y + PAD,
            width,
            theme::DANGER,
        );
        let mut y = rect.y + PAD + LINE + GAP;
        for line in &intro {
            cx.small(line, x, y, theme::DIM);
            y += step;
        }
        y += GAP;
        for line in &lines {
            cx.small(line, x, y, theme::TEXT);
            y += step;
        }
        let [show, ok] = cx.buttons_right(
            rect.right() - PAD,
            rect.bottom() - PAD - BUTTON_H,
            rect.w - 2.0 * PAD,
            80.0,
            [cx.t("mods.problems.show"), cx.t("common.ok")],
        );
        if cx.button(show, cx.t("mods.problems.show"), Btn::NORMAL) {
            return ProblemsChoice::ShowMods;
        }
        if cx.button(ok, cx.t("common.ok"), Btn::PRIMARY) {
            return ProblemsChoice::Close;
        }
        ProblemsChoice::None
    }
}
