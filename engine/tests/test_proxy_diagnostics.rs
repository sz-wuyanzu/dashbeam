use engine::{diagnose_network, ProxyConfigArg};

#[tokio::test]
async fn e2e_diagnose_network_modes_and_relay_reachability() {
    let sys_diag = diagnose_network(
        None,
        None,
        Some(ProxyConfigArg {
            mode: "system".to_string(),
            url: None,
        }),
    )
    .await
    .expect("diagnose_network system mode should not fail");
    assert_eq!(sys_diag.configured_proxy_mode, "system");
    assert!(
        sys_diag.relay_connected,
        "expected system mode relay to be reachable, got: {sys_diag:?}"
    );
    assert!(sys_diag.relay_url.is_some());
    assert!(sys_diag.relay_latency_ms.is_some());

    let direct_diag = diagnose_network(
        None,
        None,
        Some(ProxyConfigArg {
            mode: "direct".to_string(),
            url: None,
        }),
    )
    .await
    .expect("diagnose_network direct mode should not fail");
    assert_eq!(direct_diag.configured_proxy_mode, "direct");
    assert_eq!(direct_diag.effective_proxy_url, None);
    assert_eq!(direct_diag.proxy_source.as_deref(), Some("direct"));
    assert!(
        direct_diag.relay_connected,
        "expected direct mode relay to be reachable, got: {direct_diag:?}"
    );

    let invalid_custom = diagnose_network(
        None,
        None,
        Some(ProxyConfigArg {
            mode: "custom".to_string(),
            url: Some("socks5://127.0.0.1:1080".to_string()),
        }),
    )
    .await
    .expect("diagnose_network invalid custom should report warning");
    assert!(
        invalid_custom
            .warnings
            .iter()
            .any(|w| w == "custom_proxy_invalid"),
        "expected custom_proxy_invalid warning, got: {:?}",
        invalid_custom.warnings
    );
}
