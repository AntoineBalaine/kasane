//! On-disk persistence. registry.json + per-session comments.json.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::model::{CommentsFile, LocalPr, LocalPrRegistry};

pub struct Storage {
    root: PathBuf, // <repo-root>/.kasane/local-reviews/
}

impl Storage {
    pub fn new(repo_root: &Path) -> Self {
        Self {
            root: repo_root.join(".kasane").join("local-reviews"),
        }
    }

    fn registry_path(&self) -> PathBuf {
        self.root.join("registry.json")
    }

    fn session_dir(&self, pr: &LocalPr) -> PathBuf {
        let dir_name = format!("{}_{}", pr.source_branch, pr.target_branch).replace('/', "-");
        self.root.join(dir_name)
    }

    pub fn comments_path(&self, pr: &LocalPr) -> PathBuf {
        self.session_dir(pr).join("comments.json")
    }

    pub fn load_registry(&self) -> Result<LocalPrRegistry> {
        let path = self.registry_path();
        if !path.exists() {
            return Ok(LocalPrRegistry::default());
        }
        let text = fs::read_to_string(&path)
            .with_context(|| format!("read {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))
    }

    pub fn save_registry(&self, reg: &LocalPrRegistry) -> Result<()> {
        fs::create_dir_all(&self.root)?;
        let text = serde_json::to_string_pretty(reg)?;
        fs::write(self.registry_path(), text)?;
        Ok(())
    }

    pub fn load_comments(&self, pr: &LocalPr) -> Result<Option<CommentsFile>> {
        let path = self.comments_path(pr);
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path)?;
        Ok(Some(serde_json::from_str(&text)?))
    }

    pub fn save_comments(&self, pr: &LocalPr, comments: &CommentsFile) -> Result<()> {
        fs::create_dir_all(self.session_dir(pr))?;
        let text = serde_json::to_string_pretty(comments)?;
        fs::write(self.comments_path(pr), text)?;
        Ok(())
    }

    pub fn delete_session(&self, pr: &LocalPr) -> Result<()> {
        let dir = self.session_dir(pr);
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }
}
