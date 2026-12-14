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

export interface ChatReceivedEventPayload {
	message: ChatMessageRecord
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
