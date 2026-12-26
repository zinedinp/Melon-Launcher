//! Finds out where plugins and shader packs put into an instance by hand come from, and records
//! it as if they had been downloaded here; for a Java instance its jars too. Melon mods tell
//! everything themselves.

use super::{Job, modrinth, pumpkin};
use crate::content::hashes::Stamp;
use crate::content::sources::{Record, Sources};
use crate::content::{Contents, Entry, Kind};
use std::collections::HashMap;
use std::path::PathBuf;

/// Records for files of the folder `dir`.
struct Found {
    dir: PathBuf,
    records: Vec<(String, Record)>,
}

#[derive(Default)]
pub struct Identify {
    /// The files asked about, as they were then.
    asked: HashMap<PathBuf, Stamp>,
    jobs: Vec<Job<Found>>,
}

impl Identify {
    /// Asks about the files of `contents` that have no record, each once.
    pub fn ask(&mut self, contents: &Contents) {
        let Some(game_dir) = &contents.game_dir else {
            return;
        };
        let plugins: Vec<(i64, Entry)> = self
            .unknown(&contents.plugins)
            .filter_map(|e| Some((e.market?, e.clone())))
            .collect();
        let packs: Vec<(String, PathBuf)> = self
            .unknown(&contents.shaders)
            .map(|e| (e.file.clone(), e.path.clone()))
            .collect();
        let jars: Vec<(String, PathBuf)> = match contents.java {
            Some(_) => self
                .unknown(&contents.mods)
                .map(|e| (e.file.clone(), e.path.clone()))
                .collect(),
            None => Vec::new(),
        };
        let jar_entries = contents
            .java
            .as_ref()
            .map_or(&[][..], |_| &contents.mods[..]);
        for entry in contents
            .plugins
            .iter()
            .chain(&contents.shaders)
            .chain(jar_entries)
        {
            if let Some(stamp) = entry.stamp {
                self.asked.insert(entry.path.clone(), stamp);
            }
        }
        if !plugins.is_empty() {
            let dir = game_dir.join(Kind::Plugins.folder());
            self.jobs.push(Job::spawn(move |_| {
                let mut records = Vec::new();
                for (id, plugin) in plugins {
                    if let Some(mut record) = pumpkin::identify(id, &plugin.name)? {
                        // The market tells its newest version, not this file's.
                        record.version = plugin.version;
                        records.push((plugin.file, record));
                    }
                }
                Ok(Found { dir, records })
            }));
        }
        if !jars.is_empty() {
            let dir = game_dir.join(Kind::Mods.folder());
            self.jobs.push(Job::spawn(move |_| {
                let records = modrinth::identify(&jars)?;
                Ok(Found { dir, records })
            }));
        }
        if !packs.is_empty() {
            let dir = game_dir.join(Kind::Shaders.folder());
            self.jobs.push(Job::spawn(move |_| {
                let records = modrinth::identify(&packs)?;
                Ok(Found { dir, records })
            }));
        }
    }

    /// The files of `entries` without a record that were not asked about as they are now.
    fn unknown<'a>(&'a self, entries: &'a [Entry]) -> impl Iterator<Item = &'a Entry> {
        entries.iter().filter(|e| {
            e.source.is_none() && e.stamp.is_some() && self.asked.get(&e.path) != e.stamp.as_ref()
        })
    }

    /// Asks about every file again.
    pub fn forget(&mut self) {
        self.asked.clear();
    }

    /// Records what came back; true when there is something new to read.
    pub fn poll(&mut self) -> bool {
        let mut new = false;
        self.jobs.retain(|job| {
            let Some(done) = job.poll() else {
                return true;
            };
            match done {
                Ok(found) if found.records.is_empty() => {}
                Ok(found) => match keep(found) {
                    Ok(()) => new = true,
                    Err(error) => eprintln!("content records: {error}"),
                },
                Err(error) => eprintln!("content lookup: {error}"),
            }
            false
        });
        new
    }
}

/// Saves `found`, except for files that got a record in the meantime.
fn keep(found: Found) -> std::io::Result<()> {
    let mut sources = Sources::load(&found.dir);
    for (file, record) in found.records {
        sources.files.entry(file).or_insert(record);
    }
    sources.save(&found.dir)
}
