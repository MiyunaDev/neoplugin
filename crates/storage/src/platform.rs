//! Cross-platform storage directory resolution adapter (ADR-010 Section 14).

use std::path::PathBuf;

/// Abstracts platform-specific directory resolution for UEE storage backends.
pub trait PlatformStorageAdapter: Send + Sync {
    fn data_dir(&self) -> PathBuf;
    fn cache_dir(&self) -> PathBuf;
    fn temp_dir(&self) -> PathBuf;
    fn config_dir(&self) -> PathBuf;
    fn database_path(&self) -> PathBuf {
        self.data_dir().join("uee.db")
    }
}

/// Default platform adapter supporting explicit root override or OS-standard directories.
#[derive(Debug, Clone)]
pub struct DefaultPlatformStorageAdapter {
    base_dir: PathBuf,
}

impl DefaultPlatformStorageAdapter {
    /// Creates an adapter rooted at an explicit `base_dir` (recommended for embedded/test/standalone).
    pub fn with_base_dir(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
        }
    }

    /// Resolves OS-appropriate default base directory for `app_name` (e.g. `"Miyuna/uee"`).
    pub fn for_platform(app_name: &str) -> Self {
        let base = if cfg!(target_os = "windows") {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(app_name)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("Library")
                .join("Application Support")
                .join(app_name)
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME")
                        .map(|h| PathBuf::from(h).join(".local").join("share"))
                })
                .unwrap_or_else(std::env::temp_dir)
                .join(app_name)
        };
        Self { base_dir: base }
    }
}

impl PlatformStorageAdapter for DefaultPlatformStorageAdapter {
    fn data_dir(&self) -> PathBuf {
        self.base_dir.join("data")
    }

    fn cache_dir(&self) -> PathBuf {
        self.base_dir.join("cache")
    }

    fn temp_dir(&self) -> PathBuf {
        self.base_dir.join("temp")
    }

    fn config_dir(&self) -> PathBuf {
        self.base_dir.join("config")
    }
}
