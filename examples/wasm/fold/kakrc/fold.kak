# Fold plugin kakrc.
#
# Pairs with the `fold` wasm plugin. Defines user-facing commands that
# publish fold requests via window-local `ui_options`; the plugin observes
# them through `host_state::get_ui_option("kasane_fold_request")`.
#
# Source this from a kasane.kak (or directly from kakrc) once the fold
# plugin is installed in the WASM bundled set.

# :fold-indent — compute fold ranges from buffer indentation and start
# rendering them as collapsed regions. Repeat invocations are a no-op
# unless the buffer was modified in between (the plugin auto-clears
# stale ranges on `BufferContent` dirty flags); to force a refresh,
# run `:fold-clear` first.
define-command -override fold-indent \
    -docstring 'fold-indent: collapse ranges by indentation level' %{
    set-option -add window ui_options "kasane_fold_request=indent"
}

# :fold-clear — drop all fold ranges so the buffer renders flat.
# Idempotent.
define-command -override fold-clear \
    -docstring 'fold-clear: drop all active folds' %{
    set-option -add window ui_options "kasane_fold_request=clear"
}
