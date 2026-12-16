//! Texts the game keeps between runs, by name (the player's saved setups and tanks).
//!
//! Native builds keep each in a file in the user's folder for application data, web builds in
//! the browser's local storage. Where there is neither, nothing is kept.

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Where texts are kept.
#[derive(Clone, Debug, Default)]
pub struct Store(imp::Place);

impl Store {
    /// The player's own storage. (The default is to keep nothing, as in tests.)
    pub fn of_player() -> Self {
        Store(imp::Place::of_player())
    }

    #[cfg(all(test, feature = "native"))]
    pub fn in_folder(dir: &std::path::Path) -> Self {
        Store(imp::Place::in_folder(dir))
    }

    /// The text kept under `name`, if there is one.
    pub fn load(&self, name: &str) -> Result<Option<String>, String> {
        self.0.load(name)
    }

    /// Keep `text` under `name`, in place of what was there.
    pub fn save(&self, name: &str, text: &str) -> Result<(), String> {
        self.0.save(name, text)
    }

    /// The list kept under `name`; empty if there is none. What cannot be read is put aside,
    /// so that the next save does not destroy it.
    pub fn load_list<T: DeserializeOwned>(&self, name: &str) -> Result<Vec<T>, String> {
        let Some(text) = self.load(name)? else {
            return Ok(Vec::new());
        };
        ron::from_str(&text).or_else(|e| {
            let aside = format!("{name}-unreadable");
            self.save(&aside, &text)?;
            Err(format!("{e}; kept as \"{aside}\""))
        })
    }

    pub fn save_list<T: Serialize>(&self, name: &str, list: &[T]) -> Result<(), String> {
        let text = ron::ser::to_string_pretty(list, ron::ser::PrettyConfig::default());
        self.save(name, &text.map_err(|e| e.to_string())?)
    }
}

#[cfg(feature = "native")]
mod imp {
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};

    #[derive(Clone, Debug, Default)]
    pub struct Place(Option<PathBuf>);

    impl Place {
        pub fn of_player() -> Self {
            let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
            let home = || var("HOME");
            let base = if cfg!(target_os = "macos") {
                home().map(|h| h.join("Library/Application Support"))
            } else if cfg!(target_os = "windows") {
                var("APPDATA")
            } else {
                var("XDG_DATA_HOME").or_else(|| home().map(|h| h.join(".local/share")))
            };
            Place(base.map(|b| b.join("Overmatch")))
        }

        #[cfg(test)]
        pub fn in_folder(dir: &Path) -> Self {
            Place(Some(dir.to_path_buf()))
        }

        pub fn load(&self, name: &str) -> Result<Option<String>, String> {
            let Some(dir) = &self.0 else { return Ok(None) };
            match std::fs::read_to_string(file(dir, name)) {
                Ok(text) => Ok(Some(text)),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }

        pub fn save(&self, name: &str, text: &str) -> Result<(), String> {
            let Some(dir) = &self.0 else { return Ok(()) };
            // Written beside the old file and then put in its place, so that a crash
            // halfway leaves the old one whole.
            let new = dir.join(format!("{name}.new"));
            std::fs::create_dir_all(dir)
                .and_then(|()| std::fs::write(&new, text))
                .and_then(|()| std::fs::rename(&new, file(dir, name)))
                .map_err(|e| e.to_string())
        }
    }

    fn file(dir: &Path, name: &str) -> PathBuf {
        dir.join(format!("{name}.ron"))
    }
}

#[cfg(all(not(feature = "native"), target_arch = "wasm32"))]
mod imp {
    #[derive(Clone, Debug, Default)]
    pub struct Place {
        browser: bool,
    }

    /// None if the browser does not allow it (some do not in private windows).
    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    fn key(name: &str) -> String {
        format!("overmatch/{name}")
    }

    impl Place {
        pub fn of_player() -> Self {
            Place { browser: true }
        }

        pub fn load(&self, name: &str) -> Result<Option<String>, String> {
            if !self.browser {
                return Ok(None);
            }
            let storage = storage().ok_or("the browser does not allow storage")?;
            let text = storage.get_item(&key(name));
            text.map_err(|_| "the browser's storage cannot be read".into())
        }

        pub fn save(&self, name: &str, text: &str) -> Result<(), String> {
            if !self.browser {
                return Ok(());
            }
            let storage = storage().ok_or("the browser does not allow storage")?;
            let done = storage.set_item(&key(name), text);
            done.map_err(|_| "the browser's storage is full".into())
        }
    }
}

#[cfg(all(not(feature = "native"), not(target_arch = "wasm32")))]
mod imp {
    #[derive(Clone, Debug, Default)]
    pub struct Place;

    impl Place {
        pub fn of_player() -> Self {
            Place
        }
        pub fn load(&self, _: &str) -> Result<Option<String>, String> {
            Ok(None)
        }
        pub fn save(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }
}
