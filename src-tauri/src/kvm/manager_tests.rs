use super::*;

#[test]
fn coalesces_consecutive_pointer_moves_only() {
    let mut batch = Vec::new();
    push_coalesced_input(
        &mut batch,
        KvmInputEvent::PointerDelta { dx: 3.0, dy: -2.0 },
    );
    push_coalesced_input(&mut batch, KvmInputEvent::PointerDelta { dx: 5.0, dy: 4.0 });
    push_coalesced_input(
        &mut batch,
        KvmInputEvent::MouseButton {
            button: engine::KvmMouseButton::Left,
            pressed: true,
        },
    );
    push_coalesced_input(&mut batch, KvmInputEvent::PointerDelta { dx: 1.0, dy: 1.0 });

    assert_eq!(batch.len(), 3);
    assert_eq!(batch[0], KvmInputEvent::PointerDelta { dx: 8.0, dy: 2.0 });
    assert_eq!(batch[2], KvmInputEvent::PointerDelta { dx: 1.0, dy: 1.0 });
}

#[test]
fn corner_dead_zone_blocks_edge_crossing_and_center_allows_it() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.preferences.edge_dwell_ms = 0;
    cap.preferences.corner_dead_zone_px = 48;
    cap.local_rect = ScreenRect {
        id: "local".to_string(),
        x: 0,
        y: 0,
        width: 1512,
        height: 982,
    };
    cap.remotes.push(RemoteCanvasSnapshot {
        id: "win-1".to_string(),
        name: "Win Desktop".to_string(),
        os: KvmOs::Windows,
        edge: KvmEdge::Right,
        remote_rect: ScreenRect {
            id: "win-1".to_string(),
            x: 1512,
            y: 0,
            width: 1707,
            height: 960,
        },
        online: true,
        enabled: true,
    });
    let shared = Arc::new(StdMutex::new(cap));
    let suppression = backend::CaptureSuppressionState::new_for_test(false);

    // Corner dead-zone (y=18 < 48): must NOT trigger crossing
    let swallowed = handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::PointerMove {
            x: 1511.5,
            y: 18.0,
            dx: 5.0,
            dy: 0.0,
        },
    );
    assert!(!swallowed);
    assert!(rx.try_recv().is_err());

    // Safe mid-seam (y=490): triggers CrossToRemote immediately with dwell=0
    let _ = handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::PointerMove {
            x: 1511.5,
            y: 490.0,
            dx: 5.0,
            dy: 0.0,
        },
    );
    match rx.try_recv().expect("expected CrossToRemote") {
        ControllerSignal::CrossToRemote {
            remote_id, edge, ..
        } => {
            assert_eq!(remote_id, "win-1");
            assert_eq!(edge, KvmEdge::Right);
        }
        _ => panic!("expected CrossToRemote signal"),
    }
}

#[test]
fn panic_hotkey_immediately_clears_active_remote_and_emits_release() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.active_remote = Some(ActiveRemoteTrack {
        remote_id: "win-1".to_string(),
        remote_os: KvmOs::Windows,
        edge_on_local: KvmEdge::Right,
        remote_rect: ScreenRect {
            id: "win-1".to_string(),
            x: 1512,
            y: 0,
            width: 1707,
            height: 960,
        },
        virtual_x: 1900.0,
        virtual_y: 400.0,
    });
    cap.held_local_keys = HashSet::from([keymap::HID_LCTRL, keymap::HID_LALT, keymap::HID_LSHIFT]);
    let shared = Arc::new(StdMutex::new(cap));
    let suppression = backend::CaptureSuppressionState::new_for_test(true);

    let swallowed = handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_ESCAPE,
            pressed: true,
            repeat: false,
        },
    );
    assert!(swallowed);
    assert!(!suppression.is_suppressed());
    assert!(shared.lock().unwrap().active_remote.is_none());
    assert!(matches!(
        rx.try_recv().expect("expected PanicRelease"),
        ControllerSignal::PanicRelease
    ));
}

#[test]
fn return_to_local_synchronously_clears_suppression_and_active_remote() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.preferences.corner_dead_zone_px = 48;
    cap.local_rect = ScreenRect {
        id: "local".to_string(),
        x: 0,
        y: 0,
        width: 1512,
        height: 982,
    };
    cap.active_remote = Some(ActiveRemoteTrack {
        remote_id: "win-1".to_string(),
        remote_os: KvmOs::Windows,
        edge_on_local: KvmEdge::Right,
        remote_rect: ScreenRect {
            id: "win-1".to_string(),
            x: 1512,
            y: 0,
            width: 1707,
            height: 960,
        },
        virtual_x: 1518.0,
        virtual_y: 400.0,
    });
    let shared = Arc::new(StdMutex::new(cap));
    let suppression = backend::CaptureSuppressionState::new_for_test(true);

    let swallowed = handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::PointerMove {
            x: 756.0,
            y: 491.0,
            dx: -12.0,
            dy: 0.0,
        },
    );
    assert!(swallowed);
    assert!(!suppression.is_suppressed());
    assert!(shared.lock().unwrap().active_remote.is_none());
    match rx.try_recv().expect("expected ReturnToLocal") {
        ControllerSignal::ReturnToLocal {
            remote_id, edge, ..
        } => {
            assert_eq!(remote_id, "win-1");
            assert_eq!(edge, KvmEdge::Right);
        }
        _ => panic!("expected ReturnToLocal signal"),
    }
}

#[test]
fn relay_policy_and_session_link_refresh_rules() {
    assert!(should_disconnect_for_relay_policy(
        KvmTransportPath::Relay,
        false
    ));
    assert!(!should_disconnect_for_relay_policy(
        KvmTransportPath::Relay,
        true
    ));
    assert!(!should_disconnect_for_relay_policy(
        KvmTransportPath::Direct,
        false
    ));
    assert!(!should_disconnect_for_relay_policy(
        KvmTransportPath::Offline,
        false
    ));

    let base = KvmActiveSessionStatus {
        phase: KvmSessionPhase::Controlling,
        peer_id: Some("peer-1".to_string()),
        peer_name: Some("Win".to_string()),
        peer_os: Some(KvmOs::Windows),
        transport: KvmTransportPath::Direct,
        latency_ms: Some(4.0),
        entry_edge: Some(KvmEdge::Right),
        detail: None,
    };
    assert!(!should_refresh_session_link(
        &base,
        KvmTransportPath::Direct,
        Some(5.0)
    ));
    assert!(should_refresh_session_link(
        &base,
        KvmTransportPath::Direct,
        Some(5.5)
    ));
    assert!(should_refresh_session_link(
        &base,
        KvmTransportPath::Relay,
        Some(4.0)
    ));
    assert!(should_refresh_session_link(
        &base,
        KvmTransportPath::Direct,
        None
    ));

    let mut no_rtt = base.clone();
    no_rtt.latency_ms = None;
    assert!(!should_refresh_session_link(
        &no_rtt,
        KvmTransportPath::Direct,
        None
    ));
    assert!(should_refresh_session_link(
        &no_rtt,
        KvmTransportPath::Direct,
        Some(2.0)
    ));
}

#[test]
fn mobile_inbound_admission_respects_enabled_and_allow_mobile_toggle() {
    let mut prefs = KvmPreferences::default();
    assert!(prefs.allow_mobile_controller);

    // Disabled KVM rejects everyone.
    prefs.enabled = false;
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_err());
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Windows).is_err());

    // Enabled Controller mode: admits Android iff allow_mobile_controller, rejects desktop controllers.
    prefs.enabled = true;
    prefs.role = KvmRole::Controller;
    prefs.allow_mobile_controller = true;
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_ok());
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Windows).is_err());
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Macos).is_err());

    prefs.allow_mobile_controller = false;
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_err());

    // Enabled Controlled mode: admits desktop always, admits Android iff allow_mobile_controller.
    prefs.role = KvmRole::Controlled;
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Windows).is_ok());
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_err());

    prefs.allow_mobile_controller = true;
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_ok());
    assert!(parse_paired_kvm_os("android").is_none());
    assert_eq!(default_screen_for_os(KvmOs::Android).scale_factor, 3.0);
}

#[test]
fn host_manual_disconnect_pauses_controlled_mode() {
    // Controlled host manually disconnects Windows controller -> disables KVM receiving
    let mut prefs = KvmPreferences {
        enabled: true,
        role: KvmRole::Controlled,
        allow_mobile_controller: true,
        ..KvmPreferences::default()
    };
    assert!(apply_host_manual_disconnect_policy(
        &mut prefs,
        KvmOs::Windows
    ));
    assert!(!prefs.enabled);
    assert!(should_admit_inbound_controller(&prefs, KvmOs::Windows).is_err());
    // Already disabled -> idempotent false
    assert!(!apply_host_manual_disconnect_policy(
        &mut prefs,
        KvmOs::Windows
    ));

    // Controller host manually disconnects Android touchpad -> only disables mobile controller
    let mut controller_prefs = KvmPreferences {
        enabled: true,
        role: KvmRole::Controller,
        allow_mobile_controller: true,
        ..KvmPreferences::default()
    };
    assert!(apply_host_manual_disconnect_policy(
        &mut controller_prefs,
        KvmOs::Android
    ));
    assert!(controller_prefs.enabled);
    assert!(!controller_prefs.allow_mobile_controller);
    assert!(should_admit_inbound_controller(&controller_prefs, KvmOs::Android).is_err());
}

#[test]
fn reentry_and_peer_cooldowns_block_immediate_edge_retrigger() {
    let mut cap = CaptureRuntimeState::new();
    cap.update_preferences(KvmPreferences {
        enabled: true,
        role: KvmRole::Controller,
        edge_dwell_ms: 0,
        corner_dead_zone_px: 0,
        ..KvmPreferences::default()
    });
    cap.local_rect = ScreenRect {
        id: "local".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let remote_rect = ScreenRect {
        id: "mac-peer".to_string(),
        x: 1920,
        y: 0,
        width: 1440,
        height: 900,
    };
    cap.remotes = vec![RemoteCanvasSnapshot {
        id: "mac-peer".to_string(),
        name: "MacBook".to_string(),
        os: KvmOs::Macos,
        edge: KvmEdge::Right,
        remote_rect: remote_rect.clone(),
        online: true,
        enabled: true,
    }];
    cap.active_remote = Some(ActiveRemoteTrack {
        remote_id: "mac-peer".to_string(),
        remote_os: KvmOs::Macos,
        edge_on_local: KvmEdge::Right,
        remote_rect,
        virtual_x: 1922.0,
        virtual_y: 450.0,
    });

    let state = Arc::new(std::sync::Mutex::new(cap));
    let suppression = Arc::new(backend::CaptureSuppressionState::new());
    suppression.set_suppressed(true, Some((960.0, 540.0)));
    let (sig_tx, mut sig_rx) = mpsc::unbounded_channel();

    // 1. Moving left across remote left seam returns to local and arms pending + anti-bounce.
    let swallowed = handle_captured_event(
        &state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::PointerMove {
            x: 960.0,
            y: 540.0,
            dx: -10.0,
            dy: 0.0,
        },
    );
    assert!(swallowed);
    assert!(!suppression.is_suppressed());
    assert!(matches!(
        sig_rx.try_recv(),
        Ok(ControllerSignal::ReturnToLocal { .. })
    ));
    {
        let guard = state.lock().unwrap();
        assert!(guard.active_remote.is_none());
        assert!(guard.crossing_pending.is_some());
        assert!(guard.reentry_cooldown_until.is_some());
    }

    // 2. While crossing_pending is active, touching the right edge must NOT re-trigger.
    let swallowed = handle_captured_event(
        &state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::PointerMove {
            x: 1919.0,
            y: 450.0,
            dx: 2.0,
            dy: 0.0,
        },
    );
    assert!(!swallowed);
    assert!(sig_rx.try_recv().is_err());

    // 3. Even after crossing_pending clears, reentry_cooldown_until blocks immediate oscillation.
    {
        let mut guard = state.lock().unwrap();
        guard.crossing_pending = None;
    }
    let _ = handle_captured_event(
        &state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::PointerMove {
            x: 1919.0,
            y: 450.0,
            dx: 2.0,
            dy: 0.0,
        },
    );
    assert!(sig_rx.try_recv().is_err());

    // 4. After anti-bounce expires, per-peer disconnect cooldown still blocks that peer.
    {
        let mut guard = state.lock().unwrap();
        guard.reentry_cooldown_until = None;
        guard.peer_reentry_cooldowns.insert(
            "mac-peer".to_string(),
            Instant::now() + Duration::from_secs(5),
        );
    }
    let _ = handle_captured_event(
        &state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::PointerMove {
            x: 1919.0,
            y: 450.0,
            dx: 2.0,
            dy: 0.0,
        },
    );
    assert!(sig_rx.try_recv().is_err());

    // 5. Once peer cooldown expires, edge crossing works normally again.
    {
        let mut guard = state.lock().unwrap();
        guard.peer_reentry_cooldowns.clear();
    }
    let _ = handle_captured_event(
        &state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::PointerMove {
            x: 1919.0,
            y: 450.0,
            dx: 2.0,
            dy: 0.0,
        },
    );
    assert!(matches!(
        sig_rx.try_recv(),
        Ok(ControllerSignal::CrossToRemote { .. })
    ));
}

#[test]
fn screen_metrics_change_and_clamshell_pointer_remapping() {
    let builtin_retina = KvmScreenMetrics {
        width_px: 3024,
        height_px: 1964,
        scale_factor: 2.0,
    };
    let external_2k = KvmScreenMetrics {
        width_px: 2560,
        height_px: 1440,
        scale_factor: 1.0,
    };

    assert!(!screen_metrics_changed(builtin_retina, builtin_retina));
    assert!(screen_metrics_changed(builtin_retina, external_2k));
    assert!(screen_metrics_changed(
        external_2k,
        KvmScreenMetrics {
            scale_factor: 1.5,
            ..external_2k
        }
    ));

    // Controller active_remote remaps proportionally when Mac switches from built-in to external
    let mut active = ActiveRemoteTrack {
        remote_id: "mac-peer".to_string(),
        remote_os: KvmOs::Macos,
        edge_on_local: KvmEdge::Right,
        remote_rect: ScreenRect {
            id: "mac-peer".to_string(),
            x: 1920,
            y: 0,
            width: 1512,
            height: 982,
        },
        virtual_x: 1920.0 + 755.5,
        virtual_y: 490.5,
    };
    let new_rect = ScreenRect {
        id: "mac-peer".to_string(),
        x: 1920,
        y: 0,
        width: 2560,
        height: 1440,
    };
    remap_active_remote_for_rect(&mut active, new_rect.clone());
    assert_eq!(active.remote_rect, new_rect);
    assert!((active.virtual_x - (1920.0 + 1279.5)).abs() < 1.0);
    assert!((active.virtual_y - 719.5).abs() < 1.0);

    // Controlled host HeldInputState remaps cleanly when switching from larger external to smaller display
    let mut held = HeldInputState {
        last_pointer_x: 2559.0,
        last_pointer_y: 1439.0,
        ..HeldInputState::default()
    };
    remap_held_pointer_for_metrics(&mut held, external_2k, builtin_retina);
    assert!((held.last_pointer_x - 1511.0).abs() < 1.0);
    assert!((held.last_pointer_y - 981.0).abs() < 1.0);
}

#[test]
fn inbound_permissions_require_accessibility_but_not_input_monitoring() {
    let mac_controlled_ok = KvmPermissionStatus {
        supported: true,
        platform: "macos".to_string(),
        accessibility_granted: true,
        input_monitoring_granted: false,
        needs_restart_hint: true,
        elevated: false,
        secure_input_enabled: false,
        secure_input_app: None,
    };
    assert!(should_admit_inbound_permissions(&mac_controlled_ok).is_ok());

    let mac_missing_ax = KvmPermissionStatus {
        accessibility_granted: false,
        input_monitoring_granted: true,
        ..mac_controlled_ok.clone()
    };
    let err = should_admit_inbound_permissions(&mac_missing_ax)
        .expect_err("missing Accessibility must be rejected");
    assert!(
        err.contains("Accessibility"),
        "rejection reason should mention Accessibility: {err}"
    );

    let unsupported = KvmPermissionStatus {
        supported: false,
        accessibility_granted: true,
        ..mac_controlled_ok
    };
    assert!(should_admit_inbound_permissions(&unsupported).is_err());
}

#[test]
fn controlled_session_cleanup_does_not_clobber_newer_session_for_same_peer() {
    assert!(should_clear_controlled_session(Some(42), 42));
    assert!(!should_clear_controlled_session(Some(43), 42));
    assert!(!should_clear_controlled_session(None, 42));
}

#[test]
fn controller_lock_screen_suppresses_edge_crossing_and_quick_switch() {
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.local_rect = ScreenRect {
        id: "local".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    cap.remotes.push(RemoteCanvasSnapshot {
        id: "remote-1".to_string(),
        name: "Remote Mac".to_string(),
        os: KvmOs::Macos,
        edge: KvmEdge::Right,
        remote_rect: ScreenRect {
            id: "remote-1".to_string(),
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
        },
        online: true,
        enabled: true,
    });
    cap.local_screen_locked = true;

    let cap_state = Arc::new(std::sync::Mutex::new(cap));
    let suppression = Arc::new(backend::CaptureSuppressionState::new_for_test(false));
    let (sig_tx, mut sig_rx) = mpsc::unbounded_channel();

    // Pushing to the right edge while locked must NOT cross into remote
    let swallowed = handle_captured_event(
        &cap_state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::PointerMove {
            x: 1919.0,
            y: 540.0,
            dx: 5.0,
            dy: 0.0,
        },
    );
    assert!(!swallowed);
    assert!(sig_rx.try_recv().is_err());

    // Pressing QuickSwitch (Ctrl+Alt+S) while locked and local must NOT switch to remote
    assert!(!handle_captured_event(
        &cap_state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LCTRL,
            pressed: true,
            repeat: false,
        },
    ));
    assert!(!handle_captured_event(
        &cap_state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LALT,
            pressed: true,
            repeat: false,
        },
    ));
    assert!(!handle_captured_event(
        &cap_state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::Key {
            hid_usage: 0x16, // 'S'
            pressed: true,
            repeat: false,
        },
    ));
    assert!(sig_rx.try_recv().is_err());

    // Unlocking resumes edge crossing immediately
    {
        let mut st = cap_state.lock().unwrap_or_else(|e| e.into_inner());
        st.local_screen_locked = false;
        st.held_local_keys.clear();
    }
    let _ = handle_captured_event(
        &cap_state,
        &suppression,
        &sig_tx,
        KvmCapturedEvent::PointerMove {
            x: 1919.0,
            y: 540.0,
            dx: 5.0,
            dy: 0.0,
        },
    );
    assert!(matches!(
        sig_rx.try_recv(),
        Ok(ControllerSignal::CrossToRemote { .. })
    ));
}

#[tokio::test]
async fn persist_config_snapshot_saves_latest_state_without_holding_state_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = KvmConfigStore::new(dir.path());
    let persist_lock = AsyncMutex::new(());
    let state = StdMutex::new(KvmMutableState {
        config: KvmPersistedConfig::default(),
        session: KvmActiveSessionStatus::default(),
        pending_auth: None,
        runtime_error: None,
        capture_handle: None,
        controller_signal_tx: None,
        controller_task: None,
        controlled_listener_task: None,
        active_controlled: None,
    });

    {
        let mut st = state.lock().expect("lock state");
        st.config.preferences.enabled = true;
        st.config.preferences.role = KvmRole::Controlled;
    }

    persist_config_snapshot(&store, &persist_lock, &state)
        .await
        .expect("persist config snapshot");

    // State mutex must be unlocked and immediately acquirable after persistence.
    assert!(state.try_lock().is_ok());

    let reloaded = store.load();
    assert!(reloaded.preferences.enabled);
    assert_eq!(reloaded.preferences.role, KvmRole::Controlled);
}

#[test]
fn validate_text_input_checks_empty_and_utf8_byte_cap() {
    assert!(validate_text_input("").is_err());

    assert_eq!(
        validate_text_input("482910").expect("valid OTP"),
        "482910".to_string()
    );
    assert_eq!(
        validate_text_input(" 123 456 ").expect("preserves exact text"),
        " 123 456 ".to_string()
    );

    let exact_ascii = "a".repeat(KVM_MAX_TEXT_INPUT_BYTES);
    assert_eq!(
        validate_text_input(&exact_ascii)
            .expect("exact byte limit accepted")
            .len(),
        KVM_MAX_TEXT_INPUT_BYTES
    );
    assert!(validate_text_input(&"a".repeat(KVM_MAX_TEXT_INPUT_BYTES + 1)).is_err());

    // Multibyte UTF-8 boundary (3-byte CJK chars and 4-byte emoji).
    let cjk_ok = "中".repeat(KVM_MAX_TEXT_INPUT_BYTES / 3); // 1023 bytes
    assert_eq!(cjk_ok.len(), 1023);
    assert!(validate_text_input(&cjk_ok).is_ok());
    assert!(validate_text_input(&"中".repeat(KVM_MAX_TEXT_INPUT_BYTES / 3 + 1)).is_err());

    let emoji_ok = "🔑".repeat(KVM_MAX_TEXT_INPUT_BYTES / 4); // 1024 bytes
    assert_eq!(emoji_ok.len(), KVM_MAX_TEXT_INPUT_BYTES);
    assert!(validate_text_input(&emoji_ok).is_ok());
    assert!(validate_text_input(&"🔑".repeat(KVM_MAX_TEXT_INPUT_BYTES / 4 + 1)).is_err());
}

#[test]
fn take_text_input_tx_requires_controlling_phase_and_channel() {
    let make_state = |phase: KvmSessionPhase,
                      tx: Option<mpsc::UnboundedSender<ControllerSignal>>| {
        StdMutex::new(KvmMutableState {
            config: KvmPersistedConfig::default(),
            session: KvmActiveSessionStatus {
                phase,
                ..KvmActiveSessionStatus::default()
            },
            pending_auth: None,
            runtime_error: None,
            capture_handle: None,
            controller_signal_tx: tx,
            controller_task: None,
            controlled_listener_task: None,
            active_controlled: None,
        })
    };

    let (tx, mut rx) = mpsc::unbounded_channel();
    for phase in [
        KvmSessionPhase::Idle,
        KvmSessionPhase::Connecting,
        KvmSessionPhase::Controlled,
    ] {
        let st = make_state(phase, Some(tx.clone()));
        assert!(take_text_input_tx(&st).is_err());
    }

    let no_channel = make_state(KvmSessionPhase::Controlling, None);
    assert!(take_text_input_tx(&no_channel).is_err());

    let ready = make_state(KvmSessionPhase::Controlling, Some(tx));
    let sender = take_text_input_tx(&ready).expect("controlling with channel accepted");
    sender
        .send(ControllerSignal::ForwardInput(KvmInputEvent::TextInput {
            text: "482910".to_string(),
        }))
        .expect("send text input");
    assert!(matches!(
        rx.try_recv(),
        Ok(ControllerSignal::ForwardInput(KvmInputEvent::TextInput { text }))
        if text == "482910"
    ));
}

fn make_remote_track(remote_id: &str, remote_os: KvmOs) -> ActiveRemoteTrack {
    ActiveRemoteTrack {
        remote_id: remote_id.to_string(),
        remote_os,
        edge_on_local: KvmEdge::Right,
        remote_rect: ScreenRect {
            id: remote_id.to_string(),
            x: 1512,
            y: 0,
            width: 1707,
            height: 960,
        },
        virtual_x: 1900.0,
        virtual_y: 400.0,
    }
}

#[test]
fn quick_switch_local_to_remote_routes_modifier_ups_to_local() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.local_os = KvmOs::Macos;
    let shared = Arc::new(StdMutex::new(cap));
    let suppression = backend::CaptureSuppressionState::new_for_test(false);

    // Press Ctrl, Alt on local OS
    assert!(!handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LCTRL,
            pressed: true,
            repeat: false,
        },
    ));
    assert!(!handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LALT,
            pressed: true,
            repeat: false,
        },
    ));

    // Press S -> triggers QuickSwitch and swallows S down
    assert!(handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: 0x16,
            pressed: true,
            repeat: false,
        },
    ));
    assert!(matches!(rx.try_recv(), Ok(ControllerSignal::QuickSwitch)));

    // Simulate async enter_remote_screen finishing before user releases keys
    shared.lock().unwrap().active_remote = Some(make_remote_track("win-1", KvmOs::Windows));
    suppression.set_suppressed(true, Some((756.0, 490.0)));

    // S up must be swallowed (never leaked to remote or local)
    assert!(handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: 0x16,
            pressed: false,
            repeat: false,
        },
    ));
    assert!(rx.try_recv().is_err());

    // Alt up and Ctrl up must pass through to local OS (return false) and NOT be sent to remote
    assert!(!handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LALT,
            pressed: false,
            repeat: false,
        },
    ));
    assert!(!handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LCTRL,
            pressed: false,
            repeat: false,
        },
    ));
    assert!(rx.try_recv().is_err());

    let st = shared.lock().unwrap();
    assert!(st.held_local_keys.is_empty());
    assert!(st.active_key_owners.is_empty());
}

#[test]
fn swap_cmd_ctrl_toggle_while_held_keeps_original_remote_mapping() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.preferences.swap_cmd_ctrl = true;
    cap.local_os = KvmOs::Macos;
    cap.active_remote = Some(make_remote_track("win-1", KvmOs::Windows));
    let shared = Arc::new(StdMutex::new(cap));
    let suppression = backend::CaptureSuppressionState::new_for_test(true);

    // Press Cmd on macOS -> remapped to LCTRL on Windows
    assert!(handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LGUI,
            pressed: true,
            repeat: false,
        },
    ));
    assert!(matches!(
        rx.try_recv(),
        Ok(ControllerSignal::ForwardInput(KvmInputEvent::Key {
            hid_usage,
            pressed: true,
            repeat: false,
        })) if hid_usage == keymap::HID_LCTRL
    ));

    // Toggle swap_cmd_ctrl off while Cmd is still held down
    {
        let mut st = shared.lock().unwrap();
        let mut prefs = st.preferences.clone();
        prefs.swap_cmd_ctrl = false;
        st.update_preferences(prefs);
    }

    // Auto-repeat and release must still use original mapped HID_LCTRL
    assert!(handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LGUI,
            pressed: true,
            repeat: true,
        },
    ));
    assert!(matches!(
        rx.try_recv(),
        Ok(ControllerSignal::ForwardInput(KvmInputEvent::Key {
            hid_usage,
            pressed: true,
            repeat: true,
        })) if hid_usage == keymap::HID_LCTRL
    ));

    assert!(handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LGUI,
            pressed: false,
            repeat: false,
        },
    ));
    assert!(matches!(
        rx.try_recv(),
        Ok(ControllerSignal::ForwardInput(KvmInputEvent::Key {
            hid_usage,
            pressed: false,
            repeat: false,
        })) if hid_usage == keymap::HID_LCTRL
    ));
    assert!(shared.lock().unwrap().active_key_owners.is_empty());
}

#[test]
fn edge_crossing_while_holding_modifier_preserves_local_ownership() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.local_os = KvmOs::Macos;
    let shared = Arc::new(StdMutex::new(cap));
    let suppression = backend::CaptureSuppressionState::new_for_test(false);

    // Hold Shift on local OS
    assert!(!handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LSHIFT,
            pressed: true,
            repeat: false,
        },
    ));

    // Cross into remote
    shared.lock().unwrap().active_remote = Some(make_remote_track("win-1", KvmOs::Windows));
    suppression.set_suppressed(true, Some((756.0, 490.0)));

    // Release Shift -> must pass through locally and never leak to remote
    assert!(!handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::Key {
            hid_usage: keymap::HID_LSHIFT,
            pressed: false,
            repeat: false,
        },
    ));
    assert!(rx.try_recv().is_err());

    let st = shared.lock().unwrap();
    assert!(st.held_local_keys.is_empty());
    assert!(st.active_key_owners.is_empty());
}

#[test]
fn clear_remote_key_owners_preserves_local_owners() {
    let mut cap = CaptureRuntimeState::new();
    cap.held_local_keys.insert(keymap::HID_LCTRL);
    cap.active_key_owners
        .insert(keymap::HID_LCTRL, KeyOwner::Local);

    cap.held_local_keys.insert(keymap::HID_LALT);
    cap.active_key_owners.insert(
        keymap::HID_LALT,
        KeyOwner::Remote {
            remote_id: "win-1".to_string(),
            mapped_hid: keymap::HID_LALT,
        },
    );

    let cleared = cap.clear_remote_key_owners(Some("win-1"));
    assert_eq!(cleared, 1);
    assert!(cap.held_local_keys.contains(&keymap::HID_LCTRL));
    assert_eq!(
        cap.active_key_owners.get(&keymap::HID_LCTRL),
        Some(&KeyOwner::Local)
    );
    assert!(!cap.held_local_keys.contains(&keymap::HID_LALT));
    assert!(!cap.active_key_owners.contains_key(&keymap::HID_LALT));
}

#[test]
fn reset_state_clears_held_keys_and_emits_release_remote() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.active_remote = Some(make_remote_track("win-1", KvmOs::Windows));
    cap.held_local_keys.insert(keymap::HID_LCTRL);
    cap.active_key_owners.insert(
        keymap::HID_LCTRL,
        KeyOwner::Remote {
            remote_id: "win-1".to_string(),
            mapped_hid: keymap::HID_LCTRL,
        },
    );
    let shared = Arc::new(StdMutex::new(cap));
    let suppression = backend::CaptureSuppressionState::new_for_test(true);

    let swallowed = handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::ResetState {
            reason: "macos_tap_disabled_timeout",
        },
    );
    assert!(!swallowed);
    assert!(matches!(
        rx.try_recv(),
        Ok(ControllerSignal::ReleaseRemoteHeld)
    ));
    let st = shared.lock().unwrap();
    assert!(st.held_local_keys.is_empty());
    assert!(st.active_key_owners.is_empty());
}

#[test]
fn caps_lock_toggle_routes_via_active_remote_not_suppression_flag() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cap = CaptureRuntimeState::new();
    cap.preferences.enabled = true;
    cap.preferences.role = KvmRole::Controller;
    cap.active_remote = Some(make_remote_track("win-1", KvmOs::Windows));
    let shared = Arc::new(StdMutex::new(cap));
    // Simulate enter_remote_screen race where active_remote is set BEFORE suppression flips true.
    let suppression = backend::CaptureSuppressionState::new_for_test(false);

    assert!(handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::CapsLockToggle,
    ));
    assert!(matches!(
        rx.try_recv(),
        Ok(ControllerSignal::ForwardInput(KvmInputEvent::Key {
            hid_usage,
            pressed: true,
            repeat: false,
        })) if hid_usage == keymap::HID_CAPSLOCK
    ));
    assert!(matches!(
        rx.try_recv(),
        Ok(ControllerSignal::ForwardInput(KvmInputEvent::Key {
            hid_usage,
            pressed: false,
            repeat: false,
        })) if hid_usage == keymap::HID_CAPSLOCK
    ));

    // When controlling local screen, CapsLockToggle passes through locally even if suppression is stale true.
    shared.lock().unwrap().active_remote = None;
    suppression.set_suppressed(true, None);
    assert!(!handle_captured_event(
        &shared,
        &suppression,
        &tx,
        KvmCapturedEvent::CapsLockToggle,
    ));
    assert!(rx.try_recv().is_err());
}

#[test]
fn controlled_input_batch_ignored_when_screen_inactive() {
    assert!(!should_inject_controlled_input_batch(false));
    assert!(should_inject_controlled_input_batch(true));
}
