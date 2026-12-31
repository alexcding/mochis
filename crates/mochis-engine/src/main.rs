use anyhow::{Context, Result};
use mochis_engine::{Config, Host, http};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

fn main() -> Result<()> {
    let config = Config::read(std::env::args().skip(1), |key| std::env::var(key).ok())?;
    // The secret opens the engine's admin API. The bots, and the apps' programs, start from the engine's own
    // environment, so it leaves that before any of them can.
    // SAFETY: no other thread is running yet: the runtime starts below.
    unsafe { std::env::remove_var("OPENBOT_LOCAL_SERVER_SECRET") };
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(serve(config))
}

async fn serve(config: Config) -> Result<()> {
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).init();
    let listener = TcpListener::bind("127.0.0.1:0").await.context("no port on this Mac")?;
    let url = format!("http://{}", listener.local_addr()?);
    let host = Host::start(config, &url).await?;
    let app = http::router(host.clone());
    // The app reads this line, then connects.
    println!("OPENBOT_LOCAL_SERVER_READY {}", serde_json::json!({"serverId": host.id(), "apiUrl": url}));
    tokio::select! {
        done = axum::serve(listener, app) => done?,
        () = asked_to_stop() => {}
    }
    host.shutdown().await;
    // Done: a read of stdin that is still waiting would hold up the runtime's own end, so it isn't waited for.
    std::process::exit(0)
}

/// The app said so, or is gone: its end of our input closes with it.
async fn asked_to_stop() {
    let app_gone = async {
        let (mut input, mut rest) = (tokio::io::stdin(), [0; 1024]);
        while input.read(&mut rest).await.is_ok_and(|n| n > 0) {}
    };
    let mut terminate = signal(SignalKind::terminate()).expect("a signal handler");
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
        () = app_gone => {}
    }
    // If stopping takes too long, the engine ends anyway.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(5));
        std::process::exit(0)
    });
}
