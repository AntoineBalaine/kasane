use std::path::PathBuf;

use anyhow::{Context, Result};
use kasane_lpr_daemon::socket::run_server;

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut socket: Option<PathBuf> = None;
    let mut repo: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => socket = args.next().map(PathBuf::from),
            "--repo" => repo = args.next().map(PathBuf::from),
            other => return Err(anyhow::anyhow!("unknown arg {other}")),
        }
    }
    let socket = socket.context("--socket required")?;
    let repo = repo.context("--repo required")?;
    run_server(socket, repo).await
}
