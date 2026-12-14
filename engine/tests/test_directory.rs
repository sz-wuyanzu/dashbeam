mod common;

use common::TestFixture;
use engine::{download, fetch_metadata, start_share, FileMetadata, ReceiveOptions, SendOptions};

#[tokio::test]
async fn e2e_directory_roundtrip() {
    let fixture = TestFixture::new();
    let source_dir = fixture.create_dir_with_files(
        "my_folder",
        &[
            ("root.txt", b"root file content"),
            ("sub/nested.txt", b"nested file content"),
        ],
    );
    let recv_dir = fixture.output_dir();

    let share = start_share(source_dir, SendOptions::default(), None, None)
        .await
        .expect("start_share should succeed");

    assert_eq!(share.entry_type, "directory");

    let (_cancel_tx, cancel_rx) = common::no_cancel();
    download(
        share.ticket.clone(),
        ReceiveOptions {
            output_dir: Some(recv_dir.clone()),
            ..Default::default()
        },
        None,
        cancel_rx,
    )
    .await
    .expect("download should succeed");

    let root_content =
        std::fs::read(recv_dir.join("my_folder/root.txt")).expect("root.txt should exist");
    assert_eq!(root_content, b"root file content");

    let nested_content = std::fs::read(recv_dir.join("my_folder/sub/nested.txt"))
        .expect("sub/nested.txt should exist");
    assert_eq!(nested_content, b"nested file content");

    drop(share);
}

#[tokio::test]
async fn e2e_directory_with_deep_nesting() {
    let fixture = TestFixture::new();
    let source_dir = fixture.create_dir_with_files(
        "deep",
        &[
            ("a.txt", b"level 0"),
            ("l1/b.txt", b"level 1"),
            ("l1/l2/c.txt", b"level 2"),
            ("l1/l2/l3/d.txt", b"level 3"),
        ],
    );
    let recv_dir = fixture.output_dir();

    let share = start_share(source_dir, SendOptions::default(), None, None)
        .await
        .expect("start_share should succeed");

    let (_cancel_tx, cancel_rx) = common::no_cancel();
    download(
        share.ticket.clone(),
        ReceiveOptions {
            output_dir: Some(recv_dir.clone()),
            ..Default::default()
        },
        None,
        cancel_rx,
    )
    .await
    .expect("download should succeed");

    assert_eq!(
        std::fs::read(recv_dir.join("deep/a.txt")).unwrap(),
        b"level 0"
    );
    assert_eq!(
        std::fs::read(recv_dir.join("deep/l1/b.txt")).unwrap(),
        b"level 1"
    );
    assert_eq!(
        std::fs::read(recv_dir.join("deep/l1/l2/c.txt")).unwrap(),
        b"level 2"
    );
    assert_eq!(
        std::fs::read(recv_dir.join("deep/l1/l2/l3/d.txt")).unwrap(),
        b"level 3"
    );

    drop(share);
}

#[tokio::test]
async fn e2e_empty_directory_roundtrip() {
    let fixture = TestFixture::new();
    let empty_root = fixture.dir.path().join("EmptyOnly");
    std::fs::create_dir_all(&empty_root).expect("create empty dir");
    let recv_empty_dir = fixture.output_dir_named("recv_empty");

    let empty_meta = FileMetadata {
        file_name: "EmptyOnly".into(),
        item_count: 1,
        size: 0,
        thumbnail: None,
        mime_type: Some("inode/directory".into()),
        items: None,
    };
    let share_empty = start_share(empty_root, SendOptions::default(), None, Some(empty_meta))
        .await
        .expect("start_share on empty folder should succeed");
    assert_eq!(share_empty.entry_type, "directory");
    assert_eq!(share_empty.size, 0);

    let meta_empty = fetch_metadata(share_empty.ticket.clone(), ReceiveOptions::default())
        .await
        .expect("fetch_metadata on empty folder should succeed");
    assert_eq!(meta_empty.size, 0);
    assert_ne!(meta_empty.file_name, protocol::EMPTY_DIRS_MANIFEST_NAME);

    let events_empty = common::MockEventEmitter::new();
    let (_cancel_tx1, cancel_rx1) = common::no_cancel();
    let res_empty = download(
        share_empty.ticket.clone(),
        ReceiveOptions {
            output_dir: Some(recv_empty_dir.clone()),
            ..Default::default()
        },
        Some(events_empty.clone()),
        cancel_rx1,
    )
    .await
    .expect("download empty folder should succeed");
    assert_eq!(
        res_empty.saved_paths,
        vec![recv_empty_dir.join("EmptyOnly")]
    );
    assert!(!events_empty.has_event("receive-file-names"));
    let completed_empty = events_empty.events_with_name("receive-completed");
    assert_eq!(completed_empty.len(), 1);
    let completed_empty_json: serde_json::Value =
        serde_json::from_str(completed_empty[0].payload.as_deref().unwrap()).unwrap();
    assert_eq!(completed_empty_json["bytes"], 0);
    assert!(recv_empty_dir.join("EmptyOnly").is_dir());
    assert!(
        !recv_empty_dir
            .join(protocol::EMPTY_DIRS_MANIFEST_NAME)
            .exists(),
        "manifest file must not be exported"
    );

    // Mixed folder containing a file and a nested empty subdirectory.
    let mixed_root = fixture.dir.path().join("MixedEmpty");
    std::fs::create_dir_all(mixed_root.join("sub/nested_empty")).expect("create nested empty");
    std::fs::write(mixed_root.join("hello.txt"), b"hello").expect("write hello.txt");
    let recv_mixed_dir = fixture.output_dir_named("recv_mixed");

    let share_mixed = start_share(mixed_root, SendOptions::default(), None, None)
        .await
        .expect("start_share on mixed folder should succeed");
    assert_eq!(share_mixed.size, 5);

    let events_mixed = common::MockEventEmitter::new();
    let (_cancel_tx2, cancel_rx2) = common::no_cancel();
    let res_mixed = download(
        share_mixed.ticket.clone(),
        ReceiveOptions {
            output_dir: Some(recv_mixed_dir.clone()),
            ..Default::default()
        },
        Some(events_mixed.clone()),
        cancel_rx2,
    )
    .await
    .expect("download mixed folder should succeed");
    assert!(res_mixed
        .saved_paths
        .contains(&recv_mixed_dir.join("MixedEmpty/hello.txt")));
    assert!(res_mixed
        .saved_paths
        .contains(&recv_mixed_dir.join("MixedEmpty/sub/nested_empty")));
    let completed_mixed = events_mixed.events_with_name("receive-completed");
    assert_eq!(completed_mixed.len(), 1);
    let completed_mixed_json: serde_json::Value =
        serde_json::from_str(completed_mixed[0].payload.as_deref().unwrap()).unwrap();
    assert_eq!(completed_mixed_json["bytes"], 5);
    assert_eq!(
        std::fs::read(recv_mixed_dir.join("MixedEmpty/hello.txt")).unwrap(),
        b"hello"
    );
    assert!(recv_mixed_dir.join("MixedEmpty/sub/nested_empty").is_dir());
    assert!(
        !recv_mixed_dir
            .join(protocol::EMPTY_DIRS_MANIFEST_NAME)
            .exists(),
        "manifest file must not be exported"
    );

    drop(share_empty);
    drop(share_mixed);
}
