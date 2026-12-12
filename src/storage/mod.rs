pub mod credentials;
pub mod db;
pub mod thumbnails;

use std::path::PathBuf;

use directories::ProjectDirs;

pub use db::{AccountMeta, CatalogCounts, CatalogDb, CatalogEntry, CatalogKind, CategoryRow};
pub use thumbnails::ThumbnailCache;

pub fn default_data_dir() -> PathBuf {
    ProjectDirs::from("io", "iptv-player", "iptv-player")
        .map(|d| d.data_local_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".iptv-player-data"))
}

pub fn default_cache_dir() -> PathBuf {
    ProjectDirs::from("io", "iptv-player", "iptv-player")
        .map(|d| d.cache_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".iptv-player-cache"))
}
