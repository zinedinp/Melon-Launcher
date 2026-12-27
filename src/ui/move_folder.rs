//! Moving the settings, the instances or the assets to a folder the user picks: the move
//! runs on its own thread while the window waits, then everything is read again.

use super::kit::{Cx, theme};
use super::shell::Shell;
use crate::store::relocate::{self, Part, Refused};
use crate::store::settings::Settings;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};

/// A move in flight: its part and where the thread answers.
pub(super) type Moving = (Part, Receiver<Result<(), Refused>>);

impl Shell {
    /// Moves `part` into the folder `to`, unless a move is already running.
    pub(super) fn start_move(&mut self, part: Part, to: &Path) {
        if self.moving.is_some() || to.as_os_str().is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (home, to) = (self.home.clone(), to.to_path_buf());
        let spawned = std::thread::Builder::new()
            .name("move-folder".to_owned())
            .spawn(move || {
                let _ = tx.send(relocate::relocate(&home, part, &to));
            });
        match spawned {
            Ok(_) => self.moving = Some((part, rx)),
            Err(e) => self.notify(format!("move-folder: {e}")),
        }
    }

    /// Takes a finished move's answer: reads what moved again and says how it went.
    pub(super) fn poll_move(&mut self, cx: &Cx) {
        let Some((part, rx)) = &self.moving else {
            return;
        };
        let part = *part;
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(Refused::Io("move-folder".into())),
        };
        self.moving = None;
        let text = match answer {
            Ok(()) => {
                self.settings = Settings::load(&self.home);
                self.reload_accounts();
                let assets = self.settings.assets_dir(&self.home);
                self.settings_menu.show_assets_path(&assets);
                self.reload();
                let dir = part.dir(&self.home, &self.settings);
                cx.tf("move.done", &[&dir.display().to_string()])
            }
            Err(Refused::Same) => cx.t("move.same").to_owned(),
            Err(Refused::Inside) => cx.t("move.inside").to_owned(),
            Err(Refused::NotEmpty) => cx.t("move.not_empty").to_owned(),
            Err(Refused::Taken(name)) => cx.tf("move.taken", &[&name]),
            Err(Refused::Io(error)) => cx.tf("move.failed", &[&error]),
        };
        self.notify(text);
    }

    /// Dims the window while a move runs.
    pub(super) fn move_shade(&self, cx: &mut Cx) {
        if self.moving.is_none() {
            return;
        }
        cx.shade();
        let all = super::kit::Rect::new(0.0, 0.0, cx.width(), cx.height());
        cx.centered(cx.t("move.running"), all, theme::TEXT);
    }
}
