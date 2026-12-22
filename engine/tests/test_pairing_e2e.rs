mod common;

use std::path::Path;
use std::time::Duration;

use common::{wait_until, MockEventEmitter};
use engine::identity_store::identity_key_path;
use engine::{
    ChatDeliveryStatus, ChatStore, Discoverability, DiscoveryModeOption, GroupMemberDeliveryStatus,
    NodeService, PairingStatus,
};
use iroh::endpoint::RelayMode;
use iroh::SecretKey;

const START_TIMEOUT: Duration = Duration::from_secs(60);
const JOIN_DEADLINE: Duration = Duration::from_secs(90);
const SETTLE_DEADLINE: Duration = Duration::from_secs(30);

/// Pre-seed `identity.key` so each node's endpoint id is known up front.
fn seed_identity(data_dir: &Path) -> String {
    std::fs::create_dir_all(data_dir).expect("create data dir");
    let secret = SecretKey::generate();
    std::fs::write(identity_key_path(data_dir), secret.to_bytes()).expect("write identity.key");
    data_encoding::HEXLOWER.encode(secret.public().as_bytes())
}

async fn start_node(data_dir: &Path, emitter: std::sync::Arc<MockEventEmitter>) -> NodeService {
    tokio::time::timeout(
        START_TIMEOUT,
        NodeService::start(
            data_dir,
            RelayMode::Default,
            DiscoveryModeOption::Default,
            Discoverability::default(),
            Some(emitter),
        ),
    )
    .await
    .expect("node start timed out")
    .expect("node start failed")
}

fn paired_status(node: &NodeService, endpoint_id: &str) -> Option<PairingStatus> {
    node.list_paired()
        .expect("list_paired")
        .into_iter()
        .find(|d| d.endpoint_id.eq_ignore_ascii_case(endpoint_id))
        .map(|d| d.pairing_status)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_pairing_lifecycle() {
    assert!(
        std::env::var_os("IROH_SECRET").is_none(),
        "IROH_SECRET overrides the seeded per-node identities; unset it first"
    );
    let host_dir = tempfile::tempdir().expect("host dir");
    let joiner_dir = tempfile::tempdir().expect("joiner dir");
    let host_id = seed_identity(host_dir.path());
    let joiner_id = seed_identity(joiner_dir.path());
    assert_ne!(host_id, joiner_id, "nodes must not share an identity");

    let host_events = MockEventEmitter::new();
    let joiner_events = MockEventEmitter::new();
    let (host, joiner) = tokio::join!(
        start_node(host_dir.path(), host_events.clone()),
        start_node(joiner_dir.path(), joiner_events.clone())
    );
    assert_eq!(host.device_info().endpoint_id, host_id);

    // Pair while the host window is open.
    let ticket = host
        .start_pairing_host(Some(300))
        .await
        .expect("open pairing window");

    // Address discovery may lag right after the endpoints come online.
    let end = tokio::time::Instant::now() + JOIN_DEADLINE;
    loop {
        match tokio::time::timeout(Duration::from_secs(30), joiner.join_pairing(&ticket)).await {
            Ok(Ok(())) => break,
            Ok(Err(err)) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: {err:#}"
                );
                eprintln!("join attempt failed, retrying: {err:#}");
            }
            Err(_) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: last attempt hung"
                );
                eprintln!("join attempt timed out, retrying");
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    assert_eq!(
        paired_status(&joiner, &host_id),
        Some(PairingStatus::Active),
        "joiner should store the host as an active paired device"
    );
    assert!(joiner_events.has_event("device-paired"));

    // The host finishes its side of the handshake asynchronously.
    wait_until(
        "host to store the joiner as paired",
        SETTLE_DEADLINE,
        || paired_status(&host, &joiner_id) == Some(PairingStatus::Active),
    )
    .await;
    wait_until("host device-paired event", SETTLE_DEADLINE, || {
        host_events.has_event("device-paired")
    })
    .await;

    // With the window closed, unknown peers must be rejected.
    host.stop_pairing_host().await;

    let stranger_dir = tempfile::tempdir().expect("stranger dir");
    let stranger_id = seed_identity(stranger_dir.path());
    let stranger = start_node(stranger_dir.path(), MockEventEmitter::new()).await;
    let denied = tokio::time::timeout(START_TIMEOUT, stranger.join_pairing(&ticket))
        .await
        .expect("stranger join attempt did not resolve");
    assert!(
        denied.is_err(),
        "join must fail for an unknown peer while the pairing window is closed"
    );
    assert_eq!(
        paired_status(&host, &stranger_id),
        None,
        "host must not store the rejected peer"
    );

    // Forget propagates to the peer.
    joiner.forget_paired(&host_id).await.expect("forget host");
    assert_eq!(
        paired_status(&joiner, &host_id),
        None,
        "forgetting removes the device locally"
    );
    wait_until(
        "host to mark the joiner unpaired-remotely",
        SETTLE_DEADLINE,
        || paired_status(&host, &joiner_id) == Some(PairingStatus::UnpairedRemotely),
    )
    .await;
    wait_until("host device-unpaired event", SETTLE_DEADLINE, || {
        host_events.has_event("device-unpaired")
    })
    .await;

    let (stranger_down, joiner_down, host_down) =
        tokio::join!(stranger.shutdown(), joiner.shutdown(), host.shutdown());
    stranger_down.expect("shutdown stranger");
    joiner_down.expect("shutdown joiner");
    host_down.expect("shutdown host");
}

/// When `Forget` never arrives, the remaining side must detect the peer's
/// "not permitted for unpaired peer" close and mark `UnpairedRemotely` —
/// otherwise it keeps the peer `Active` and flaps online every reconnect tick.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missed_forget_still_marks_unpaired_remotely() {
    assert!(
        std::env::var_os("IROH_SECRET").is_none(),
        "IROH_SECRET overrides the seeded per-node identities; unset it first"
    );
    let host_dir = tempfile::tempdir().expect("host dir");
    let joiner_dir = tempfile::tempdir().expect("joiner dir");
    let host_id = seed_identity(host_dir.path());
    let joiner_id = seed_identity(joiner_dir.path());

    let host_events = MockEventEmitter::new();
    let joiner_events = MockEventEmitter::new();
    let (host, joiner) = tokio::join!(
        start_node(host_dir.path(), host_events.clone()),
        start_node(joiner_dir.path(), joiner_events.clone())
    );

    let ticket = host
        .start_pairing_host(Some(300))
        .await
        .expect("open pairing window");

    let end = tokio::time::Instant::now() + JOIN_DEADLINE;
    loop {
        match tokio::time::timeout(Duration::from_secs(30), joiner.join_pairing(&ticket)).await {
            Ok(Ok(())) => break,
            Ok(Err(err)) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: {err:#}"
                );
            }
            Err(_) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: last attempt hung"
                );
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    wait_until(
        "host to store the joiner as paired",
        SETTLE_DEADLINE,
        || paired_status(&host, &joiner_id) == Some(PairingStatus::Active),
    )
    .await;
    host.stop_pairing_host().await;

    // Joiner drops the host without sending Forget (missed notify).
    joiner
        .forget_paired_silently_for_tests(&host_id)
        .await
        .expect("silent forget");
    assert_eq!(paired_status(&joiner, &host_id), None);

    // Host still believes the relationship is active until it learns otherwise.
    assert_eq!(
        paired_status(&host, &joiner_id),
        Some(PairingStatus::Active),
        "precondition: host has not received Forget"
    );

    // Nudge a reconnect rather than wait out backoff; the joiner accepts the
    // dial then rejects Recognition as unpaired.
    host.force_paired_reconnect_for_tests(&joiner_id).await;

    wait_until(
        "host to mark joiner unpaired-remotely after Recognition rejection",
        SETTLE_DEADLINE,
        || paired_status(&host, &joiner_id) == Some(PairingStatus::UnpairedRemotely),
    )
    .await;
    wait_until(
        "host device-unpaired event after missed Forget",
        SETTLE_DEADLINE,
        || host_events.has_event("device-unpaired"),
    )
    .await;

    let (joiner_down, host_down) = tokio::join!(joiner.shutdown(), host.shutdown());
    joiner_down.expect("shutdown joiner");
    host_down.expect("shutdown host");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_offline_chat_outbox_flushes_fifo_on_reconnect() {
    assert!(
        std::env::var_os("IROH_SECRET").is_none(),
        "IROH_SECRET overrides the seeded per-node identities; unset it first"
    );
    let host_dir = tempfile::tempdir().expect("host dir");
    let joiner_dir = tempfile::tempdir().expect("joiner dir");
    let host_id = seed_identity(host_dir.path());
    let joiner_id = seed_identity(joiner_dir.path());

    let host_events = MockEventEmitter::new();
    let joiner_events = MockEventEmitter::new();
    let (host, joiner) = tokio::join!(
        start_node(host_dir.path(), host_events.clone()),
        start_node(joiner_dir.path(), joiner_events.clone())
    );

    let ticket = host
        .start_pairing_host(Some(300))
        .await
        .expect("open pairing window");

    let end = tokio::time::Instant::now() + JOIN_DEADLINE;
    loop {
        match tokio::time::timeout(Duration::from_secs(30), joiner.join_pairing(&ticket)).await {
            Ok(Ok(())) => break,
            Ok(Err(err)) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: {err:#}"
                );
            }
            Err(_) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: last attempt hung"
                );
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    wait_until(
        "host to store joiner as active paired device",
        SETTLE_DEADLINE,
        || paired_status(&host, &joiner_id) == Some(PairingStatus::Active),
    )
    .await;
    host.stop_pairing_host().await;

    // Shut down the joiner so it becomes offline.
    joiner.shutdown().await.expect("shutdown joiner");
    wait_until("host to mark joiner offline", SETTLE_DEADLINE, || {
        !host
            .list_paired()
            .expect("list_paired")
            .into_iter()
            .find(|d| d.endpoint_id.eq_ignore_ascii_case(&joiner_id))
            .map(|d| d.online)
            .unwrap_or(false)
    })
    .await;

    let m1 = host
        .send_text_message(&joiner_id, "offline-msg-1", None)
        .await
        .expect("queue first offline message");
    let m2 = host
        .send_text_message(&joiner_id, "offline-msg-2", None)
        .await
        .expect("queue second offline message");
    assert_eq!(m1.status, ChatDeliveryStatus::Queued);
    assert_eq!(m2.status, ChatDeliveryStatus::Queued);

    // Bring joiner back online on the same data dir; host should reconnect and drain FIFO.
    let joiner_restarted = start_node(joiner_dir.path(), MockEventEmitter::new()).await;
    let host_chat_store = ChatStore::new(host_dir.path());
    let joiner_chat_store = ChatStore::new(joiner_dir.path());

    wait_until(
        "queued messages to flush to Delivered on host",
        JOIN_DEADLINE,
        || {
            let msgs = host_chat_store
                .list_messages(&joiner_id)
                .unwrap_or_default();
            msgs.iter()
                .filter(|m| m.id == m1.id || m.id == m2.id)
                .filter(|m| m.status == ChatDeliveryStatus::Delivered)
                .count()
                == 2
        },
    )
    .await;

    wait_until(
        "joiner to receive both offline messages in FIFO order",
        SETTLE_DEADLINE,
        || {
            let msgs = joiner_chat_store
                .list_messages(&host_id)
                .unwrap_or_default();
            msgs.len() == 2
        },
    )
    .await;

    let received = joiner_chat_store
        .list_messages(&host_id)
        .expect("joiner list_messages");
    assert_eq!(received[0].text, "offline-msg-1");
    assert_eq!(received[1].text, "offline-msg-2");

    let (joiner_down, host_down) = tokio::join!(joiner_restarted.shutdown(), host.shutdown());
    joiner_down.expect("shutdown joiner_restarted");
    host_down.expect("shutdown host");
}

async fn pair_peer(host: &NodeService, joiner: &NodeService, host_id: &str, joiner_id: &str) {
    let ticket = host
        .start_pairing_host(Some(300))
        .await
        .expect("open pairing window");
    let end = tokio::time::Instant::now() + JOIN_DEADLINE;
    loop {
        match tokio::time::timeout(Duration::from_secs(30), joiner.join_pairing(&ticket)).await {
            Ok(Ok(())) => break,
            Ok(Err(err)) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: {err:#}"
                );
            }
            Err(_) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: last attempt hung"
                );
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    wait_until(
        "host to store joiner as active paired device",
        SETTLE_DEADLINE,
        || paired_status(host, joiner_id) == Some(PairingStatus::Active),
    )
    .await;
    wait_until(
        "joiner to store host as active paired device",
        SETTLE_DEADLINE,
        || paired_status(joiner, host_id) == Some(PairingStatus::Active),
    )
    .await;
    host.stop_pairing_host().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_group_chat_sync_and_offline_outbox() {
    assert!(
        std::env::var_os("IROH_SECRET").is_none(),
        "IROH_SECRET overrides the seeded per-node identities; unset it first"
    );
    let host_dir = tempfile::tempdir().expect("host dir");
    let joiner_dir = tempfile::tempdir().expect("joiner dir");
    let third_dir = tempfile::tempdir().expect("third dir");
    let host_id = seed_identity(host_dir.path());
    let joiner_id = seed_identity(joiner_dir.path());
    let third_id = seed_identity(third_dir.path());

    let host_events = MockEventEmitter::new();
    let joiner_events = MockEventEmitter::new();
    let third_events = MockEventEmitter::new();
    let (host, joiner, third) = tokio::join!(
        start_node(host_dir.path(), host_events.clone()),
        start_node(joiner_dir.path(), joiner_events.clone()),
        start_node(third_dir.path(), third_events.clone()),
    );

    // Partial mesh: host pairs with joiner and third, while joiner and third are NOT paired.
    pair_peer(&host, &joiner, &host_id, &joiner_id).await;
    pair_peer(&host, &third, &host_id, &third_id).await;

    let group = host
        .create_chat_group("E2E Mesh", vec![joiner_id.clone(), third_id.clone()])
        .await
        .expect("create_chat_group");

    let joiner_chat = ChatStore::new(joiner_dir.path());
    let third_chat = ChatStore::new(third_dir.path());
    let host_chat = ChatStore::new(host_dir.path());

    wait_until("joiner to receive GroupSync", SETTLE_DEADLINE, || {
        joiner_chat
            .get_group(&group.id)
            .ok()
            .flatten()
            .is_some_and(|g| g.name == "E2E Mesh" && g.members.len() == 3)
    })
    .await;
    wait_until("third to receive GroupSync", SETTLE_DEADLINE, || {
        third_chat
            .get_group(&group.id)
            .ok()
            .flatten()
            .is_some_and(|g| g.name == "E2E Mesh" && g.members.len() == 3)
    })
    .await;

    // Take third offline, then host sends a group message: delivered to joiner, queued for third.
    third.shutdown().await.expect("shutdown third");
    wait_until("host to mark third offline", SETTLE_DEADLINE, || {
        !host
            .list_paired()
            .expect("list_paired")
            .into_iter()
            .find(|d| d.endpoint_id.eq_ignore_ascii_case(&third_id))
            .map(|d| d.online)
            .unwrap_or(false)
    })
    .await;

    let host_msg = host
        .send_group_text_message(&group.id, "hello-mesh", None)
        .await
        .expect("host send_group_text_message");
    assert_eq!(host_msg.status, ChatDeliveryStatus::Queued);
    assert_eq!(
        host_msg
            .deliveries
            .iter()
            .find(|d| d.endpoint_id == joiner_id)
            .map(|d| d.status),
        Some(GroupMemberDeliveryStatus::Delivered)
    );
    assert_eq!(
        host_msg
            .deliveries
            .iter()
            .find(|d| d.endpoint_id == third_id)
            .map(|d| d.status),
        Some(GroupMemberDeliveryStatus::Queued)
    );

    wait_until("joiner receives host group text", SETTLE_DEADLINE, || {
        joiner_chat
            .list_group_messages(&group.id)
            .unwrap_or_default()
            .iter()
            .any(|m| m.id == host_msg.id && m.text == "hello-mesh")
    })
    .await;

    // Joiner replies on partial mesh: host receives it, unpaired third is marked Unpaired.
    let joiner_reply = joiner
        .send_group_text_message(&group.id, "reply-partial", None)
        .await
        .expect("joiner send_group_text_message");
    assert_eq!(
        joiner_reply
            .deliveries
            .iter()
            .find(|d| d.endpoint_id == host_id)
            .map(|d| d.status),
        Some(GroupMemberDeliveryStatus::Delivered)
    );
    assert_eq!(
        joiner_reply
            .deliveries
            .iter()
            .find(|d| d.endpoint_id == third_id)
            .map(|d| d.status),
        Some(GroupMemberDeliveryStatus::Unpaired)
    );
    wait_until("host receives joiner group reply", SETTLE_DEADLINE, || {
        host_chat
            .list_group_messages(&group.id)
            .unwrap_or_default()
            .iter()
            .any(|m| m.id == joiner_reply.id && m.text == "reply-partial")
    })
    .await;

    // Restart third; host's outbox flushes the queued group message cleanly.
    let third_restarted = start_node(third_dir.path(), MockEventEmitter::new()).await;
    wait_until(
        "third receives queued group message on reconnect",
        JOIN_DEADLINE,
        || {
            third_chat
                .list_group_messages(&group.id)
                .unwrap_or_default()
                .iter()
                .any(|m| m.id == host_msg.id && m.text == "hello-mesh")
        },
    )
    .await;
    wait_until(
        "host marks group message Delivered for third",
        SETTLE_DEADLINE,
        || {
            host_chat
                .list_group_messages(&group.id)
                .unwrap_or_default()
                .into_iter()
                .find(|m| m.id == host_msg.id)
                .is_some_and(|m| m.status == ChatDeliveryStatus::Delivered)
        },
    )
    .await;

    let (joiner_down, third_down, host_down) = tokio::join!(
        joiner.shutdown(),
        third_restarted.shutdown(),
        host.shutdown()
    );
    joiner_down.expect("shutdown joiner");
    third_down.expect("shutdown third");
    host_down.expect("shutdown host");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_profile_and_avatar_sync() {
    assert!(
        std::env::var_os("IROH_SECRET").is_none(),
        "IROH_SECRET overrides the seeded per-node identities; unset it first"
    );
    let host_dir = tempfile::tempdir().expect("host dir");
    let joiner_dir = tempfile::tempdir().expect("joiner dir");
    let host_id = seed_identity(host_dir.path());
    let joiner_id = seed_identity(joiner_dir.path());

    let host_events = MockEventEmitter::new();
    let joiner_events = MockEventEmitter::new();
    let (host, joiner) = tokio::join!(
        start_node(host_dir.path(), host_events.clone()),
        start_node(joiner_dir.path(), joiner_events.clone())
    );

    // Pair host and joiner.
    let ticket = host
        .start_pairing_host(Some(300))
        .await
        .expect("open pairing window");
    let end = tokio::time::Instant::now() + JOIN_DEADLINE;
    loop {
        match tokio::time::timeout(Duration::from_secs(30), joiner.join_pairing(&ticket)).await {
            Ok(Ok(())) => break,
            Ok(Err(err)) => {
                assert!(
                    tokio::time::Instant::now() < end,
                    "join_pairing did not succeed within {JOIN_DEADLINE:?}: {err:#}"
                );
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(_) => {
                assert!(tokio::time::Instant::now() < end, "join_pairing timed out");
            }
        }
    }

    // Wait for both sides to become online.
    wait_until("joiner sees host online", JOIN_DEADLINE, || {
        joiner
            .list_paired()
            .unwrap_or_default()
            .into_iter()
            .any(|d| d.endpoint_id.eq_ignore_ascii_case(&host_id) && d.online)
    })
    .await;
    wait_until("host sees joiner online", JOIN_DEADLINE, || {
        host.list_paired()
            .unwrap_or_default()
            .into_iter()
            .any(|d| d.endpoint_id.eq_ignore_ascii_case(&joiner_id) && d.online)
    })
    .await;

    // Build a valid minimal 16x16 PNG header payload.
    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&16u32.to_be_bytes());
    png.extend_from_slice(&16u32.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0]);
    png.extend_from_slice(&[0u8; 4]);

    // Host updates display name and sets a custom avatar.
    host.set_device_display_name("Alice Studio")
        .expect("set host display name");
    let host_info = host.set_device_avatar(&png).expect("set host avatar");
    let expected_hash = host_info.avatar_hash.clone().expect("host avatar hash");

    // Joiner receives synced display name AND fetches/caches the avatar image.
    wait_until("joiner syncs host name and avatar", SETTLE_DEADLINE, || {
        let synced_meta = joiner
            .list_paired()
            .unwrap_or_default()
            .into_iter()
            .find(|d| d.endpoint_id.eq_ignore_ascii_case(&host_id))
            .is_some_and(|d| {
                d.display_name == "Alice Studio"
                    && d.effective_display_name() == "Alice Studio"
                    && d.avatar_hash.as_deref() == Some(expected_hash.as_str())
            });
        let cached_url = joiner
            .get_avatar_data_url(&host_id)
            .ok()
            .flatten()
            .is_some_and(|u| u.starts_with("data:image/png;base64,"));
        synced_meta && cached_url
    })
    .await;

    // Joiner sets a local alias; subsequent remote rename updates `display_name`
    // while keeping `local_alias` active until explicitly cleared.
    joiner
        .rename_paired(&host_id, "Office Mac")
        .expect("set local alias");
    host.set_device_display_name("Alice Desk")
        .expect("host renames again");

    wait_until(
        "joiner syncs remote display_name while preserving local alias",
        SETTLE_DEADLINE,
        || {
            joiner
                .list_paired()
                .unwrap_or_default()
                .into_iter()
                .find(|d| d.endpoint_id.eq_ignore_ascii_case(&host_id))
                .is_some_and(|d| {
                    d.display_name == "Alice Desk"
                        && d.local_alias.as_deref() == Some("Office Mac")
                        && d.effective_display_name() == "Office Mac"
                })
        },
    )
    .await;

    let restored = joiner
        .clear_paired_alias(&host_id)
        .expect("clear local alias");
    assert_eq!(restored.local_alias, None);
    assert_eq!(restored.effective_display_name(), "Alice Desk");

    // Host clears avatar; joiner drops cached avatar file and hash.
    host.clear_device_avatar().expect("clear host avatar");
    wait_until("joiner clears cached host avatar", SETTLE_DEADLINE, || {
        let hash_cleared = joiner
            .list_paired()
            .unwrap_or_default()
            .into_iter()
            .find(|d| d.endpoint_id.eq_ignore_ascii_case(&host_id))
            .is_some_and(|d| d.avatar_hash.is_none());
        let url_cleared = joiner
            .get_avatar_data_url(&host_id)
            .ok()
            .flatten()
            .is_none();
        hash_cleared && url_cleared
    })
    .await;

    let (joiner_down, host_down) = tokio::join!(joiner.shutdown(), host.shutdown());
    joiner_down.expect("shutdown joiner");
    host_down.expect("shutdown host");
}
