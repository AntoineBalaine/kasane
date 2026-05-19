use anyhow::{Context, Result};
use kasane_poc_daemon::serve;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut kak_session: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--kak-session" => {
                kak_session = args
                    .next()
                    .context("--kak-session expects a value")?
                    .into();
            }
            other => {
                anyhow::bail!("unknown argument: {other}");
            }
        }
    }
    let kak_session = kak_session.context("--kak-session is required")?;
    serve(&kak_session)
}
