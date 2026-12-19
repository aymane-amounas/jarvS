//! A proposal is the exact bytes that would be written. Its digest is what the
//! owner approves, and applying reads nothing but the stored proposal.

use serde::{Deserialize, Serialize};

use crate::action::Edit;
use crate::workspace::{FILE_LIMIT, Workspace, components, fold};
use crate::{Error, Result, err, render, sha256_hex};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub path: String,
    /// Content being replaced; `None` creates a new file.
    pub before: Option<String>,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub summary: String,
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    Applied,
    NotApplied,
    Unknown,
}

impl Proposal {
    /// Turn the model's edits into exact before and after contents.
    pub fn build(workspace: &Workspace, summary: String, edits: Vec<Edit>) -> Result<Self> {
        let mut changes: Vec<Change> = Vec::new();
        for edit in edits {
            let path = match &edit {
                Edit::Create { path, .. } | Edit::Replace { path, .. } => {
                    components(path)?.join("/")
                }
            };
            // Two spellings that name one file on a case-insensitive disk.
            let seen = changes.iter().position(|c| fold(&c.path) == fold(&path));
            if let Some(i) = seen
                && changes[i].path != path
            {
                return err(format!("{path}: listed twice with different capitals"));
            }
            match edit {
                Edit::Create { content, .. } => {
                    if seen.is_some() || workspace.exists(&path)? {
                        return err(format!(
                            "{path}: already exists; change it with \"old\" and \"new\""
                        ));
                    }
                    changes.push(Change {
                        path,
                        before: None,
                        after: content,
                    });
                }
                Edit::Replace { old, new, .. } => {
                    let i = match seen {
                        Some(i) => i,
                        None => {
                            let current = workspace.read(&path)?;
                            changes.push(Change {
                                path: path.clone(),
                                before: Some(current.clone()),
                                after: current,
                            });
                            changes.len() - 1
                        }
                    };
                    // Overlapping matches count too: any of them could be meant.
                    let text = &changes[i].after;
                    let count = text
                        .char_indices()
                        .filter(|(at, _)| text[*at..].starts_with(&old))
                        .count();
                    if count != 1 {
                        return err(format!(
                            "{path}: \"old\" must appear exactly once, it appears {count} times"
                        ));
                    }
                    changes[i].after = changes[i].after.replacen(&old, &new, 1);
                }
            }
        }
        changes.retain(|c| c.before.as_deref() != Some(c.after.as_str()));
        if changes.is_empty() {
            return err("the proposal changes nothing");
        }
        if changes
            .iter()
            .any(|c| c.after.len() as u64 > FILE_LIMIT || c.after.contains('\0'))
        {
            return err("a proposed file is too large or not text");
        }
        Ok(Self { summary, changes })
    }

    pub fn digest(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("proposals always serialize");
        sha256_hex(&bytes)
    }

    /// Everything the owner is approving.
    pub fn render(&self) -> String {
        self.changes
            .iter()
            .map(|c| render::diff(&c.path, c.before.as_deref(), &c.after))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Fails unless every file is still as it was when proposed.
    pub fn check_fresh(&self, workspace: &Workspace) -> Result<()> {
        for change in &self.changes {
            let fresh = match &change.before {
                Some(before) => workspace.read(&change.path)? == *before,
                None => !workspace.exists(&change.path)?,
            };
            if !fresh {
                return err(format!("{}: changed since it was proposed", change.path));
            }
        }
        Ok(())
    }
}

impl Change {
    pub fn apply(&self, workspace: &Workspace) -> Result<()> {
        match &self.before {
            Some(before) => {
                workspace.replace(&self.path, &sha256_hex(before.as_bytes()), &self.after)
            }
            None => workspace.create(&self.path, &self.after),
        }
    }

    /// What is on disk now, for recovery after a crash.
    pub fn state(&self, workspace: &Workspace) -> FileState {
        let current: Result<Option<String>> = match workspace.exists(&self.path) {
            Ok(true) => workspace.read(&self.path).map(Some),
            Ok(false) => Ok(None),
            Err(e) => Err(Error(e.0)),
        };
        match current {
            Ok(Some(text)) if text == self.after => FileState::Applied,
            Ok(current) if current == self.before => FileState::NotApplied,
            _ => FileState::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::tests::temp_dir;
    use std::fs;

    fn replace(path: &str, old: &str, new: &str) -> Edit {
        Edit::Replace {
            path: path.into(),
            old: old.into(),
            new: new.into(),
        }
    }

    fn create(path: &str, content: &str) -> Edit {
        Edit::Create {
            path: path.into(),
            content: content.into(),
        }
    }

    #[test]
    fn builds_exact_contents_and_refuses_ambiguity() {
        let dir = temp_dir("prop");
        fs::write(dir.join("a"), "one two two").unwrap();
        let ws = Workspace::open(&dir).unwrap();
        let build = |edits| Proposal::build(&ws, String::new(), edits);

        let ok = build(vec![replace("a", "one", "1"), replace("./a", "1 two", "x")]).unwrap();
        assert_eq!(ok.changes.len(), 1);
        assert_eq!(ok.changes[0].after, "x two");
        assert!(build(vec![replace("a", "two", "2")]).is_err(), "twice");
        assert!(build(vec![replace("a", "three", "3")]).is_err(), "absent");
        assert!(build(vec![replace("a", "one", "one")]).is_err(), "no-op");
        fs::write(dir.join("braces"), "}\n}\n}\n").unwrap();
        assert!(
            build(vec![replace("braces", "}\n}\n", "")]).is_err(),
            "overlap"
        );
        assert!(build(vec![create("a", "x")]).is_err(), "exists");
        assert!(build(vec![create("b", "1"), create("b", "2")]).is_err());
        assert!(build(vec![create("b", "1"), create("B", "2")]).is_err());
        assert!(build(vec![create("../b", "1")]).is_err());
        assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "one two two");
    }

    #[test]
    fn digest_covers_every_byte_and_state_is_read_from_disk() {
        let dir = temp_dir("digest");
        fs::write(dir.join("a"), "old").unwrap();
        let ws = Workspace::open(&dir).unwrap();
        let p = Proposal::build(&ws, "s".into(), vec![replace("a", "old", "new")]).unwrap();
        let mut other = p.clone();
        other.changes[0].after.push(' ');
        assert_ne!(p.digest(), other.digest());
        let mut other = p.clone();
        other.changes[0].path = "b".into();
        assert_ne!(p.digest(), other.digest());

        p.check_fresh(&ws).unwrap();
        assert_eq!(p.changes[0].state(&ws), FileState::NotApplied);
        p.changes[0].apply(&ws).unwrap();
        assert_eq!(p.changes[0].state(&ws), FileState::Applied);
        assert!(p.check_fresh(&ws).is_err());
        fs::write(dir.join("a"), "third").unwrap();
        assert_eq!(p.changes[0].state(&ws), FileState::Unknown);
    }
}
