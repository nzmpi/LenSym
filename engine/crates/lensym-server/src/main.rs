//! `lensym-server`: serves `EngineService` over gRPC.
//!
//! Environment: `LENSYM_ENGINE_ADDR` (default `127.0.0.1:50051`), `LENSYM_RESULTS_DIR`
//! (default `./results`). On SIGTERM or Ctrl-C it cancels all runs, finishes the
//! running run's sink, and exits.

use std::net::SocketAddr;
use std::path::PathBuf;

use lensym_proto::v1::engine_service_server::EngineServiceServer;
use lensym_server::{ENGINE_VERSION, Engine, GIT_SHA, REMEMBERED_RUNS, open_sink};
use tokio::signal::unix::{SignalKind, signal};
use tonic::transport::Server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr: SocketAddr = std::env::var("LENSYM_ENGINE_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:50051".into())
        .parse()?;
    let results = std::env::var_os("LENSYM_RESULTS_DIR").map_or("results".into(), PathBuf::from);
    let engine = Engine::new(open_sink(results), REMEMBERED_RUNS);
    let mut term = signal(SignalKind::terminate())?;

    eprintln!("lensym-server {ENGINE_VERSION} ({GIT_SHA}) listening on {addr}");
    let stopping = engine.clone();
    Server::builder()
        .add_service(EngineServiceServer::new(engine.clone()))
        .serve_with_shutdown(addr, async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            eprintln!("shutting down: cancelling runs");
            stopping.cancel_all();
        })
        .await?;
    engine.wait_idle().await;
    Ok(())
}
