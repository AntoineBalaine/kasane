# scooter integration — pressing 'e' in scooter opens the file in this
# kak session. Mirrors the lazygit-from-kak pattern: bake the session +
# client into a per-invocation wrapper script and a per-invocation
# scooter config, then launch scooter inside `tmux popup`.
#
# Source from your kakrc:
#   source "/tank/projects/kasane/integrations/scooter/scooter.kak"

define-command scooter -docstring 'Open scooter, pressing e returns the file to this kak session' %{
    evaluate-commands %sh{
        if [ -z "$kak_client_env_TMUX" ]; then
            printf '%s\n' "echo -markup '{Error}scooter integration requires tmux'"
            exit
        fi

        # Per-invocation wrapper — same shape as your lazygit one. Baking
        # $kak_session + $kak_client into the script means the wrapper
        # doesn't need any env vars set when scooter runs it.
        wrapper=$(mktemp "${TMPDIR:-/tmp}/kak-scooter-edit.XXXXXX")
        chmod +x "$wrapper"
        cat > "$wrapper" <<EOF
#!/bin/sh
# Resolve to absolute path: scooter passes paths relative to its own cwd,
# but the kak session may have a different cwd, and :edit resolves
# relative paths against the session's cwd.
file=\$(realpath -- "\$1")
line=\${2:-1}
col=\${3:-1}
# Background the kak -p call so the wrapper returns immediately. With
# exit=true, scooter waits for this wrapper before tearing down its
# TUI; any delay here shows up as a black-screen flash before the popup
# closes. The kak session lives in another terminal entirely and the
# delivery is fire-and-forget — losing the return code is acceptable.
( echo "evaluate-commands -client '$kak_client' 'edit -existing %{\$file} \$line \$col'" \
    | kak -p '$kak_session' ) >/dev/null 2>&1 &
EOF

        # Per-invocation scooter config dir. The --config-dir flag means
        # this overlay doesn't disturb the user's normal scooter config
        # if they have one.
        # exit = true so scooter closes after the user picks a result —
        # focus returns to the kak buffer that just got the edit command.
        config_dir=$(mktemp -d "${TMPDIR:-/tmp}/kak-scooter-XXXXXX")
        cat > "$config_dir/config.toml" <<EOF
[editor_open]
command = '$wrapper "%file" "%line" "%col"'
exit = true
EOF

        # Launch in a tmux popup, same geometry as your lazygit setup.
        # -d "$PWD" so scooter searches the kak working directory by
        # default. Cleanup on exit.
        tmux popup -E -w 90% -h 90% -d "$PWD" \
            "scooter --config-dir '$config_dir'; rm -f '$wrapper'; rm -rf '$config_dir'"
    }
}

alias global sc scooter
