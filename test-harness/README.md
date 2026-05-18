# kasane test-harness

Shell-level integration test infrastructure for kasane plugins.
Models its shape on kakoune-lsp's `test/`.

## Quick start

Write a test at `<plugin>/tests/tmux/<name>.sh`:

    #!/bin/sh
    # REQUIRES: command -v git

    . "$KASANE_TEST_HARNESS/lib.sh"

    cat > .config/kak/kakrc <<'EOF'
    source "/path/to/your/plugin/kakrc/your-plugin.kak"
    EOF

    test_tmux_kasane_start 'edit hello.txt'
    test_sleep
    test_kak_type 'your-plugin-command'
    test_sleep_until "test_capture | grep -q 'expected output'"
    test_capture | tail -3
    # CHECK: expected output

Run it:

    kasane-test <plugin>/tests/tmux/<name>.sh

Run a directory:

    kasane-test <plugin>/tests/tmux/*.sh

Debug interactively by inserting `test_tmux attach` mid-script and
running the script directly without `kasane-test`. You'll land in
the live kasane at the test's exact state.

## Conventions

- `# REQUIRES: <cmd>` skip the test if `<cmd>` fails.
- `# CHECK: <pattern>` match the next line of stdout. Each CHECK is
  anchored to the full line (modulo surrounding whitespace), so trailing
  variable content needs `{{.*}}`. Literal text is escaped; `{{regex}}`
  embeds a regex within the line.

The vendored `littlecheck.py` does not support `CHECK-NOT` or
`CHECK-SAME` — only `CHECK` and `CHECKERR` (for stderr) are recognized.

## Helpers exposed by `lib.sh`

See `docs/plans/kasane-test-harness.md` for the full contract.
Key ones:

- `test_tmux_kasane_start <init>` — boot kasane in a fresh tmux pane.
- `test_tmux <args>` — wrapped tmux call.
- `test_capture` — `tmux capture-pane -p`.
- `test_sleep` — 1s normally, 10s in CI.
- `test_sleep_until <expr>` — poll up to 100s.
- `test_kak_send <cmds>` — pipe kakscript into the session daemon.
  Use for pure side-effect commands (set-option, define-command, etc.).
  Echo output from commands run this way has no client to render to.
- `test_kak_type <cmd>` — type a `:`-prompt command into the focused
  kak client via tmux. Use whenever the effect needs to be visible
  (echo, buffer switches, prompts).
