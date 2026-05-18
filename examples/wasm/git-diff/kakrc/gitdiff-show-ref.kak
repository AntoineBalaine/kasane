# gitdiff-show-ref: open `git diff <ref> -- <current-file>` output in a
# scratch buffer with filetype=diff. Replaces the kasane git-diff plugin's
# old composer/viewer flow with vanilla kak semantics: the result is a
# real buffer the user can search, scroll, write to file, copy from, etc.
#
# Usage:
#   :gitdiff-show-ref        — diff against HEAD
#   :gitdiff-show-ref main   — diff against `main`
#
# Source this file from your kakrc, or paste the body inline.

define-command -override \
    -params 0..1 \
    -docstring 'gitdiff-show-ref [ref]: open `git diff <ref>` for the current buffer in a scratch *gitdiff* buffer.' \
    gitdiff-show-ref %{
    evaluate-commands %sh{
        ref="${1:-HEAD}"
        if [ -z "$kak_buffile" ]; then
            printf "fail 'gitdiff-show-ref: no file associated with buffer'\n"
            exit 0
        fi
        dir=$(dirname -- "$kak_buffile")
        name=$(basename -- "$kak_buffile")
        # Stash output in a temp file so we don't have to escape it for kak.
        tmp=$(mktemp)
        (cd -- "$dir" && git diff --no-color -U3 "$ref" -- "$name") >"$tmp" 2>&1
        # Single-quote-escape ref + tmp for the splice below.
        esc_ref=$(printf '%s' "$ref" | sed "s/'/''/g")
        esc_tmp=$(printf '%s' "$tmp" | sed "s/'/''/g")
        printf "edit -scratch '*gitdiff:%s*'\n" "$esc_ref"
        printf "execute-keys '%%d'\n"
        printf "execute-keys '!cat %s<ret>'\n" "$esc_tmp"
        printf "set-option buffer filetype diff\n"
        printf "set-option buffer readonly true\n"
        printf "nop %%sh{ rm -- '%s' }\n" "$esc_tmp"
    }
}
