//! Persistent per-peer quick-chat history and incoming text handler for native
//! desktop and mobile builds.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Context;
use iroh::endpoint::SendStream;
use protocol::{
    write_message, AppHandle, ChatGroupMemberWire, ChatGroupWire, ControlMessage, GroupSyncAction,
    CHAT_GROUP_MAX_MEMBERS, CHAT_GROUP_MAX_NAME_BYTES, CHAT_MAX_TEXT_BYTES,
};
use serde::{Deserialize, Serialize};

use crate::device_identity::PairedDeviceStore;
use crate::pairing_util::{
    emit_chat_group_message_received, emit_chat_group_updated, emit_chat_message_received,
};

/// Maximum persisted messages retained per paired peer (oldest dropped first).
pub const MAX_MESSAGES_PER_PEER: usize = 200;

/// Maximum persisted messages retained per group chat (oldest dropped first).
pub const MAX_MESSAGES_PER_GROUP: usize = 200;

pub const CHAT_FILE: &str = "chat-messages.json";

/// Last known-good backup written before every atomic replace of `CHAT_FILE`.
pub const BACKUP_CHAT_FILE: &str = "chat-messages.json.bak";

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessagePage<T> {
    pub items: Vec<T>,
    pub has_more: bool,
    pub next_before_created_at: Option<u64>,
    pub next_before_id: Option<String>,
}

fn paginate_messages<T: Clone, FTime, FId>(
    list: &[T],
    limit: usize,
    before_created_at: Option<u64>,
    before_id: Option<&str>,
    get_time: FTime,
    get_id: FId,
) -> ChatMessagePage<T>
where
    FTime: Fn(&T) -> u64,
    FId: Fn(&T) -> &str,
{
    if list.is_empty() {
        return ChatMessagePage {
            items: Vec::new(),
            has_more: false,
            next_before_created_at: None,
            next_before_id: None,
        };
    }

    let clamped = limit.clamp(1, MAX_MESSAGES_PER_PEER);
    let mut ordered: Vec<&T> = list.iter().collect();
    ordered.sort_by_key(|m| get_time(m));

    let eligible: Vec<&T> = match before_created_at {
        None => ordered,
        Some(cursor_ts) => {
            let trimmed_id = before_id.map(str::trim).filter(|id| !id.is_empty());
            if let Some(cursor_id) = trimmed_id {
                if let Some(pos) = ordered
                    .iter()
                    .rposition(|m| get_time(m) == cursor_ts && get_id(m) == cursor_id)
                {
                    ordered[..pos].to_vec()
                } else {
                    ordered
                        .into_iter()
                        .filter(|m| {
                            let ts = get_time(m);
                            ts < cursor_ts || (ts == cursor_ts && get_id(m) < cursor_id)
                        })
                        .collect()
                }
            } else {
                ordered
                    .into_iter()
                    .filter(|m| get_time(m) < cursor_ts)
                    .collect()
            }
        }
    };

    let has_more = eligible.len() > clamped;
    let start = eligible.len().saturating_sub(clamped);
    let items: Vec<T> = eligible[start..].iter().map(|m| (*m).clone()).collect();
    let (next_before_created_at, next_before_id) = match items.first() {
        Some(oldest) => (Some(get_time(oldest)), Some(get_id(oldest).to_string())),
        None => (None, None),
    };

    ChatMessagePage {
        items,
        has_more,
        next_before_created_at,
        next_before_id,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGroupMember {
    pub endpoint_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub device_type: String,
}

impl From<&ChatGroupMember> for ChatGroupMemberWire {
    fn from(member: &ChatGroupMember) -> Self {
        Self {
            endpoint_id: member.endpoint_id.clone(),
            display_name: member.display_name.clone(),
            device_type: member.device_type.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGroupRecord {
    pub id: String,
    pub name: String,
    pub created_by: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub version: u64,
    #[serde(default)]
    pub members: Vec<ChatGroupMember>,
    #[serde(default)]
    pub left: bool,
}

impl ChatGroupRecord {
    pub fn to_wire(&self) -> ChatGroupWire {
        ChatGroupWire {
            id: self.id.clone(),
            name: self.name.clone(),
            created_by: self.created_by.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            version: self.version,
            members: self.members.iter().map(ChatGroupMemberWire::from).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GroupMemberDeliveryStatus {
    Queued,
    Sending,
    Delivered,
    Failed,
    Unpaired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMemberDelivery {
    pub endpoint_id: String,
    pub status: GroupMemberDeliveryStatus,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGroupMessageRecord {
    pub id: String,
    pub group_id: String,
    pub sender_endpoint_id: String,
    #[serde(default)]
    pub sender_name: String,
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
    #[serde(default)]
    pub deliveries: Vec<GroupMemberDelivery>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGroupSummary {
    pub group: ChatGroupRecord,
    pub last_message: Option<ChatGroupMessageRecord>,
    pub unread_count: usize,
    pub total_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingGroupSync {
    pub group_id: String,
    pub action: GroupSyncAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_snapshot: Option<ChatGroupWire>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatDocument {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    conversations: HashMap<String, Vec<ChatMessageRecord>>,
    #[serde(default)]
    groups: HashMap<String, ChatGroupRecord>,
    #[serde(default)]
    group_conversations: HashMap<String, Vec<ChatGroupMessageRecord>>,
    #[serde(default)]
    pending_group_syncs: HashMap<String, Vec<PendingGroupSync>>,
}

const fn default_version() -> u32 {
    2
}

impl Default for ChatDocument {
    fn default() -> Self {
        Self {
            version: default_version(),
            conversations: HashMap::new(),
            groups: HashMap::new(),
            group_conversations: HashMap::new(),
            pending_group_syncs: HashMap::new(),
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

fn clamp_utf8(value: &str, max_bytes: usize) -> String {
    let mut s = value.trim().to_string();
    if s.len() > max_bytes {
        let mut end = max_bytes;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

/// Normalizes and validates a group name for creation or rename.
pub fn validate_group_name(name: &str) -> anyhow::Result<String> {
    let trimmed = clamp_utf8(name, CHAT_GROUP_MAX_NAME_BYTES);
    anyhow::ensure!(!trimmed.is_empty(), "Group name cannot be empty");
    Ok(trimmed)
}

fn sanitize_group_members(members: Vec<ChatGroupMember>) -> Vec<ChatGroupMember> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for m in members {
        let id = m.endpoint_id.trim().to_lowercase();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        out.push(ChatGroupMember {
            endpoint_id: id,
            display_name: clamp_utf8(&m.display_name, 128),
            device_type: clamp_utf8(&m.device_type, 32),
        });
        if out.len() >= CHAT_GROUP_MAX_MEMBERS {
            break;
        }
    }
    out
}

/// Computes aggregate delivery status across individual group member states.
pub fn aggregate_group_status(
    deliveries: &[GroupMemberDelivery],
) -> (ChatDeliveryStatus, Option<String>) {
    if deliveries.is_empty() {
        return (ChatDeliveryStatus::Delivered, None);
    }
    if deliveries
        .iter()
        .any(|d| d.status == GroupMemberDeliveryStatus::Sending)
    {
        return (ChatDeliveryStatus::Sending, None);
    }
    if deliveries
        .iter()
        .any(|d| d.status == GroupMemberDeliveryStatus::Queued)
    {
        return (ChatDeliveryStatus::Queued, None);
    }
    let has_delivered = deliveries
        .iter()
        .any(|d| d.status == GroupMemberDeliveryStatus::Delivered);
    if let Some(failed) = deliveries
        .iter()
        .find(|d| d.status == GroupMemberDeliveryStatus::Failed)
    {
        return (ChatDeliveryStatus::Failed, failed.error.clone());
    }
    if has_delivered {
        return (ChatDeliveryStatus::Delivered, None);
    }
    // All recipients are `Unpaired`.
    (
        ChatDeliveryStatus::Failed,
        Some("No paired recipients available".to_string()),
    )
}

/// Mutex-serialized JSON store keeping per-device and group chat histories on disk.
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

fn pending_group_send(row: &ChatGroupMessageRecord) -> bool {
    row.direction == ChatDirection::Send
        && matches!(
            row.status,
            ChatDeliveryStatus::Queued | ChatDeliveryStatus::Sending
        )
}

fn trim_history_with<T>(list: &mut Vec<T>, max_items: usize, is_pending: impl Fn(&T) -> bool) {
    let mut overflow = list.len().saturating_sub(max_items);
    if overflow == 0 {
        return;
    }
    // If all older entries are pending, retain the newest received message too.
    let last = list.len() - 1;
    let mut i = 0;
    list.retain(|row| {
        let evict = overflow > 0 && i != last && !is_pending(row);
        i += 1;
        if evict {
            overflow -= 1;
        }
        !evict
    });
}

fn trim_history(list: &mut Vec<ChatMessageRecord>) {
    trim_history_with(list, MAX_MESSAGES_PER_PEER, pending_send);
}

fn trim_group_history(list: &mut Vec<ChatGroupMessageRecord>) {
    trim_history_with(list, MAX_MESSAGES_PER_GROUP, pending_group_send);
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

fn append_group_with_history_limit(
    list: &mut Vec<ChatGroupMessageRecord>,
    record: ChatGroupMessageRecord,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !pending_group_send(&record)
            || list.iter().filter(|r| pending_group_send(r)).count() < MAX_MESSAGES_PER_GROUP,
        "Outbox full: wait for pending messages to finish or remove one before sending"
    );
    list.push(record);
    trim_group_history(list);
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

    fn backup_path(&self) -> PathBuf {
        self.path.with_file_name(BACKUP_CHAT_FILE)
    }

    fn try_load_backup_unlocked(&self) -> Option<ChatDocument> {
        let bak_path = self.backup_path();
        let raw = std::fs::read_to_string(&bak_path).ok()?;
        if raw.trim().is_empty() {
            return None;
        }
        serde_json::from_str::<ChatDocument>(&raw).ok()
    }

    fn replace_file_with_retry(src: &Path, dst: &Path) -> std::io::Result<()> {
        let mut last_err = None;
        for attempt in 0..5u32 {
            match std::fs::rename(src, dst) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    let retryable = matches!(
                        err.kind(),
                        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
                    );
                    last_err = Some(err);
                    if !retryable || attempt == 4 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10u64 << attempt));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::Other, "failed to replace chat file")
        }))
    }

    fn load_unlocked(&self) -> anyhow::Result<ChatDocument> {
        if !self.path.exists() {
            if let Some(recovered) = self.try_load_backup_unlocked() {
                tracing::warn!(
                    backup = %self.backup_path().display(),
                    "primary chat history missing; recovered from backup"
                );
                let _ = self.write_unlocked(&recovered);
                return Ok(recovered);
            }
            return Ok(ChatDocument::default());
        }
        let raw = std::fs::read_to_string(&self.path)
            .with_context(|| format!("read chat history at {}", self.path.display()))?;
        if raw.trim().is_empty() {
            if let Some(recovered) = self.try_load_backup_unlocked() {
                tracing::warn!(
                    backup = %self.backup_path().display(),
                    "primary chat history empty/truncated; recovered from backup"
                );
                let _ = self.write_unlocked(&recovered);
                return Ok(recovered);
            }
            return Ok(ChatDocument::default());
        }
        match serde_json::from_str::<ChatDocument>(&raw) {
            Ok(doc) => Ok(doc),
            Err(err) => {
                let corrupt_path = self.path.with_file_name(CORRUPT_CHAT_FILE);
                let _ = std::fs::rename(&self.path, &corrupt_path);
                if let Some(recovered) = self.try_load_backup_unlocked() {
                    tracing::warn!(
                        error = %err,
                        quarantined = %corrupt_path.display(),
                        backup = %self.backup_path().display(),
                        "corrupt chat history moved aside; recovered from backup"
                    );
                    let _ = self.write_unlocked(&recovered);
                    return Ok(recovered);
                }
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
        let mut to_write = doc.clone();
        to_write.version = default_version();
        let serialized = serde_json::to_string_pretty(&to_write)?;

        let unique_tmp = self.path.with_file_name(format!(
            "{}.{}.tmp",
            CHAT_FILE,
            uuid::Uuid::new_v4().simple()
        ));
        let write_result = (|| -> std::io::Result<()> {
            let mut file = std::fs::File::create(&unique_tmp)?;
            file.write_all(serialized.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&unique_tmp);
            return Err(err).with_context(|| {
                format!("write temp chat history at {}", unique_tmp.display())
            });
        }

        // Snapshot the current valid file to `.bak` before replacing it.
        if self.path.exists() {
            if let Ok(meta) = std::fs::metadata(&self.path) {
                if meta.len() > 2 {
                    let _ = std::fs::copy(&self.path, self.backup_path());
                }
            }
        }

        if let Err(err) = Self::replace_file_with_retry(&unique_tmp, &self.path) {
            let _ = std::fs::remove_file(&unique_tmp);
            return Err(err)
                .with_context(|| format!("commit chat history at {}", self.path.display()));
        }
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
        for messages in doc.group_conversations.values_mut() {
            for msg in messages.iter_mut() {
                let mut touched = false;
                for delivery in msg.deliveries.iter_mut() {
                    if delivery.status == GroupMemberDeliveryStatus::Sending {
                        delivery.status = GroupMemberDeliveryStatus::Failed;
                        delivery.error = Some("Interrupted before delivery".to_string());
                        touched = true;
                    }
                }
                if msg.status == ChatDeliveryStatus::Sending || touched {
                    if msg.deliveries.is_empty() {
                        msg.status = ChatDeliveryStatus::Failed;
                        msg.error = Some("Interrupted before delivery".to_string());
                    } else {
                        let (status, error) = aggregate_group_status(&msg.deliveries);
                        msg.status = status;
                        msg.error = error;
                    }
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

    /// Returns a chronological ascending page of messages strictly older than
    /// the optional `(before_created_at, before_id)` cursor.
    pub fn list_messages_page(
        &self,
        peer_endpoint_id: &str,
        limit: usize,
        before_created_at: Option<u64>,
        before_id: Option<&str>,
    ) -> anyhow::Result<ChatMessagePage<ChatMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let list = doc
            .conversations
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Ok(paginate_messages(
            list,
            limit,
            before_created_at,
            before_id,
            |m| m.created_at,
            |m| m.id.as_str(),
        ))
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

    fn enqueue_pending_group_sync_unlocked(
        doc: &mut ChatDocument,
        peer_endpoint_id: &str,
        item: PendingGroupSync,
    ) {
        let key = Self::normalize_peer(peer_endpoint_id);
        if key.is_empty() {
            return;
        }
        let list = doc.pending_group_syncs.entry(key).or_default();
        list.retain(|existing| existing.group_id != item.group_id);
        list.push(item);
    }

    /// Lists all persisted group chat records sorted by most recently updated.
    pub fn list_groups(&self) -> anyhow::Result<Vec<ChatGroupRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let mut groups: Vec<ChatGroupRecord> = doc.groups.into_values().collect();
        groups.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        Ok(groups)
    }

    /// Returns per-group summary metadata (group info, last message, and unread count).
    pub fn list_group_summaries(&self) -> anyhow::Result<Vec<ChatGroupSummary>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let mut out: Vec<ChatGroupSummary> = doc
            .groups
            .into_iter()
            .map(|(group_id, group)| {
                let msgs = doc
                    .group_conversations
                    .get(&group_id)
                    .cloned()
                    .unwrap_or_default();
                let unread_count = msgs
                    .iter()
                    .filter(|m| m.direction == ChatDirection::Receive && m.unread)
                    .count();
                let total_count = msgs.len();
                let last_message = msgs.into_iter().last();
                ChatGroupSummary {
                    group,
                    last_message,
                    unread_count,
                    total_count,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            let ta = a
                .last_message
                .as_ref()
                .map(|m| m.created_at)
                .unwrap_or(a.group.updated_at);
            let tb = b
                .last_message
                .as_ref()
                .map(|m| m.created_at)
                .unwrap_or(b.group.updated_at);
            tb.cmp(&ta)
        });
        Ok(out)
    }

    /// Returns a single group record by ID, if present.
    pub fn get_group(&self, group_id: &str) -> anyhow::Result<Option<ChatGroupRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        Ok(doc.groups.get(group_id.trim()).cloned())
    }

    /// Creates a new group locally and enqueues `Upsert` syncs for all other members.
    pub fn create_group(
        &self,
        name: &str,
        self_member: ChatGroupMember,
        other_members: Vec<ChatGroupMember>,
    ) -> anyhow::Result<ChatGroupRecord> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let normalized_name = validate_group_name(name)?;
        let self_id = Self::normalize_peer(&self_member.endpoint_id);
        anyhow::ensure!(!self_id.is_empty(), "Missing local endpoint id");

        let mut raw_members = Vec::with_capacity(other_members.len() + 1);
        raw_members.push(self_member);
        raw_members.extend(other_members);
        let members = sanitize_group_members(raw_members);
        anyhow::ensure!(
            members.len() >= 2,
            "Select at least one paired device to create a group"
        );

        let now = protocol::identity::unix_now_ms();
        let group = ChatGroupRecord {
            id: uuid::Uuid::new_v4().simple().to_string(),
            name: normalized_name,
            created_by: self_id.clone(),
            created_at: now,
            updated_at: now,
            version: 1,
            members,
            left: false,
        };

        for member in &group.members {
            if member.endpoint_id != self_id {
                Self::enqueue_pending_group_sync_unlocked(
                    &mut doc,
                    &member.endpoint_id,
                    PendingGroupSync {
                        group_id: group.id.clone(),
                        action: GroupSyncAction::Upsert,
                        group_snapshot: None,
                    },
                );
            }
        }
        doc.groups.insert(group.id.clone(), group.clone());
        self.write_unlocked(&doc)?;
        Ok(group)
    }

    /// Renames an active group and queues `Upsert` syncs for all other members.
    pub fn rename_group(
        &self,
        group_id: &str,
        self_endpoint_id: &str,
        new_name: &str,
    ) -> anyhow::Result<ChatGroupRecord> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let normalized_name = validate_group_name(new_name)?;
        let self_id = Self::normalize_peer(self_endpoint_id);
        let group = doc
            .groups
            .get_mut(group_id.trim())
            .context("Group not found")?;
        anyhow::ensure!(!group.left, "You have left this group");
        anyhow::ensure!(
            group.members.iter().any(|m| m.endpoint_id == self_id),
            "Only group members can rename the group"
        );
        if group.name == normalized_name {
            return Ok(group.clone());
        }
        group.name = normalized_name;
        group.version = group.version.saturating_add(1);
        group.updated_at = protocol::identity::unix_now_ms();
        let updated = group.clone();

        for member in &updated.members {
            if member.endpoint_id != self_id {
                Self::enqueue_pending_group_sync_unlocked(
                    &mut doc,
                    &member.endpoint_id,
                    PendingGroupSync {
                        group_id: updated.id.clone(),
                        action: GroupSyncAction::Upsert,
                        group_snapshot: None,
                    },
                );
            }
        }
        self.write_unlocked(&doc)?;
        Ok(updated)
    }

    /// Adds new members to an active group and queues `Upsert` syncs for all peers.
    pub fn add_group_members(
        &self,
        group_id: &str,
        self_endpoint_id: &str,
        new_members: Vec<ChatGroupMember>,
    ) -> anyhow::Result<(ChatGroupRecord, Vec<String>)> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let self_id = Self::normalize_peer(self_endpoint_id);
        let group = doc
            .groups
            .get_mut(group_id.trim())
            .context("Group not found")?;
        anyhow::ensure!(!group.left, "You have left this group");
        anyhow::ensure!(
            group.members.iter().any(|m| m.endpoint_id == self_id),
            "Only group members can add participants"
        );

        let existing_ids: HashSet<String> =
            group.members.iter().map(|m| m.endpoint_id.clone()).collect();
        let mut combined = group.members.clone();
        combined.extend(new_members);
        let sanitized = sanitize_group_members(combined);

        let added_ids: Vec<String> = sanitized
            .iter()
            .filter(|m| !existing_ids.contains(&m.endpoint_id))
            .map(|m| m.endpoint_id.clone())
            .collect();
        if added_ids.is_empty() {
            return Ok((group.clone(), Vec::new()));
        }

        group.members = sanitized;
        group.version = group.version.saturating_add(1);
        group.updated_at = protocol::identity::unix_now_ms();
        let updated = group.clone();

        for member in &updated.members {
            if member.endpoint_id != self_id {
                Self::enqueue_pending_group_sync_unlocked(
                    &mut doc,
                    &member.endpoint_id,
                    PendingGroupSync {
                        group_id: updated.id.clone(),
                        action: GroupSyncAction::Upsert,
                        group_snapshot: None,
                    },
                );
            }
        }
        self.write_unlocked(&doc)?;
        Ok((updated, added_ids))
    }

    /// Marks the local device as having left `group_id` and queues `Leave` syncs
    /// for all other group members so they remove this device from their roster.
    pub fn leave_group(
        &self,
        group_id: &str,
        self_endpoint_id: &str,
    ) -> anyhow::Result<(ChatGroupRecord, Vec<String>)> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let self_id = Self::normalize_peer(self_endpoint_id);
        let group = doc
            .groups
            .get_mut(group_id.trim())
            .context("Group not found")?;

        if group.left {
            return Ok((group.clone(), Vec::new()));
        }

        let target_peers: Vec<String> = group
            .members
            .iter()
            .filter(|m| m.endpoint_id != self_id)
            .map(|m| m.endpoint_id.clone())
            .collect();

        group.members.retain(|m| m.endpoint_id != self_id);
        group.left = true;
        group.version = group.version.saturating_add(1);
        group.updated_at = protocol::identity::unix_now_ms();
        let updated = group.clone();
        let snapshot = updated.to_wire();

        for peer_id in &target_peers {
            Self::enqueue_pending_group_sync_unlocked(
                &mut doc,
                peer_id,
                PendingGroupSync {
                    group_id: updated.id.clone(),
                    action: GroupSyncAction::Leave,
                    group_snapshot: Some(snapshot.clone()),
                },
            );
        }
        self.write_unlocked(&doc)?;
        Ok((updated, target_peers))
    }

    /// Deletes a group and its local message history. If the local device has not
    /// left the group yet, queues `Leave` syncs with a wire snapshot so peers still
    /// receive the departure notification.
    pub fn delete_group(
        &self,
        group_id: &str,
        self_endpoint_id: &str,
    ) -> anyhow::Result<(bool, Option<(ChatGroupRecord, Vec<String>)>)> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let gid = group_id.trim().to_string();
        let self_id = Self::normalize_peer(self_endpoint_id);

        let mut leave_notice = None;
        if let Some(mut existing) = doc.groups.remove(&gid) {
            if !existing.left {
                let target_peers: Vec<String> = existing
                    .members
                    .iter()
                    .filter(|m| m.endpoint_id != self_id)
                    .map(|m| m.endpoint_id.clone())
                    .collect();
                existing.members.retain(|m| m.endpoint_id != self_id);
                existing.left = true;
                existing.version = existing.version.saturating_add(1);
                existing.updated_at = protocol::identity::unix_now_ms();
                let snapshot = existing.to_wire();
                for peer_id in &target_peers {
                    Self::enqueue_pending_group_sync_unlocked(
                        &mut doc,
                        peer_id,
                        PendingGroupSync {
                            group_id: gid.clone(),
                            action: GroupSyncAction::Leave,
                            group_snapshot: Some(snapshot.clone()),
                        },
                    );
                }
                if !target_peers.is_empty() {
                    leave_notice = Some((existing, target_peers));
                }
            }
            doc.group_conversations.remove(&gid);
            self.write_unlocked(&doc)?;
            return Ok((true, leave_notice));
        }

        let removed_msgs = doc.group_conversations.remove(&gid).is_some();
        if removed_msgs {
            self.write_unlocked(&doc)?;
        }
        Ok((removed_msgs, None))
    }

    /// Applies an authenticated inbound `GroupSync` from `remote_endpoint_id`.
    /// Returns `Ok(Some((record, changed)))` when authorized (even if stale/idempotent),
    /// or `Ok(None)` when rejected by membership/validation rules.
    pub fn apply_incoming_group_sync(
        &self,
        self_endpoint_id: &str,
        remote_endpoint_id: &str,
        action: GroupSyncAction,
        wire: ChatGroupWire,
    ) -> anyhow::Result<Option<(ChatGroupRecord, bool)>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let self_id = Self::normalize_peer(self_endpoint_id);
        let remote_id = Self::normalize_peer(remote_endpoint_id);
        let gid = wire.id.trim().to_string();
        if gid.is_empty() || self_id.is_empty() || remote_id.is_empty() {
            return Ok(None);
        }
        let Ok(clean_name) = validate_group_name(&wire.name) else {
            return Ok(None);
        };
        let sanitized_members = sanitize_group_members(
            wire.members
                .into_iter()
                .map(|m| ChatGroupMember {
                    endpoint_id: m.endpoint_id,
                    display_name: m.display_name,
                    device_type: m.device_type,
                })
                .collect(),
        );

        match action {
            GroupSyncAction::Upsert => {
                if let Some(existing) = doc.groups.get(&gid).cloned() {
                    let remote_known = existing.members.iter().any(|m| m.endpoint_id == remote_id);
                    if !remote_known {
                        return Ok(None);
                    }
                    let incoming_key = (wire.version, wire.updated_at);
                    let existing_key = (existing.version, existing.updated_at);
                    if incoming_key <= existing_key {
                        return Ok(Some((existing, false)));
                    }
                    let contains_self = sanitized_members.iter().any(|m| m.endpoint_id == self_id);
                    if existing.left && !contains_self {
                        return Ok(Some((existing, false)));
                    }
                    let updated = ChatGroupRecord {
                        id: gid.clone(),
                        name: clean_name,
                        created_by: if existing.created_by.is_empty() {
                            Self::normalize_peer(&wire.created_by)
                        } else {
                            existing.created_by
                        },
                        created_at: existing.created_at.min(wire.created_at.max(1)),
                        updated_at: wire.updated_at.max(existing.updated_at),
                        version: wire.version,
                        members: sanitized_members,
                        left: !contains_self,
                    };
                    doc.groups.insert(gid, updated.clone());
                    self.write_unlocked(&doc)?;
                    Ok(Some((updated, true)))
                } else {
                    // Never resurrect a group whose local Leave sync is still pending delivery.
                    let has_pending_leave = doc.pending_group_syncs.values().any(|entries| {
                        entries.iter().any(|entry| {
                            entry.group_id == gid && entry.action == GroupSyncAction::Leave
                        })
                    });
                    if has_pending_leave {
                        return Ok(None);
                    }
                    let contains_self = sanitized_members.iter().any(|m| m.endpoint_id == self_id);
                    let contains_remote =
                        sanitized_members.iter().any(|m| m.endpoint_id == remote_id);
                    if !contains_self || !contains_remote {
                        return Ok(None);
                    }
                    let now = protocol::identity::unix_now_ms();
                    let created = ChatGroupRecord {
                        id: gid.clone(),
                        name: clean_name,
                        created_by: {
                            let cb = Self::normalize_peer(&wire.created_by);
                            if cb.is_empty() {
                                remote_id
                            } else {
                                cb
                            }
                        },
                        created_at: if wire.created_at == 0 {
                            now
                        } else {
                            wire.created_at
                        },
                        updated_at: if wire.updated_at == 0 {
                            now
                        } else {
                            wire.updated_at
                        },
                        version: wire.version.max(1),
                        members: sanitized_members,
                        left: false,
                    };
                    doc.groups.insert(gid, created.clone());
                    self.write_unlocked(&doc)?;
                    Ok(Some((created, true)))
                }
            }
            GroupSyncAction::Leave => {
                let Some(mut existing) = doc.groups.get(&gid).cloned() else {
                    return Ok(None);
                };
                if !existing.members.iter().any(|m| m.endpoint_id == remote_id) {
                    return Ok(Some((existing, false)));
                }
                existing.members.retain(|m| m.endpoint_id != remote_id);
                existing.version = existing.version.max(wire.version);
                existing.updated_at = existing
                    .updated_at
                    .max(wire.updated_at)
                    .max(protocol::identity::unix_now_ms());
                doc.groups.insert(gid, existing.clone());
                self.write_unlocked(&doc)?;
                Ok(Some((existing, true)))
            }
        }
    }

    /// Returns all active (not locally left) groups that include `peer_endpoint_id`
    /// as a member. Used on peer reconnect to reconcile group rosters if either side
    /// lost local metadata (e.g. after an installer upgrade).
    pub fn list_active_groups_for_peer(
        &self,
        peer_endpoint_id: &str,
    ) -> anyhow::Result<Vec<ChatGroupRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let peer_id = Self::normalize_peer(peer_endpoint_id);
        if peer_id.is_empty() {
            return Ok(Vec::new());
        }
        let mut groups: Vec<ChatGroupRecord> = doc
            .groups
            .into_values()
            .filter(|g| !g.left && g.members.iter().any(|m| m.endpoint_id == peer_id))
            .collect();
        groups.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(groups)
    }

    /// Ensures a placeholder (`version = 0`) group exists if an authorized group
    /// message/attachment races ahead of `GroupSync`. Returns `Ok(None)` if the
    /// local user left the group or if an authoritative group (`version > 0`) rejects
    /// `remote_member`.
    pub fn ensure_placeholder_group(
        &self,
        group_id: &str,
        group_name: Option<&str>,
        self_member: ChatGroupMember,
        remote_member: ChatGroupMember,
    ) -> anyhow::Result<Option<ChatGroupRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let gid = group_id.trim().to_string();
        if gid.is_empty() {
            return Ok(None);
        }
        let remote_id = Self::normalize_peer(&remote_member.endpoint_id);
        let self_id = Self::normalize_peer(&self_member.endpoint_id);
        if let Some(existing) = doc.groups.get_mut(&gid) {
            if existing.left {
                return Ok(None);
            }
            let remote_known = existing.members.iter().any(|m| m.endpoint_id == remote_id);
            if existing.version > 0 && !remote_known {
                return Ok(None);
            }
            let mut updated = false;
            if existing.version == 0 && !remote_known {
                let mut combined = existing.members.clone();
                combined.push(remote_member);
                existing.members = sanitize_group_members(combined);
                updated = true;
            }
            let result = existing.clone();
            if updated {
                self.write_unlocked(&doc)?;
            }
            return Ok(Some(result));
        }

        let now = protocol::identity::unix_now_ms();
        let fallback_name = group_name
            .and_then(|n| validate_group_name(n).ok())
            .unwrap_or_else(|| "Group Chat".to_string());
        let members = sanitize_group_members(vec![self_member, remote_member]);
        if !members.iter().any(|m| m.endpoint_id == self_id) || members.len() < 2 {
            return Ok(None);
        }
        let placeholder = ChatGroupRecord {
            id: gid.clone(),
            name: fallback_name,
            created_by: remote_id,
            created_at: now,
            updated_at: now,
            version: 0,
            members,
            left: false,
        };
        doc.groups.insert(gid, placeholder.clone());
        self.write_unlocked(&doc)?;
        Ok(Some(placeholder))
    }

    /// Lists all pending `GroupSync` entries waiting to be sent to `peer_endpoint_id`.
    pub fn list_pending_group_syncs_for_peer(
        &self,
        peer_endpoint_id: &str,
    ) -> anyhow::Result<Vec<PendingGroupSync>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        Ok(doc
            .pending_group_syncs
            .get(&key)
            .cloned()
            .unwrap_or_default())
    }

    /// Returns a specific pending `GroupSync` for `(peer, group_id)` if queued.
    pub fn pending_group_sync_for_peer(
        &self,
        peer_endpoint_id: &str,
        group_id: &str,
    ) -> anyhow::Result<Option<PendingGroupSync>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        Ok(doc
            .pending_group_syncs
            .get(&key)
            .and_then(|items| items.iter().find(|item| item.group_id == group_id).cloned()))
    }

    /// Clears a pending `GroupSync` entry once acknowledged at `acked_version`.
    pub fn clear_pending_group_sync(
        &self,
        peer_endpoint_id: &str,
        group_id: &str,
        acked_version: u64,
    ) -> anyhow::Result<bool> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let Some(list) = doc.pending_group_syncs.get_mut(&key) else {
            return Ok(false);
        };
        let current_group_version = doc.groups.get(group_id).map(|g| g.version);
        let before = list.len();
        list.retain(|item| {
            if item.group_id != group_id {
                return true;
            }
            let target_version = match item.action {
                GroupSyncAction::Leave => item
                    .group_snapshot
                    .as_ref()
                    .map(|s| s.version)
                    .or(current_group_version)
                    .unwrap_or(0),
                GroupSyncAction::Upsert => current_group_version.unwrap_or(0),
            };
            acked_version < target_version
        });
        let changed = list.len() != before;
        if list.is_empty() {
            doc.pending_group_syncs.remove(&key);
        }
        if changed {
            self.write_unlocked(&doc)?;
        }
        Ok(changed)
    }

    /// Lists persisted messages for a group in chronological order.
    pub fn list_group_messages(&self, group_id: &str) -> anyhow::Result<Vec<ChatGroupMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        Ok(doc
            .group_conversations
            .get(group_id.trim())
            .cloned()
            .unwrap_or_default())
    }

    /// Returns a chronological ascending page of group messages strictly older
    /// than the optional `(before_created_at, before_id)` cursor.
    pub fn list_group_messages_page(
        &self,
        group_id: &str,
        limit: usize,
        before_created_at: Option<u64>,
        before_id: Option<&str>,
    ) -> anyhow::Result<ChatMessagePage<ChatGroupMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let list = doc
            .group_conversations
            .get(group_id.trim())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Ok(paginate_messages(
            list,
            limit,
            before_created_at,
            before_id,
            |m| m.created_at,
            |m| m.id.as_str(),
        ))
    }

    /// Appends a message to a group conversation, deduplicating `(direction, sender, id)`.
    pub fn append_group_message(
        &self,
        mut record: ChatGroupMessageRecord,
    ) -> anyhow::Result<(ChatGroupMessageRecord, bool)> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        record.group_id = record.group_id.trim().to_string();
        record.sender_endpoint_id = Self::normalize_peer(&record.sender_endpoint_id);

        let list = doc
            .group_conversations
            .entry(record.group_id.clone())
            .or_default();
        if let Some(existing) = list.iter().find(|m| {
            m.id == record.id
                && m.direction == record.direction
                && m.sender_endpoint_id == record.sender_endpoint_id
        }) {
            return Ok((existing.clone(), false));
        }

        append_group_with_history_limit(list, record.clone())?;
        self.write_unlocked(&doc)?;
        Ok((record, true))
    }

    /// Upserts a group message keyed by `(direction, sender_endpoint_id, id)`.
    pub fn upsert_group_message(
        &self,
        mut record: ChatGroupMessageRecord,
    ) -> anyhow::Result<(ChatGroupMessageRecord, bool)> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        record.group_id = record.group_id.trim().to_string();
        record.sender_endpoint_id = Self::normalize_peer(&record.sender_endpoint_id);

        let list = doc
            .group_conversations
            .entry(record.group_id.clone())
            .or_default();
        if let Some(existing) = list.iter_mut().find(|m| {
            m.id == record.id
                && m.direction == record.direction
                && m.sender_endpoint_id == record.sender_endpoint_id
        }) {
            existing.text = record.text;
            existing.status = record.status;
            existing.error = record.error;
            existing.kind = record.kind;
            existing.attachment = record.attachment;
            existing.deliveries = record.deliveries;
            existing.unread = existing.unread && record.unread;
            let updated = existing.clone();
            self.write_unlocked(&doc)?;
            return Ok((updated, false));
        }

        append_group_with_history_limit(list, record.clone())?;
        self.write_unlocked(&doc)?;
        Ok((record, true))
    }

    /// Creates or retries an outgoing group text message. When `retry_message_id`
    /// matches an existing outgoing message, members already marked `Delivered`
    /// keep their `Delivered` status so retries never duplicate-deliver.
    pub fn prepare_group_send(
        &self,
        group_id: &str,
        self_endpoint_id: &str,
        self_display_name: &str,
        text: &str,
        retry_message_id: Option<&str>,
        deliveries: Vec<GroupMemberDelivery>,
    ) -> anyhow::Result<ChatGroupMessageRecord> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let gid = group_id.trim().to_string();
        let self_id = Self::normalize_peer(self_endpoint_id);
        let now = protocol::identity::unix_now_ms();

        let list = doc.group_conversations.entry(gid.clone()).or_default();
        if let Some(id) = retry_message_id {
            if let Some(target) = list
                .iter_mut()
                .find(|m| m.id == id && m.direction == ChatDirection::Send)
            {
                let already_delivered: HashSet<String> = target
                    .deliveries
                    .iter()
                    .filter(|d| d.status == GroupMemberDeliveryStatus::Delivered)
                    .map(|d| d.endpoint_id.clone())
                    .collect();
                let merged_deliveries: Vec<GroupMemberDelivery> = deliveries
                    .into_iter()
                    .map(|mut d| {
                        d.endpoint_id = Self::normalize_peer(&d.endpoint_id);
                        if already_delivered.contains(&d.endpoint_id) {
                            d.status = GroupMemberDeliveryStatus::Delivered;
                            d.error = None;
                        }
                        d
                    })
                    .collect();
                let (status, error) = aggregate_group_status(&merged_deliveries);
                target.text = text.to_string();
                target.deliveries = merged_deliveries;
                target.status = status;
                target.error = error;
                target.created_at = now;
                let updated = target.clone();
                self.write_unlocked(&doc)?;
                return Ok(updated);
            }
        }

        let normalized_deliveries: Vec<GroupMemberDelivery> = deliveries
            .into_iter()
            .map(|mut d| {
                d.endpoint_id = Self::normalize_peer(&d.endpoint_id);
                d
            })
            .collect();
        let (status, error) = aggregate_group_status(&normalized_deliveries);
        let created = ChatGroupMessageRecord {
            id: retry_message_id
                .map(str::to_string)
                .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()),
            group_id: gid,
            sender_endpoint_id: self_id,
            sender_name: clamp_utf8(self_display_name, 128),
            direction: ChatDirection::Send,
            text: text.to_string(),
            created_at: now,
            status,
            error,
            unread: false,
            kind: ChatMessageKind::Text,
            attachment: None,
            deliveries: normalized_deliveries,
        };
        append_group_with_history_limit(list, created.clone())?;
        self.write_unlocked(&doc)?;
        Ok(created)
    }

    /// Updates a single recipient's delivery state within an outgoing group message
    /// and recalculates the aggregate message status.
    pub fn update_group_member_status(
        &self,
        group_id: &str,
        message_id: &str,
        member_endpoint_id: &str,
        status: GroupMemberDeliveryStatus,
        error: Option<String>,
        expected: Option<GroupMemberDeliveryStatus>,
    ) -> anyhow::Result<Option<ChatGroupMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let gid = group_id.trim();
        let member_id = Self::normalize_peer(member_endpoint_id);
        let Some(list) = doc.group_conversations.get_mut(gid) else {
            return Ok(None);
        };
        let Some(target) = list
            .iter_mut()
            .find(|m| m.id == message_id && m.direction == ChatDirection::Send)
        else {
            return Ok(None);
        };
        let Some(entry) = target
            .deliveries
            .iter_mut()
            .find(|d| d.endpoint_id == member_id)
        else {
            return Ok(None);
        };
        if expected.is_some_and(|exp| exp != entry.status) {
            return Ok(None);
        }
        entry.status = status;
        entry.error = error;
        let (agg_status, agg_err) = aggregate_group_status(&target.deliveries);
        target.status = agg_status;
        target.error = agg_err;
        let updated = target.clone();
        trim_group_history(list);
        self.write_unlocked(&doc)?;
        Ok(Some(updated))
    }

    /// Updates aggregate `status`/`error` on a group message (primarily for attachments),
    /// transitioning any remaining `Sending` per-member deliveries to match terminal failure
    /// or delivery when requested.
    pub fn update_group_message_status_if(
        &self,
        group_id: &str,
        message_id: &str,
        direction: ChatDirection,
        status: ChatDeliveryStatus,
        error: Option<String>,
        expected: Option<ChatDeliveryStatus>,
    ) -> anyhow::Result<Option<ChatGroupMessageRecord>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let gid = group_id.trim();
        let Some(list) = doc.group_conversations.get_mut(gid) else {
            return Ok(None);
        };
        let Some(target) = list
            .iter_mut()
            .find(|m| m.id == message_id && m.direction == direction)
        else {
            return Ok(None);
        };
        if expected.is_some_and(|exp| exp != target.status) {
            return Ok(None);
        }
        if direction == ChatDirection::Send && !target.deliveries.is_empty() {
            match status {
                ChatDeliveryStatus::Failed => {
                    for d in &mut target.deliveries {
                        if d.status == GroupMemberDeliveryStatus::Sending
                            || d.status == GroupMemberDeliveryStatus::Queued
                        {
                            d.status = GroupMemberDeliveryStatus::Failed;
                            d.error = error.clone();
                        }
                    }
                }
                ChatDeliveryStatus::Delivered => {
                    for d in &mut target.deliveries {
                        if d.status == GroupMemberDeliveryStatus::Sending {
                            d.status = GroupMemberDeliveryStatus::Delivered;
                            d.error = None;
                        }
                    }
                }
                ChatDeliveryStatus::Sending | ChatDeliveryStatus::Queued => {}
            }
            let (agg_status, agg_err) = aggregate_group_status(&target.deliveries);
            target.status = agg_status;
            target.error = agg_err.or(error);
        } else {
            target.status = status;
            target.error = error;
        }
        let updated = target.clone();
        trim_group_history(list);
        self.write_unlocked(&doc)?;
        Ok(Some(updated))
    }

    /// Lists queued outgoing group text messages for a specific peer in FIFO order.
    pub fn list_queued_group_for_peer(
        &self,
        peer_endpoint_id: &str,
    ) -> anyhow::Result<Vec<(String, ChatGroupMessageRecord)>> {
        let _guard = self.lock.lock().expect("chat store lock");
        let doc = self.load_unlocked()?;
        let key = Self::normalize_peer(peer_endpoint_id);
        let mut out = Vec::new();
        for (group_id, msgs) in &doc.group_conversations {
            let Some(group) = doc.groups.get(group_id) else {
                continue;
            };
            if group.left {
                continue;
            }
            for msg in msgs {
                if msg.direction == ChatDirection::Send
                    && msg.kind == ChatMessageKind::Text
                    && msg.deliveries.iter().any(|d| {
                        d.endpoint_id == key && d.status == GroupMemberDeliveryStatus::Queued
                    })
                {
                    out.push((group_id.clone(), msg.clone()));
                }
            }
        }
        out.sort_by_key(|(_, m)| m.created_at);
        Ok(out)
    }

    /// Marks all incoming unread messages in `group_id` as read.
    pub fn mark_group_read(&self, group_id: &str) -> anyhow::Result<usize> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let Some(list) = doc.group_conversations.get_mut(group_id.trim()) else {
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

    /// Deletes a single message from a group conversation.
    pub fn delete_group_message(
        &self,
        group_id: &str,
        message_id: &str,
        direction: Option<ChatDirection>,
    ) -> anyhow::Result<bool> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let gid = group_id.trim().to_string();
        let Some(list) = doc.group_conversations.get_mut(&gid) else {
            return Ok(false);
        };
        let before = list.len();
        list.retain(|m| m.id != message_id || direction.is_some_and(|dir| m.direction != dir));
        let removed = list.len() != before;
        if list.is_empty() {
            doc.group_conversations.remove(&gid);
        }
        if removed {
            self.write_unlocked(&doc)?;
        }
        Ok(removed)
    }

    /// Clears all persisted messages for a group without deleting the group itself.
    pub fn clear_group_conversation(&self, group_id: &str) -> anyhow::Result<usize> {
        let _guard = self.lock.lock().expect("chat store lock");
        let mut doc = self.load_unlocked()?;
        let removed = doc
            .group_conversations
            .remove(group_id.trim())
            .map(|v| v.len())
            .unwrap_or(0);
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
        .map(|d| d.effective_display_name().to_string())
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

/// Shared handler for inbound `ControlMessage::GroupSync` arriving over `CONTROL_ALPN`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_incoming_group_sync(
    app_handle: &AppHandle,
    paired_store: &PairedDeviceStore,
    chat_store: &ChatStore,
    self_endpoint_id: &str,
    remote_endpoint_id: &str,
    action: GroupSyncAction,
    group: ChatGroupWire,
    sender_name: String,
    mut send: SendStream,
) {
    let group_id = group.id.clone();
    let version = group.version;
    let Ok(Some((saved, changed))) =
        chat_store.apply_incoming_group_sync(self_endpoint_id, remote_endpoint_id, action, group)
    else {
        return;
    };

    if changed {
        let actor_name = paired_store
            .get(remote_endpoint_id)
            .ok()
            .flatten()
            .map(|d| d.effective_display_name().to_string())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| sender_name.trim().to_string());
        let action_label = match action {
            GroupSyncAction::Upsert => "upsert",
            GroupSyncAction::Leave => "leave",
        };
        emit_chat_group_updated(app_handle, &saved, action_label, &actor_name);
    }

    let ack = ControlMessage::GroupSyncAck {
        group_id,
        version: saved.version.max(version),
        received_at: protocol::identity::unix_now_ms(),
    };
    if write_message(&mut send, &ack).await.is_ok() {
        let _ = send.finish();
    }
}

/// Shared handler for inbound `ControlMessage::GroupTextMessage` arriving over `CONTROL_ALPN`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_incoming_group_text_message(
    app_handle: &AppHandle,
    paired_store: &PairedDeviceStore,
    chat_store: &ChatStore,
    self_endpoint_id: &str,
    self_display_name: &str,
    self_device_type: &str,
    remote_endpoint_id: &str,
    group_id: String,
    message_id: String,
    text: String,
    _sent_at: u64,
    sender_name: String,
    group_name: String,
    mut send: SendStream,
) {
    if validate_chat_text(&text).is_err() || group_id.trim().is_empty() {
        return;
    }

    let resolved_peer = paired_store.get(remote_endpoint_id).ok().flatten();
    let resolved_name = resolved_peer
        .as_ref()
        .map(|d| d.effective_display_name().to_string())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| sender_name.trim().to_string());
    let resolved_device_type = resolved_peer
        .map(|d| d.device_type)
        .unwrap_or_default();

    let Ok(Some(group)) = chat_store.ensure_placeholder_group(
        &group_id,
        Some(&group_name),
        ChatGroupMember {
            endpoint_id: self_endpoint_id.to_lowercase(),
            display_name: self_display_name.to_string(),
            device_type: self_device_type.to_string(),
        },
        ChatGroupMember {
            endpoint_id: remote_endpoint_id.to_lowercase(),
            display_name: resolved_name.clone(),
            device_type: resolved_device_type,
        },
    ) else {
        return;
    };

    if group.version == 0 {
        emit_chat_group_updated(app_handle, &group, "upsert", &resolved_name);
    }

    let id = if message_id.trim().is_empty() {
        uuid::Uuid::new_v4().simple().to_string()
    } else {
        message_id
    };

    let record = ChatGroupMessageRecord {
        id: id.clone(),
        group_id: group.id.clone(),
        sender_endpoint_id: remote_endpoint_id.to_lowercase(),
        sender_name: resolved_name.clone(),
        direction: ChatDirection::Receive,
        text,
        created_at: protocol::identity::unix_now_ms(),
        status: ChatDeliveryStatus::Delivered,
        error: None,
        unread: true,
        kind: ChatMessageKind::Text,
        attachment: None,
        deliveries: Vec::new(),
    };

    let Ok((saved, inserted)) = chat_store.append_group_message(record) else {
        return;
    };

    if inserted {
        emit_chat_group_message_received(
            app_handle,
            &saved,
            &group.name,
            &resolved_name,
            false,
        );
    }

    let ack = ControlMessage::GroupTextAck {
        group_id: group.id,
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

    fn member(id: &str, name: &str) -> ChatGroupMember {
        ChatGroupMember {
            endpoint_id: id.to_string(),
            display_name: name.to_string(),
            device_type: "laptop".to_string(),
        }
    }

    #[test]
    fn migrates_v1_chat_file_cleanly() {
        let dir = tempdir().unwrap();
        let peer = "aa".repeat(32);
        let v1_json = serde_json::json!({
            "version": 1,
            "conversations": {
                peer.clone(): [
                    {
                        "id": "legacy-1",
                        "peerEndpointId": peer.clone(),
                        "direction": "receive",
                        "text": "from v1",
                        "createdAt": 12345,
                        "status": "delivered",
                        "unread": true
                    }
                ]
            }
        });
        std::fs::write(
            dir.path().join(CHAT_FILE),
            serde_json::to_string_pretty(&v1_json).unwrap(),
        )
        .unwrap();

        let store = ChatStore::new(dir.path());
        let msgs = store.list_messages(&peer).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].text, "from v1");
        assert!(store.list_groups().unwrap().is_empty());
    }

    #[test]
    fn group_lifecycle_sync_queue_and_authorization() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let alice = "aa".repeat(32);
        let bob = "bb".repeat(32);
        let carol = "cc".repeat(32);
        let mallory = "dd".repeat(32);

        let group = store
            .create_group(
                "  Design Mesh  ",
                member(&alice, "Alice"),
                vec![member(&bob, "Bob"), member(&bob, "Bob Dup")],
            )
            .unwrap();
        assert_eq!(group.name, "Design Mesh");
        assert_eq!(group.members.len(), 2);
        assert_eq!(group.version, 1);

        // Pending Upsert sync queued for Bob.
        let bob_syncs = store.list_pending_group_syncs_for_peer(&bob).unwrap();
        assert_eq!(bob_syncs.len(), 1);
        assert_eq!(bob_syncs[0].action, GroupSyncAction::Upsert);

        // Rename bumps version and updates pending sync.
        let renamed = store.rename_group(&group.id, &alice, "Eng Mesh").unwrap();
        assert_eq!(renamed.name, "Eng Mesh");
        assert_eq!(renamed.version, 2);

        // Add Carol.
        let (with_carol, added) = store
            .add_group_members(&group.id, &alice, vec![member(&carol, "Carol")])
            .unwrap();
        assert_eq!(added, vec![carol.clone()]);
        assert_eq!(with_carol.members.len(), 3);
        assert_eq!(with_carol.version, 3);

        // Old ACK version 2 does not clear version 3 pending sync; version 3 does.
        assert!(!store.clear_pending_group_sync(&bob, &group.id, 2).unwrap());
        assert!(store.clear_pending_group_sync(&bob, &group.id, 3).unwrap());
        assert!(store
            .list_pending_group_syncs_for_peer(&bob)
            .unwrap()
            .is_empty());

        // Non-member Mallory cannot mutate existing group via GroupSync.
        let mut forged = with_carol.to_wire();
        forged.version = 99;
        forged.name = "Hacked".to_string();
        assert!(store
            .apply_incoming_group_sync(&alice, &mallory, GroupSyncAction::Upsert, forged)
            .unwrap()
            .is_none());
        assert_eq!(store.get_group(&group.id).unwrap().unwrap().name, "Eng Mesh");

        // Stale sync from Bob is ignored cleanly (changed == false).
        let mut stale = with_carol.to_wire();
        stale.version = 2;
        let (_, changed) = store
            .apply_incoming_group_sync(&alice, &bob, GroupSyncAction::Upsert, stale)
            .unwrap()
            .unwrap();
        assert!(!changed);

        // Carol leaving removes only Carol.
        let mut carol_leave = with_carol.to_wire();
        carol_leave.version = 4;
        let (after_carol_left, changed) = store
            .apply_incoming_group_sync(&alice, &carol, GroupSyncAction::Leave, carol_leave)
            .unwrap()
            .unwrap();
        assert!(changed);
        assert_eq!(after_carol_left.members.len(), 2);
        assert!(after_carol_left
            .members
            .iter()
            .all(|m| m.endpoint_id != carol));

        // Alice deletes group without having left yet -> queues Leave snapshot for Bob.
        let (deleted, leave_notice) = store.delete_group(&group.id, &alice).unwrap();
        assert!(deleted);
        let (_, notify_peers) = leave_notice.unwrap();
        assert_eq!(notify_peers, vec![bob.clone()]);
        let pending_leave = store.list_pending_group_syncs_for_peer(&bob).unwrap();
        assert_eq!(pending_leave.len(), 1);
        assert_eq!(pending_leave[0].action, GroupSyncAction::Leave);
        assert!(pending_leave[0].group_snapshot.is_some());
    }

    #[test]
    fn group_messages_retry_preserves_delivered_and_reconciles_sending() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let alice = "aa".repeat(32);
        let bob = "bb".repeat(32);
        let carol = "cc".repeat(32);
        let dave = "dd".repeat(32);

        let group = store
            .create_group(
                "Ops",
                member(&alice, "Alice"),
                vec![
                    member(&bob, "Bob"),
                    member(&carol, "Carol"),
                    member(&dave, "Dave"),
                ],
            )
            .unwrap();

        let created = store
            .prepare_group_send(
                &group.id,
                &alice,
                "Alice",
                "deploying",
                None,
                vec![
                    GroupMemberDelivery {
                        endpoint_id: bob.clone(),
                        status: GroupMemberDeliveryStatus::Sending,
                        error: None,
                    },
                    GroupMemberDelivery {
                        endpoint_id: carol.clone(),
                        status: GroupMemberDeliveryStatus::Queued,
                        error: None,
                    },
                    GroupMemberDelivery {
                        endpoint_id: dave.clone(),
                        status: GroupMemberDeliveryStatus::Unpaired,
                        error: Some("Not paired".to_string()),
                    },
                ],
            )
            .unwrap();
        assert_eq!(created.status, ChatDeliveryStatus::Sending);

        // Bob delivers.
        let after_bob = store
            .update_group_member_status(
                &group.id,
                &created.id,
                &bob,
                GroupMemberDeliveryStatus::Delivered,
                None,
                Some(GroupMemberDeliveryStatus::Sending),
            )
            .unwrap()
            .unwrap();
        assert_eq!(after_bob.status, ChatDeliveryStatus::Queued);

        // Carol is queued in outbox for flush.
        let carol_queued = store.list_queued_group_for_peer(&carol).unwrap();
        assert_eq!(carol_queued.len(), 1);
        assert_eq!(carol_queued[0].0, group.id);
        assert_eq!(carol_queued[0].1.id, created.id);

        // Simulate Carol marked Sending then crash -> reconcile turns Sending into Failed.
        store
            .update_group_member_status(
                &group.id,
                &created.id,
                &carol,
                GroupMemberDeliveryStatus::Sending,
                None,
                None,
            )
            .unwrap();
        assert_eq!(store.reconcile_interrupted().unwrap(), 1);
        let msgs = store.list_group_messages(&group.id).unwrap();
        assert_eq!(msgs[0].status, ChatDeliveryStatus::Failed);

        // Retry keeps Bob as Delivered!
        let retried = store
            .prepare_group_send(
                &group.id,
                &alice,
                "Alice",
                "deploying",
                Some(&created.id),
                vec![
                    GroupMemberDelivery {
                        endpoint_id: bob.clone(),
                        status: GroupMemberDeliveryStatus::Queued,
                        error: None,
                    },
                    GroupMemberDelivery {
                        endpoint_id: carol.clone(),
                        status: GroupMemberDeliveryStatus::Sending,
                        error: None,
                    },
                    GroupMemberDelivery {
                        endpoint_id: dave.clone(),
                        status: GroupMemberDeliveryStatus::Unpaired,
                        error: Some("Not paired".to_string()),
                    },
                ],
            )
            .unwrap();
        let bob_delivery = retried
            .deliveries
            .iter()
            .find(|d| d.endpoint_id == bob)
            .unwrap();
        assert_eq!(bob_delivery.status, GroupMemberDeliveryStatus::Delivered);
    }

    #[test]
    fn recovers_groups_from_backup_when_primary_file_is_corrupt_or_truncated() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ChatStore::new(tmp.path());
        let alice = "a".repeat(64);
        let bob = "b".repeat(64);

        let group = store
            .create_group(
                "Release Team",
                ChatGroupMember {
                    endpoint_id: alice.clone(),
                    display_name: "Alice".to_string(),
                    device_type: "desktop".to_string(),
                },
                vec![ChatGroupMember {
                    endpoint_id: bob.clone(),
                    display_name: "Bob".to_string(),
                    device_type: "desktop".to_string(),
                }],
            )
            .unwrap();
        // Perform a second write so `.bak` contains the valid persisted group snapshot.
        let _ = store
            .prepare_group_send(
                &group.id,
                &alice,
                "Alice",
                "ping",
                None,
                vec![GroupMemberDelivery {
                    endpoint_id: bob.clone(),
                    status: GroupMemberDeliveryStatus::Sending,
                    error: None,
                }],
            )
            .unwrap();

        let primary = tmp.path().join(CHAT_FILE);
        let bak = tmp.path().join(BACKUP_CHAT_FILE);
        assert!(primary.exists());
        assert!(bak.exists());

        // Case 1: primary JSON is corrupted -> automatically recovers from `.bak`.
        std::fs::write(&primary, "{broken-json").unwrap();
        let recovered = store.list_groups().unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].id, group.id);
        assert_eq!(recovered[0].name, "Release Team");

        // Case 2: primary file is 0-byte truncated -> automatically recovers from `.bak`.
        std::fs::write(&primary, "").unwrap();
        let recovered_after_trunc = store.list_groups().unwrap();
        assert_eq!(recovered_after_trunc.len(), 1);
        assert_eq!(recovered_after_trunc[0].id, group.id);
    }

    #[test]
    fn list_active_groups_for_peer_and_pending_leave_blocks_resurrection() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ChatStore::new(tmp.path());
        let alice = "a".repeat(64);
        let bob = "b".repeat(64);
        let carol = "c".repeat(64);

        let g1 = store
            .create_group(
                "Alpha",
                ChatGroupMember {
                    endpoint_id: alice.clone(),
                    display_name: "Alice".to_string(),
                    device_type: "desktop".to_string(),
                },
                vec![ChatGroupMember {
                    endpoint_id: bob.clone(),
                    display_name: "Bob".to_string(),
                    device_type: "desktop".to_string(),
                }],
            )
            .unwrap();
        let g2 = store
            .create_group(
                "Beta",
                ChatGroupMember {
                    endpoint_id: alice.clone(),
                    display_name: "Alice".to_string(),
                    device_type: "desktop".to_string(),
                },
                vec![ChatGroupMember {
                    endpoint_id: carol.clone(),
                    display_name: "Carol".to_string(),
                    device_type: "mobile".to_string(),
                }],
            )
            .unwrap();

        let for_bob = store.list_active_groups_for_peer(&bob).unwrap();
        assert_eq!(for_bob.len(), 1);
        assert_eq!(for_bob[0].id, g1.id);

        let g1_wire_before_delete = g1.to_wire();
        // Deleting g1 queues a Leave sync for Bob and removes g1 locally.
        let (deleted, leave_notice) = store.delete_group(&g1.id, &alice).unwrap();
        assert!(deleted);
        assert!(leave_notice.is_some());
        assert!(store.list_active_groups_for_peer(&bob).unwrap().is_empty());

        // If Bob reconnects and sends a stale Upsert before receiving our Leave,
        // g1 must NOT be resurrected while Leave is still pending.
        let res = store
            .apply_incoming_group_sync(&alice, &bob, GroupSyncAction::Upsert, g1_wire_before_delete)
            .unwrap();
        assert!(res.is_none());
        assert!(store.get_group(&g1.id).unwrap().is_none());
        assert_eq!(store.list_active_groups_for_peer(&carol).unwrap().len(), 1);
        assert_eq!(store.list_active_groups_for_peer(&carol).unwrap()[0].id, g2.id);
    }

    #[test]
    fn list_messages_page_paginates_without_gaps_or_duplicates() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let peer = "ee".repeat(32);

        // Empty conversation.
        let empty = store.list_messages_page(&peer, 5, None, None).unwrap();
        assert!(empty.items.is_empty());
        assert!(!empty.has_more);
        assert_eq!(empty.next_before_created_at, None);
        assert_eq!(empty.next_before_id, None);

        // Insert 7 messages, including identical timestamps with non-sorted IDs.
        let spec = [
            ("z1", 100u64),
            ("a2", 100),
            ("m3", 100),
            ("k4", 200),
            ("b5", 200),
            ("q6", 300),
            ("c7", 400),
        ];
        for (id, ts) in spec {
            let mut msg = sample_msg(id, ChatDirection::Send, false);
            msg.peer_endpoint_id = peer.clone();
            msg.created_at = ts;
            store.append_message(msg).unwrap();
        }

        // Page 1: newest 3 -> k4/b5/q6/c7 tail = [b5, q6, c7]
        let p1 = store.list_messages_page(&peer, 3, None, None).unwrap();
        assert!(p1.has_more);
        assert_eq!(
            p1.items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["b5", "q6", "c7"]
        );
        assert_eq!(p1.next_before_created_at, Some(200));
        assert_eq!(p1.next_before_id.as_deref(), Some("b5"));

        // Page 2: strictly older than (200, "b5") -> [a2, m3, k4]
        let p2 = store
            .list_messages_page(
                &peer,
                3,
                p1.next_before_created_at,
                p1.next_before_id.as_deref(),
            )
            .unwrap();
        assert!(p2.has_more);
        assert_eq!(
            p2.items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["a2", "m3", "k4"]
        );
        assert_eq!(p2.next_before_created_at, Some(100));
        assert_eq!(p2.next_before_id.as_deref(), Some("a2"));

        // Page 3: final page -> [z1]
        let p3 = store
            .list_messages_page(
                &peer,
                3,
                p2.next_before_created_at,
                p2.next_before_id.as_deref(),
            )
            .unwrap();
        assert!(!p3.has_more);
        assert_eq!(
            p3.items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["z1"]
        );
        assert_eq!(p3.next_before_created_at, Some(100));
        assert_eq!(p3.next_before_id.as_deref(), Some("z1"));

        // Reconstructing full list from pages produces exact chronological order with zero gaps/dupes.
        let mut reconstructed = Vec::new();
        reconstructed.extend(p3.items.into_iter().map(|m| m.id));
        reconstructed.extend(p2.items.into_iter().map(|m| m.id));
        reconstructed.extend(p1.items.into_iter().map(|m| m.id));
        assert_eq!(
            reconstructed,
            vec!["z1", "a2", "m3", "k4", "b5", "q6", "c7"]
        );

        // Limit clamps to >= 1.
        let clamped_min = store.list_messages_page(&peer, 0, None, None).unwrap();
        assert_eq!(clamped_min.items.len(), 1);
        assert_eq!(clamped_min.items[0].id, "c7");
        assert!(clamped_min.has_more);

        // Limit clamps to <= MAX_MESSAGES_PER_PEER and returns full set here.
        let clamped_max = store.list_messages_page(&peer, 999, None, None).unwrap();
        assert_eq!(clamped_max.items.len(), 7);
        assert!(!clamped_max.has_more);

        // Deleted cursor falls back cleanly to `(created_at, id)` comparison.
        let fallback = store
            .list_messages_page(&peer, 10, Some(200), Some("c0"))
            .unwrap();
        assert_eq!(
            fallback
                .items
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            vec!["z1", "a2", "m3", "b5"]
        );
    }

    #[test]
    fn list_group_messages_page_handles_empty_and_identical_timestamps() {
        let dir = tempdir().unwrap();
        let store = ChatStore::new(dir.path());
        let group_id = "grp-page-1";
        let sender = "ff".repeat(32);

        let empty = store
            .list_group_messages_page(group_id, 2, None, None)
            .unwrap();
        assert!(empty.items.is_empty());
        assert!(!empty.has_more);

        for (id, ts) in [("g1", 500u64), ("g2", 500), ("g3", 500), ("g4", 600)] {
            store
                .append_group_message(ChatGroupMessageRecord {
                    id: id.to_string(),
                    group_id: group_id.to_string(),
                    sender_endpoint_id: sender.clone(),
                    sender_name: "Alice".to_string(),
                    direction: ChatDirection::Receive,
                    text: format!("group {id}"),
                    created_at: ts,
                    status: ChatDeliveryStatus::Delivered,
                    error: None,
                    unread: false,
                    kind: ChatMessageKind::Text,
                    attachment: None,
                    deliveries: Vec::new(),
                })
                .unwrap();
        }

        let p1 = store
            .list_group_messages_page(group_id, 2, None, None)
            .unwrap();
        assert!(p1.has_more);
        assert_eq!(
            p1.items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["g3", "g4"]
        );

        let p2 = store
            .list_group_messages_page(
                group_id,
                2,
                p1.next_before_created_at,
                p1.next_before_id.as_deref(),
            )
            .unwrap();
        assert!(!p2.has_more);
        assert_eq!(
            p2.items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["g1", "g2"]
        );
        assert_eq!(p2.next_before_created_at, Some(500));
        assert_eq!(p2.next_before_id.as_deref(), Some("g1"));
    }
}
