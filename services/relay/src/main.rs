use anyhow::Result;
use clap::Parser;
use std::{io::Write, net::SocketAddr};

/// Passes sealed messages between Langrad on a computer and its paired
/// browsers. It cannot read them and keeps nothing.
#[derive(Parser)]
#[command(name = "relay", version)]
struct Args {
    /// Where to listen. Other addresses than this computer's own need a
    /// program in front that adds encryption (TLS).
    #[arg(long, default_value = "127.0.0.1:4720")]
    listen: SocketAddr,
    /// Address of a web page whose visitors may connect, such as
    /// https://example.org. Repeat for more. Without it no browser may.
    #[arg(long = "origin")]
    origins: Vec<String>,
    /// Requests come through a proxy that puts the visitor's address last in
    /// X-Forwarded-For. Without such a proxy visitors could invent theirs.
    #[arg(long)]
    behind_proxy: bool,
    /// Connections at the same time
    #[arg(long, default_value_t = 1000)]
    connections: usize,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let limits = relay::Limits {
        connections: args.connections,
        ..Default::default()
    };
    let config = relay::Config {
        listen: args.listen,
        origins: args.origins,
        behind_proxy: args.behind_proxy,
        limits,
    };
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let relay = relay::start(config).await?;
        println!("listening on {}", relay.address);
        std::io::stdout().flush()?;
        asked_to_stop().await?;
        println!("stopping");
        relay.stop().await;
        println!("stopped");
        Ok(())
    })
}

#[cfg(unix)]
async fn asked_to_stop() -> Result<()> {
    use anyhow::Context;
    use tokio::signal::unix::{SignalKind, signal};
    let mut end = signal(SignalKind::terminate()).context("listening for signals")?;
    tokio::select! {
        r = tokio::signal::ctrl_c() => r?,
        _ = end.recv() => {}
    }
    Ok(())
}

#[cfg(not(unix))]
async fn asked_to_stop() -> Result<()> {
    Ok(tokio::signal::ctrl_c().await?)
}
