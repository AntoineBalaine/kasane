//! Socket loop. Accepts connections, reads one JSON request per line,
//! writes one JSON response per line.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Mutex;

use kasane_lpr_protocol::{Request, Response, decode_request, encode_response};

use crate::git::Git;
use crate::state::DaemonState;
use crate::storage::Storage;

use std::collections::HashMap;
use kasane_lpr_protocol::Hunk;

/// Cache key for parsed diffs. Per (target_commit, source_commit, path).
/// The commits are session-stored and don't change mid-session, so a
/// (file, session) lookup runs `git diff` at most once.
type DiffCacheKey = (String, String, String);

pub struct DaemonContext {
    pub state: Mutex<DaemonState>,
    pub storage: Storage,
    pub git: Git,
    pub diff_cache: Mutex<HashMap<DiffCacheKey, Vec<Hunk>>>,
}

/// Load comments.json for the currently-active session into state.comments
/// if not already loaded. No-op when there is no active session or no
/// on-disk comments file. Errors propagate so the caller can surface them.
fn load_active_comments(ctx: &DaemonContext, state: &mut DaemonState) -> Result<()> {
    let Some(pr) = state.active().cloned() else {
        return Ok(());
    };
    if state.comments.contains_key(&pr.id) {
        return Ok(());
    }
    if let Some(c) = ctx.storage.load_comments(&pr)? {
        state.comments.insert(pr.id, c);
    }
    Ok(())
}

fn save_active_comments(ctx: &DaemonContext, state: &DaemonState) -> Result<()> {
    let Some(pr) = state.active() else {
        return Ok(());
    };
    if let Some(c) = state.comments.get(&pr.id) {
        ctx.storage.save_comments(pr, c)?;
    }
    Ok(())
}

pub async fn run_server(socket_path: PathBuf, repo: PathBuf) -> Result<()> {
    if socket_path.exists() {
        std::fs::remove_file(&socket_path)?;
    }
    let listener = UnixListener::bind(&socket_path)?;
    let storage = Storage::new(&repo);
    let mut state = DaemonState::default();
    state.registry = storage.load_registry().unwrap_or_default();
    let ctx = Arc::new(DaemonContext {
        state: Mutex::new(state),
        storage,
        git: Git::new(repo),
        diff_cache: Mutex::new(HashMap::new()),
    });
    loop {
        let (stream, _) = listener.accept().await?;
        let ctx = Arc::clone(&ctx);
        tokio::spawn(async move {
            if let Err(e) = handle_client(stream, ctx).await {
                eprintln!("client error: {e}");
            }
        });
    }
}

async fn handle_client(stream: UnixStream, ctx: Arc<DaemonContext>) -> Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Some(line) = lines.next_line().await? {
        let resp = match decode_request(&line) {
            Ok(req) => dispatch(req, Arc::clone(&ctx)).await,
            Err(e) => Response::Error {
                message: format!("decode: {e}"),
            },
        };
        let mut text = encode_response(&resp).unwrap_or_else(|e| {
            // Last-ditch fallback if even the response fails to serialize.
            format!(r#"{{"kind":"error","message":"encode failed: {e}"}}"#)
        });
        text.push('\n');
        write.write_all(text.as_bytes()).await?;
    }
    Ok(())
}

/// Dispatch one request to the appropriate handler. Each variant locks
/// state, optionally does git or storage IO, mutates state, returns a
/// Response. Variants not yet implemented return Error — they get
/// filled in incrementally as the kakrc and renderer steps need them.
async fn dispatch(req: Request, ctx: Arc<DaemonContext>) -> Response {
    match req {
        Request::SessionStart { base, compare } => {
            let mut state = ctx.state.lock().await;
            let target_commit = match ctx.git.rev_parse(&base) {
                Ok(h) => h,
                Err(e) => return Response::Error { message: e.to_string() },
            };
            // Two modes:
            //   - Some(compare): pin the right side to compare's commit.
            //     source_branch = compare, source_commit = rev_parse(compare).
            //   - None: working-tree mode. source_branch = current branch,
            //     source_commit = None. Diff updates live on every save.
            let (source_branch, source_commit) = match compare {
                Some(c) => {
                    let commit = match ctx.git.rev_parse(&c) {
                        Ok(h) => h,
                        Err(e) => return Response::Error { message: e.to_string() },
                    };
                    (c, Some(commit))
                }
                None => {
                    let branch = match ctx.git.current_branch() {
                        Ok(b) if b != "HEAD" => b,
                        Ok(_) => return Response::Error {
                            message: "working-tree mode requires a named branch (detached HEAD)".into(),
                        },
                        Err(e) => return Response::Error { message: e.to_string() },
                    };
                    (branch, None)
                }
            };
            let id = state
                .create_session(source_branch, base.clone(), source_commit, target_commit)
                .id
                .clone();
            if let Err(e) = ctx.storage.save_registry(&state.registry) {
                return Response::Error { message: e.to_string() };
            }
            // Load any existing comments for this session so resumed
            // reviews show their prior threads without a separate RPC.
            if let Err(e) = load_active_comments(&ctx, &mut state) {
                return Response::Error { message: e.to_string() };
            }
            Response::Data {
                json: serde_json::json!({ "id": id }),
            }
        }

        Request::SessionList => {
            let state = ctx.state.lock().await;
            Response::Data {
                json: serde_json::to_value(&state.registry.reviews).unwrap_or(serde_json::Value::Null),
            }
        }

        Request::SessionInfo => {
            let state = ctx.state.lock().await;
            match state.active() {
                Some(pr) => Response::Data {
                    json: serde_json::to_value(pr).unwrap_or(serde_json::Value::Null),
                },
                None => Response::Data { json: serde_json::Value::Null },
            }
        }

        Request::SessionActivate { id } => {
            let mut state = ctx.state.lock().await;
            if let Err(e) = state.activate(&id) {
                return Response::Error { message: e.to_string() };
            }
            if let Err(e) = ctx.storage.save_registry(&state.registry) {
                return Response::Error { message: e.to_string() };
            }
            if let Err(e) = load_active_comments(&ctx, &mut state) {
                return Response::Error { message: e.to_string() };
            }
            Response::Ok
        }

        Request::SessionDelete { id } => {
            let mut state = ctx.state.lock().await;
            match state.delete_session(&id) {
                Ok(pr) => {
                    if let Err(e) = ctx.storage.delete_session(&pr) {
                        return Response::Error { message: e.to_string() };
                    }
                    if let Err(e) = ctx.storage.save_registry(&state.registry) {
                        return Response::Error { message: e.to_string() };
                    }
                    Response::Ok
                }
                Err(e) => Response::Error { message: e.to_string() },
            }
        }

        Request::FileList => {
            let state = ctx.state.lock().await;
            let Some(pr) = state.active() else {
                return Response::Error { message: "no active session".into() };
            };
            let changes = match ctx
                .git
                .diff_name_status(&pr.target_commit, pr.source_commit.as_deref())
            {
                Ok(c) => c,
                Err(e) => return Response::Error { message: e.to_string() },
            };
            let reviewed: std::collections::HashSet<&str> =
                pr.reviewed_files.iter().map(String::as_str).collect();
            let items: Vec<serde_json::Value> = changes
                .iter()
                .map(|c| {
                    serde_json::json!({
                        "path": c.path,
                        "status": c.status,
                        "old_path": c.old_path,
                        "reviewed": reviewed.contains(c.path.as_str()),
                    })
                })
                .collect();
            Response::Data { json: serde_json::Value::Array(items) }
        }

        Request::FileMarkReviewed { path, reviewed } => {
            let mut state = ctx.state.lock().await;
            if let Err(e) = state.mark_reviewed(path, reviewed) {
                return Response::Error { message: e.to_string() };
            }
            match ctx.storage.save_registry(&state.registry) {
                Ok(()) => Response::Ok,
                Err(e) => Response::Error { message: e.to_string() },
            }
        }

        Request::DiffForFile { path } => {
            // Snapshot the active session's commits up front so we
            // can release the state lock before doing IO.
            let session_commits = {
                let state = ctx.state.lock().await;
                state.active().map(|pr| {
                    (pr.target_commit.clone(), pr.source_commit.clone())
                })
            };
            let Some((target, source)) = session_commits else {
                return Response::Error { message: "no active session".into() };
            };
            // Cache only in committed mode. Working-tree mode (source =
            // None) must re-run git on every call — the working tree
            // mutates as the user edits, and a stale cached entry
            // would mask the live state.
            let cache_key = source
                .as_ref()
                .map(|s| (target.clone(), s.clone(), path.clone()));
            if let Some(ref k) = cache_key {
                let cache = ctx.diff_cache.lock().await;
                if let Some(hunks) = cache.get(k) {
                    return Response::Data {
                        json: serde_json::to_value(hunks)
                            .unwrap_or(serde_json::Value::Null),
                    };
                }
            }
            let raw = match ctx
                .git
                .diff_unified_zero(&target, source.as_deref(), &path)
            {
                Ok(s) => s,
                Err(e) => return Response::Error { message: e.to_string() },
            };
            let hunks = crate::diff::parse_unified_diff(&raw);
            if let Some(k) = cache_key {
                ctx.diff_cache.lock().await.insert(k, hunks.clone());
            }
            Response::Data {
                json: serde_json::to_value(&hunks).unwrap_or(serde_json::Value::Null),
            }
        }

        Request::SessionStats => {
            // Snapshot session metadata before doing any IO so the
            // state lock doesn't span the per-file git calls.
            let session_meta = {
                let state = ctx.state.lock().await;
                state.active().map(|pr| {
                    (
                        pr.id.clone(),
                        pr.source_branch.clone(),
                        pr.target_branch.clone(),
                        pr.target_commit.clone(),
                        pr.source_commit.clone(),
                    )
                })
            };
            let Some((id, source_branch, target_branch, target_commit, source_commit)) =
                session_meta
            else {
                return Response::Error { message: "no active session".into() };
            };
            let changes = match ctx
                .git
                .diff_name_status(&target_commit, source_commit.as_deref())
            {
                Ok(c) => c,
                Err(e) => return Response::Error { message: e.to_string() },
            };
            let mut per_file: Vec<serde_json::Value> = Vec::with_capacity(changes.len());
            let mut total_added: u32 = 0;
            let mut total_removed: u32 = 0;
            for fc in &changes {
                // Same cache strategy as DiffForFile: cache only when
                // pinned to a commit. Working-tree mode re-runs git
                // every time so the stats reflect the live tree.
                let cache_key = source_commit
                    .as_ref()
                    .map(|s| (target_commit.clone(), s.clone(), fc.path.clone()));
                let hunks: Vec<Hunk> = match cache_key.as_ref() {
                    Some(k) => match ctx.diff_cache.lock().await.get(k).cloned() {
                        Some(h) => h,
                        None => {
                            let raw = ctx
                                .git
                                .diff_unified_zero(&target_commit, source_commit.as_deref(), &fc.path)
                                .unwrap_or_default();
                            crate::diff::parse_unified_diff(&raw)
                        }
                    },
                    None => {
                        let raw = ctx
                            .git
                            .diff_unified_zero(&target_commit, source_commit.as_deref(), &fc.path)
                            .unwrap_or_default();
                        crate::diff::parse_unified_diff(&raw)
                    }
                };
                if let Some(k) = cache_key {
                    if !hunks.is_empty() {
                        ctx.diff_cache.lock().await.insert(k, hunks.clone());
                    }
                }
                let added: u32 = hunks.iter().map(|h| h.added.len() as u32).sum();
                let removed: u32 = hunks.iter().map(|h| h.removed.len() as u32).sum();
                total_added += added;
                total_removed += removed;
                per_file.push(serde_json::json!({
                    "path": fc.path,
                    "status": fc.status,
                    "added": added,
                    "removed": removed,
                }));
            }
            // Thread counts from the active session's loaded comments.
            let (threads_unresolved, threads_resolved) = {
                let state = ctx.state.lock().await;
                match state.comments.get(&id) {
                    Some(c) => {
                        let mut u = 0u32;
                        let mut r = 0u32;
                        for t in &c.threads {
                            match t.state {
                                kasane_lpr_protocol::ThreadState::Unresolved => u += 1,
                                kasane_lpr_protocol::ThreadState::Resolved => r += 1,
                            }
                        }
                        (u, r)
                    }
                    None => (0, 0),
                }
            };
            Response::Data {
                json: serde_json::json!({
                    "session_id": id,
                    "source_branch": source_branch,
                    "target_branch": target_branch,
                    "files_changed": per_file.len(),
                    "total_added": total_added,
                    "total_removed": total_removed,
                    "threads_unresolved": threads_unresolved,
                    "threads_resolved": threads_resolved,
                    "files": per_file,
                }),
            }
        }

        Request::BaseFileContent { path } => {
            let state = ctx.state.lock().await;
            let Some(pr) = state.active() else {
                return Response::Error { message: "no active session".into() };
            };
            match ctx.git.show_file(&pr.target_commit, &path) {
                Ok(content) => Response::Data {
                    json: serde_json::Value::String(content),
                },
                Err(e) => Response::Error { message: e.to_string() },
            }
        }

        Request::ThreadCreate {
            file,
            start_line,
            end_line,
            side,
            body,
        } => {
            let mut state = ctx.state.lock().await;
            let author = std::env::var("USER").unwrap_or_else(|_| "anonymous".into());
            let id = match state.create_thread(file, start_line, end_line, side, body, author) {
                Ok(t) => t.id.clone(),
                Err(e) => return Response::Error { message: e.to_string() },
            };
            if let Err(e) = save_active_comments(&ctx, &state) {
                return Response::Error { message: e.to_string() };
            }
            Response::Data {
                json: serde_json::json!({ "id": id }),
            }
        }

        Request::ThreadEdit { thread_id, body } => {
            let mut state = ctx.state.lock().await;
            if let Err(e) = state.edit_thread_body(&thread_id, body) {
                return Response::Error { message: e.to_string() };
            }
            match save_active_comments(&ctx, &state) {
                Ok(()) => Response::Ok,
                Err(e) => Response::Error { message: e.to_string() },
            }
        }

        Request::ThreadResolve { thread_id, resolved } => {
            let mut state = ctx.state.lock().await;
            if let Err(e) = state.resolve_thread(&thread_id, resolved) {
                return Response::Error { message: e.to_string() };
            }
            match save_active_comments(&ctx, &state) {
                Ok(()) => Response::Ok,
                Err(e) => Response::Error { message: e.to_string() },
            }
        }

        Request::ThreadDelete { thread_id } => {
            let mut state = ctx.state.lock().await;
            if let Err(e) = state.delete_thread(&thread_id) {
                return Response::Error { message: e.to_string() };
            }
            match save_active_comments(&ctx, &state) {
                Ok(()) => Response::Ok,
                Err(e) => Response::Error { message: e.to_string() },
            }
        }

        Request::ThreadList { file, state: state_filter } => {
            let state = ctx.state.lock().await;
            let threads = state.list_threads(file.as_deref(), state_filter);
            Response::Data {
                json: serde_json::to_value(&threads).unwrap_or(serde_json::Value::Null),
            }
        }

        Request::ExportMarkdown { scope } => {
            let state = ctx.state.lock().await;
            let Some(pr) = state.active() else {
                return Response::Error { message: "no active session".into() };
            };
            let Some(comments) = state.comments.get(&pr.id) else {
                return Response::Error {
                    message: "no comments loaded for active session".into(),
                };
            };
            match crate::markdown::format_session(comments, &scope) {
                Some(md) => Response::Data {
                    json: serde_json::Value::String(md),
                },
                None => Response::Error {
                    message: "no matching thread for the requested scope".into(),
                },
            }
        }

        Request::ExportJson { scope } => {
            let state = ctx.state.lock().await;
            let Some(pr) = state.active() else {
                return Response::Error { message: "no active session".into() };
            };
            let Some(comments) = state.comments.get(&pr.id) else {
                return Response::Error {
                    message: "no comments loaded for active session".into(),
                };
            };
            let filtered: Vec<&crate::model::ReviewThread> = match &scope {
                kasane_lpr_protocol::ExportScope::Session => comments.threads.iter().collect(),
                kasane_lpr_protocol::ExportScope::File { path } => comments
                    .threads
                    .iter()
                    .filter(|t| &t.file_path == path)
                    .collect(),
                kasane_lpr_protocol::ExportScope::Thread { thread_id } => match comments
                    .threads
                    .iter()
                    .find(|t| &t.id == thread_id)
                {
                    Some(t) => vec![t],
                    None => return Response::Error {
                        message: "no matching thread for the requested scope".into(),
                    },
                },
            };
            // Wrap in the same envelope shape as the on-disk comments.json
            // so consumers can round-trip the export back through the
            // storage layer if they want.
            let payload = serde_json::json!({
                "version": comments.version,
                "sourceBranch": comments.source_branch,
                "targetBranch": comments.target_branch,
                "sourceCommit": comments.source_commit,
                "targetCommit": comments.target_commit,
                "threads": filtered,
            });
            Response::Data { json: payload }
        }
    }
}
