import { IS_PAIRING_CAPABLE } from './platform'
import { invoke } from './platform-api'

export type ChatDirection = 'send' | 'receive'

export type ChatDeliveryStatus = 'queued' | 'sending' | 'delivered' | 'failed'

export type ChatMessageKind = 'text' | 'image' | 'file'

export interface ChatAttachment {
	name: string
	itemCount: number
	totalBytes: number
	paths: string[]
	thumbnailDataUrl?: string | null
}

export interface ChatMessageRecord {
	id: string
	peerEndpointId: string
	direction: ChatDirection
	text: string
	createdAt: number
	status: ChatDeliveryStatus
	error?: string | null
	unread: boolean
	kind?: ChatMessageKind
	attachment?: ChatAttachment | null
}

export interface ChatConversationSummary {
	peerEndpointId: string
	lastMessage?: ChatMessageRecord | null
	unreadCount: number
	totalCount: number
}

export interface ChatMessagePage<T> {
	items: T[]
	hasMore: boolean
	nextBeforeCreatedAt: number | null
	nextBeforeId: string | null
}

export interface ChatReceivedEventPayload {
	message: ChatMessageRecord
	sender_name?: string
	is_update?: boolean
}

export interface ChatGroupMember {
	endpointId: string
	displayName: string
	deviceType: string
}

export interface ChatGroupRecord {
	id: string
	name: string
	createdBy: string
	createdAt: number
	updatedAt: number
	version: number
	members: ChatGroupMember[]
	left: boolean
}

export type GroupMemberDeliveryStatus =
	| 'queued'
	| 'sending'
	| 'delivered'
	| 'failed'
	| 'unpaired'

export interface GroupMemberDelivery {
	endpointId: string
	status: GroupMemberDeliveryStatus
	error?: string | null
}

export interface ChatGroupMessageRecord {
	id: string
	groupId: string
	senderEndpointId: string
	senderName: string
	direction: ChatDirection
	text: string
	createdAt: number
	status: ChatDeliveryStatus
	error?: string | null
	unread: boolean
	kind?: ChatMessageKind
	attachment?: ChatAttachment | null
	deliveries: GroupMemberDelivery[]
}

export interface ChatGroupSummary {
	group: ChatGroupRecord
	lastMessage?: ChatGroupMessageRecord | null
	unreadCount: number
	totalCount: number
}

export interface ChatGroupUpdatedEventPayload {
	group: ChatGroupRecord
	action: string
	actor_name?: string
}

export interface ChatGroupReceivedEventPayload {
	message: ChatGroupMessageRecord
	group_name?: string
	sender_name?: string
	is_update?: boolean
}

export async function listChatSummaries(): Promise<ChatConversationSummary[]> {
	if (!IS_PAIRING_CAPABLE) return []
	return invoke<ChatConversationSummary[]>('chat_list_summaries')
}

export async function listChatMessages(
	peerEndpointId: string
): Promise<ChatMessageRecord[]> {
	if (!IS_PAIRING_CAPABLE) return []
	return invoke<ChatMessageRecord[]>('chat_list_messages', {
		peerEndpointId,
	})
}

export async function listChatMessagesPage(
	peerEndpointId: string,
	options?: {
		limit?: number
		beforeCreatedAt?: number | null
		beforeId?: string | null
	}
): Promise<ChatMessagePage<ChatMessageRecord>> {
	if (!IS_PAIRING_CAPABLE) {
		return {
			items: [],
			hasMore: false,
			nextBeforeCreatedAt: null,
			nextBeforeId: null,
		}
	}
	return invoke<ChatMessagePage<ChatMessageRecord>>('chat_list_messages_page', {
		peerEndpointId,
		limit: options?.limit ?? 50,
		beforeCreatedAt: options?.beforeCreatedAt ?? null,
		beforeId: options?.beforeId ?? null,
	})
}

export async function sendChatMessage(
	peerEndpointId: string,
	text: string,
	retryMessageId?: string
): Promise<ChatMessageRecord> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Quick chat requires native desktop or mobile app')
	}
	return invoke<ChatMessageRecord>('chat_send_message', {
		peerEndpointId,
		text,
		retryMessageId: retryMessageId ?? null,
	})
}

export async function markChatRead(peerEndpointId: string): Promise<number> {
	if (!IS_PAIRING_CAPABLE) return 0
	return invoke<number>('chat_mark_read', { peerEndpointId })
}

export async function deleteChatMessage(
	peerEndpointId: string,
	messageId: string,
	direction?: ChatDirection
): Promise<boolean> {
	if (!IS_PAIRING_CAPABLE) return false
	return invoke<boolean>('chat_delete_message', {
		peerEndpointId,
		messageId,
		direction: direction ?? null,
	})
}

export async function clearChatConversation(
	peerEndpointId: string
): Promise<number> {
	if (!IS_PAIRING_CAPABLE) return 0
	return invoke<number>('chat_clear_conversation', { peerEndpointId })
}

export async function recordChatAttachmentMessage(
	peerEndpointId: string,
	paths: string[],
	status?: ChatDeliveryStatus,
	error?: string | null
): Promise<ChatMessageRecord> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Quick chat requires native desktop or mobile app')
	}
	return invoke<ChatMessageRecord>('chat_record_attachment_message', {
		peerEndpointId,
		paths,
		status: status ?? null,
		error: error ?? null,
	})
}

export async function updateChatMessageStatus(
	peerEndpointId: string,
	messageId: string,
	status: ChatDeliveryStatus,
	error?: string | null,
	direction?: ChatDirection,
	expectedStatus?: ChatDeliveryStatus
): Promise<ChatMessageRecord | null> {
	if (!IS_PAIRING_CAPABLE) return null
	return invoke<ChatMessageRecord | null>('chat_update_message_status', {
		peerEndpointId,
		messageId,
		status,
		error: error ?? null,
		direction: direction ?? null,
		expectedStatus: expectedStatus ?? null,
	})
}

export async function resolveChatAttachmentTarget(
	paths: string[]
): Promise<string | null> {
	if (!IS_PAIRING_CAPABLE || paths.length === 0) return null
	return invoke<string | null>('chat_resolve_attachment_target', { paths })
}

export type PendingChatImageInfo = {
	path: string
	originalPath: string
	name: string
	sizeBytes: number
	convertedFromHeic: boolean
	thumbnailDataUrl: string | null
}

export async function inspectPendingChatImages(
	paths: string[]
): Promise<PendingChatImageInfo[]> {
	if (!IS_PAIRING_CAPABLE || paths.length === 0) return []
	return invoke<PendingChatImageInfo[]>('chat_inspect_pending_images', {
		paths,
	})
}

export async function stageClipboardImage(
	bytes: Uint8Array,
	mimeType?: string
): Promise<string> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Clipboard image staging requires native app')
	}
	return invoke<string>('stage_clipboard_image', {
		bytes: Array.from(bytes),
		mimeType: mimeType ?? null,
	})
}

export async function listChatGroups(): Promise<ChatGroupSummary[]> {
	if (!IS_PAIRING_CAPABLE) return []
	return invoke<ChatGroupSummary[]>('chat_list_groups')
}

export async function createChatGroup(
	name: string,
	memberEndpointIds: string[]
): Promise<ChatGroupRecord> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Group chat requires native desktop or mobile app')
	}
	return invoke<ChatGroupRecord>('chat_create_group', {
		name,
		memberEndpointIds,
	})
}

export async function renameChatGroup(
	groupId: string,
	name: string
): Promise<ChatGroupRecord> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Group chat requires native desktop or mobile app')
	}
	return invoke<ChatGroupRecord>('chat_rename_group', {
		groupId,
		name,
	})
}

export async function addChatGroupMembers(
	groupId: string,
	memberEndpointIds: string[]
): Promise<ChatGroupRecord> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Group chat requires native desktop or mobile app')
	}
	return invoke<ChatGroupRecord>('chat_add_group_members', {
		groupId,
		memberEndpointIds,
	})
}

export async function leaveChatGroup(
	groupId: string
): Promise<ChatGroupRecord> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Group chat requires native desktop or mobile app')
	}
	return invoke<ChatGroupRecord>('chat_leave_group', { groupId })
}

export async function deleteChatGroup(groupId: string): Promise<boolean> {
	if (!IS_PAIRING_CAPABLE) return false
	return invoke<boolean>('chat_delete_group', { groupId })
}

export async function listGroupMessages(
	groupId: string
): Promise<ChatGroupMessageRecord[]> {
	if (!IS_PAIRING_CAPABLE) return []
	return invoke<ChatGroupMessageRecord[]>('chat_list_group_messages', {
		groupId,
	})
}

export async function listGroupMessagesPage(
	groupId: string,
	options?: {
		limit?: number
		beforeCreatedAt?: number | null
		beforeId?: string | null
	}
): Promise<ChatMessagePage<ChatGroupMessageRecord>> {
	if (!IS_PAIRING_CAPABLE) {
		return {
			items: [],
			hasMore: false,
			nextBeforeCreatedAt: null,
			nextBeforeId: null,
		}
	}
	return invoke<ChatMessagePage<ChatGroupMessageRecord>>(
		'chat_list_group_messages_page',
		{
			groupId,
			limit: options?.limit ?? 50,
			beforeCreatedAt: options?.beforeCreatedAt ?? null,
			beforeId: options?.beforeId ?? null,
		}
	)
}

export async function sendGroupMessage(
	groupId: string,
	text: string,
	retryMessageId?: string
): Promise<ChatGroupMessageRecord> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Group chat requires native desktop or mobile app')
	}
	return invoke<ChatGroupMessageRecord>('chat_send_group_message', {
		groupId,
		text,
		retryMessageId: retryMessageId ?? null,
	})
}

export async function markGroupRead(groupId: string): Promise<number> {
	if (!IS_PAIRING_CAPABLE) return 0
	return invoke<number>('chat_mark_group_read', { groupId })
}

export async function deleteGroupMessage(
	groupId: string,
	messageId: string,
	direction?: ChatDirection
): Promise<boolean> {
	if (!IS_PAIRING_CAPABLE) return false
	return invoke<boolean>('chat_delete_group_message', {
		groupId,
		messageId,
		direction: direction ?? null,
	})
}

export async function clearGroupConversation(groupId: string): Promise<number> {
	if (!IS_PAIRING_CAPABLE) return 0
	return invoke<number>('chat_clear_group_conversation', { groupId })
}

export async function recordGroupAttachmentMessage(
	groupId: string,
	paths: string[],
	deliveries?: GroupMemberDelivery[] | null
): Promise<ChatGroupMessageRecord> {
	if (!IS_PAIRING_CAPABLE) {
		throw new Error('Group chat requires native desktop or mobile app')
	}
	return invoke<ChatGroupMessageRecord>(
		'chat_record_group_attachment_message',
		{
			groupId,
			paths,
			deliveries: deliveries ?? null,
		}
	)
}

export async function updateGroupMessageStatus(
	groupId: string,
	messageId: string,
	status: ChatDeliveryStatus,
	error?: string | null,
	direction?: ChatDirection,
	expectedStatus?: ChatDeliveryStatus
): Promise<ChatGroupMessageRecord | null> {
	if (!IS_PAIRING_CAPABLE) return null
	return invoke<ChatGroupMessageRecord | null>(
		'chat_update_group_message_status',
		{
			groupId,
			messageId,
			status,
			error: error ?? null,
			direction: direction ?? null,
			expectedStatus: expectedStatus ?? null,
		}
	)
}

export async function updateGroupMemberStatus(
	groupId: string,
	messageId: string,
	memberEndpointId: string,
	status: GroupMemberDeliveryStatus,
	error?: string | null,
	expectedStatus?: GroupMemberDeliveryStatus
): Promise<ChatGroupMessageRecord | null> {
	if (!IS_PAIRING_CAPABLE) return null
	return invoke<ChatGroupMessageRecord | null>(
		'chat_update_group_member_status',
		{
			groupId,
			messageId,
			memberEndpointId,
			status,
			error: error ?? null,
			expectedStatus: expectedStatus ?? null,
		}
	)
}
