# local-pr-review.kak — kakrc client for the kasane-lpr-daemon.
#
# Source from your kakrc:
#   source "/tank/projects/kasane/plugins/local-pr-review/kakrc/local-pr-review.kak"
#
# Spawns the daemon lazily on the first :lpr-* call. Per-session socket
# at $XDG_RUNTIME_DIR/kasane-lpr-<session>.sock (falls back to /tmp).
# Each command sends one JSON request via socat and parses the JSON
# response with jq.
#
# Requires: socat, jq, git.

declare-option -hidden str lpr_socket
declare-option -hidden str lpr_repo_root
declare-option -hidden str lpr_daemon_bin '/tank/projects/kasane/plugins/local-pr-review/target/release/kasane-lpr-daemon'

# Compute socket path once per session. Prefer XDG_RUNTIME_DIR for
# per-user runtime sockets (its lifetime tracks the login session). Fall
# back to TMPDIR so hermetic test runs that set TMPDIR=$HOME keep the
# socket inside their tempdir and don't leak across runs. Last-resort
# /tmp for systems with neither set.
hook -group lpr global KakBegin .* %{
    evaluate-commands %sh{
        runtime=${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}
        printf "set-option global lpr_socket '%s/kasane-lpr-%s.sock'\n" "$runtime" "$kak_session"
    }
}

define-command -hidden lpr--ensure-daemon %{
    evaluate-commands %sh{
        if [ -S "$kak_opt_lpr_socket" ]; then
            exit 0
        fi
        repo=$(git -C "$(dirname -- "${kak_buffile:-$PWD}")" rev-parse --show-toplevel 2>/dev/null) || {
            printf "fail 'lpr: not in a git repo'\n"
            exit 0
        }
        printf "set-option global lpr_repo_root '%s'\n" "$repo"
        log=/tmp/kasane-lpr-${kak_session}.log
        nohup "$kak_opt_lpr_daemon_bin" \
            --socket "$kak_opt_lpr_socket" \
            --repo "$repo" \
            </dev/null >"$log" 2>&1 &
        # Wait for socket (≤ 2s).
        for _ in $(seq 1 200); do
            [ -S "$kak_opt_lpr_socket" ] && exit 0
            sleep 0.01
        done
        printf "fail 'lpr: daemon socket never appeared (see %s)'\n" "$log"
    }
}

# lpr-start <base> [<compare>]
#   With both args: committed-vs-committed review (compare..base).
#   With only <base>: working-tree-vs-base. Diff updates live as the
#   user saves files; a BufWritePost hook re-publishes hunks.
define-command -params 1..2 lpr-start \
    -docstring 'lpr-start <base> [<compare>]: review base vs compare (or working tree if compare omitted)' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        # jq's --arg always strings; for the optional compare side we
        # build the request via two paths so the second key can be a
        # JSON null (not the literal string "null").
        if [ -n "${2:-}" ]; then
            req=$(jq -nc --arg base "$1" --arg compare "$2" \
                '{kind:"session_start", base:$base, compare:$compare}')
            label="$1..$2"
        else
            req=$(jq -nc --arg base "$1" \
                '{kind:"session_start", base:$base, compare:null}')
            label="$1..working-tree"
        fi
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        case "$kind" in
            data)
                id=$(printf '%s' "$resp" | jq -r '.json.id')
                printf "echo -markup %%{{Information}lpr: review started (%s, id=%s)}\n" "$label" "$id"
                ;;
            error)
                msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
                printf "fail %%|lpr-start: %s|\n" "$msg"
                ;;
            *)
                printf "fail 'lpr-start: unexpected response kind %s'\n" "$kind"
                ;;
        esac
    }
    # Bootstrap the lpr_diff renderer's inputs immediately so the
    # overlay appears on the focused file without needing the user
    # to switch buffers first. WinDisplay covers later buffer switches.
    try %{ lpr--publish-repo-root } catch %{}
    try %{ lpr--publish-diff } catch %{}
    try %{ lpr--publish-threads } catch %{}
    # Auto-open the file-list sidebar when running in tmux, unless
    # the user opted out. Override:
    #   set-option global lpr_auto_sidebar 'false'
    evaluate-commands %sh{
        if [ -n "$TMUX" ] \
            && [ "$kak_opt_lpr_auto_sidebar" != "false" ] \
            && [ "$kak_opt_lpr_sidebar_open" != "true" ]; then
            printf "try %%{ lpr-sidebar-open } catch %%{}\n"
        fi
    }
}

# lpr-stop — end the active review session: close the sidebar pane,
# clear the per-window ui_options the kakrc publishes
# (kasane_lpr_repo_root, kasane_lpr_diff_hunks, kasane_lpr_threads),
# kill the per-session daemon process matched by its --socket
# argument, and remove the socket file so lpr--ensure-daemon does not
# see a stale path on a subsequent :lpr-start.
#
# Idempotent: safe to call when nothing is running. The ui_options
# clear only affects the calling window; overlays in other windows
# clear naturally on their next BufWritePost (lpr--publish-diff sees
# no socket and emits an empty payload).
define-command lpr-stop \
    -docstring 'lpr-stop: end the active review (kill daemon, drop sidebar, clear overlays)' %{
    try %{ lpr-sidebar-close }
    set-option -add window ui_options "kasane_lpr_repo_root="
    set-option -add window ui_options "kasane_lpr_diff_hunks="
    set-option -add window ui_options "kasane_lpr_threads="
    nop %sh{
        socket="$kak_opt_lpr_socket"
        if [ -n "$socket" ]; then
            pkill -f "kasane-lpr-daemon --socket $socket" 2>/dev/null
            rm -f "$socket"
        fi
    }
    echo -markup '{Information}lpr: stopped'
}

# lpr-list — open *lpr-list* with one review per line:
#   <active-marker> <id-prefix>  <source>..<target>  <createdAt>
define-command lpr-list -docstring 'lpr-list: open the saved-reviews list' %{
    lpr--ensure-daemon
    edit -scratch '*lpr-list*'
    set-option buffer filetype lpr-list
    execute-keys '%d'
    evaluate-commands %sh{
        resp=$(printf '{"kind":"session_list"}\n' | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        active=$(printf '%s\n' "$resp" | jq -r '.json[0].id // empty')  # placeholder; SessionInfo would give us active
        # Format: id-prefix  source..target  createdAt  [active marker]
        # Use session_info to determine active, since the registry's
        # active_review_id isn't in SessionList's payload.
        info=$(printf '{"kind":"session_info"}\n' | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        active=$(printf '%s' "$info" | jq -r '.json.id // empty')
        body=$(printf '%s\n' "$resp" | jq -r --arg active "$active" '
            .json[] | "\((.id|.[0:8]))  \(.sourceBranch)..\(.targetBranch)  \(.createdAt)\(if .id == $active then "  [active]" else "" end)"
        ')
        if [ -z "$body" ]; then
            body="(no reviews — use :lpr-start <base> <compare>)"
        fi
        tmp=$(mktemp)
        printf '%s\n' "$body" >"$tmp"
        printf "execute-keys '!cat %s<ret>'\n" "$tmp"
        printf "nop %%sh{ rm -f '%s' }\n" "$tmp"
        printf "set-option buffer readonly true\n"
    }
}

# lpr-activate <id> — switch active session.
define-command -params 1 lpr-activate \
    -docstring 'lpr-activate <id>: switch the active review (accepts full or 8-char prefix)' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        # Allow prefix match by listing then expanding to full id.
        list=$(printf '{"kind":"session_list"}\n' | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        full=$(printf '%s' "$list" | jq -r --arg p "$1" '.json[] | select(.id | startswith($p)) | .id' | head -1)
        if [ -z "$full" ]; then
            printf "fail 'lpr-activate: no review with id prefix %s'\n" "$1"
            exit 0
        fi
        req=$(jq -nc --arg id "$full" '{kind:"session_activate", id:$id}')
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        case "$kind" in
            ok)
                printf "echo -markup %%{{Information}lpr: activated %s}\n" "$(printf '%s' "$full" | cut -c1-8)"
                ;;
            error)
                msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
                printf "fail %%|lpr-activate: %s|\n" "$msg"
                ;;
        esac
    }
}

# lpr-delete <id> — remove a review and its persisted JSON.
define-command -params 1 lpr-delete \
    -docstring 'lpr-delete <id>: remove a review and its on-disk comments (accepts prefix)' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        list=$(printf '{"kind":"session_list"}\n' | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        full=$(printf '%s' "$list" | jq -r --arg p "$1" '.json[] | select(.id | startswith($p)) | .id' | head -1)
        if [ -z "$full" ]; then
            printf "fail 'lpr-delete: no review with id prefix %s'\n" "$1"
            exit 0
        fi
        req=$(jq -nc --arg id "$full" '{kind:"session_delete", id:$id}')
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        case "$kind" in
            ok)
                printf "echo -markup %%{{Information}lpr: deleted %s}\n" "$(printf '%s' "$full" | cut -c1-8)"
                ;;
            error)
                msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
                printf "fail %%|lpr-delete: %s|\n" "$msg"
                ;;
        esac
    }
}

# lpr-status — echo the active session metadata to the message bar.
define-command lpr-status -docstring 'lpr-status: print active review info' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        resp=$(printf '{"kind":"session_info"}\n' | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        payload=$(printf '%s' "$resp" | jq -r '.json')
        if [ "$payload" = "null" ] || [ -z "$payload" ]; then
            printf "echo -markup %%{{Information}lpr: no active review}\n"
            exit 0
        fi
        msg=$(printf '%s' "$resp" | jq -r '.json | "\((.id|.[0:8]))  \(.sourceBranch)..\(.targetBranch)  reviewed=\(.reviewedFiles|length)"')
        # Escape closing brace for kak markup.
        msg_safe=$(printf '%s' "$msg" | sed -e 's/{/_/g' -e 's/}/_/g')
        printf "echo -markup %%{{Information}lpr: %s}\n" "$msg_safe"
    }
}

# lpr-files (alias :lpr) — open *lpr-files* listing changed files.
# Each line: "[✓|·] <path>  (status)" with reviewed-marker first column.
# <ret> on a line opens the file in the working tree.
define-command lpr-files -docstring 'lpr-files: list changed files in the active review' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        resp=$(printf '{"kind":"file_list"}\n' | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        if [ "$kind" = "error" ]; then
            msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
            printf "fail %%|lpr-files: %s|\n" "$msg"
            exit 0
        fi
        body=$(printf '%s' "$resp" | jq -r '.json[] | "\(if .reviewed then "[✓]" else "[ ]" end) \(.path)  (\(.status))"')
        if [ -z "$body" ]; then
            body="(no changed files)"
        fi
        tmp=$(mktemp)
        printf '%s\n' "$body" >"$tmp"
        printf "edit -scratch '*lpr-files*'\n"
        printf "set-option buffer filetype lpr-files\n"
        printf "execute-keys '%%d'\n"
        printf "execute-keys '!cat %s<ret>'\n" "$tmp"
        printf "nop %%sh{ rm -f '%s' }\n" "$tmp"
        printf "set-option buffer readonly true\n"
        # Per-buffer keymap: <ret> opens the file on the cursor line.
        printf "map buffer normal '<ret>' ': lpr-files-open<ret>'\n"
    }
}
alias global lpr lpr-files

# Internal: open the file referenced on the current line of *lpr-files*.
# Wrapped in -draft so we can extend the selection to the full line
# (kak_selection is whatever is selected at the moment <ret> fires,
# which after the buffer is populated is the inserted text — every
# line at once). `execute-keys x` selects just the line under the
# cursor inside the draft scope, then we read $kak_selection there.
define-command -hidden lpr-files-open %{
    evaluate-commands -draft %{
        execute-keys 'gh<a-l>'
        evaluate-commands %sh{
            line="$kak_selection"
            # Strip trailing newline `x` adds when selecting full line.
            line=${line%$'\n'}
            path=$(printf '%s' "$line" | sed -n 's/^\[.\] \(.*\)  ([^)]*)$/\1/p')
            if [ -z "$path" ]; then
                printf "fail 'lpr-files: not on a file line'\n"
                exit 0
            fi
            printf "edit '%s/%s'\n" "$kak_opt_lpr_repo_root" "$path"
        }
    }
}

# lpr-threads — open *lpr-threads* listing every thread in the
# active review. Each row: "[<glyph>] <file>:<line>  <body-preview>"
# where <glyph> is 💬 for unresolved, ✓ for resolved. <ret> on a
# row opens that file and jumps the cursor to the threaded line.
define-command lpr-threads \
    -docstring 'lpr-threads: list every thread in the active review' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        resp=$(printf '{"kind":"thread_list","file":null,"state":null}\n' \
            | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        if [ "$kind" = "error" ]; then
            msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
            printf "fail %%|lpr-threads: %s|\n" "$msg"
            exit 0
        fi
        body=$(printf '%s' "$resp" | jq -r '
            .json
            | sort_by(.filePath, .startLine)
            | .[]
            | "\(if .state == "resolved" then "[✓]" else "[💬]" end) \(.filePath):\(.startLine)  \(.comments[0].body // "" | gsub("\n"; " ") | .[0:60])"
        ')
        if [ -z "$body" ]; then
            body="(no threads — use :lpr-comment to add one)"
        fi
        tmp=$(mktemp)
        printf '%s\n' "$body" >"$tmp"
        printf "edit -scratch '*lpr-threads*'\n"
        printf "set-option buffer filetype lpr-threads\n"
        printf "execute-keys '%%d'\n"
        printf "execute-keys '!cat %s<ret>'\n" "$tmp"
        printf "nop %%sh{ rm -f '%s' }\n" "$tmp"
        printf "set-option buffer readonly true\n"
        # <ret> opens the threaded file at the line and closes the
        # threads list — same single-pane convention as :lpr-files.
        printf "map buffer normal '<ret>' ': lpr-threads-open<ret>'\n"
    }
}

define-command -hidden lpr-threads-open %{
    evaluate-commands -draft %{
        execute-keys 'gh<a-l>'
        evaluate-commands %sh{
            line="$kak_selection"
            line=${line%$'\n'}
            # Row shape: "[<glyph>] <file>:<linenum>  <body>"
            file=$(printf '%s' "$line" | sed -n 's/^\[[^]]*\] \([^:]*\):\([0-9][0-9]*\).*$/\1/p')
            ln=$(printf '%s' "$line" | sed -n 's/^\[[^]]*\] \([^:]*\):\([0-9][0-9]*\).*$/\2/p')
            if [ -z "$file" ] || [ -z "$ln" ]; then
                printf "fail 'lpr-threads: not on a thread row'\n"
                exit 0
            fi
            printf "edit '%s/%s'\n" "$kak_opt_lpr_repo_root" "$file"
            printf "execute-keys '%sg'\n" "$ln"
        }
    }
}

# lpr-mark-reviewed — toggle the current file's reviewed flag.
define-command lpr-mark-reviewed \
    -docstring 'lpr-mark-reviewed: toggle the reviewed flag for the current file' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        if [ -z "$kak_buffile" ]; then
            printf "fail 'lpr-mark-reviewed: no file associated with buffer'\n"
            exit 0
        fi
        case "$kak_buffile" in
            "$kak_opt_lpr_repo_root"/*)
                rel=${kak_buffile#$kak_opt_lpr_repo_root/}
                ;;
            *)
                printf "fail 'lpr-mark-reviewed: %%{%s} is outside the review repo %%{%s}'\n" \
                    "$kak_buffile" "$kak_opt_lpr_repo_root"
                exit 0
                ;;
        esac
        # Look up current reviewed state from file_list.
        flist=$(printf '{"kind":"file_list"}\n' | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        cur=$(printf '%s' "$flist" | jq -r --arg p "$rel" '.json[] | select(.path == $p) | .reviewed')
        if [ "$cur" = "true" ]; then
            new=false
        else
            new=true
        fi
        req=$(jq -nc --arg path "$rel" --argjson reviewed "$new" \
            '{kind:"file_mark_reviewed", path:$path, reviewed:$reviewed}')
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        case "$kind" in
            ok)
                printf "echo -markup %%{{Information}lpr: %s reviewed=%s}\n" "$rel" "$new"
                ;;
            error)
                msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
                printf "fail %%|lpr-mark-reviewed: %s|\n" "$msg"
                ;;
        esac
    }
}

# lpr-show-base — open the base-side content of the current file as a
# scratch buffer named *lpr-base:<repo-relative-path>*. The renderer
# pattern-matches this name to know it should anchor threads to the
# OLD side instead of the NEW side.
define-command lpr-show-base \
    -docstring 'lpr-show-base: open base-branch version of current file in *lpr-base:<path>*' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        if [ -z "$kak_buffile" ]; then
            printf "fail 'lpr-show-base: no file associated with buffer'\n"
            exit 0
        fi
        case "$kak_buffile" in
            "$kak_opt_lpr_repo_root"/*)
                rel=${kak_buffile#$kak_opt_lpr_repo_root/}
                ;;
            *)
                printf "fail 'lpr-show-base: file outside review repo'\n"
                exit 0
                ;;
        esac
        req=$(jq -nc --arg path "$rel" '{kind:"base_file_content", path:$path}')
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        case "$kind" in
            data)
                tmp=$(mktemp)
                printf '%s' "$resp" | jq -r '.json' >"$tmp"
                printf "edit -scratch '*lpr-base:%s*'\n" "$rel"
                printf "execute-keys '%%d'\n"
                printf "execute-keys '!cat %s<ret>'\n" "$tmp"
                printf "nop %%sh{ rm -f '%s' }\n" "$tmp"
                printf "set-option buffer readonly true\n"
                ;;
            error)
                msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
                printf "fail %%|lpr-show-base: %s|\n" "$msg"
                ;;
        esac
    }
}

# --- comments -----------------------------------------------------------

declare-option -hidden str lpr_compose_file
declare-option -hidden int lpr_compose_start_line
declare-option -hidden int lpr_compose_end_line
declare-option -hidden str lpr_compose_side
declare-option -hidden str lpr_compose_thread_id

# lpr-comment — open a markdown scratch buffer anchored to the
# cursor's line range (or the current selection's line span). <ret>
# in the composer's normal mode saves the thread; :db! discards.
#
# Side is inferred from the buffer name: *lpr-base:<path>* buffers
# anchor to the OLD side of the diff (base branch). Working-tree
# buffers anchor to the NEW side.
define-command lpr-comment \
    -docstring 'lpr-comment: add a thread anchored to the current selection' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        # Resolve repo-relative file and which side this buffer represents.
        case "$kak_buffile" in
            "*lpr-base:"*"*")
                # Strip the *lpr-base: prefix and the trailing *.
                rel=${kak_buffile#*lpr-base:}
                rel=${rel%*}
                side=old
                ;;
            "$kak_opt_lpr_repo_root"/*)
                rel=${kak_buffile#$kak_opt_lpr_repo_root/}
                side=new
                ;;
            *)
                printf "fail 'lpr-comment: buffer is not inside the review (buffile=%s)'\n" \
                    "$kak_buffile"
                exit 0
                ;;
        esac
        # Selection-desc is "<sl>.<sc>,<el>.<ec>" — take the line parts.
        sl=${kak_selection_desc%%.*}
        rest=${kak_selection_desc#*,}
        el=${rest%%.*}
        # Order the pair; selections can extend backwards.
        if [ "$sl" -gt "$el" ]; then
            tmp=$sl; sl=$el; el=$tmp
        fi
        printf "set-option global lpr_compose_file '%s'\n" "$rel"
        printf "set-option global lpr_compose_start_line %s\n" "$sl"
        printf "set-option global lpr_compose_end_line %s\n" "$el"
        printf "set-option global lpr_compose_side '%s'\n" "$side"
        printf "set-option global lpr_compose_thread_id ''\n"
    }
    edit -scratch '*lpr-comment-NEW*'
    set-option buffer filetype markdown
    map buffer normal '<ret>' ': lpr-comment-save<ret>'
}

declare-option -hidden str lpr_compose_body_tmp

# Internal: read the composer buffer's content, send ThreadCreate or
# ThreadEdit, close the composer. Done in two stages so the buffer
# write completes before the shell block reads it back: stage 1 emits
# the `write` and queues the finalize call; stage 2 reads the file and
# dispatches the RPC.
define-command -hidden lpr-comment-save %{
    evaluate-commands %sh{
        tmp=$(mktemp)
        printf "set-option global lpr_compose_body_tmp '%s'\n" "$tmp"
        printf "write -force '%s'\n" "$tmp"
        printf "lpr--comment-save-finalize\n"
    }
}

define-command -hidden lpr--comment-save-finalize %{
    evaluate-commands %sh{
        tmp=$kak_opt_lpr_compose_body_tmp
        body=$(cat "$tmp"); rm -f "$tmp"
        # Whitespace-only bodies are a no-op: drop the composer and
        # bail without persisting an empty thread. Same behavior for
        # new threads and edits — edits to empty get treated as "the
        # user changed their mind", composer just closes.
        trimmed=$(printf '%s' "$body" | tr -d '[:space:]')
        if [ -z "$trimmed" ]; then
            printf "echo -markup %%{{Information}lpr: empty body — discarded}\n"
            printf "delete-buffer!\n"
            exit 0
        fi
        if [ -z "$kak_opt_lpr_compose_thread_id" ]; then
            req=$(jq -nc \
                --arg file "$kak_opt_lpr_compose_file" \
                --argjson sl "$kak_opt_lpr_compose_start_line" \
                --argjson el "$kak_opt_lpr_compose_end_line" \
                --arg side "$kak_opt_lpr_compose_side" \
                --arg body "$body" \
                '{kind:"thread_create", file:$file, start_line:$sl, end_line:$el, side:$side, body:$body}')
        else
            req=$(jq -nc \
                --arg id "$kak_opt_lpr_compose_thread_id" \
                --arg body "$body" \
                '{kind:"thread_edit", thread_id:$id, body:$body}')
        fi
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        case "$kind" in
            data|ok)
                printf "echo -markup %%{{Information}lpr: thread saved}\n"
                printf "delete-buffer!\n"
                printf "lpr--publish-threads\n"
                ;;
            error)
                msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
                printf "fail %%|lpr-comment-save: %s|\n" "$msg"
                ;;
        esac
    }
}

# lpr-comment-edit <thread-id> — fetch the thread, prefill the
# composer with its current body, save edits in-place.
define-command -params 1 lpr-comment-edit \
    -docstring 'lpr-comment-edit <thread-id>: reopen an existing thread for editing' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        full=$(printf '{"kind":"thread_list","file":null,"state":null}\n' \
            | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}" \
            | jq -r --arg p "$1" '.json[] | select(.id | startswith($p))')
        if [ -z "$full" ]; then
            printf "fail 'lpr-comment-edit: no thread with id prefix %s'\n" "$1"
            exit 0
        fi
        thread_id=$(printf '%s' "$full" | jq -r '.id')
        file=$(printf '%s' "$full" | jq -r '.filePath')
        sl=$(printf '%s' "$full" | jq -r '.startLine')
        el=$(printf '%s' "$full" | jq -r '.endLine')
        side=$(printf '%s' "$full" | jq -r '.side')
        body=$(printf '%s' "$full" | jq -r '.comments[0].body')
        tmp=$(mktemp)
        printf '%s' "$body" >"$tmp"
        printf "set-option global lpr_compose_file '%s'\n" "$file"
        printf "set-option global lpr_compose_start_line %s\n" "$sl"
        printf "set-option global lpr_compose_end_line %s\n" "$el"
        printf "set-option global lpr_compose_side '%s'\n" "$side"
        printf "set-option global lpr_compose_thread_id '%s'\n" "$thread_id"
        # Use a short id-prefix in the buffer name so multiple edits
        # don't collide and the user can see which thread is being edited.
        printf "edit -scratch '*lpr-comment-%s*'\n" "$(printf '%s' "$thread_id" | cut -c1-8)"
        printf "set-option buffer filetype markdown\n"
        printf "execute-keys '%%d'\n"
        printf "execute-keys '!cat %s<ret>'\n" "$tmp"
        printf "nop %%sh{ rm -f '%s' }\n" "$tmp"
        printf "map buffer normal '<ret>' ': lpr-comment-save<ret>'\n"
    }
}

# lpr-resolve / lpr-unresolve / lpr-delete-thread — accept full or
# 8-char prefix. Common helper wraps the ResolveThread RPC.
define-command -params 1 lpr-resolve \
    -docstring 'lpr-resolve <id>: mark a thread resolved (accepts prefix)' %{
    lpr--ensure-daemon
    lpr--thread-set-resolved %arg{1} true
}
define-command -params 1 lpr-unresolve \
    -docstring 'lpr-unresolve <id>: mark a thread unresolved (accepts prefix)' %{
    lpr--ensure-daemon
    lpr--thread-set-resolved %arg{1} false
}
define-command -hidden -params 2 lpr--thread-set-resolved %{
    evaluate-commands %sh{
        full=$(printf '{"kind":"thread_list","file":null,"state":null}\n' \
            | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}" \
            | jq -r --arg p "$1" '.json[] | select(.id | startswith($p)) | .id' | head -1)
        if [ -z "$full" ]; then
            printf "fail 'lpr-resolve: no thread with id prefix %s'\n" "$1"
            exit 0
        fi
        req=$(jq -nc --arg id "$full" --argjson r "$2" \
            '{kind:"thread_resolve", thread_id:$id, resolved:$r}')
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        case "$kind" in
            ok) printf "echo -markup %%{{Information}lpr: thread %s resolved=%s}\n" \
                "$(printf '%s' "$full" | cut -c1-8)" "$2"
                printf "lpr--publish-threads\n" ;;
            error) msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g');
                   printf "fail %%|lpr-resolve: %s|\n" "$msg" ;;
        esac
    }
}

define-command -params 1 lpr-delete-thread \
    -docstring 'lpr-delete-thread <id>: delete a thread (accepts prefix)' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        full=$(printf '{"kind":"thread_list","file":null,"state":null}\n' \
            | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}" \
            | jq -r --arg p "$1" '.json[] | select(.id | startswith($p)) | .id' | head -1)
        if [ -z "$full" ]; then
            printf "fail 'lpr-delete-thread: no thread with id prefix %s'\n" "$1"
            exit 0
        fi
        req=$(jq -nc --arg id "$full" '{kind:"thread_delete", thread_id:$id}')
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        case "$kind" in
            ok) printf "echo -markup %%{{Information}lpr: thread %s deleted}\n" \
                "$(printf '%s' "$full" | cut -c1-8)"
                printf "lpr--publish-threads\n" ;;
            error) msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g');
                   printf "fail %%|lpr-delete-thread: %s|\n" "$msg" ;;
        esac
    }
}

# Navigation: jump to the next/prev thread in the current file,
# relative to the cursor line. Threads are sorted by start_line.
# When no thread exists past/before the cursor, wraps around.
define-command lpr-jump-next-comment \
    -docstring 'lpr-jump-next-comment: jump to the next thread in this file' %{
    lpr--ensure-daemon
    lpr--jump-thread next
}
define-command lpr-jump-prev-comment \
    -docstring 'lpr-jump-prev-comment: jump to the previous thread in this file' %{
    lpr--ensure-daemon
    lpr--jump-thread prev
}
define-command -hidden -params 1 lpr--jump-thread %{
    evaluate-commands %sh{
        if [ -z "$kak_buffile" ]; then
            printf "fail 'lpr-jump: no file associated with buffer'\n"
            exit 0
        fi
        case "$kak_buffile" in
            "$kak_opt_lpr_repo_root"/*) rel=${kak_buffile#$kak_opt_lpr_repo_root/} ;;
            *) printf "fail 'lpr-jump: buffer outside review repo'\n"; exit 0 ;;
        esac
        req=$(jq -nc --arg f "$rel" '{kind:"thread_list", file:$f, state:null}')
        threads=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}" \
            | jq -r '.json | sort_by(.startLine) | .[].startLine')
        if [ -z "$threads" ]; then
            printf "echo -markup %%{{Information}lpr: no threads in this file}\n"
            exit 0
        fi
        cur=$kak_cursor_line
        # Linear scan; thread counts per file stay small.
        target=
        if [ "$1" = "next" ]; then
            for line in $threads; do
                if [ "$line" -gt "$cur" ]; then target=$line; break; fi
            done
            # Wrap: first thread if none ahead.
            [ -z "$target" ] && target=$(printf '%s\n' "$threads" | head -1)
        else
            for line in $threads; do
                if [ "$line" -lt "$cur" ]; then target=$line; fi
            done
            # Wrap: last thread if none behind.
            [ -z "$target" ] && target=$(printf '%s\n' "$threads" | tail -1)
        fi
        printf "execute-keys '%sg'\n" "$target"
    }
}

# Navigation: jump to the next/prev diff hunk in the current file,
# relative to the cursor line. Reads kasane_lpr_diff_hunks (base64
# JSON already in ui_options — no daemon round-trip needed). No wrap:
# stops at the first/last hunk and says so.
define-command lpr-jump-next-hunk \
    -docstring 'lpr-jump-next-hunk: jump to the next diff hunk in this file' %{
    lpr--jump-hunk next
}
define-command lpr-jump-prev-hunk \
    -docstring 'lpr-jump-prev-hunk: jump to the previous diff hunk in this file' %{
    lpr--jump-hunk prev
}
define-command -hidden -params 1 lpr--jump-hunk %{
    evaluate-commands %sh{
        case "$kak_buffile" in
            "$kak_opt_lpr_repo_root"/*) rel=${kak_buffile#$kak_opt_lpr_repo_root/} ;;
            *) printf "fail 'lpr-jump-hunk: buffer outside review repo'\n"; exit 0 ;;
        esac
        encoded=$(printf '%s' "$kak_opt_ui_options" \
            | tr ' ' '\n' \
            | grep '^kasane_lpr_diff_hunks=' \
            | cut -d= -f2-)
        if [ -z "$encoded" ]; then
            printf "echo -markup %%{{Information}lpr: no diff hunks for this file}\n"
            exit 0
        fi
        cur=$kak_cursor_line
        decoded=$(printf '%s' "$encoded" | tr -- '-_' '+/' | base64 -d 2>/dev/null)
        keys=$(printf '%s' "$decoded" | jq -r 'keys[]' 2>/dev/null)
        starts=$(printf '%s' "$decoded" | jq -r --arg p "$rel" '.[$p] // [] | .[].new_start' 2>/dev/null)
        printf "echo -debug 'lpr-jump-hunk: rel=%s cur=%s keys=%s starts=%s'\n" \
            "$rel" "$cur" "$keys" "$starts"
        if [ "$1" = "next" ]; then
            target=$(printf '%s' "$decoded" \
                | jq -r --arg p "$rel" --argjson cur "$cur" \
                    '.[$p] // [] | map(if .new_start == 0 then 1 else .new_start end) | map(select(. > $cur)) | min | select(. != null)')
        else
            target=$(printf '%s' "$decoded" \
                | jq -r --arg p "$rel" --argjson cur "$cur" \
                    '.[$p] // [] | map(if .new_start == 0 then 1 else .new_start end) | map(select(. < $cur)) | max | select(. != null)')
        fi
        if [ -z "$target" ] || [ "$target" = "null" ]; then
            printf "echo -markup %%{{Information}lpr: no %s hunk}\n" "$1"
        else
            printf "execute-keys '%sg'\n" "$target"
        fi
    }
}

# --- export -------------------------------------------------------------

# Internal helper: send an ExportMarkdown or ExportJson request, open
# the result in a scratch buffer. $1 = "markdown" or "json".
define-command -hidden -params 1 lpr--export %{
    evaluate-commands %sh{
        case "$1" in
            markdown) req='{"kind":"export_markdown","scope":{"kind":"session"}}'; ext=md; tag=md ;;
            json)     req='{"kind":"export_json","scope":{"kind":"session"}}';     ext=json; tag=json ;;
            *) printf "fail 'lpr--export: unknown format %s'\n" "$1"; exit 0 ;;
        esac
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        if [ "$kind" = "error" ]; then
            msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
            printf "fail %%|lpr-export: %s|\n" "$msg"
            exit 0
        fi
        tmp=$(mktemp --suffix=.$ext)
        if [ "$1" = "markdown" ]; then
            printf '%s' "$resp" | jq -r '.json' >"$tmp"
            ft=markdown
        else
            printf '%s' "$resp" | jq '.json' >"$tmp"
            ft=json
        fi
        printf "edit -scratch '*lpr-export:%s*'\n" "$tag"
        printf "execute-keys '%%d'\n"
        printf "execute-keys '!cat %s<ret>'\n" "$tmp"
        printf "set-option buffer filetype %s\n" "$ft"
        printf "set-option buffer readonly true\n"
        printf "nop %%sh{ rm -f '%s' }\n" "$tmp"
    }
}

# lpr-export-md — open the markdown export in *lpr-export:md*.
define-command lpr-export-md \
    -docstring 'lpr-export-md: open the active review formatted as markdown' %{
    lpr--ensure-daemon
    lpr--export markdown
}

# lpr-export-json — open the structured JSON export in *lpr-export:json*.
define-command lpr-export-json \
    -docstring 'lpr-export-json: open the active review as structured JSON' %{
    lpr--ensure-daemon
    lpr--export json
}

# lpr-export-md-clipboard — copy the markdown to the system clipboard
# via xclip / pbcopy / wl-copy. Best-effort, falls back to OSC 52 when
# nothing else is available (works through tmux/SSH).
define-command lpr-export-md-clipboard \
    -docstring 'lpr-export-md-clipboard: copy the active review markdown to the clipboard' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        req='{"kind":"export_markdown","scope":{"kind":"session"}}'
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        if [ "$kind" = "error" ]; then
            msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
            printf "fail %%|lpr-export-md-clipboard: %s|\n" "$msg"
            exit 0
        fi
        md=$(printf '%s' "$resp" | jq -r '.json')
        if command -v wl-copy >/dev/null; then
            printf '%s' "$md" | wl-copy
        elif command -v xclip >/dev/null; then
            printf '%s' "$md" | xclip -selection clipboard
        elif command -v pbcopy >/dev/null; then
            printf '%s' "$md" | pbcopy
        elif [ -n "$TMUX" ]; then
            # tmux load-buffer -w forwards to the outer terminal's clipboard
            # via OSC 52 even when no native clipboard utility is present.
            printf '%s' "$md" | tmux load-buffer -w -
        else
            # Last resort: dump to a known path the user can grab manually.
            outpath=/tmp/kasane-lpr-export.md
            printf '%s' "$md" >"$outpath"
            printf "echo -markup %%{{Information}lpr: no clipboard tool found; wrote %s}\n" "$outpath"
            exit 0
        fi
        printf "echo -markup %%{{Information}lpr: review copied to clipboard}\n"
    }
}

# --- inline diff publisher (tier 1.5) -----------------------------------

# kasane_lpr_repo_root + kasane_lpr_diff_hunks ui_options drive the
# lpr_diff renderer. The renderer is purely an option observer; this
# publisher is the bridge between daemon state and what the renderer
# can see.

# Publish kasane_lpr_repo_root once per session — mirror the
# lpr_repo_root option that ensure-daemon stores into ui_options so
# the lpr_diff renderer can read it.
define-command -hidden lpr--publish-repo-root %{
    set-option -add window ui_options "kasane_lpr_repo_root=%opt{lpr_repo_root}"
}

# Publish kasane_lpr_diff_hunks for the current buffer. Replaces the
# whole strmap entry each time — at any one moment the renderer only
# cares about the focused buffer's hunks.
#
# Fires on WinDisplay (buffer switches) and after :lpr-start. Cheap
# because the daemon caches diff results per (path, target_commit,
# source_commit), so repeated invocations against the same file
# return instantly from cache.
define-command -hidden lpr--publish-diff %{
    evaluate-commands %sh{
        [ -S "$kak_opt_lpr_socket" ] || exit 0
        case "$kak_buffile" in
            ""|\**) exit 0 ;;
        esac
        [ -n "$kak_opt_lpr_repo_root" ] || exit 0
        case "$kak_buffile" in
            "$kak_opt_lpr_repo_root"/*)
                rel=${kak_buffile#$kak_opt_lpr_repo_root/}
                ;;
            *)
                # Buffer outside the review repo — clear the option so
                # leftover hunks from a previous file don't render.
                printf "set-option -add window ui_options %%{kasane_lpr_diff_hunks=}\n"
                exit 0
                ;;
        esac
        req=$(jq -nc --arg path "$rel" '{kind:"diff_for_file", path:$path}')
        resp=$(printf '%s\n' "$req" | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}" 2>/dev/null)
        kind=$(printf '%s' "$resp" | jq -r '.kind' 2>/dev/null)
        if [ "$kind" != "data" ]; then
            printf "set-option -add window ui_options %%{kasane_lpr_diff_hunks=}\n"
            exit 0
        fi
        # Wrap hunks in a {"<rel>": [...]} dict and base64-encode the
        # whole payload. ui_options is a space-delimited strmap; values
        # containing spaces (which JSON-encoded diff content has plenty
        # of — `let n = 42`, etc.) get truncated at the first space
        # when stored. Base64 is space-free, lossless, and trivial to
        # decode on the renderer side.
        # URL-safe base64, no padding. ui_options strmap values that
        # contain '=' are silently dropped (the parser interprets the
        # '=' as a key/value separator and discards the malformed
        # entry). Standard base64 padding produces trailing '='; the
        # URL-safe-no-pad variant avoids it.
        payload=$(printf '%s' "$resp" \
            | jq -c --arg path "$rel" '{($path): .json}' \
            | base64 -w0 \
            | tr '+/' '-_' \
            | tr -d '=')
        printf "set-option -add window ui_options %%{kasane_lpr_diff_hunks=%s}\n" "$payload"
    }
}

# Auto-refresh the diff overlay whenever a window shows a new buffer.
# Idempotent — the daemon cache keeps repeated calls free in committed
# mode; in working-tree mode the daemon skips its cache and re-runs
# git so live edits are reflected.
hook -group lpr global WinDisplay .* %{
    try %{ lpr--publish-repo-root } catch %{}
    try %{ lpr--publish-diff } catch %{}
}

# Working-tree mode needs an extra trigger: after the user saves a
# file, its diff against base may have changed (lines added/removed
# but the buffer's identity didn't, so WinDisplay doesn't fire).
# BufWritePost catches the save and refreshes the overlay.
hook -group lpr global BufWritePost .* %{
    try %{ lpr--publish-diff } catch %{}
}

# --- threads publisher (tier 1.5) ---------------------------------------

# Publish kasane_lpr_threads so the lpr_render comment renderer paints
# 💬 / ✓ glyphs and inline body previews. Whole-session payload — the
# renderer keys by file path internally, so one publish covers every
# file under review and we only need to refresh on Thread mutations
# (not on buffer switches).
#
# Payload shape (matches the renderer's ThreadsPayload):
#   { "threads_by_file": {
#       "<rel-path>": [
#         { "start_line": <n>, "end_line": <n>, "side": "new"|"old",
#           "state": "unresolved"|"resolved",
#           "body_preview": "<first 80 chars of root comment>",
#           "comment_count": <n> }
#       ]
#   }}
#
# URL-safe base64 encoded over kak's ui_options strmap for the same
# reasons as the diff payload (commit dbaf5bf): no spaces, no '='.
define-command -hidden lpr--publish-threads %{
    evaluate-commands %sh{
        [ -S "$kak_opt_lpr_socket" ] || exit 0
        resp=$(printf '{"kind":"thread_list","file":null,"state":null}\n' \
            | socat -t 5 - "UNIX-CONNECT:${kak_opt_lpr_socket}" 2>/dev/null)
        kind=$(printf '%s' "$resp" | jq -r '.kind' 2>/dev/null)
        if [ "$kind" != "data" ]; then
            printf "set-option -add window ui_options %%{kasane_lpr_threads=}\n"
            exit 0
        fi
        payload=$(printf '%s' "$resp" | jq -c '
            { threads_by_file:
                (reduce (.json[]?) as $t ({};
                    .[$t.filePath] += [{
                        start_line: $t.startLine,
                        end_line: $t.endLine,
                        side: $t.side,
                        state: $t.state,
                        body_preview: (($t.comments[0].body // "") | .[0:80]),
                        comment_count: ($t.comments | length)
                    }]))
            }' \
            | base64 -w0 \
            | tr '+/' '-_' \
            | tr -d '=')
        printf "set-option -add window ui_options %%{kasane_lpr_threads=%s}\n" "$payload"
    }
}

# --- toggles ------------------------------------------------------------

# Toggle inline thread-body previews. When OFF the renderer keeps the
# gutter glyph (you still see which lines have threads) but stops
# emitting the virtual-row preview below the anchor line. Useful when
# the inline view is too noisy or when :lpr-threads is the overview
# surface you want instead.
define-command lpr-toggle-inline-threads \
    -docstring 'lpr-toggle-inline-threads: turn inline thread-body previews on/off' %{
    evaluate-commands %sh{
        case "$kak_opt_ui_options" in
            *kasane_lpr_show_inline_threads=false*) new=true ;;
            *) new=false ;;
        esac
        printf "set-option -add window ui_options kasane_lpr_show_inline_threads=%s\n" "$new"
        printf "echo -markup %%{{Information}lpr: inline threads %s}\n" "$new"
    }
}

# --- sidebar (tier 1.5) -------------------------------------------------

declare-option -hidden str lpr_main_client
declare-option -hidden bool lpr_sidebar_open false
declare-option -hidden str lpr_kasane_bin '/tank/projects/kasane/kasane/target/release/kasane'
declare-option -hidden str lpr_auto_sidebar 'true'

# Record the calling client's name on first attach so the sidebar can
# route `<ret>` opens back to it via `evaluate-commands -client`.
# Skip the "sidebar" client itself (it attaches second).
hook -group lpr global ClientCreate .* %{
    evaluate-commands %sh{
        if [ -z "$kak_opt_lpr_main_client" ] && [ "$kak_client" != "sidebar" ]; then
            printf "set-option global lpr_main_client '%s'\n" "$kak_client"
        fi
    }
}

# lpr-sidebar-open — spawn a left tmux split running a second kasane
# attached to the same kak session, renamed `sidebar`, with the file
# list pre-rendered and `<ret>` rebound to route opens back to the
# main client. Idempotent: re-opening when the sidebar already exists
# is a no-op.
define-command lpr-sidebar-open \
    -docstring 'lpr-sidebar-open: open the file list as a left tmux split pane' %{
    evaluate-commands %sh{
        if [ -z "$TMUX" ]; then
            printf "fail 'lpr-sidebar: not running in tmux'\n"
            exit 0
        fi
        if [ "$kak_opt_lpr_sidebar_open" = "true" ]; then
            printf "echo -markup %%{{Information}lpr: sidebar already open}\n"
            exit 0
        fi
        # Spawn detached so the main kak isn't blocked while the
        # sidebar's kasane starts up. The sidebar runs lpr-files and
        # rebinds <ret> in *lpr-files* to lpr-sidebar-jump so opens
        # route to the main client rather than opening in the sidebar.
        tmux split-window -h -b -l 40 \
            "$kak_opt_lpr_kasane_bin -c $kak_session -e 'rename-client sidebar; lpr-files; map buffer normal <ret> %{: lpr-sidebar-jump<ret>}'" \
            >/dev/null 2>&1 &
        printf "set-option global lpr_sidebar_open true\n"
    }
}

# lpr-sidebar-close — quit the sidebar client. Its tmux pane closes
# automatically when the kasane process exits.
define-command lpr-sidebar-close \
    -docstring 'lpr-sidebar-close: close the sidebar pane' %{
    try %{ evaluate-commands -client sidebar quit! }
    set-option global lpr_sidebar_open false
}

define-command lpr-sidebar-toggle \
    -docstring 'lpr-sidebar-toggle: toggle the file-list sidebar' %{
    evaluate-commands %sh{
        if [ "$kak_opt_lpr_sidebar_open" = "true" ]; then
            printf "lpr-sidebar-close\n"
        else
            printf "lpr-sidebar-open\n"
        fi
    }
}

# Internal: <ret> handler used in the sidebar's *lpr-files*. Parses
# the file row, routes the :edit to the main client.
define-command -hidden lpr-sidebar-jump %{
    evaluate-commands -draft %{
        execute-keys 'gh<a-l>'
        evaluate-commands %sh{
            line="$kak_selection"
            line=${line%$'\n'}
            path=$(printf '%s' "$line" | sed -n 's/^\[.\] \(.*\)  ([^)]*)$/\1/p')
            if [ -z "$path" ]; then
                printf "fail 'lpr-sidebar: not on a file line'\n"
                exit 0
            fi
            main="$kak_opt_lpr_main_client"
            if [ -z "$main" ]; then
                printf "fail 'lpr-sidebar: no main client recorded (run :lpr-start from the main pane first)'\n"
                exit 0
            fi
            printf "evaluate-commands -client '%s' %%{edit '%s/%s'}\n" \
                "$main" "$kak_opt_lpr_repo_root" "$path"
        }
    }
}

# --- stats dashboard (tier 1.5) ----------------------------------------

# :lpr-stats — open *lpr-stats* with a per-file summary, totals, and a
# reference list of every :lpr-* command with a brief description.
# Layout takes after `git diff --stat`'s shape for the file table and
# appends a static actions block so the user has an in-editor quick
# reference for the surface.
define-command lpr-stats \
    -docstring 'lpr-stats: open the review dashboard (file stats + actions)' %{
    lpr--ensure-daemon
    evaluate-commands %sh{
        resp=$(printf '{"kind":"session_stats"}\n' \
            | socat -t 10 - "UNIX-CONNECT:${kak_opt_lpr_socket}")
        kind=$(printf '%s' "$resp" | jq -r '.kind')
        if [ "$kind" = "error" ]; then
            msg=$(printf '%s' "$resp" | jq -r '.message' | sed -e 's/{/_/g' -e 's/}/_/g' -e 's/|/_/g')
            printf "fail %%|lpr-stats: %s|\n" "$msg"
            exit 0
        fi
        # Header + totals. Stays at the very top regardless of how
        # many files changed.
        header=$(printf '%s' "$resp" | jq -r '
            .json as $s
            | "Local PR review",
              "",
              "Session  \($s.session_id | .[0:8])  \($s.source_branch) ⇡ \($s.target_branch)",
              "Files    \($s.files_changed)    Lines  +\($s.total_added) -\($s.total_removed)",
              "Threads  \($s.threads_unresolved) unresolved, \($s.threads_resolved) resolved"
        ' 2>/dev/null)
        # Per-file rows — git-diff-stat-like, with a unicode bar scaled
        # to the max change count in the session for visual proportion.
        files=$(printf '%s' "$resp" | jq -r '
            .json as $s
            | ([$s.files[] | (.added + .removed)] | max // 1) as $max
            | $s.files[] |
                ((.added + .removed) as $total |
                 ($total * 30 / $max | floor) as $width |
                 "  \(.path | .[0:30] | . + (" " * (30 - length)))  +\(.added) -\(.removed)  " +
                 ("█" * (.added * $width / ($total + 1) | floor + 1)) +
                 ("░" * (.removed * $width / ($total + 1) | floor))
                )
        ' 2>/dev/null)
        if [ -z "$header" ]; then
            header="(no stats available)"
        fi
        if [ -z "$files" ]; then
            files="  (no changed files)"
        fi
        # Actions reference comes BEFORE the files list so it stays
        # readable on screen one even when the review has many files.
        actions='

Actions

  Start / resume a review        :lpr-start <base> [<compare>]
  (working-tree mode if no compare)
  Stop the active review         :lpr-stop
  Switch / list reviews          :lpr-list, :lpr-activate <id>, :lpr-delete <id>
  Show active review info        :lpr-status
  File list (also :lpr)          :lpr-files
  Toggle file reviewed flag      :lpr-mark-reviewed
  Open base-branch version       :lpr-show-base
  Add a comment on cursor line   :lpr-comment
  Edit existing thread           :lpr-comment-edit <id>
  Resolve / unresolve / delete   :lpr-resolve <id>, :lpr-unresolve <id>, :lpr-delete-thread <id>
  Jump between threads in file   :lpr-jump-next-comment, :lpr-jump-prev-comment
  Jump between diff hunks        :lpr-jump-next-hunk, :lpr-jump-prev-hunk
  Threads overview               :lpr-threads
  Toggle inline thread previews  :lpr-toggle-inline-threads
  Sidebar (file list, kak-tree)  :lpr-sidebar-toggle, :lpr-sidebar-open, :lpr-sidebar-close
  Export as markdown / json      :lpr-export-md, :lpr-export-md-clipboard, :lpr-export-json
  This dashboard                 :lpr-stats
'
        tmp=$(mktemp)
        { printf '%s\n' "$header";
          printf '%s' "$actions";
          printf '\nFiles\n\n%s\n' "$files"; } >"$tmp"
        printf "edit -scratch '*lpr-stats*'\n"
        printf "set-option buffer filetype lpr-stats\n"
        printf "execute-keys '%%d'\n"
        printf "execute-keys '!cat %s<ret>'\n" "$tmp"
        printf "nop %%sh{ rm -f '%s' }\n" "$tmp"
        printf "set-option buffer readonly true\n"
    }
}

