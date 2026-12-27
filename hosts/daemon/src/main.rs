//! Standalone UEE Sidecar Daemon (HTTP + WebSocket JSON-RPC 2.0).

use std::path::PathBuf;
use uee_api_http::{build_router, EngineContext};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = std::env::var("UEE_ADDR").unwrap_or_else(|_| "127.0.0.1:47821".into());
    let token = std::env::var("UEE_TOKEN").unwrap_or_else(|_| "miyuna-dev-token".into());
    let data_root = std::env::var("UEE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(".uee-data"));

    let ctx = EngineContext::bootstrap(data_root, token).await?;
    let app = build_router(ctx);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!("UEE Daemon listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}
