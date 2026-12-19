//! One config file, one workspace, one model, one endpoint. No environment
//! variable can change the workspace or the endpoint.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use directories::{BaseDirs, ProjectDirs};
use serde::{Deserialize, Serialize};

use crate::{Error, Result, err};

pub const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:11434";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub workspace: PathBuf,
    pub model: String,
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
    /// Finished runs older than this are deleted. 0 keeps them.
    #[serde(default = "default_retention")]
    pub retention_days: u64,
}

fn default_endpoint() -> String {
    DEFAULT_ENDPOINT.into()
}

fn default_retention() -> u64 {
    30
}

/// Where jarvS keeps its own files. `JARVS_CONFIG_DIR` and `JARVS_DATA_DIR`
/// override them for portable installs and tests.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl Paths {
    pub fn discover() -> Result<Self> {
        let dirs = ProjectDirs::from("dev", "jarvS", "jarvs")
            .ok_or_else(|| Error("could not determine a home directory".into()))?;
        let pick = |name: &str, default: &Path| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map_or_else(|| default.to_path_buf(), PathBuf::from)
        };
        Ok(Self {
            config_dir: pick("JARVS_CONFIG_DIR", dirs.config_dir()),
            data_dir: pick("JARVS_DATA_DIR", dirs.data_local_dir()),
        })
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("jarvs.toml")
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Result<Self> {
        let file = paths.config_file();
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return err("not set up yet: run `jarvs init <folder>`");
            }
            Err(e) => return err(format!("cannot read {}: {e}", file.display())),
        };
        let config: Self = toml::from_str(&text)
            .map_err(|e| Error(format!("invalid config {}: {e}", file.display())))?;
        check_workspace(&config.workspace, paths)?;
        Ok(config)
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        fs::create_dir_all(&paths.config_dir)?;
        let text = toml::to_string_pretty(self).map_err(|e| Error(e.to_string()))?;
        fs::write(paths.config_file(), text)?;
        Ok(())
    }
}

/// The canonical form of a folder that is safe to hand to the model. Refuses
/// the filesystem root, the home directory and anything overlapping jarvS's own
/// config or state.
pub fn check_workspace(dir: &Path, paths: &Paths) -> Result<PathBuf> {
    let root = dir
        .canonicalize()
        .map_err(|e| Error(format!("workspace {}: {e}", dir.display())))?;
    if !root.is_dir() {
        return err(format!("workspace {} is not a folder", root.display()));
    }
    if root.parent().is_none() {
        return err("the filesystem root cannot be a workspace");
    }
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if let Some(base) = BaseDirs::new() {
        let home = canonical(base.home_dir());
        if home.starts_with(&root) {
            return err("the home folder (or a parent of it) cannot be a workspace");
        }
    }
    for own in [&paths.config_dir, &paths.data_dir] {
        let own = canonical(own);
        if own.starts_with(&root) || root.starts_with(&own) {
            return err("the workspace cannot overlap jarvS's own config or data folder");
        }
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::tests::temp_dir;

    #[test]
    fn refuses_root_home_and_own_state() {
        let base = temp_dir("cfg");
        let paths = Paths {
            config_dir: base.join("own/config"),
            data_dir: base.join("own/data"),
        };
        fs::create_dir_all(&paths.data_dir).unwrap();
        fs::create_dir_all(base.join("project")).unwrap();
        assert!(check_workspace(&base.join("project"), &paths).is_ok());
        assert!(check_workspace(&base.join("own"), &paths).is_err());
        assert!(check_workspace(&paths.data_dir, &paths).is_err());
        assert!(check_workspace(Path::new("/"), &paths).is_err());
        assert!(check_workspace(BaseDirs::new().unwrap().home_dir(), &paths).is_err());
        assert!(check_workspace(&base.join("missing"), &paths).is_err());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(toml::from_str::<Config>("workspace='/a'\nmodel='m'\ntypo=1").is_err());
    }
}
