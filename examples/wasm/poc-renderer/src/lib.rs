//! POC renderer plugin for the daemon-plugin architecture.
//!
//! Behaviour:
//!
//! - Observes the `kasane_poc_refresh` ui_option. Each bump triggers
//!   one query_daemon("poc", ItemsList{count:N}) call. The response
//!   is parsed and stored in plugin state.
//! - Receives `on_daemon_event("poc", "items.events", payload)` for
//!   Tick broadcasts. Updates a local counter.
//! - Emits eval-command on each refresh to fill the `*poc-items*`
//!   scratch buffer with one line per item plus a footer showing the
//!   latest tick counter. The kakrc is responsible for creating the
//!   scratch buffer up-front via :poc-start.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

#[cfg(target_arch = "wasm32")]
mod plugin {
    use crate::plugin::host_state::QueryDaemonError;
    use kasane_poc_protocol::{DaemonEvent, DaemonResponse, HostRequest, decode_payload, encode_payload};

    /// Format the item list (and latest tick counter) as the contents
    /// of the `*poc-items*` buffer.
    fn format_buffer(items: &[kasane_poc_protocol::Item], last_tick: u32) -> String {
        let mut out = String::new();
        if items.is_empty() {
            out.push_str("(no items)\n");
        } else {
            for item in items {
                out.push_str(&format!(
                    "[{}] {} line={} payload-len={}: {}\n",
                    item.id,
                    item.kind,
                    item.line,
                    item.payload.len(),
                    item.message,
                ));
            }
        }
        out.push_str(&format!("\n-- last tick: {last_tick} --\n"));
        out
    }

    /// Build the eval-command that writes the formatted items text
    /// to /tmp/poc-items-text and triggers the kakrc render. Avoids
    /// heredoc-with-embedded-newlines (which broke kak's eval-string
    /// parser) by passing each line as a separately-quoted printf
    /// argument. The synthetic data is known not to contain
    /// apostrophes, so single-quote per line is safe.
    fn build_render_command(text: &str) -> String {
        let mut args = String::new();
        for line in text.lines() {
            args.push('\'');
            args.push_str(line);
            args.push_str("' ");
        }
        format!(
            "nop %sh{{ printf '%s\\n' {args}> /tmp/poc-items-text }}; poc--render-from-file",
            args = args,
        )
    }

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            #[bind(
                host_state::get_ui_option("kasane_poc_refresh").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            refresh_token: String = String::new(),

            #[bind(
                host_state::get_ui_option("kasane_poc_item_count")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(5),
                on: dirty::OPTIONS
            )]
            item_count: u32 = 5,

            items: Vec<kasane_poc_protocol::Item> = Vec::new(),
            last_tick: u32 = 0,
            last_seen_refresh: String = String::new(),
        },

        on_state_changed_effects(flags) {
            let _ = flags;
            // Only act when the refresh token actually changed.
            if state.refresh_token.is_empty() || state.refresh_token == state.last_seen_refresh {
                return KakouneSideEffects {
                    redraw: 0,
                    commands: vec![],
                    scroll_plans: vec![],
                };
            }
            state.last_seen_refresh = state.refresh_token.clone();

            // Query the daemon for items.
            let request = HostRequest::ItemsList { count: state.item_count };
            let request_bytes = match encode_payload(&request) {
                Ok(b) => b,
                Err(_) => {
                    return KakouneSideEffects {
                        redraw: 0,
                        commands: vec![KakouneSideCommand::EvalCommand(
                            "echo -markup '{Error}poc: encode failed'".to_string(),
                        )],
                        scroll_plans: vec![],
                    };
                }
            };

            let response_bytes = match host_state::query_daemon("poc", &request_bytes) {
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
                            "echo -markup '{{Error}}poc: {msg}'"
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
                            "echo -markup '{Error}poc: decode failed'".to_string(),
                        )],
                        scroll_plans: vec![],
                    };
                }
            };

            match response {
                DaemonResponse::Items(items) => {
                    state.items = items;
                }
                DaemonResponse::Error { message } => {
                    return KakouneSideEffects {
                        redraw: 0,
                        commands: vec![KakouneSideCommand::EvalCommand(format!(
                            "echo -markup '{{Error}}poc-daemon: {message}'"
                        ))],
                        scroll_plans: vec![],
                    };
                }
            }

            let buffer_text = format_buffer(&state.items, state.last_tick);
            let cmd = build_render_command(&buffer_text);
            KakouneSideEffects {
                redraw: 0,
                commands: vec![KakouneSideCommand::EvalCommand(cmd)],
                scroll_plans: vec![],
            }
        },

        impl {
            /// Daemon-pushed Tick events update the local counter. We
            /// do NOT re-render the buffer on every tick (every 2s);
            /// the counter is rendered into the buffer footer on the
            /// next refresh.
            fn on_daemon_event(daemon_name: String, channel: String, payload: Vec<u8>) -> KakouneSideEffects {
                if daemon_name != "poc" || channel != "items.events" {
                    return KakouneSideEffects {
                        redraw: 0,
                        commands: vec![],
                        scroll_plans: vec![],
                    };
                }
                if let Ok(DaemonEvent::Tick { counter, .. }) =
                    decode_payload::<DaemonEvent>(&payload)
                {
                    STATE.with(|s| {
                        let mut st = s.borrow_mut();
                        st.last_tick = counter;
                        st.bump_generation();
                    });
                }
                KakouneSideEffects {
                    redraw: 0,
                    commands: vec![],
                    scroll_plans: vec![],
                }
            }
        },
    }
}
