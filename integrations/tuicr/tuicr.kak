# tuicr integration — pressing 'e' in tuicr opens the focused file at the
# focused line in this kak session. Mirrors the scooter pattern.
#
# Source from your kakrc:
#   source "/tank/projects/kasane/integrations/tuicr/tuicr.kak"
#
# Usage:
#   :tuicr              — review the active LPR range if one is running,
#                         otherwise the uncommitted working-tree diff.
#   :tuicr <revset>     — review an explicit range (e.g. HEAD~3..HEAD).
#
# Requires: tuicr binary at $kak_opt_tuicr_bin (default points at the
# local fork's debug build), tmux, jq, socat (only for LPR auto-detect).

declare-option -hidden str tuicr_bin '/tank/projects/kasane/reference/tuicr/target/debug/tuicr'

define-command -params 0..1 tuicr \
    -docstring 'tuicr [<revset>]: review a commit range; defaults to the active LPR range or working tree' %{
    evaluate-commands %sh{
        if [ -z "$kak_client_env_TMUX" ]; then
            printf '%s\n' "echo -markup '{Error}tuicr integration requires tmux'"
            exit
        fi
        if [ ! -x "$kak_opt_tuicr_bin" ]; then
            printf "echo -markup '{Error}tuicr binary not found at %s'\n" "$kak_opt_tuicr_bin"
            exit
        fi

        # Resolve the commit range. Explicit arg wins. Otherwise, if an
        # LPR session is active, ask the daemon for its base + compare.
        # Otherwise fall back to plain working-tree mode.
        #
        # LPR semantics: target_branch is the base of the review (the
        # first :lpr-start arg). source_branch is the compare side: in
        # working-tree mode (source_commit is null) it is the current
        # branch name and the diff is computed live against the working
        # tree; in committed-vs-committed mode it is the second
        # :lpr-start arg pinned to source_commit. Tuicr maps to:
        #   working tree:        -r <target_branch> -w
        #   committed-committed: -r <target_branch>..<source_branch>
        tuicr_args=""
        if [ -n "${1:-}" ]; then
            tuicr_args="-r $1"
        elif [ -n "$kak_opt_lpr_socket" ] && [ -S "$kak_opt_lpr_socket" ]; then
            info=$(printf '{"kind":"session_info"}\n' \
                | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}" 2>/dev/null || true)
            kind=$(printf '%s' "$info" | jq -r '.kind // empty' 2>/dev/null)
            if [ "$kind" = "data" ]; then
                target=$(printf '%s' "$info" | jq -r '.json.targetBranch // empty')
                source=$(printf '%s' "$info" | jq -r '.json.sourceBranch // empty')
                source_commit=$(printf '%s' "$info" | jq -r '.json.sourceCommit // empty')
                if [ -n "$target" ] && [ -z "$source_commit" ]; then
                    tuicr_args="-r $target -w"
                elif [ -n "$target" ] && [ -n "$source" ]; then
                    tuicr_args="-r $target..$source"
                fi
            fi
        fi

        # Per-invocation XDG_CONFIG_HOME with a tuicr/ subdir holding our
        # config.toml. Tuicr resolves config as
        # $XDG_CONFIG_HOME/tuicr/config.toml, so pointing XDG_CONFIG_HOME
        # at this dir reads our overlay without touching the user's
        # normal tuicr config. Created before the wrapper so the wrapper
        # can bake in its cleanup path.
        config_dir=$(mktemp -d "${TMPDIR:-/tmp}/kak-tuicr-XXXXXX")
        mkdir -p "$config_dir/tuicr"

        # Per-invocation wrapper script. Bakes $kak_session, $kak_client,
        # and $config_dir so the wrapper does not need the env at runtime.
        #
        # Cleanup of the wrapper file and the config dir happens inside
        # the wrapper itself, not in the popup's outer command. The popup
        # tears down its pty the moment tuicr exits, so tuicr's
        # editor_open spawn would lose its child to SIGHUP if it stayed
        # attached. The tuicr-side fix calls setsid() before exec to
        # detach (see src/handler.rs handle_open_in_editor). Wrapper
        # cleanup at the END runs after the kak -p call returns so the
        # tempfile and config dir survive for as long as they are needed.
        wrapper=$(mktemp "${TMPDIR:-/tmp}/kak-tuicr-edit.XXXXXX")
        chmod +x "$wrapper"
        cat > "$wrapper" <<EOF
#!/bin/sh
file=\$(realpath -- "\$1" 2>/dev/null || printf '%s' "\$1")
line=\${2:-1}
printf '%s\n' "evaluate-commands -client '$kak_client' 'edit -existing %{\$file} \$line'" \
    | kak -p '$kak_session' >/dev/null 2>&1
rm -f -- "\$0"
rm -rf -- "$config_dir"
EOF

        # exit = true so tuicr closes after the user picks a file —
        # focus returns to the kak buffer that just got the edit.
        cat > "$config_dir/tuicr/config.toml" <<EOF
[editor_open]
command = '$wrapper "%file" "%line"'
exit = true
EOF

        # Launch in a tmux popup. -d "$PWD" so tuicr runs in the kak
        # session's working directory (which is normally the repo root
        # for LPR sessions). XDG_CONFIG_HOME points at the per-invocation
        # config dir so tuicr reads our editor_open settings.
        tmux popup -E -w 100% -h 100% -d "$PWD" \
            "XDG_CONFIG_HOME='$config_dir' '$kak_opt_tuicr_bin' $tuicr_args"
    }
}

alias global tc tuicr
