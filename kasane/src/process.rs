//! Kakoune child process management: spawning, I/O piping, exit code propagation.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use kasane_core::session::SessionSpec;

thread_local! {
    static LAST_KAK_EXIT_CODE: Cell<Option<i32>> = const { Cell::new(None) };
}

/// Writer half: wraps Kakoune's stdin as a `Write` impl.
pub struct KakouneWriter {
    stdin: ChildStdin,
}

impl Write for KakouneWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.stdin.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stdin.flush()
    }
}

/// Reader half: reads JSON-RPC lines from Kakoune's stdout.
pub struct KakouneReader {
    stdout: BufReader<ChildStdout>,
}

impl std::io::Read for KakouneReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.stdout.read(buf)
    }
}

impl BufRead for KakouneReader {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.stdout.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        self.stdout.consume(amt);
    }
}

/// Handle to the Kakoune child process.
/// Waits for the child on drop.
pub struct KakouneChild {
    child: Child,
}

impl KakouneChild {
    pub fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.child.wait()
    }
}

impl Drop for KakouneChild {
    fn drop(&mut self) {
        let code = self.child.wait().ok().and_then(|status| {
            if status.success() {
                None
            } else {
                Some(status.code().unwrap_or(1))
            }
        });
        LAST_KAK_EXIT_CODE.with(|cell| cell.set(code));
    }
}

/// Returns the exit code of the last dropped KakouneChild, if it exited with failure.
pub fn last_kak_exit_code() -> Option<i32> {
    LAST_KAK_EXIT_CODE.with(|cell| cell.get())
}

/// Spawn a Kakoune process from a pre-configured Command and return split handles.
fn start_kakoune(mut cmd: Command) -> Result<(KakouneReader, KakouneWriter, KakouneChild)> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "kak binary not found. Kasane requires Kakoune.\n\
                 \n\
                 Install Kakoune: https://kakoune.org\n\
                 \n\
                 Arch:   pacman -S kakoune\n\
                 Debian: apt install kakoune\n\
                 macOS:  brew install kakoune\n\
                 Nix:    nix-env -i kakoune"
            )
        } else {
            anyhow::anyhow!("failed to spawn kak: {e}")
        }
    })?;

    let stdin = child.stdin.take().context("failed to get kak stdin")?;
    let stdout = child.stdout.take().context("failed to get kak stdout")?;

    Ok((
        KakouneReader {
            stdout: BufReader::new(stdout),
        },
        KakouneWriter { stdin },
        KakouneChild { child },
    ))
}

/// Spawn Kakoune and return split reader/writer handles.
pub fn spawn_kakoune(args: &[String]) -> Result<(KakouneReader, KakouneWriter, KakouneChild)> {
    spawn_kakoune_for_spec(&SessionSpec::primary(None, args.to_vec()))
}

/// Kakoune init command injected via `-e` to propagate buffer/window metadata
/// through `ui_options`.
///
/// - `remove-hooks` + `hook -group`: idempotent (safe on `-c` reconnect)
/// - `set-option -add`: preserves existing ui_options (e.g. kak-lsp filetype)
/// - Quoted values: handles paths with spaces
///
/// Hooks:
/// - `WinDisplay` fires on `:edit`/`:buffer` switches.
/// - `NormalIdle`/`InsertIdle` fire after kak goes idle following keystroke
///   processing. Idle (not `NormalKey`/`InsertKey`) because per-key hooks
///   observe `%val{window_range}` *before* kak scrolls the viewport to follow
///   the cursor; idle hooks see the post-scroll state. ~50 ms latency before
///   the scrollbar refreshes, imperceptible in practice.
/// - `WinResize` fires on window resize.
///
/// **Every hook sets all four keys**, not just the scroll geometry pair.
/// Necessary because `WinDisplay` does **not** fire for files passed on
/// the kak command line at startup — only for runtime `:edit`/`:buffer`
/// switches. Without the idle hooks pulling `%val{buffile}` themselves,
/// plugins gated on `kasane_buffile` (git-diff, pane_manager, tree) would
/// never see the focused file's path on the very first buffer kasane
/// loads. Idempotent: `set-option -add` for a strmap replaces by key.
///
/// Published values:
/// - `kasane_buffile`, `kasane_bufname` — focused buffer identity.
/// - `kasane_window_range` — `<line> <col> <rows> <cols>` of the visible
///   window (1-indexed).
/// - `kasane_buf_line_count` — total buffer line count.
const KASANE_INIT_COMMAND: &str = "\
    remove-hooks global kasane-meta; \
    hook -group kasane-meta global WinDisplay .* %{ \
        set-option -add window ui_options \
            \"kasane_buffile=%val{buffile}\" \
            \"kasane_bufname=%val{bufname}\" \
            \"kasane_window_range=%val{window_range}\" \
            \"kasane_buf_line_count=%val{buf_line_count}\" \
    }; \
    hook -group kasane-meta global NormalIdle .* %{ \
        set-option -add window ui_options \
            \"kasane_buffile=%val{buffile}\" \
            \"kasane_bufname=%val{bufname}\" \
            \"kasane_window_range=%val{window_range}\" \
            \"kasane_buf_line_count=%val{buf_line_count}\" \
    }; \
    hook -group kasane-meta global InsertIdle .* %{ \
        set-option -add window ui_options \
            \"kasane_buffile=%val{buffile}\" \
            \"kasane_bufname=%val{bufname}\" \
            \"kasane_window_range=%val{window_range}\" \
            \"kasane_buf_line_count=%val{buf_line_count}\" \
    }; \
    hook -group kasane-meta global WinResize .* %{ \
        set-option -add window ui_options \
            \"kasane_buffile=%val{buffile}\" \
            \"kasane_bufname=%val{bufname}\" \
            \"kasane_window_range=%val{window_range}\" \
            \"kasane_buf_line_count=%val{buf_line_count}\" \
    }";

fn kak_command_argv(spec: &SessionSpec) -> Vec<String> {
    let mut argv = vec!["-ui".to_string(), "json".to_string()];

    // Kakoune accepts only one `-e` switch (it errors with
    // "Fatal error: switch '-e' specified more than once" on a
    // duplicate). Plugins that spawn pane clients (tree, fuzzy
    // finder, etc.) need to ship their own init script alongside
    // the kasane metadata-propagation hook below. Scan spec.args
    // for an existing `-e <cmd>` and, if present, merge it with
    // `KASANE_INIT_COMMAND` separated by `;` — the two commands are
    // independent statements, so merging preserves semantics.
    let mut combined_init = KASANE_INIT_COMMAND.to_string();
    let mut filtered_args: Vec<String> = Vec::with_capacity(spec.args.len());
    let mut iter = spec.args.iter();
    while let Some(arg) = iter.next() {
        if arg == "-e" {
            if let Some(user_cmd) = iter.next() {
                combined_init.push(';');
                combined_init.push(' ');
                combined_init.push_str(user_cmd);
            }
        } else {
            filtered_args.push(arg.clone());
        }
    }

    argv.push("-e".to_string());
    argv.push(combined_init);
    argv.extend(filtered_args);
    argv
}

/// Spawn Kakoune for a specific managed session.
pub fn spawn_kakoune_for_spec(
    spec: &SessionSpec,
) -> Result<(KakouneReader, KakouneWriter, KakouneChild)> {
    let mut cmd = Command::new("kak");
    cmd.args(kak_command_argv(spec));
    start_kakoune(cmd)
}

/// Handle to a headless Kakoune daemon (`kak -d`).
///
/// Does **not** kill the daemon on drop — if kasane panics, the daemon
/// survives and the user can reconnect with `kasane -c <session>`.
/// Normal shutdown calls [`DaemonHandle::kill`] explicitly.
pub struct DaemonHandle {
    child: Child,
    session_name: String,
}

impl DaemonHandle {
    /// Poll until the daemon's session appears in `kak -l` output.
    pub fn wait_ready(&mut self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            let output = Command::new("kak").arg("-l").output()?;
            let listing = String::from_utf8_lossy(&output.stdout);
            if listing.lines().any(|line| line.trim() == self.session_name) {
                return Ok(());
            }
            if let Some(status) = self.child.try_wait()? {
                bail!("kakoune daemon exited immediately ({status})");
            }
            if Instant::now() >= deadline {
                bail!(
                    "timeout waiting for kakoune daemon session '{}'",
                    self.session_name
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Gracefully shut down the daemon, falling back to kill.
    pub fn kill(&mut self) {
        // Fast path: daemon already dead (e.g. user ran :kill)
        if let Ok(Some(_)) = self.child.try_wait() {
            return;
        }

        // Try graceful shutdown via `kak -p <session> <<< kill!`.
        // `kill!` is Kakoune's actual daemon-terminate command (commands.cc);
        // the previous spelling `kill-session` did not exist, was silently
        // dropped by the daemon, and we always fell through to SIGKILL —
        // skipping KakEnd hooks (`:` prompt history persistence, kak-lsp
        // lsp-exit, etc.). The bang variant skips the modified-buffers
        // refusal that `kill` does on its own.
        let _ = Command::new("kak")
            .arg("-p")
            .arg(&self.session_name)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .and_then(|mut p| {
                if let Some(ref mut stdin) = p.stdin {
                    let _ = stdin.write_all(b"kill!\n");
                }
                p.wait()
            });

        // Wait briefly for kakoune to process kill! and run KakEnd hooks.
        // Most hooks complete within 200ms. Hooks that take longer (e.g.
        // kak-lsp's lsp-exit) are interrupted, but LSP servers handle client
        // disconnect gracefully per the LSP specification.
        let deadline = Instant::now() + Duration::from_millis(200);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => break,
            }
        }

        // Fallback: forcibly kill and reap
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    pub fn session_name(&self) -> &str {
        &self.session_name
    }
}

/// Check whether a Kakoune session is listed in `kak -l` output.
pub fn is_session_alive(session_name: &str) -> bool {
    Command::new("kak")
        .arg("-l")
        .output()
        .ok()
        .is_some_and(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .any(|line| line.trim() == session_name)
        })
}

/// Spawn a headless Kakoune daemon: `kak -d -s <session_name> [daemon_args...]`.
pub fn spawn_kakoune_daemon(session_name: &str, daemon_args: &[String]) -> Result<DaemonHandle> {
    let mut cmd = Command::new("kak");
    cmd.arg("-d")
        .arg("-s")
        .arg(session_name)
        .args(daemon_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());

    let child = cmd.spawn().context("failed to spawn kakoune daemon")?;

    Ok(DaemonHandle {
        child,
        session_name: session_name.to_string(),
    })
}

/// Replace the current process with kak, passing through all arguments.
/// This function never returns on success.
pub fn exec_kak(args: &[String]) -> ! {
    use std::os::unix::process::CommandExt;

    let mut cmd = Command::new("kak");
    cmd.args(args);
    let err = cmd.exec();
    eprintln!("error: failed to exec kak: {err}");
    std::process::exit(1);
}

/// Get the kak version string for display.
pub fn get_kak_version() -> String {
    match Command::new("kak").arg("-version").output() {
        Ok(output) => String::from_utf8_lossy(&output.stdout).trim().to_string(),
        Err(_) => "kak not found".to_string(),
    }
}

/// Minimum dated Kakoune release Kasane's protocol parser supports.
/// Mirrors the message in `kasane-core/src/protocol/parse.rs` (OldProtocol).
const REQUIRED_KAK_VERSION: (u16, u16, u16) = (2026, 4, 12);

/// Verify the `kak` on PATH is new enough before we spawn a session.
///
/// Returns Ok for tagged releases ≥ v2026.04.12 and for unparseable strings
/// (e.g. master/dev builds like `kak unknown`) — those still get caught by the
/// runtime `set_cursor` check in the protocol parser, but for tagged releases
/// failing fast with an actionable message beats a cryptic `OldProtocol` after
/// the daemon is already up.
pub fn verify_kak_version() -> Result<()> {
    let output = Command::new("kak").arg("-version").output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "kak binary not found. Kasane requires Kakoune.\n\
                 \n\
                 Install Kakoune: https://kakoune.org"
            )
        } else {
            anyhow::anyhow!("failed to run `kak -version`: {e}")
        }
    })?;
    let raw = String::from_utf8_lossy(&output.stdout);
    let line = raw.lines().next().unwrap_or("").trim();
    if let Some(found) = parse_dated_kak_version(line)
        && found < REQUIRED_KAK_VERSION
    {
        let (ry, rm, rd) = REQUIRED_KAK_VERSION;
        let (fy, fm, fd) = found;
        bail!(
            "Kakoune v{fy:04}.{fm:02}.{fd:02} is too old for Kasane.\n\
             Kasane requires Kakoune v{ry:04}.{rm:02}.{rd:02} or later.\n\
             Update Kakoune: https://github.com/mawww/kakoune"
        );
    }
    Ok(())
}

/// Parse a dated Kakoune version like `Kakoune v2026.04.12` into `(year, month, day)`.
/// Returns None for development builds, empty input, or any string without a `vYYYY.MM.DD` token.
fn parse_dated_kak_version(s: &str) -> Option<(u16, u16, u16)> {
    let token = s.split_whitespace().find(|w| {
        w.starts_with('v') && w[1..].chars().next().is_some_and(|c| c.is_ascii_digit())
    })?;
    let mut parts = token.trim_start_matches('v').split('.');
    let y = parts.next()?.parse().ok()?;
    let m = parts.next()?.parse().ok()?;
    let d = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((y, m, d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_session_spec_does_not_add_connect_flag() {
        let spec = SessionSpec::primary(None, vec!["file.txt".to_string()]);
        let argv = kak_command_argv(&spec);

        assert_eq!(argv[0], "-ui");
        assert_eq!(argv[1], "json");
        assert_eq!(argv[2], "-e");
        assert_eq!(argv[3], KASANE_INIT_COMMAND);
        assert_eq!(argv[4], "file.txt");
        assert_eq!(argv.len(), 5);
    }

    #[test]
    fn connect_flag_from_args_is_preserved() {
        let spec = SessionSpec::primary(
            Some("project".to_string()),
            vec![
                "-c".to_string(),
                "project".to_string(),
                "file.txt".to_string(),
            ],
        );
        let argv = kak_command_argv(&spec);

        assert_eq!(&argv[0..4], &["-ui", "json", "-e", KASANE_INIT_COMMAND]);
        assert_eq!(&argv[4..], &["-c", "project", "file.txt"]);
    }

    #[test]
    fn named_session_flag_from_args_is_preserved() {
        let spec = SessionSpec::primary(
            Some("myses".to_string()),
            vec![
                "-s".to_string(),
                "myses".to_string(),
                "file.txt".to_string(),
            ],
        );
        let argv = kak_command_argv(&spec);

        assert_eq!(&argv[0..4], &["-ui", "json", "-e", KASANE_INIT_COMMAND]);
        assert_eq!(&argv[4..], &["-s", "myses", "file.txt"]);
    }

    #[test]
    fn plain_file_open_has_no_session_flags() {
        let spec = SessionSpec::primary(None, vec!["file.txt".to_string()]);
        let argv = kak_command_argv(&spec);

        assert_eq!(&argv[0..4], &["-ui", "json", "-e", KASANE_INIT_COMMAND]);
        assert_eq!(&argv[4..], &["file.txt"]);
    }

    #[test]
    fn kasane_init_command_publishes_scroll_options() {
        // The init command must register hooks that push window_range and
        // buf_line_count into ui_options on the events that change them.
        // Plugins (scrollbar, future minimap, etc.) depend on these keys
        // being kept fresh.
        assert!(KASANE_INIT_COMMAND.contains("kasane_window_range=%val{window_range}"));
        assert!(KASANE_INIT_COMMAND.contains("kasane_buf_line_count=%val{buf_line_count}"));
        // Bootstrap on initial display.
        assert!(KASANE_INIT_COMMAND.contains("WinDisplay"));
        // Ongoing tracking through scrolling — NormalIdle/InsertIdle so the
        // hook observes the post-scroll window_range, not the pre-scroll one.
        assert!(KASANE_INIT_COMMAND.contains("NormalIdle"));
        assert!(KASANE_INIT_COMMAND.contains("InsertIdle"));
        // Resize.
        assert!(KASANE_INIT_COMMAND.contains("WinResize"));
    }

    #[test]
    fn kasane_init_command_merges_with_user_e_arg() {
        // Kakoune rejects duplicate `-e` switches with a fatal error,
        // so kasane's init command and any user/plugin `-e <cmd>` must
        // collapse into a single combined `-e` separated by `;`.
        let spec = SessionSpec::primary(
            None,
            vec![
                "-e".to_string(),
                "colorscheme gruvbox".to_string(),
                "file.txt".to_string(),
            ],
        );
        let argv = kak_command_argv(&spec);

        // Single -e at index 2-3 with kasane init + user cmd merged.
        assert_eq!(argv[2], "-e");
        let combined = format!("{}; colorscheme gruvbox", KASANE_INIT_COMMAND);
        assert_eq!(argv[3], combined);
        assert_eq!(argv[4], "file.txt");
        // No second -e in the argv.
        assert_eq!(argv.iter().filter(|a| a.as_str() == "-e").count(), 1);
    }

    #[test]
    fn parses_tagged_release_string() {
        assert_eq!(
            parse_dated_kak_version("Kakoune v2026.04.12"),
            Some((2026, 4, 12))
        );
        assert_eq!(
            parse_dated_kak_version("Kakoune v2024.05.10"),
            Some((2024, 5, 10))
        );
    }

    #[test]
    fn rejects_dev_and_garbage_versions() {
        assert_eq!(parse_dated_kak_version(""), None);
        assert_eq!(parse_dated_kak_version("Kakoune unknown"), None);
        assert_eq!(parse_dated_kak_version("kak master-3dd6f30d"), None);
        assert_eq!(parse_dated_kak_version("Kakoune v2024"), None);
        assert_eq!(parse_dated_kak_version("Kakoune v2024.05.10.1"), None);
        assert_eq!(parse_dated_kak_version("v"), None);
    }

    #[test]
    fn ordering_matches_calendar_order() {
        let new = parse_dated_kak_version("Kakoune v2026.04.12").unwrap();
        let old = parse_dated_kak_version("Kakoune v2024.05.10").unwrap();
        assert!(old < new);
        assert!(old < REQUIRED_KAK_VERSION);
        assert!(new == REQUIRED_KAK_VERSION);
    }
}
