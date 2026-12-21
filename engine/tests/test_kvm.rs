//! Pure-Rust KVM QUIC transport & security-gate integration tests.
//!
//! Runs completely offline with `RelayMode::Disabled` over local IP loopback.

mod common;

use std::time::Duration;

use engine::{
    inspect_connection_link, read_kvm_message, write_kvm_message, Discoverability,
    DiscoveryModeOption, KvmClipboardPayload, KvmControlMessage, KvmEdge, KvmInputEvent,
    KvmMouseButton, KvmOs, KvmScreenMetrics, KvmTransportPath, NodeService, KVM_PROTOCOL_VERSION,
};
use iroh::endpoint::RelayMode;
use tokio::sync::mpsc;

async fn spawn_lan_node(name: &str) -> (NodeService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = NodeService::start(
        dir.path(),
        RelayMode::Disabled,
        DiscoveryModeOption::Default,
        Discoverability::Everyone,
        None,
    )
    .await
    .expect("start offline LAN NodeService");
    service
        .set_device_display_name(name)
        .expect("set display name");
    (service, dir)
}

#[tokio::test]
async fn unpaired_peer_is_rejected_on_kvm_alpn_even_when_discoverable_and_pairing_open() {
    let (controller, _dir_a) = spawn_lan_node("Controller Mac").await;
    let (controlled, _dir_b) = spawn_lan_node("Controlled Win").await;

    // Even when pairing host is open AND discoverability is Everyone, KVM_ALPN
    // must strictly reject unpaired peers at the QUIC handshake hook.
    let _ticket = controlled
        .start_pairing_host(Some(60))
        .await
        .expect("open pairing host");

    let (tx, mut rx) = mpsc::unbounded_channel();
    controlled.set_kvm_inbound_handler(Some(tx)).await;

    let target_addr = controlled.endpoint_addr().await;
    let dial = controller.connect_kvm_to_addr(target_addr).await;
    match dial {
        Err(_) => {}
        Ok(conn) => {
            // Server rejects in `after_handshake` and sends QUIC APPLICATION_CLOSE(403).
            let close_err = tokio::time::timeout(Duration::from_secs(3), conn.closed())
                .await
                .expect("unpaired KVM connection must be closed by server");
            let err_text = format!("{close_err}");
            assert!(
                err_text.contains("403") || err_text.contains("unauthorized"),
                "expected 403 unauthorized close reason, got: {err_text}"
            );
        }
    }

    let leaked = tokio::time::timeout(Duration::from_millis(250), rx.recv()).await;
    assert!(
        leaked.is_err(),
        "unpaired peer must never reach KVM inbound handler"
    );

    let _ = controller.shutdown().await;
    let _ = controlled.shutdown().await;
}

#[tokio::test]
async fn paired_peers_exchange_kvm_control_and_input_over_direct_quic() {
    let (controlled, _dir_b) = spawn_lan_node("Controlled Win").await;
    let (controller, _dir_a) = spawn_lan_node("Controller Mac").await;

    // Wait briefly for mDNS to populate local address lookup for offline pairing.
    let controlled_id = controlled.device_info().endpoint_id;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        let seen = controller
            .list_nearby()
            .await
            .into_iter()
            .any(|d| d.endpoint_id.eq_ignore_ascii_case(&controlled_id));
        if seen {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let ticket = controlled
        .start_pairing_host(Some(120))
        .await
        .expect("open pairing host");
    controller
        .join_pairing(&ticket)
        .await
        .expect("pair offline nodes over LAN/loopback");

    let (tx, mut rx) = mpsc::unbounded_channel();
    controlled.set_kvm_inbound_handler(Some(tx)).await;

    let target_addr = controlled.endpoint_addr().await;
    let client_conn = controller
        .connect_kvm_to_addr(target_addr)
        .await
        .expect("paired peer connects over KVM_ALPN");

    let incoming = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("timed out waiting for inbound KVM connection")
        .expect("inbound channel open");

    assert_eq!(
        incoming.peer_endpoint_id,
        controller.device_info().endpoint_id
    );
    assert_eq!(incoming.peer_display_name, "Controller Mac");
    assert!(incoming.fingerprint.contains('·'));

    let link = inspect_connection_link(&client_conn);
    assert_eq!(link.path, KvmTransportPath::Direct);
    assert!(link.rtt_ms.is_some());

    // Server task handles Hello + EnterScreen + InputBatch + ReleaseAllKeys.
    let server_task = tokio::spawn(async move {
        let (mut send, mut recv) = incoming.connection.accept_bi().await.expect("accept bi");
        let hello = read_kvm_message(&mut recv).await.expect("read Hello");
        assert!(matches!(
            hello,
            KvmControlMessage::Hello {
                version: KVM_PROTOCOL_VERSION,
                os: KvmOs::Macos,
                ..
            }
        ));

        let ack = KvmControlMessage::HelloAck {
            version: KVM_PROTOCOL_VERSION,
            accepted: true,
            reason: None,
            device_name: "Controlled Win".into(),
            os: KvmOs::Windows,
            screen: KvmScreenMetrics {
                width_px: 2560,
                height_px: 1440,
                scale_factor: 1.5,
            },
        };
        write_kvm_message(&mut send, &ack)
            .await
            .expect("write HelloAck");

        let enter = read_kvm_message(&mut recv).await.expect("read EnterScreen");
        match enter {
            KvmControlMessage::EnterScreen {
                entry_edge,
                entry_norm_x,
                entry_norm_y,
                clipboard,
            } => {
                assert_eq!(entry_edge, KvmEdge::Left);
                assert!((entry_norm_x - 0.0).abs() < 1e-6);
                assert!((entry_norm_y - 0.5).abs() < 1e-6);
                let clip = clipboard.expect("clipboard payload");
                assert_eq!(clip.text, "hello across screens");
            }
            other => panic!("unexpected enter message: {other:?}"),
        }

        let batch = read_kvm_message(&mut recv).await.expect("read InputBatch");
        assert!(
            matches!(batch, KvmControlMessage::InputBatch { seq: 1, events } if events.len() == 2)
        );

        let release = read_kvm_message(&mut recv)
            .await
            .expect("read ReleaseAllKeys");
        assert_eq!(release, KvmControlMessage::ReleaseAllKeys);
    });

    let (mut c_send, mut c_recv) = client_conn.open_bi().await.expect("open bi");
    write_kvm_message(
        &mut c_send,
        &KvmControlMessage::Hello {
            version: KVM_PROTOCOL_VERSION,
            device_name: "Controller Mac".into(),
            os: KvmOs::Macos,
            screen: KvmScreenMetrics {
                width_px: 3024,
                height_px: 1964,
                scale_factor: 2.0,
            },
            allow_relay: false,
        },
    )
    .await
    .expect("write Hello");

    let ack = read_kvm_message(&mut c_recv).await.expect("read HelloAck");
    assert!(matches!(
        ack,
        KvmControlMessage::HelloAck {
            accepted: true,
            os: KvmOs::Windows,
            ..
        }
    ));

    let clip = KvmClipboardPayload::from_text("hello across screens".into()).expect("clip");
    write_kvm_message(
        &mut c_send,
        &KvmControlMessage::EnterScreen {
            entry_edge: KvmEdge::Left,
            entry_norm_x: 0.0,
            entry_norm_y: 0.5,
            clipboard: Some(clip),
        },
    )
    .await
    .expect("write EnterScreen");

    write_kvm_message(
        &mut c_send,
        &KvmControlMessage::InputBatch {
            seq: 1,
            events: vec![
                KvmInputEvent::PointerDelta { dx: 12.0, dy: -4.0 },
                KvmInputEvent::MouseButton {
                    button: KvmMouseButton::Left,
                    pressed: true,
                },
            ],
        },
    )
    .await
    .expect("write InputBatch");

    write_kvm_message(&mut c_send, &KvmControlMessage::ReleaseAllKeys)
        .await
        .expect("write ReleaseAllKeys");

    server_task.await.expect("server task completed");

    // Once handler is cleared, new KVM connections are refused with "kvm disabled".
    controlled.set_kvm_inbound_handler(None).await;
    let second_conn = controller
        .connect_kvm_to_addr(controlled.endpoint_addr().await)
        .await;
    if let Ok(conn) = second_conn {
        let closed = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
        assert!(
            closed.is_ok(),
            "connection should close when KVM is disabled"
        );
    }

    let _ = controller.shutdown().await;
    let _ = controlled.shutdown().await;
}
