use anyhow::{Context, Result};
use kasane_git_daemon::serve;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut kak_session: Option<String> = None;
    let mut repo: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--kak-session" => {
                kak_session = Some(args.next().context("--kak-session expects a value")?);
            }
            "--repo" => {
                repo = Some(args.next().context("--repo expects a value")?);
            }
            other => {
                anyhow::bail!("unknown argument: {other}");
            }
        }
    }
    let kak_session = kak_session.context("--kak-session is required")?;
    let repo = repo.context("--repo is required (absolute path to the git working tree)")?;
    serve(&kak_session, &repo)
}
