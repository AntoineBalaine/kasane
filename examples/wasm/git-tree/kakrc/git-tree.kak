# git-tree kakrc.
#
# Pairs with the git_tree wasm plugin and the kasane-git-daemon
# binary. The user is expected to set:
#
#   set-option global git_tree_daemon_bin '/abs/path/to/kasane-git-daemon'
#
# before sourcing this file.

declare-option -hidden str git_tree_daemon_bin
declare-option -hidden str git_tree_repo_root

declare-option -hidden str git_tree_main_client
hook -group git-tree global ClientCreate .* %{
    evaluate-commands %sh{
        if [ -z "$kak_opt_git_tree_main_client" ]; then
            printf "set-option global git_tree_main_client '%s'\n" "$kak_client"
        fi
    }
}

# :git-tree-start [<repo-root>] — spawn the git daemon for the repo
# containing the current buffer (or the supplied repo-root override),
# publish its socket path so the renderer connects, create the
# *git-tree* scratch buffer, trigger the first refresh.
define-command -params 0..1 git-tree-start \
    -docstring 'git-tree-start [<repo-root>]: open the git tree view' %{
    evaluate-commands %sh{
        # Resolve repo root: explicit arg wins, else from buffer file.
        if [ -n "${1:-}" ]; then
            repo="$1"
        else
            repo=$(git -C "$(dirname -- "${kak_buffile:-$PWD}")" rev-parse --show-toplevel 2>/dev/null)
        fi
        if [ -z "$repo" ]; then
            printf "fail 'git-tree-start: not in a git repo'\n"
            exit 0
        fi
        printf "set-option global git_tree_repo_root '%s'\n" "$repo"
    }
    nop %sh{
        runtime=${XDG_RUNTIME_DIR:-/tmp}
        socket="$runtime/kasane-git-$kak_session.sock"
        rm -f "$socket"
        nohup "$kak_opt_git_tree_daemon_bin" \
            --kak-session "$kak_session" \
            --repo "$kak_opt_git_tree_repo_root" \
            >"/tmp/kasane-git-$kak_session.log" 2>&1 </dev/null &
        for _ in $(seq 1 200); do
            [ -S "$socket" ] && exit 0
            sleep 0.01
        done
    }
    evaluate-commands %sh{
        runtime=${XDG_RUNTIME_DIR:-/tmp}
        socket="$runtime/kasane-git-$kak_session.sock"
        if [ ! -S "$socket" ]; then
            printf "fail 'git-tree-start: git daemon socket %s never appeared'\n" "$socket"
            exit 0
        fi
        printf "set-option -add window ui_options 'kasane_git_daemon_socket=%s'\n" "$socket"
    }
    try %{ edit -scratch '*git-tree*' }
    set-option buffer filetype git-tree
    set-option buffer readonly true
    git-tree-refresh
}

# :git-tree-refresh — bump the refresh ui_option. The wasm plugin
# observes the new value and re-queries the daemon.
define-command git-tree-refresh \
    -docstring 'git-tree-refresh: re-query git ls-tree and re-render *git-tree*' %{
    set-option -add window ui_options %sh{
        printf 'kasane_git_tree_refresh=%s' "$(date +%s%N)"
    }
}

# :git-tree-set-revision <rev> — change the revision the next refresh
# queries.
define-command -params 1 git-tree-set-revision \
    -docstring 'git-tree-set-revision <rev>: switch git ls-tree revision' %{
    set-option -add window ui_options "kasane_git_tree_revision=%arg{1}"
}

# Internal helper: replace *git-tree* buffer contents with the file
# the plugin just wrote.
define-command -hidden git-tree--render-from-file %{
    evaluate-commands -try-client %opt{git_tree_main_client} %{
        try %{ edit -scratch '*git-tree*' }
        set-option buffer readonly false
        execute-keys '%<a-x>'
        try %{ execute-keys -draft '%d' }
        try %{ execute-keys '!cat /tmp/git-tree-text<ret>' }
        set-option buffer readonly true
    }
}

# :git-tree-stop — kill the daemon, clear options, drop the buffer.
define-command git-tree-stop \
    -docstring 'git-tree-stop: stop the git daemon and close *git-tree*' %{
    nop %sh{
        pkill -f "kasane-git-daemon --kak-session $kak_session" 2>/dev/null
        runtime=${XDG_RUNTIME_DIR:-/tmp}
        rm -f "$runtime/kasane-git-$kak_session.sock"
    }
    set-option -add window ui_options "kasane_git_daemon_socket="
    set-option -add window ui_options "kasane_git_tree_refresh="
    try %{ delete-buffer '*git-tree*' }
    echo -markup '{Information}git-tree: stopped'
}
