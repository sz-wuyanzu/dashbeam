//! Persistent per-peer quick-chat history and incoming text handler for native
//! desktop and mobile builds.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Context;
use iroh::endpoint::SendStream;
use protocol::{write_message, AppHandle, ControlMessage, CHAT_MAX_TEXT_BYTES};
use serde::{Deserialize, Serialize};

use crate::device_identity::PairedDeviceStore;
use crate::pairing_util::emit_chat_message_received;

/// Maximum persisted messages retained per paired peer (oldest dropped first).
pub const MAX_MESSAGES_PER_PEER: usize = 200;

pub const CHAT_FILE: &str = "chat-messages.json";

/// An unparseable chat file is moved aside rather than overwritten, preserving
/// user history on serialization bugs.
pub const CORRUPT_CHAT_FILE: &str = "chat-messages.corrupt.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatDirection {
    Send,
    Receive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatDeliveryStatus {
    Queued,
    Sending,
    Delivered,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatMessageKind {
    #[default]
    Text,
    Image,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAttachment {
    pub name: String,
    #[serde(default)]
    pub item_count: u32,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub thumbnail_data_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessageRecord {
    pub id: String,
    pub peer_endpoint_id: String,
    pub direction: ChatDirection,
    pub text: String,
    pub created_at: u64,
    pub status: ChatDeliveryStatus,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub kind: ChatMessageKind,
    #[serde(default)]
    pub attachment: Option<ChatAttachment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatConversationSummary {
    pub peer_endpoint_id: String,
    pub last_message: Option<ChatMessageRecord>,
    pub unread_count: usize,
    pub total_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatDocument {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    conversations: HashMap<String, Vec<ChatMessageRecord>>,
}

const fn default_version() -> u32 {
    1
}

impl Default for ChatDocument {
    fn default() -> Self {
        Self {
            version: default_version(),
            conversations: HashMap::new(),
        }
    }
}

/// Validates outgoing or incoming quick-chat text before network or disk write.
pub fn validate_chat_text(text: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!text.trim().is_empty(), "Message cannot be empty");
    anyhow::ensure!(
        text.len() <= CHAT_MAX_TEXT_BYTES,
        "Message exceeds {CHAT_MAX_TEXT_BYTES} byte limit"
    );
    Ok(())
}

/// Mutex-serialized JSON store keeping per-device chat conversations on disk.
pub struct ChatStore {
    path: PathBuf,
    lock: Mutex<()>,
}

// History rotation must never silently cancel work the user already queued.
fn pending_send(row: &ChatMessageRecord) -> bool {
    row.direction == ChatDirection::Send
        && matches!(
            row.status,
            ChatDeliveryStatus::Queued | ChatDeliveryStatus::Sending
        )
}

fn trim_history(list: &mut Vec<ChatMessageRecord>) {
    let mut overflow = list.len().saturating_sub(MAX_MESSAGES_PER_PEER);
    if overflow == 0 {
        return;
    }
    // If all older entries are pending, retain the newest received message too.
    let last = list.len() - 1;
    let mut i = 0;
    list.retain(|row| {
        let evict = overflow > 0 && i != last && !pending_send(row);
        i += 1;
        if evict {
            overflow -= 1;
        }
        !evict
    });
}

fn append_with_history_limit(
    list: &mut Vec<ChatMessageRecord>,
    record: ChatMessageRecord,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !pending_send(&record)
            || list.iter().filter(|r| pending_send(r)).count() < MAX_MESSAGES_PER_PEER,
        "Outbox full: wait for pending messages to finish or remove one before sending"
    );
    list.push(record);
    trim_history(list);
    Ok(())
}

impl ChatStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(CHAT_FILE),
            lock: Mutex::new(()),
        }
    }

    fn normalize_peer(peer_endpoint_id: &str) -> String {
        peer_endpoint_id.trim().to_lowercase()
    }

    fn load_unlocked(&self) -> anyhow::Result<ChatDocument> {
        if !self.path.exists() {
            return Ok(ChatDocument::default());
        }
        let raw = std::fs::read_to_string(&self.path)
            .with_context(|| format!("read chat history at {}", self.path.display()))?;
        if raw.trim().is_empty() {
            return Ok(ChatDocument::default());
        }
        match serde_json::from_str::<ChatDocument>(&raw) {
            Ok(doc) => Ok(doc),
            Err(err) => {
                let corrupt_path = self.path.with_file_name(CORRUPT_CHAT_FILE);
                let _ = std::fs::rename(&self.path, &corrupt_path);
                tracing::warn!(
                    error = %err,
                    quarantined = %corrupt_path.display(),
                    "corrupt chat history moved aside; starting fresh"
                );
                Ok(ChatDocument::default())
            }
        }
    }

    fn write_unlocked(&self, doc: &ChatDocument) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp_path = self.path.with_extension("tmp");
        let serialized = serde_json::to_string_pretty(doc)?;
        std::fs::write(&tmp_path, serialized)
            .with_context(|| format!("write temp chat history at {}", tmp_path.display()))?;
        std::fs::rename(&tmp_path, &self.path)
            .with_context(|| format!("commit chat history at {}", self.path.display()))?;
        Ok(())
    }

    /// Reconciles any `Sending` rows left behind after an unclean process exit.
    pub fn reconcile_interrupted(&self) -> anyhow::Result<usize> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let mut updated = 0usize;
        for messages in doc.conversations.values_mut() {
            for msg in messages.iter_mut() {
                if msg.status == ChatDeliveryStatus::Sending {
                    msg.status = ChatDeliveryStatus::Failed;
                    msg.error = Some("Interrupted before delivery".to_string());
                    updated += 1;
                }
            }
        }
        if updated > 0 {
            self.write_unlocked(&doc)?;
        }
        Ok(updated)
    }

    /// Lists persisted messages for a paired device in chronological order.
    pub fn list_messages(&self, peer_endpoint_id: &str) -> anyhow::Result<Vec<ChatMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        Ok(doc.conversations.get(&key).cloned().unwrap_or_default())
    }

    /// Attachments waiting for the desktop sender. Text has its own engine outbox.
    pub fn queued_attachments(&self) -> anyhow::Result<Vec<ChatMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        Ok(self
            .load_unlocked()?
            .conversations
            .into_values()
            .flatten()
            .filter(|m| {
                m.direction == ChatDirection::Send
                    && m.kind != ChatMessageKind::Text
                    && m.status == ChatDeliveryStatus::Queued
            })
            .collect())
    }

    /// Returns per-peer summary metadata (last message and unread count).
    pub fn list_summaries(&self) -> anyhow::Result<Vec<ChatConversationSummary>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let mut out: Vec<ChatConversationSummary> = doc
            .conversations
            .into_iter()
            .filter(|(_, msgs)| !msgs.is_empty())
            .map(|(peer_endpoint_id, msgs)| {
                let unread_count = msgs
                    .iter()
                    .filter(|m| m.direction == ChatDirection::Receive && m.unread)
                    .count();
                let total_count = msgs.len();
                let last_message = msgs.into_iter().last();
                ChatConversationSummary {
                    peer_endpoint_id,
                    last_message,
                    unread_count,
                    total_count,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            let ta = a.last_message.as_ref().map(|m| m.created_at).unwrap_or(0);
            let tb = b.last_message.as_ref().map(|m| m.created_at).unwrap_or(0);
            tb.cmp(&ta)
        });
        Ok(out)
    }

    /// Appends a message to a peer conversation, deduplicating `(direction, id)`
    /// retries and capping history to `MAX_MESSAGES_PER_PEER`. Returns `(record, inserted)`.
    pub fn append_message(
        &self,
        mut record: ChatMessageRecord,
    ) -> anyhow::Result<(ChatMessageRecord, bool)> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(&record.peer_endpoint_id);
        record.peer_endpoint_id = key.clone();

        let list = doc.conversations.entry(key).or_default();
        if let Some(existing) = list
            .iter()
            .find(|m| m.id == record.id && m.direction == record.direction)
        {
            return Ok((existing.clone(), false));
        }

        append_with_history_limit(list, record.clone())?;
        self.write_unlocked(&doc)?;
        Ok((record, true))
    }

    /// Upserts a message keyed by `(direction, id)`.
    ///
    /// When an existing entry matches `(direction, id)`, its `text`, `status`,
    /// `error`, `kind`, and `attachment` are updated in place (and `unread` is
    /// cleared if the caller marks it read), returning `(updated, false)`.
    pub fn upsert_message(
        &self,
        mut record: ChatMessageRecord,
    ) -> anyhow::Result<(ChatMessageRecord, bool)> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(&record.peer_endpoint_id);
        record.peer_endpoint_id = key.clone();

        let list = doc.conversations.entry(key).or_default();
        if let Some(existing) = list
            .iter_mut()
            .find(|m| m.id == record.id && m.direction == record.direction)
        {
            existing.text = record.text;
            existing.status = record.status;
            existing.error = record.error;
            existing.kind = record.kind;
            existing.attachment = record.attachment;
            existing.unread = existing.unread && record.unread;
            let updated = existing.clone();
            self.write_unlocked(&doc)?;
            return Ok((updated, false));
        }

        append_with_history_limit(list, record.clone())?;
        self.write_unlocked(&doc)?;
        Ok((record, true))
    }

    /// Lists queued outgoing text messages for a peer in chronological (FIFO) order.
    pub fn list_queued_for_peer(
        &self,
        peer_endpoint_id: &str,
    ) -> anyhow::Result<Vec<ChatMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let queued = doc
            .conversations
            .get(&key)
            .map(|msgs| {
                msgs.iter()
                    .filter(|m| {
                        m.direction == ChatDirection::Send
                            && m.kind == ChatMessageKind::Text
                            && m.status == ChatDeliveryStatus::Queued
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        Ok(queued)
    }

    /// Creates or resets an outgoing text message with the requested initial `status`
    /// (`Sending` when a live session exists, or `Queued` when offline).
    pub fn prepare_send(
        &self,
        peer_endpoint_id: &str,
        text: &str,
        retry_message_id: Option<&str>,
        status: ChatDeliveryStatus,
    ) -> anyhow::Result<ChatMessageRecord> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let now = protocol::identity::unix_now_ms();

        let list = doc.conversations.entry(key.clone()).or_default();
        if let Some(id) = retry_message_id {
            if let Some(target) = list
                .iter_mut()
                .find(|m| m.id == id && m.direction == ChatDirection::Send)
            {
                target.text = text.to_string();
                target.status = status;
                target.error = None;
                target.created_at = now;
                let updated = target.clone();
                self.write_unlocked(&doc)?;
                return Ok(updated);
            }
        }

        let created = ChatMessageRecord {
            id: retry_message_id
                .map(str::to_string)
                .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()),
            peer_endpoint_id: key,
            direction: ChatDirection::Send,
            text: text.to_string(),
            created_at: now,
            status,
            error: None,
            unread: false,
            kind: ChatMessageKind::Text,
            attachment: None,
        };
        append_with_history_limit(list, created.clone())?;
        self.write_unlocked(&doc)?;
        Ok(created)
    }

    /// Resets an existing failed outgoing message to `Sending` for retry.
    pub fn prepare_retry(
        &self,
        peer_endpoint_id: &str,
        message_id: &str,
        text: &str,
    ) -> anyhow::Result<Option<ChatMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let Some(list) = doc.conversations.get_mut(&key) else {
            return Ok(None);
        };
        let Some(target) = list
            .iter_mut()
            .find(|m| m.id == message_id && m.direction == ChatDirection::Send)
        else {
            return Ok(None);
        };
        target.text = text.to_string();
        target.status = ChatDeliveryStatus::Sending;
        target.error = None;
        target.created_at = protocol::identity::unix_now_ms();
        let updated = target.clone();
        self.write_unlocked(&doc)?;
        Ok(Some(updated))
    }

    /// Updates delivery status and optional error on an outgoing message.
    pub fn update_status(
        &self,
        peer_endpoint_id: &str,
        message_id: &str,
        status: ChatDeliveryStatus,
        error: Option<String>,
    ) -> anyhow::Result<Option<ChatMessageRecord>> {
        self.update_status_for_direction(
            peer_endpoint_id,
            message_id,
            ChatDirection::Send,
            status,
            error,
        )
    }

    /// Updates delivery status and optional error for a message matching `(direction, id)`.
    pub fn update_status_for_direction(
        &self,
        peer_endpoint_id: &str,
        message_id: &str,
        direction: ChatDirection,
        status: ChatDeliveryStatus,
        error: Option<String>,
    ) -> anyhow::Result<Option<ChatMessageRecord>> {
        self.update_status_if(peer_endpoint_id, message_id, direction, status, error, None)
    }

    /// Check and transition under the same lock. A stale webview outbox snapshot
    /// must not turn an already-sent (or deleted) attachment back into a send.
    pub fn update_status_if(
        &self,
        peer_endpoint_id: &str,
        message_id: &str,
        direction: ChatDirection,
        status: ChatDeliveryStatus,
        error: Option<String>,
        expected: Option<ChatDeliveryStatus>,
    ) -> anyhow::Result<Option<ChatMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let Some(list) = doc.conversations.get_mut(&key) else {
            return Ok(None);
        };
        let Some(target) = list
            .iter_mut()
            .find(|m| m.id == message_id && m.direction == direction)
        else {
            return Ok(None);
        };
        if expected.is_some_and(|s| s != target.status) {
            return Ok(None);
        }
        target.status = status;
        target.error = error;
        let updated = target.clone();
        trim_history(list);
        self.write_unlocked(&doc)?;
        Ok(Some(updated))
    }

    /// Marks all incoming unread messages for `peer_endpoint_id` as read.
    pub fn mark_conversation_read(&self, peer_endpoint_id: &str) -> anyhow::Result<usize> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let Some(list) = doc.conversations.get_mut(&key) else {
            return Ok(0);
        };
        let mut marked = 0usize;
        for msg in list.iter_mut() {
            if msg.direction == ChatDirection::Receive && msg.unread {
                msg.unread = false;
                marked += 1;
            }
        }
        if marked > 0 {
            self.write_unlocked(&doc)?;
        }
        Ok(marked)
    }

    /// Deletes a single message from a peer conversation.
    ///
    /// When `direction` is provided, only entries matching both `id` and
    /// `direction` are removed so colliding IDs across directions stay intact.
    pub fn delete_message(
        &self,
        peer_endpoint_id: &str,
        message_id: &str,
        direction: Option<ChatDirection>,
    ) -> anyhow::Result<bool> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let Some(list) = doc.conversations.get_mut(&key) else {
            return Ok(false);
        };
        let before = list.len();
        list.retain(|m| m.id != message_id || direction.is_some_and(|dir| m.direction != dir));
        let removed = list.len() != before;
        if list.is_empty() {
            doc.conversations.remove(&key);
        }
        if removed {
            self.write_unlocked(&doc)?;
        }
        Ok(removed)
    }

    /// Clears all persisted messages for a peer conversation.
    pub fn clear_conversation(&self, peer_endpoint_id: &str) -> anyhow::Result<usize> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let removed = doc.conversations.remove(&key).map(|v| v.len()).unwrap_or(0);
        if removed > 0 {
            self.write_unlocked(&doc)?;
        }
        Ok(removed)
    }
}

/// Shared handler for inbound `ControlMessage::TextMessage` arriving over either
/// an inbound (`node.rs`) or outbound (`paired_connections.rs`) `CONTROL_ALPN` session.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_incoming_text_message(
    app_handle: &AppHandle,
    paired_store: &PairedDeviceStore,
    chat_store: &ChatStore,
    remote_endpoint_id: &str,
    message_id: String,
    text: String,
    _sent_at: u64,
    sender_name: String,
    mut send: SendStream,
) {
    if validate_chat_text(&text).is_err() {
        return;
    }

    let id = if message_id.trim().is_empty() {
        uuid::Uuid::new_v4().simple().to_string()
    } else {
        message_id
    };

    let resolved_name = paired_store
        .get(remote_endpoint_id)
        .ok()
        .flatten()
        .map(|d| d.display_name)
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| sender_name.trim().to_string());

    let record = ChatMessageRecord {
        id: id.clone(),
        peer_endpoint_id: remote_endpoint_id.to_lowercase(),
        direction: ChatDirection::Receive,
        text,
        created_at: protocol::identity::unix_now_ms(),
        status: ChatDeliveryStatus::Delivered,
        error: None,
        unread: true,
        kind: ChatMessageKind::Text,
        attachment: None,
    };

    let Ok((saved, inserted)) = chat_store.append_message(record) else {
        return;
    };

    if inserted {
        emit_chat_message_received(app_handle, &saved, &resolved_name, false);
    }

    let ack = ControlMessage::TextAck {
        message_id: id,
        received_at: protocol::identity::unix_now_ms(),
    };
    if write_message(&mut send, &ack).await.is_ok() {
        let _ = send.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_msg(id: &str, direction: ChatDirection, unread: bool) -> ChatMessageRecord {
        ChatMessageRecord {
            id: id.to_string(),
            peer_endpoint_id: "AA".repeat(32),
            direction,
            text: format!("msg {id}"),
            created_at: 100,
            status: ChatDeliveryStatus::Delivered,
            error: None,
            unread,
            kind: ChatMessageKind::Text,
            attachment: None,
        }
    }

    #[test]
    fn validates_empty_and_oversized_text() {
        assert!(validate_chat_text("").is_err());
        assert!(validate_chat_text("   \n\t ").is_err());
        assert!(validate_chat_text("hello").is_ok());
        let ok = "a".repeat(CHAT_MAX_TEXT_BYTES);
        assert!(validate_chat_text(&ok).is_ok());
        let too_big = "a".repeat(CHAT_MAX_TEXT_BYTES + 1);
        assert!(validate_chat_text(&too_big).is_err());
    }

    #[test]
    fn append_dedupes_caps_and_marks_read() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let peer = "aa".repeat(32);

        let (saved, inserted) = store
            .append_message(sample_msg("m1", ChatDirection::Receive, true))
            .unwrap();
        assert!(inserted);
        assert_eq!(saved.peer_endpoint_id, peer);

        // Retry with same id + direction is deduplicated.
        let (_, inserted_dup) = store
            .append_message(sample_msg("m1", ChatDirection::Receive, true))
            .unwrap();
        assert!(!inserted_dup);

        // Same id with opposite direction is still distinct.
        let (_, inserted_send) = store
            .append_message(sample_msg("m1", ChatDirection::Send, false))
            .unwrap();
        assert!(inserted_send);

        let summaries = store.list_summaries().unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].unread_count, 1);
        assert_eq!(summaries[0].total_count, 2);

        let marked = store.mark_conversation_read(&peer).unwrap();
        assert_eq!(marked, 1);
        let summaries = store.list_summaries().unwrap();
        assert_eq!(summaries[0].unread_count, 0);

        // Cap at MAX_MESSAGES_PER_PEER
        for idx in 0..(MAX_MESSAGES_PER_PEER + 15) {
            store
                .append_message(sample_msg(
                    &format!("cap-{idx}"),
                    ChatDirection::Send,
                    false,
                ))
                .unwrap();
        }
        let msgs = store.list_messages(&peer).unwrap();
        assert_eq!(msgs.len(), MAX_MESSAGES_PER_PEER);
    }

    #[test]
    fn delete_clear_and_reconcile_interrupted() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let peer = "bb".repeat(32);

        let mut sending = sample_msg("s1", ChatDirection::Send, false);
        sending.peer_endpoint_id = peer.clone();
        sending.status = ChatDeliveryStatus::Sending;
        store.append_message(sending).unwrap();

        assert_eq!(store.reconcile_interrupted().unwrap(), 1);
        let msgs = store.list_messages(&peer).unwrap();
        assert_eq!(msgs[0].status, ChatDeliveryStatus::Failed);

        assert!(store
            .delete_message(&peer, "s1", Some(ChatDirection::Send))
            .unwrap());
        assert!(store.list_messages(&peer).unwrap().is_empty());

        let mut m2 = sample_msg("s2", ChatDirection::Send, false);
        m2.peer_endpoint_id = peer.clone();
        store.append_message(m2).unwrap();
        assert_eq!(store.clear_conversation(&peer).unwrap(), 1);
        assert!(store.list_summaries().unwrap().is_empty());
    }

    #[test]
    fn direction_scoped_update_delete_and_upsert() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let peer = "cc".repeat(32);

        let mut recv = sample_msg("dup-1", ChatDirection::Receive, true);
        recv.peer_endpoint_id = peer.clone();
        recv.status = ChatDeliveryStatus::Sending;
        store.upsert_message(recv.clone()).unwrap();

        let mut sent = sample_msg("dup-1", ChatDirection::Send, false);
        sent.peer_endpoint_id = peer.clone();
        sent.status = ChatDeliveryStatus::Sending;
        store.append_message(sent).unwrap();

        // `update_status` only modifies the `Send` entry.
        store
            .update_status(&peer, "dup-1", ChatDeliveryStatus::Delivered, None)
            .unwrap();
        let msgs = store.list_messages(&peer).unwrap();
        assert_eq!(msgs[0].direction, ChatDirection::Receive);
        assert_eq!(msgs[0].status, ChatDeliveryStatus::Sending);
        assert_eq!(msgs[1].direction, ChatDirection::Send);
        assert_eq!(msgs[1].status, ChatDeliveryStatus::Delivered);

        // `upsert_message` updates the matching `Receive` entry without inserting a duplicate.
        recv.status = ChatDeliveryStatus::Delivered;
        recv.unread = true;
        let (upserted, inserted) = store.upsert_message(recv).unwrap();
        assert!(!inserted);
        assert_eq!(upserted.status, ChatDeliveryStatus::Delivered);
        assert_eq!(store.list_messages(&peer).unwrap().len(), 2);

        // Direction-scoped delete removes only `Send`.
        assert!(store
            .delete_message(&peer, "dup-1", Some(ChatDirection::Send))
            .unwrap());
        let remaining = store.list_messages(&peer).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].direction, ChatDirection::Receive);
    }

    #[test]
    fn queued_messages_survive_reconcile_and_drain_fifo() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let peer = "dd".repeat(32);

        let mut sending = sample_msg("s-send", ChatDirection::Send, false);
        sending.peer_endpoint_id = peer.clone();
        sending.status = ChatDeliveryStatus::Sending;
        store.append_message(sending).unwrap();

        let q1 = store
            .prepare_send(&peer, "first offline", None, ChatDeliveryStatus::Queued)
            .unwrap();
        let q2 = store
            .prepare_send(&peer, "second offline", None, ChatDeliveryStatus::Queued)
            .unwrap();

        let mut file = sample_msg("a-file", ChatDirection::Send, false);
        file.peer_endpoint_id = peer.clone();
        file.kind = ChatMessageKind::File;
        file.status = ChatDeliveryStatus::Queued;
        store.append_message(file).unwrap();

        // Only `Sending` turns into `Failed`; `Queued` outbox entries remain intact.
        assert_eq!(store.reconcile_interrupted().unwrap(), 1);

        let queued = store.list_queued_for_peer(&peer).unwrap();
        assert_eq!(queued.len(), 2);
        assert_eq!(queued[0].id, q1.id);
        assert_eq!(queued[1].id, q2.id);

        let restored = ChatStore::new(dir.path()).queued_attachments().unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].id, "a-file");
    }

    #[test]
    fn queue_survives_history_rotation_and_restart() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let mut pending = sample_msg("kept", ChatDirection::Send, false);
        pending.kind = ChatMessageKind::File;
        pending.status = ChatDeliveryStatus::Queued;
        let peer = pending.peer_endpoint_id.clone();
        store.append_message(pending).unwrap();
        for i in 0..MAX_MESSAGES_PER_PEER {
            store
                .upsert_message(sample_msg(
                    &format!("new-{i}"),
                    ChatDirection::Receive,
                    false,
                ))
                .unwrap();
        }
        let restarted = ChatStore::new(dir.path());
        assert_eq!(restarted.queued_attachments().unwrap().len(), 1);
        let history = restarted.list_messages(&peer).unwrap();
        assert_eq!(history.len(), MAX_MESSAGES_PER_PEER);
        assert_eq!(history.first().unwrap().id, "kept");
        assert_eq!(
            history.last().unwrap().id,
            format!("new-{}", MAX_MESSAGES_PER_PEER - 1)
        );
    }

    #[test]
    fn stale_outbox_snapshot_cannot_reclaim_a_completed_send() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let mut file = sample_msg("same-id", ChatDirection::Send, false);
        file.kind = ChatMessageKind::File;
        file.status = ChatDeliveryStatus::Queued;
        let peer = file.peer_endpoint_id.clone();
        store.append_message(file).unwrap();
        let stale = store.queued_attachments().unwrap().pop().unwrap();
        let claim = || {
            store
                .update_status_if(
                    &peer,
                    &stale.id,
                    ChatDirection::Send,
                    ChatDeliveryStatus::Sending,
                    None,
                    Some(ChatDeliveryStatus::Queued),
                )
                .unwrap()
        };
        assert!(claim().is_some());
        store
            .update_status(&peer, &stale.id, ChatDeliveryStatus::Delivered, None)
            .unwrap();
        assert!(claim().is_none(), "the same invite would be sent twice");
        assert_eq!(
            store.list_messages(&peer).unwrap()[0].status,
            ChatDeliveryStatus::Delivered
        );
    }

    #[test]
    fn full_outbox_refuses_new_send_without_evicting_prior_work() {
        let mut list = Vec::new();
        for i in 0..MAX_MESSAGES_PER_PEER {
            let mut row = sample_msg(&i.to_string(), ChatDirection::Send, false);
            row.status = ChatDeliveryStatus::Queued;
            append_with_history_limit(&mut list, row).unwrap();
        }
        let mut extra = list[0].clone();
        extra.id = "extra".into();
        assert!(append_with_history_limit(&mut list, extra).is_err());
        for id in ["incoming1", "incoming2"] {
            append_with_history_limit(&mut list, sample_msg(id, ChatDirection::Receive, true))
                .unwrap();
        }
        assert_eq!(
            list.iter().filter(|r| pending_send(r)).count(),
            MAX_MESSAGES_PER_PEER
        );
        assert_eq!(list.len(), MAX_MESSAGES_PER_PEER + 1);
        assert_eq!(list.last().unwrap().id, "incoming2");
    }

    #[test]
    fn quarantines_corrupt_history_file() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join(CHAT_FILE), "{not valid json").unwrap();
        let store = ChatStore::new(dir.path());
        assert!(store.list_summaries().unwrap().is_empty());
        assert!(dir.path().join(CORRUPT_CHAT_FILE).exists());
    }
}
