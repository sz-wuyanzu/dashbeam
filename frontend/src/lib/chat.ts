import type {
	ChatConversationSummary,
	ChatDirection,
	ChatGroupMessageRecord,
	ChatGroupRecord,
	ChatGroupSummary,
	ChatMessageRecord,
	GroupMemberDelivery,
} from './chat-api.js'

export const CHAT_MAX_TEXT_BYTES = 64 * 1024
export const CHAT_MAX_MESSAGES_PER_PEER = 200

const textEncoder = new TextEncoder()

export function getUtf8ByteLength(text: string): number {
	return textEncoder.encode(text).length
}

export type ChatDraftValidation =
	| { ok: true; bytes: number }
	| { ok: false; reason: 'empty' | 'too_long'; bytes: number }

export function validateChatDraft(text: string): ChatDraftValidation {
	const bytes = getUtf8ByteLength(text)
	if (!text.trim()) {
		return { ok: false, reason: 'empty', bytes }
	}
	if (bytes > CHAT_MAX_TEXT_BYTES) {
		return { ok: false, reason: 'too_long', bytes }
	}
	return { ok: true, bytes }
}

export interface ChatTextSegment {
	type: 'text' | 'url'
	value: string
}

const URL_PATTERN = /https?:\/\/[^\s<>"'`]+/gi
const TRAILING_PUNCTUATION = /[.,;:!?)]+$/

/**
 * Splits plain message text into text and safe http(s) URL segments without
 * rendering raw HTML.
 */
export function splitTextSegments(text: string): ChatTextSegment[] {
	if (!text) return []
	const segments: ChatTextSegment[] = []
	let lastIndex = 0
	URL_PATTERN.lastIndex = 0

	for (const match of text.matchAll(URL_PATTERN)) {
		const rawUrl = match[0]
		const index = match.index ?? 0
		if (index > lastIndex) {
			segments.push({ type: 'text', value: text.slice(lastIndex, index) })
		}

		// Strip trailing sentence punctuation unless balanced inside URL (like Wikipedia parens).
		let cleanUrl = rawUrl
		const trailing = rawUrl.match(TRAILING_PUNCTUATION)?.[0]
		if (trailing) {
			const openParens = (rawUrl.match(/\(/g) ?? []).length
			const closeParens = (rawUrl.match(/\)/g) ?? []).length
			if (trailing === ')' && openParens >= closeParens) {
				cleanUrl = rawUrl
			} else {
				cleanUrl = rawUrl.slice(0, rawUrl.length - trailing.length)
			}
		}

		if (cleanUrl) {
			segments.push({ type: 'url', value: cleanUrl })
		}
		const consumedEnd = index + cleanUrl.length
		lastIndex = consumedEnd
	}

	if (lastIndex < text.length) {
		segments.push({ type: 'text', value: text.slice(lastIndex) })
	}
	return segments
}

export function formatChatTimestamp(timestampMs: number): string {
	const d = new Date(timestampMs)
	const hh = String(d.getHours()).padStart(2, '0')
	const mm = String(d.getMinutes()).padStart(2, '0')
	const ss = String(d.getSeconds()).padStart(2, '0')
	return `${hh}:${mm}:${ss}`
}

export function formatChatBytes(bytes: number): string {
	if (bytes < 1024) return `${bytes} B`
	return `${(bytes / 1024).toFixed(1)} KB`
}

export interface KeyEventLike {
	key: string
	shiftKey: boolean
	ctrlKey: boolean
	metaKey: boolean
	altKey: boolean
	isComposing?: boolean
	nativeEvent?: { isComposing?: boolean }
}

/**
 * Desktop composer send shortcut: bare `Enter` sends when not inside an IME
 * composition session; `Shift+Enter` inserts a newline.
 */
export interface ChatPreviewLabels {
	imageLabel: string
	fileLabel: string
	multiName: (name: string, count: number) => string
}

export function formatChatAttachmentLabel(
	kind: 'text' | 'image' | 'file' | undefined,
	attachment: { name: string; itemCount: number } | null | undefined,
	labels: ChatPreviewLabels
): string | null {
	if ((kind !== 'image' && kind !== 'file') || !attachment) return null
	const displayName =
		attachment.itemCount > 1
			? labels.multiName(attachment.name, attachment.itemCount)
			: attachment.name
	const prefix = kind === 'image' ? labels.imageLabel : labels.fileLabel
	return `${prefix} ${displayName}`.trim()
}

export function formatChatMessagePreview(
	message: {
		text: string
		kind?: 'text' | 'image' | 'file'
		attachment?: { name: string; itemCount: number } | null
	},
	labels: ChatPreviewLabels
): string {
	const attachmentLabel = formatChatAttachmentLabel(
		message.kind,
		message.attachment,
		labels
	)
	if (attachmentLabel) return attachmentLabel
	return message.text.replace(/\s+/g, ' ').trim()
}

export function shouldSendOnKeyDown(event: KeyEventLike): boolean {
	if (event.key !== 'Enter') return false
	if (event.isComposing || event.nativeEvent?.isComposing) return false
	if (event.shiftKey || event.ctrlKey || event.metaKey || event.altKey) {
		return false
	}
	return true
}

export function computeChatTotalUnread(
	summariesByPeer: Record<string, ChatConversationSummary>
): number {
	let sum = 0
	for (const summary of Object.values(summariesByPeer)) {
		sum += summary.unreadCount
	}
	return sum
}

export function buildChatSummaryFromMessages(
	peerEndpointId: string,
	messages: ChatMessageRecord[]
): ChatConversationSummary | null {
	if (messages.length === 0) return null
	const unreadCount = messages.filter(
		(m) => m.direction === 'receive' && m.unread
	).length
	return {
		peerEndpointId,
		lastMessage: messages[messages.length - 1],
		unreadCount,
		totalCount: messages.length,
	}
}

export function upsertChatMessageList(
	existing: ChatMessageRecord[],
	incoming: ChatMessageRecord
): ChatMessageRecord[] {
	const idx = existing.findIndex(
		(m) => m.id === incoming.id && m.direction === incoming.direction
	)
	const next =
		idx >= 0
			? existing.map((m, i) => (i === idx ? incoming : m))
			: [...existing, incoming]
	let overflow = next.length - CHAT_MAX_MESSAGES_PER_PEER
	if (overflow <= 0) return next
	// Mirror ChatStore::trim_history: the UI also drives attachment delivery.
	return next.filter((m, i) => {
		const pending =
			m.direction === 'send' &&
			(m.status === 'queued' || m.status === 'sending')
		if (overflow > 0 && !pending && i < next.length - 1) {
			overflow--
			return false
		}
		return true
	})
}

export function filterChatMessageList(
	existing: ChatMessageRecord[],
	messageId: string,
	direction?: ChatDirection
): ChatMessageRecord[] {
	return existing.filter((m) =>
		direction
			? !(m.id === messageId && m.direction === direction)
			: m.id !== messageId
	)
}

export function applyIncomingChatUpdate(params: {
	peer: string
	rawMessage: ChatMessageRecord
	existingMessages: ChatMessageRecord[]
	prevSummary?: ChatConversationSummary
	isPeerLoaded: boolean
	markReadImmediately: boolean
	isUpdate?: boolean
}): {
	messages: ChatMessageRecord[]
	summary: ChatConversationSummary
} {
	const {
		peer,
		rawMessage,
		existingMessages,
		prevSummary,
		isPeerLoaded,
		markReadImmediately,
		isUpdate = false,
	} = params
	const message: ChatMessageRecord = {
		...rawMessage,
		peerEndpointId: peer,
		unread: markReadImmediately ? false : rawMessage.unread,
	}
	const alreadyExists = existingMessages.some(
		(m) => m.id === message.id && m.direction === message.direction
	)
	const isKnownUpdate = alreadyExists || isUpdate
	const messages = upsertChatMessageList(existingMessages, message)
	const nextUnread = markReadImmediately
		? 0
		: (prevSummary?.unreadCount ?? 0) +
			(message.direction === 'receive' && !isKnownUpdate ? 1 : 0)
	const isSameAsLast =
		prevSummary?.lastMessage?.id === message.id &&
		prevSummary?.lastMessage?.direction === message.direction
	const nextLastMessage =
		isKnownUpdate && prevSummary?.lastMessage && !isSameAsLast
			? prevSummary.lastMessage
			: message
	const summary: ChatConversationSummary = isPeerLoaded
		? (buildChatSummaryFromMessages(peer, messages) ?? {
				peerEndpointId: peer,
				lastMessage: nextLastMessage,
				unreadCount: nextUnread,
				totalCount: 1,
			})
		: {
				peerEndpointId: peer,
				lastMessage: nextLastMessage,
				unreadCount: nextUnread,
				totalCount: (prevSummary?.totalCount ?? 0) + (isKnownUpdate ? 0 : 1),
			}
	return { messages, summary }
}

export function computeAllChatTotalUnread(
	summariesByPeer: Record<string, ChatConversationSummary>,
	groupsById: Record<string, ChatGroupSummary>
): number {
	let sum = computeChatTotalUnread(summariesByPeer)
	for (const summary of Object.values(groupsById)) {
		sum += summary.unreadCount
	}
	return sum
}

export function buildGroupSummaryFromMessages(
	group: ChatGroupRecord,
	messages: ChatGroupMessageRecord[]
): ChatGroupSummary {
	const unreadCount = messages.filter(
		(m) => m.direction === 'receive' && m.unread
	).length
	return {
		group,
		lastMessage: messages.length > 0 ? messages[messages.length - 1] : null,
		unreadCount,
		totalCount: messages.length,
	}
}

export function upsertGroupMessageList(
	existing: ChatGroupMessageRecord[],
	incoming: ChatGroupMessageRecord
): ChatGroupMessageRecord[] {
	const idx = existing.findIndex(
		(m) => m.id === incoming.id && m.direction === incoming.direction
	)
	const next =
		idx >= 0
			? existing.map((m, i) => (i === idx ? incoming : m))
			: [...existing, incoming]
	let overflow = next.length - CHAT_MAX_MESSAGES_PER_PEER
	if (overflow <= 0) return next
	return next.filter((m, i) => {
		const pending =
			m.direction === 'send' &&
			(m.status === 'queued' || m.status === 'sending')
		if (overflow > 0 && !pending && i < next.length - 1) {
			overflow--
			return false
		}
		return true
	})
}

export function filterGroupMessageList(
	existing: ChatGroupMessageRecord[],
	messageId: string,
	direction?: ChatDirection
): ChatGroupMessageRecord[] {
	return existing.filter((m) =>
		direction
			? !(m.id === messageId && m.direction === direction)
			: m.id !== messageId
	)
}

export function applyIncomingGroupChatUpdate(params: {
	groupId: string
	fallbackGroupName?: string
	rawMessage: ChatGroupMessageRecord
	existingMessages: ChatGroupMessageRecord[]
	prevSummary?: ChatGroupSummary
	isGroupLoaded: boolean
	markReadImmediately: boolean
	isUpdate?: boolean
}): {
	messages: ChatGroupMessageRecord[]
	summary: ChatGroupSummary
} {
	const {
		groupId,
		fallbackGroupName,
		rawMessage,
		existingMessages,
		prevSummary,
		isGroupLoaded,
		markReadImmediately,
		isUpdate = false,
	} = params
	const message: ChatGroupMessageRecord = {
		...rawMessage,
		groupId,
		unread: markReadImmediately ? false : rawMessage.unread,
	}
	const alreadyExists = existingMessages.some(
		(m) => m.id === message.id && m.direction === message.direction
	)
	const isKnownUpdate = alreadyExists || isUpdate
	const messages = upsertGroupMessageList(existingMessages, message)
	const nextUnread = markReadImmediately
		? 0
		: (prevSummary?.unreadCount ?? 0) +
			(message.direction === 'receive' && !isKnownUpdate ? 1 : 0)
	const isSameAsLast =
		prevSummary?.lastMessage?.id === message.id &&
		prevSummary?.lastMessage?.direction === message.direction
	const nextLastMessage =
		isKnownUpdate && prevSummary?.lastMessage && !isSameAsLast
			? prevSummary.lastMessage
			: message
	const group: ChatGroupRecord = prevSummary?.group ?? {
		id: groupId,
		name: fallbackGroupName?.trim() || groupId.slice(0, 8),
		createdBy: rawMessage.senderEndpointId,
		createdAt: rawMessage.createdAt,
		updatedAt: rawMessage.createdAt,
		version: 0,
		members: [],
		left: false,
	}
	const summary: ChatGroupSummary = isGroupLoaded
		? buildGroupSummaryFromMessages(group, messages)
		: {
				group,
				lastMessage: nextLastMessage,
				unreadCount: nextUnread,
				totalCount: (prevSummary?.totalCount ?? 0) + (isKnownUpdate ? 0 : 1),
			}
	return { messages, summary }
}

export interface GroupDeliveryCounts {
	total: number
	delivered: number
	queued: number
	sending: number
	failed: number
	unpaired: number
}

export function getGroupDeliveryCounts(
	deliveries: GroupMemberDelivery[]
): GroupDeliveryCounts {
	const counts: GroupDeliveryCounts = {
		total: deliveries.length,
		delivered: 0,
		queued: 0,
		sending: 0,
		failed: 0,
		unpaired: 0,
	}
	for (const d of deliveries) {
		switch (d.status) {
			case 'delivered':
				counts.delivered += 1
				break
			case 'queued':
				counts.queued += 1
				break
			case 'sending':
				counts.sending += 1
				break
			case 'failed':
				counts.failed += 1
				break
			case 'unpaired':
				counts.unpaired += 1
				break
		}
	}
	return counts
}
