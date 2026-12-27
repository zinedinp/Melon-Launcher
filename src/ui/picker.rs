//! Native file dialogs on their own thread, so the window keeps drawing and answering while
//! one is open.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

/// What a dialog's answer is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A picture for the instance with this id.
    InstanceIcon(String),
    /// A Java runtime for the instance with this id.
    InstanceJava(String),
    /// The Java runtime every instance uses by default.
    DefaultJava,
    /// The client jar assets are extracted from.
    AssetsJar,
    /// The folder assets are extracted into.
    AssetsFolder,
    /// The folder this part of the data folder moves into.
    MoveFolder(crate::store::relocate::Part),
}

/// The one dialog that may be open.
#[derive(Default)]
pub struct Picker {
    open: Option<(Pick, Receiver<Option<PathBuf>>)>,
}

impl Picker {
    /// A dialog is open.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Asks for a file ending in `extension`, unless a dialog is already open.
    pub fn file(&mut self, pick: Pick, title: &str, extension: &str) {
        let (title, extension) = (title.to_owned(), extension.to_owned());
        self.start(pick, move || {
            melon_base::platform::pick_file(&title, &extension)
        });
    }

    /// Asks for a folder, unless a dialog is already open.
    pub fn folder(&mut self, pick: Pick, title: &str) {
        let title = title.to_owned();
        self.start(pick, move || melon_base::platform::pick_folder(&title));
    }

    fn start(&mut self, pick: Pick, ask: impl FnOnce() -> Option<PathBuf> + Send + 'static) {
        if self.open.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(ask());
        });
        self.open = Some((pick, rx));
    }

    /// What was picked, once the dialog closed with a pick.
    pub fn poll(&mut self) -> Option<(Pick, PathBuf)> {
        let (_, rx) = self.open.as_ref()?;
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        let (pick, _) = self.open.take()?;
        match &answer {
            Some(path) => melon_base::info!("file dialog: {pick:?} picked {}", path.display()),
            None => melon_base::info!("file dialog: {pick:?} closed without a pick"),
        }
        answer.map(|path| (pick, path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_dialog_at_a_time_and_its_answer_once() {
        let mut picker = Picker::default();
        picker.start(Pick::AssetsJar, || Some(PathBuf::from("a.jar")));
        picker.start(Pick::DefaultJava, || Some(PathBuf::from("java")));
        let mut answer = None;
        for _ in 0..200 {
            answer = picker.poll();
            if answer.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(answer, Some((Pick::AssetsJar, PathBuf::from("a.jar"))));
        assert!(!picker.is_open());
        assert_eq!(picker.poll(), None);
    }

    #[test]
    fn a_cancelled_dialog_closes_without_an_answer() {
        let mut picker = Picker::default();
        picker.start(Pick::AssetsFolder, || None);
        for _ in 0..200 {
            if picker.poll().is_none() && !picker.is_open() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the dialog never closed");
    }
}
