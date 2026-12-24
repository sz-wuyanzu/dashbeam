mod config;
mod http;
mod qr;
mod state;
mod sys;

use std::sync::Arc;

use anyhow::Context;
use native::{EventEmitter, NodeService, TransferHistoryStore};
use protocol::{DiscoveryModeOption, ProxyModeOption};
use tokio::net::TcpListener;

use crate::config::ServerConfig;
use crate::state::{ServerEventEmitter, ServerState};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cfg = ServerConfig::from_env()?;
    std::fs::create_dir_all(&cfg.data_dir)
        .with_context(|| format!("create data dir {}", cfg.data_dir.display()))?;
    std::fs::create_dir_all(&cfg.inbox_dir)
        .with_context(|| format!("create inbox dir {}", cfg.inbox_dir.display()))?;

    let history = Arc::new(TransferHistoryStore::new(&cfg.data_dir));
    let swept = history.mark_interrupted().unwrap_or(0);
    if swept > 0 {
        tracing::info!(swept, "marked interrupted transfers from previous run");
    }

    let emitter = Arc::new(ServerEventEmitter::new(tokio::runtime::Handle::current()));
    let app_handle: Option<Arc<dyn EventEmitter>> = Some(emitter.clone());

    let node = Arc::new(
        NodeService::start_with_proxy_and_chat_store(
            &cfg.data_dir,
            cfg.relay_mode()?,
            DiscoveryModeOption::Default,
            ProxyModeOption::System,
            cfg.discoverability,
            app_handle,
            Arc::new(native::ChatStore::new(&cfg.data_dir)),
        )
        .await
        .context("start DashBeam node service")?,
    );

    if let Some(name) = &cfg.device_name {
        if let Err(err) = node.set_device_display_name(name) {
            tracing::warn!(name = %name, error = %err, "failed to apply DASHBEAM_DEVICE_NAME");
        }
    }

    let info = node.device_info();
    tracing::info!(
        device = %info.display_name,
        endpoint_id = %info.endpoint_id,
        data_dir = %cfg.data_dir.display(),
        inbox_dir = %cfg.inbox_dir.display(),
        "dashbeam-server node ready"
    );

    let state = Arc::new(ServerState::new(cfg.clone(), node.clone(), history));
    emitter.bind_state(Arc::clone(&state));

    if cfg.open_pairing_on_start {
        if let Err(err) = state.open_pairing(Some(cfg.pair_ttl_secs)).await {
            tracing::warn!("failed to open pairing window on startup: {err}");
        }
    }

    let listener = TcpListener::bind(cfg.http_addr)
        .await
        .with_context(|| format!("bind HTTP UI on {}", cfg.http_addr))?;
    tracing::info!(
        url = %format!("http://{}", cfg.http_addr),
        auth_enabled = cfg.web_token.is_some(),
        "Web UI listening"
    );

    let http_task = tokio::spawn(http::serve(listener, Arc::clone(&state)));

    wait_for_shutdown_signal().await;
    tracing::info!("shutting down dashbeam-server");
    http_task.abort();
    if let Err(err) = node.shutdown().await {
        tracing::warn!("node shutdown error: {err}");
    }
    Ok(())
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = term.recv() => {},
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
