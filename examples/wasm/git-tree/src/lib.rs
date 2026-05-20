//! git-tree wasm plugin.
//!
//! Queries the kasane-git-daemon for `ls-tree` of the configured
//! revision and renders the result into the `*git-tree*` scratch
//! buffer. Driven by the kakrc which bumps `kasane_git_tree_refresh`
//! to trigger a re-query.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

#[cfg(target_arch = "wasm32")]
mod plugin {
    use crate::plugin::host_state::QueryDaemonError;
    use kasane_git_protocol::{
        DaemonResponse, HostRequest, LsTreeEntry, decode_payload, encode_payload,
    };

    /// Format ls-tree entries as the contents of the *git-tree* buffer.
    fn format_buffer(entries: &[LsTreeEntry]) -> String {
        let mut out = String::new();
        if entries.is_empty() {
            out.push_str("(no entries)\n");
        } else {
            for e in entries {
                out.push_str(&format!("{} {} {}\t{}\n", e.mode, e.kind, &e.sha[..12], e.path));
            }
        }
        out.push_str(&format!("\n-- {} entries --\n", entries.len()));
        out
    }

    fn build_render_command(text: &str) -> String {
        let mut args = String::new();
        for line in text.lines() {
            args.push('\'');
            args.push_str(line);
            args.push_str("' ");
        }
        format!(
            "nop %sh{{ printf '%s\\n' {args}> /tmp/git-tree-text }}; git-tree--render-from-file",
            args = args,
        )
    }

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            #[bind(
                host_state::get_ui_option("kasane_git_tree_refresh").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            refresh_token: String = String::new(),

            #[bind(
                host_state::get_ui_option("kasane_git_tree_revision").unwrap_or_else(|| "HEAD".to_string()),
                on: dirty::OPTIONS
            )]
            revision: String = String::from("HEAD"),

            #[bind(
                host_state::get_ui_option("kasane_git_tree_subpath").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            subpath: String = String::new(),

            entries: Vec<LsTreeEntry> = Vec::new(),
            last_seen_refresh: String = String::new(),
        },

        on_state_changed_effects(flags) {
            let _ = flags;
            if state.refresh_token.is_empty() || state.refresh_token == state.last_seen_refresh {
                return KakouneSideEffects {
                    redraw: 0,
                    commands: vec![],
                    scroll_plans: vec![],
                };
            }
            state.last_seen_refresh = state.refresh_token.clone();

            let request = HostRequest::LsTree {
                revision: state.revision.clone(),
                path: state.subpath.clone(),
            };
            let request_bytes = match encode_payload(&request) {
                Ok(b) => b,
                Err(_) => {
                    return KakouneSideEffects {
                        redraw: 0,
                        commands: vec![KakouneSideCommand::EvalCommand(
                            "echo -markup '{Error}git-tree: encode failed'".to_string(),
                        )],
                        scroll_plans: vec![],
                    };
                }
            };
            let response_bytes = match host_state::query_daemon("git", &request_bytes) {
                Ok(b) => b,
                Err(e) => {
                    let msg = match e {
                        QueryDaemonError::DaemonNotFound => "daemon-not-found".to_string(),
                        QueryDaemonError::DaemonDisconnected(m) => format!("disconnected: {m}"),
                        QueryDaemonError::DaemonError(m) => format!("daemon-error: {m}"),
                    };
                    return KakouneSideEffects {
                        redraw: 0,
                        commands: vec![KakouneSideCommand::EvalCommand(format!(
                            "echo -markup '{{Error}}git-tree: {msg}'"
                        ))],
                        scroll_plans: vec![],
                    };
                }
            };
            let response: DaemonResponse = match decode_payload(&response_bytes) {
                Ok(r) => r,
                Err(_) => {
                    return KakouneSideEffects {
                        redraw: 0,
                        commands: vec![KakouneSideCommand::EvalCommand(
                            "echo -markup '{Error}git-tree: decode failed'".to_string(),
                        )],
                        scroll_plans: vec![],
                    };
                }
            };
            match response {
                DaemonResponse::LsTree(entries) => {
                    state.entries = entries;
                }
                DaemonResponse::Error { message } => {
                    return KakouneSideEffects {
                        redraw: 0,
                        commands: vec![KakouneSideCommand::EvalCommand(format!(
                            "echo -markup '{{Error}}git-daemon: {message}'"
                        ))],
                        scroll_plans: vec![],
                    };
                }
                _ => {
                    return KakouneSideEffects {
                        redraw: 0,
                        commands: vec![KakouneSideCommand::EvalCommand(
                            "echo -markup '{Error}git-tree: unexpected response variant'"
                                .to_string(),
                        )],
                        scroll_plans: vec![],
                    };
                }
            }

            let buffer_text = format_buffer(&state.entries);
            let cmd = build_render_command(&buffer_text);
            KakouneSideEffects {
                redraw: 0,
                commands: vec![KakouneSideCommand::EvalCommand(cmd)],
                scroll_plans: vec![],
            }
        },
    }
}
