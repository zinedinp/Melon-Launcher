//! The faces of Microsoft accounts: their skin's head, from the skin cache shared with the client.
//! Offline profiles and accounts whose skin cannot be fetched show an initial instead.

use melon_base::auth::accounts::Account;
use melon_base::auth::skin::{self, SkinSource, cache::SkinCache};
use melon_base::gfx::{Renderer2d, TextureId};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// How long a fetched skin is used before the profile is asked for again.
const FRESH: Duration = Duration::from_hours(24);

pub struct Heads {
    textures: HashMap<String, TextureId>,
    skins: SkinCache<String>,
}

impl Heads {
    pub fn new(launcher_dir: &Path) -> Self {
        // Heads were kept flat before the cache held whole skins.
        let _ = std::fs::remove_dir_all(launcher_dir.join("cache").join("heads"));
        Self {
            textures: HashMap::new(),
            skins: SkinCache::new(skin::cache::dir(launcher_dir), FRESH),
        }
    }

    /// The face of the account with this key, once it is loaded.
    pub fn get(&self, key: &str) -> Option<TextureId> {
        self.textures.get(key).copied()
    }

    /// Takes in the faces that arrived and asks for those still missing.
    pub fn update(&mut self, accounts: &[Account], renderer: &mut Renderer2d) {
        let Self { textures, skins } = self;
        skins.poll(|key, skin| {
            let head = skin.and_then(|skin| skin::head_from_skin(&skin.image));
            if let Some(texture) = head.and_then(|head| renderer.load_texture(&head).ok())
                && let Some(old) = textures.insert(key.clone(), texture)
            {
                renderer.free_texture(old);
            }
        });
        for account in accounts {
            let source = match account {
                Account::Microsoft(_) => SkinSource::mojang(),
                Account::Alternative(stored) => SkinSource::of(&stored.provider),
                Account::Offline { .. } => continue,
            };
            let key = account.key();
            if !skins.contains(&key) {
                skins.request(key, &source, &account.uuid());
            }
        }
    }
}
