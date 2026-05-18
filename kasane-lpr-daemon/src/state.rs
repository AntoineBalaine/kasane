//! In-memory state and pure operations on it.

use std::collections::HashMap;

use anyhow::{Result, anyhow};
use chrono::Utc;
use uuid::Uuid;

use kasane_lpr_protocol::{Side, ThreadState};

use crate::model::{CommentsFile, LocalPr, LocalPrRegistry, ReviewComment, ReviewThread};

#[derive(Debug, Default)]
pub struct DaemonState {
    pub registry: LocalPrRegistry,
    /// Loaded comments per session id.
    pub comments: HashMap<String, CommentsFile>,
}

impl DaemonState {
    pub fn active(&self) -> Option<&LocalPr> {
        let id = self.registry.active_review_id.as_ref()?;
        self.registry.reviews.iter().find(|r| &r.id == id)
    }

    pub fn create_session(
        &mut self,
        source_branch: String,
        target_branch: String,
        source_commit: Option<String>,
        target_commit: String,
    ) -> &LocalPr {
        // If a session for this branch pair already exists, refresh
        // its commit pointers to the new values and activate.
        // Re-running :lpr-start with different arguments is a "pin
        // me to these commits" gesture — silently keeping the old
        // pointers would let stale state shadow what the user
        // explicitly asked for. The new source_commit may be None
        // (working-tree mode), which is also a deliberate choice.
        if let Some(idx) = self
            .registry
            .reviews
            .iter()
            .position(|r| r.source_branch == source_branch && r.target_branch == target_branch)
        {
            self.registry.reviews[idx].source_commit = source_commit;
            self.registry.reviews[idx].target_commit = target_commit;
            self.registry.active_review_id = Some(self.registry.reviews[idx].id.clone());
            return &self.registry.reviews[idx];
        }

        let pr = LocalPr::new(source_branch, target_branch, source_commit, target_commit);
        self.registry.active_review_id = Some(pr.id.clone());
        self.registry.reviews.push(pr);
        self.registry.reviews.last().unwrap()
    }

    pub fn delete_session(&mut self, id: &str) -> Result<LocalPr> {
        let idx = self
            .registry
            .reviews
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| anyhow!("no session with id {id}"))?;
        let pr = self.registry.reviews.remove(idx);
        if self.registry.active_review_id.as_deref() == Some(id) {
            self.registry.active_review_id = None;
        }
        self.comments.remove(id);
        Ok(pr)
    }

    pub fn activate(&mut self, id: &str) -> Result<()> {
        if !self.registry.reviews.iter().any(|r| r.id == id) {
            return Err(anyhow!("no session with id {id}"));
        }
        self.registry.active_review_id = Some(id.into());
        Ok(())
    }

    pub fn create_thread(
        &mut self,
        file: String,
        start_line: u32,
        end_line: u32,
        side: Side,
        body: String,
        author: String,
    ) -> Result<&ReviewThread> {
        let active = self.active().ok_or_else(|| anyhow!("no active session"))?;
        let id = active.id.clone();
        // Lift the active session info we need before borrowing
        // self.comments mutably.
        let active_meta = (
            active.source_branch.clone(),
            active.target_branch.clone(),
            active.source_commit.clone(),
            active.target_commit.clone(),
        );
        let comments = self.comments.entry(id).or_insert_with(|| CommentsFile {
            version: 1,
            source_branch: active_meta.0,
            target_branch: active_meta.1,
            source_commit: active_meta.2,
            target_commit: active_meta.3,
            threads: vec![],
        });
        let thread = ReviewThread {
            id: Uuid::new_v4().to_string(),
            file_path: file,
            start_line,
            end_line,
            side,
            state: ThreadState::Unresolved,
            comments: vec![ReviewComment {
                id: Uuid::new_v4().to_string(),
                body,
                author,
                timestamp: Utc::now(),
            }],
        };
        comments.threads.push(thread);
        Ok(comments.threads.last().unwrap())
    }

    pub fn resolve_thread(&mut self, thread_id: &str, resolved: bool) -> Result<()> {
        let session_id = self.active().ok_or_else(|| anyhow!("no active"))?.id.clone();
        let comments = self
            .comments
            .get_mut(&session_id)
            .ok_or_else(|| anyhow!("no comments for session"))?;
        let thread = comments
            .threads
            .iter_mut()
            .find(|t| t.id == thread_id)
            .ok_or_else(|| anyhow!("no thread {thread_id}"))?;
        thread.state = if resolved {
            ThreadState::Resolved
        } else {
            ThreadState::Unresolved
        };
        Ok(())
    }

    pub fn delete_thread(&mut self, thread_id: &str) -> Result<()> {
        let session_id = self.active().ok_or_else(|| anyhow!("no active"))?.id.clone();
        let comments = self
            .comments
            .get_mut(&session_id)
            .ok_or_else(|| anyhow!("no comments"))?;
        let len_before = comments.threads.len();
        comments.threads.retain(|t| t.id != thread_id);
        if comments.threads.len() == len_before {
            return Err(anyhow!("no thread {thread_id}"));
        }
        Ok(())
    }

    pub fn mark_reviewed(&mut self, file: String, reviewed: bool) -> Result<()> {
        let id = self
            .registry
            .active_review_id
            .clone()
            .ok_or_else(|| anyhow!("no active"))?;
        let pr = self
            .registry
            .reviews
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| anyhow!("no session"))?;
        if reviewed {
            if !pr.reviewed_files.contains(&file) {
                pr.reviewed_files.push(file);
            }
        } else {
            pr.reviewed_files.retain(|p| p != &file);
        }
        Ok(())
    }

    pub fn edit_thread_body(&mut self, thread_id: &str, body: String) -> Result<()> {
        let session_id = self.active().ok_or_else(|| anyhow!("no active"))?.id.clone();
        let comments = self
            .comments
            .get_mut(&session_id)
            .ok_or_else(|| anyhow!("no comments for session"))?;
        let thread = comments
            .threads
            .iter_mut()
            .find(|t| t.id == thread_id)
            .ok_or_else(|| anyhow!("no thread {thread_id}"))?;
        // Tier 1: each thread carries exactly one comment. Edits target
        // its body in place rather than appending a new comment (which
        // would be the reply-thread semantics deferred to tier 3).
        let comment = thread
            .comments
            .first_mut()
            .ok_or_else(|| anyhow!("thread {thread_id} has no comments"))?;
        comment.body = body;
        comment.timestamp = Utc::now();
        Ok(())
    }

    /// Read-only view over threads in the active session, optionally
    /// filtered by file path and/or state. Returns an empty Vec when
    /// there are no comments loaded for the active session.
    pub fn list_threads(
        &self,
        file: Option<&str>,
        state_filter: Option<ThreadState>,
    ) -> Vec<&ReviewThread> {
        let Some(session_id) = self.registry.active_review_id.as_ref() else {
            return vec![];
        };
        let Some(comments) = self.comments.get(session_id) else {
            return vec![];
        };
        comments
            .threads
            .iter()
            .filter(|t| match file {
                Some(f) => t.file_path == f,
                None => true,
            })
            .filter(|t| match state_filter {
                Some(s) => t.state == s,
                None => true,
            })
            .collect()
    }

    pub fn comment_count(&self) -> usize {
        self.comments
            .values()
            .flat_map(|c| c.threads.iter())
            .map(|t| t.comments.len())
            .sum()
    }
}
