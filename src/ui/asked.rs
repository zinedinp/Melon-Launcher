//! Answers fetched off the window's thread and kept by what was asked: each key is asked once,
//! the first time it is wanted.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// What is known of one answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Known<T> {
    Asking,
    /// It could not be asked: offline, say.
    Failed,
    Got(T),
}

pub struct Asked<K, V> {
    known: HashMap<K, Known<V>>,
    answers: Vec<Receiver<(K, Known<V>)>>,
}

impl<K, V> Default for Asked<K, V> {
    fn default() -> Self {
        Self {
            known: HashMap::new(),
            answers: Vec::new(),
        }
    }
}

impl<K, V> Asked<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    /// The answer for `key`; the first time, `fetch` starts on a thread of its own.
    pub fn get(
        &mut self,
        key: K,
        fetch: impl FnOnce(&K) -> Result<V, String> + Send + 'static,
    ) -> Known<V> {
        if let Some(known) = self.known.get(&key) {
            return known.clone();
        }
        let (tx, rx) = mpsc::channel();
        let asked = key.clone();
        let spawned = std::thread::Builder::new()
            .name("asked".to_owned())
            .spawn(move || {
                let answer = match fetch(&asked) {
                    Ok(value) => Known::Got(value),
                    Err(_) => Known::Failed,
                };
                let _ = tx.send((asked, answer));
            });
        let known = match spawned {
            Ok(_) => {
                self.answers.push(rx);
                Known::Asking
            }
            Err(_) => Known::Failed,
        };
        self.known.insert(key, known.clone());
        known
    }

    /// Sets the answer for `key`, as if it had come.
    #[cfg(test)]
    pub fn answer(&mut self, key: K, value: V) {
        self.known.insert(key, Known::Got(value));
    }

    /// Takes in the answers that came.
    pub fn poll(&mut self) {
        let known = &mut self.known;
        self.answers.retain(|rx| match rx.try_recv() {
            Ok((key, answer)) => {
                known.insert(key, answer);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_asked_once_and_its_answer_kept() {
        let mut asked: Asked<u32, String> = Asked::default();
        assert_eq!(asked.get(1, |k| Ok(format!("one {k}"))), Known::Asking);
        assert_eq!(asked.get(2, |_| Err("offline".into())), Known::Asking);
        let mut waited = 0;
        while asked.get(1, |_| panic!("asked again")) == Known::Asking
            || asked.get(2, |_| panic!("asked again")) == Known::Asking
        {
            asked.poll();
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited += 1;
            assert!(waited < 5000);
        }
        assert_eq!(asked.get(1, |_| panic!()), Known::Got("one 1".into()));
        assert_eq!(asked.get(2, |_| panic!()), Known::Failed);
    }
}
