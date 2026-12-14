//! Binary entry point for the `rtkk` pure HTTP/SSE Daemon.

#[tokio::main]
async fn main() {
    let result = rtkk::args::run_daemon_cli().await;
    rtkk::logging::shutdown_logging();
    if let Err(e) = result {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}
