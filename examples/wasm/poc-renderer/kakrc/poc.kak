# POC daemon-plugin kakrc.
#
# Pairs with the poc_renderer wasm plugin and the kasane-poc-daemon
# binary. The user is expected to set:
#
#   set-option global poc_daemon_bin '/absolute/path/to/kasane-poc-daemon'
#
# in their kakrc before sourcing this file. setup-style scripts
# usually do this automatically.

# Path to the daemon binary. Override before sourcing.
declare-option -hidden str poc_daemon_bin '/tank/projects/kasane/kasane-daemon-poc/target/debug/kasane-poc-daemon'

# Cached socket path (computed once at :poc-start). The wasm plugin
# observes the matching ui_option (not this declared option) to learn
# where to connect.
declare-option -hidden str poc_daemon_socket

# Cached daemon pid so :poc-stop knows who to kill. We do not capture
# it directly because the daemon is spawned via nohup-and-disown; the
# pid is recovered via pgrep -f against the unique --kak-session arg.

# The wasm plugin emits its render eval-commands inside an
# `evaluate-commands -try-client %opt{poc_main_client}` block so the
# `edit -scratch *poc-items*` lands in the user's main pane and not
# inside whatever transient client kasane synthesises for the plugin.
# Capture the first non-special client to attach as the main one.
declare-option -hidden str poc_main_client
hook -group poc global ClientCreate .* %{
    evaluate-commands %sh{
        if [ -z "$kak_opt_poc_main_client" ]; then
            printf "set-option global poc_main_client '%s'\n" "$kak_client"
        fi
    }
}

# :poc-start — spawn the daemon, publish its socket path via a
# ui_option so the wasm plugin picks it up, and pre-create the
# *poc-items* scratch buffer the plugin will fill.
define-command poc-start \
    -docstring 'poc-start: spawn the POC daemon and open the *poc-items* buffer' %{
    nop %sh{
        runtime=${XDG_RUNTIME_DIR:-/tmp}
        socket="$runtime/kasane-poc-$kak_session.sock"
        # Remove a stale socket from a previous run before spawning.
        rm -f "$socket"
        nohup "$kak_opt_poc_daemon_bin" --kak-session "$kak_session" \
            >"/tmp/kasane-poc-$kak_session.log" 2>&1 </dev/null &
        # Wait briefly for the socket to appear (max 2 seconds).
        for _ in $(seq 1 200); do
            [ -S "$socket" ] && break
            sleep 0.01
        done
    }
    evaluate-commands %sh{
        runtime=${XDG_RUNTIME_DIR:-/tmp}
        socket="$runtime/kasane-poc-$kak_session.sock"
        if [ ! -S "$socket" ]; then
            printf "fail 'poc-start: daemon socket %s never appeared'\n" "$socket"
            exit 0
        fi
        # Publish the socket path via ui_option so the renderer
        # connects outbound (Way A discovery).
        printf "set-option -add window ui_options 'kasane_poc_daemon_socket=%s'\n" "$socket"
        printf "set-option global poc_daemon_socket '%s'\n" "$socket"
    }
    try %{ edit -scratch '*poc-items*' }
    set-option buffer filetype poc-items
    set-option buffer readonly true
    # Trigger the initial render.
    poc-refresh
}

# :poc-refresh — bump the refresh ui_option. The wasm plugin observes
# the new value and re-queries the daemon.
define-command poc-refresh \
    -docstring 'poc-refresh: re-query the POC daemon and re-render *poc-items*' %{
    set-option -add window ui_options %sh{
        printf 'kasane_poc_refresh=%s' "$(date +%s%N)"
    }
}

# :poc--render-from-file — internal helper called by the wasm plugin
# after it has written the latest items to /tmp/poc-items-text. The
# plugin cannot directly populate a kak buffer (no plugin-side write
# primitive), so it produces the file via %sh{} heredoc and asks
# the kakrc to swap it into the *poc-items* scratch buffer.
define-command -hidden poc--render-from-file %{
    evaluate-commands -try-client %opt{poc_main_client} %{
        try %{ edit -scratch '*poc-items*' }
        set-option buffer readonly false
        execute-keys '%<a-x>'
        try %{ execute-keys -draft '%d' }
        try %{ execute-keys '!cat /tmp/poc-items-text<ret>' }
        set-option buffer readonly true
    }
}

# :poc-set-count <n> — change how many items the next :poc-refresh
# asks for.
define-command -params 1 poc-set-count \
    -docstring 'poc-set-count <n>: number of items to request on :poc-refresh' %{
    set-option -add window ui_options "kasane_poc_item_count=%arg{1}"
}

# :poc-stop — kill the daemon by matching its --kak-session argument,
# clear the relevant ui_options, drop the *poc-items* buffer.
define-command poc-stop \
    -docstring 'poc-stop: end the POC session (kill daemon, drop overlays, close buffer)' %{
    nop %sh{
        pkill -f "kasane-poc-daemon --kak-session $kak_session" 2>/dev/null
        runtime=${XDG_RUNTIME_DIR:-/tmp}
        rm -f "$runtime/kasane-poc-$kak_session.sock"
    }
    set-option -add window ui_options "kasane_poc_daemon_socket="
    set-option -add window ui_options "kasane_poc_refresh="
    try %{ delete-buffer '*poc-items*' }
    echo -markup '{Information}poc: stopped'
}
