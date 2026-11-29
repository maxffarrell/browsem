use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::{env, fs, path::PathBuf};

#[derive(Clone, Serialize, Deserialize)]
pub struct Visit {
    pub id: u64,
    pub title: String,
    pub url: String,
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new() -> Self {
        let root = if let Some(root) = env::var_os("BROWSEM_DATA_DIR") {
            PathBuf::from(root)
        } else if cfg!(windows) {
            env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(env::temp_dir)
                .join("Browsem")
        } else if cfg!(target_os = "macos") {
            env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(env::temp_dir)
                .join("Library/Application Support/Browsem")
        } else {
            env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
                })
                .unwrap_or_else(env::temp_dir)
                .join("browsem")
        };
        Self { root }
    }

    pub fn env_file(&self) -> PathBuf {
        self.root.join(".env")
    }

    pub fn icon(&self, site: &str) -> Option<RgbaImage> {
        image::open(self.icon_path(site))
            .ok()
            .map(|image| image.into_rgba8())
    }

    pub fn save_icon(&self, site: &str, image: &RgbaImage) {
        let path = self.icon_path(site);
        if path
            .parent()
            .is_some_and(|parent| fs::create_dir_all(parent).is_ok())
        {
            let _ = image.save(path);
        }
    }

    fn icon_path(&self, site: &str) -> PathBuf {
        let id = site.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
        self.root.join("icons").join(format!("{id:016x}.png"))
    }

    pub fn visits(&self) -> Vec<Visit> {
        fs::read(self.root.join("visits.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, visits: &[Visit]) -> anyhow::Result<()> {
        fs::create_dir_all(&self.root)?;
        let temporary = self.root.join("visits.json.tmp");
        fs::write(&temporary, serde_json::to_vec(visits)?)?;
        fs::rename(temporary, self.root.join("visits.json"))?;
        Ok(())
    }

    pub fn preview(&self, id: u64) -> Option<RgbaImage> {
        image::open(self.root.join("previews").join(format!("{id}.png")))
            .ok()
            .map(|image| image.into_rgba8())
    }

    pub fn capture(&self, id: u64, image: &RgbaImage) {
        let root = self.root.join("previews");
        if fs::create_dir_all(&root).is_ok() {
            let _ = image.save(root.join(format!("{id}.png")));
        }
    }
}
