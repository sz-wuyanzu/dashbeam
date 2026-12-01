import { IS_PAIRING_CAPABLE } from './platform'
import { invoke } from './platform-api'

export type ChatDirection = 'send' | 'receive'

export type ChatDeliveryStatus = 'sending' | 'delivered' | 'failed'

export interface ChatMessageRecord {
	id: string
	peerEndpointId: string
	direction: ChatDirection
	text: string
	createdAt: number
	status: ChatDeliveryStatus
	error?: string | null
	unread: boolean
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
	messageId: string
): Promise<boolean> {
	if (!IS_PAIRING_CAPABLE) return false
	return invoke<boolean>('chat_delete_message', { peerEndpointId, messageId })
}

export async function clearChatConversation(
	peerEndpointId: string
): Promise<number> {
	if (!IS_PAIRING_CAPABLE) return 0
	return invoke<number>('chat_clear_conversation', { peerEndpointId })
}
