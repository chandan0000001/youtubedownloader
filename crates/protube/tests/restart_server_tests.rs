//! Isolated process: the restart flag must not affect other HTTP test targets.
use std::{net::IpAddr, time::Duration};

use protube::{
    auth::AuthManager,
    lifecycle,
    ports::{resolve_and_bind_listener, PortSpec},
    web::{serve_bound_until, ServerOptions},
};
use protube_core::{cleanup::CleanupManager, store::Store, ProTubeEngine};

#[tokio::test]
async fn idle_listener_observes_restart_without_another_connection() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("db.sqlite")).unwrap();
    let mut settings = store.get_settings().unwrap();
    settings.output_dir = temp.path().join("downloads").to_string_lossy().into();
    store.save_settings(settings).unwrap();
    let cleanup = CleanupManager::with_limits(
        Some(temp.path().join("stage")),
        Duration::from_secs(60),
        1024 * 1024,
    );
    let engine = ProTubeEngine::with_parts(store, cleanup);
    let bound = resolve_and_bind_listener(IpAddr::from([127, 0, 0, 1]), PortSpec::Auto, false)
        .await
        .unwrap();
    let port = bound.actual_port;
    let auth = AuthManager::try_new_for_port(false, false, None, Some(port)).unwrap();
    let (shutdown, receiver) = tokio::sync::watch::channel(false);
    let mut server = tokio::spawn(serve_bound_until(
        engine,
        ServerOptions {
            port: PortSpec::Auto,
            lan_mode: false,
            pairing_code: None,
            auto_open: false,
            allow_insecure_http: false,
            tls_cert: None,
            tls_key: None,
            allow_remote_settings: false,
        },
        bound,
        auth,
        None,
        None,
        Some(receiver),
    ));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let response = client
        .get(format!("http://127.0.0.1:{port}/api/jobs"))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let _ = response.bytes().await.unwrap();
    // The request completed on a keep-alive connection; no more network traffic
    // or external shutdown signal may be needed to observe the restart flag.
    tokio::task::yield_now().await;
    lifecycle::request_restart();
    match tokio::time::timeout(Duration::from_secs(2), &mut server).await {
        Ok(result) => result.unwrap().unwrap(),
        Err(_) => {
            let _ = shutdown.send(true);
            let _ = tokio::time::timeout(Duration::from_secs(2), &mut server).await;
            server.abort();
            panic!(
                "Idle listener missed the restart request; another connection must not be required"
            );
        }
    }
}
