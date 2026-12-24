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
export const CHAT_PAGE_SIZE = 50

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

export type ChatConversationKind = 'direct' | 'group'

export function chatConversationKey(
	kind: ChatConversationKind,
	id: string
): string {
	const trimmed = id.trim()
	if (!trimmed) return ''
	return kind === 'direct'
		? `direct:${trimmed.toLowerCase()}`
		: `group:${trimmed}`
}

export function normalizeMutedChatConversations(input: unknown): string[] {
	if (!Array.isArray(input)) return []
	const seen = new Set<string>()
	const out: string[] = []
	for (const raw of input) {
		if (typeof raw !== 'string') continue
		const trimmed = raw.trim()
		let canonical = ''
		if (trimmed.startsWith('direct:')) {
			canonical = chatConversationKey('direct', trimmed.slice('direct:'.length))
		} else if (trimmed.startsWith('group:')) {
			canonical = chatConversationKey('group', trimmed.slice('group:'.length))
		}
		if (!canonical || seen.has(canonical)) continue
		seen.add(canonical)
		out.push(canonical)
	}
	return out
}

export function isChatConversationMuted(
	mutedKeys: readonly string[],
	kind: ChatConversationKind,
	id: string
): boolean {
	const key = chatConversationKey(kind, id)
	if (!key) return false
	return mutedKeys.includes(key)
}

export function toggleMutedChatConversation(
	mutedKeys: readonly string[],
	kind: ChatConversationKind,
	id: string,
	muted?: boolean
): string[] {
	const key = chatConversationKey(kind, id)
	const normalized = normalizeMutedChatConversations(mutedKeys)
	if (!key) return normalized
	const currentlyMuted = normalized.includes(key)
	const nextMuted = muted ?? !currentlyMuted
	if (nextMuted) {
		return currentlyMuted ? normalized : [...normalized, key]
	}
	return normalized.filter((item) => item !== key)
}

export function computeAlertableChatTotalUnread(
	summariesByPeer: Record<string, ChatConversationSummary>,
	groupsById: Record<string, ChatGroupSummary>,
	mutedKeys: readonly string[]
): number {
	const mutedSet = new Set(normalizeMutedChatConversations(mutedKeys))
	let sum = 0
	for (const summary of Object.values(summariesByPeer)) {
		const key = chatConversationKey('direct', summary.peerEndpointId)
		if (!mutedSet.has(key)) {
			sum += summary.unreadCount
		}
	}
	for (const summary of Object.values(groupsById)) {
		const key = chatConversationKey('group', summary.group.id)
		if (!mutedSet.has(key)) {
			sum += summary.unreadCount
		}
	}
	return sum
}

export function chatMessageSelectionKey(
	msg: Pick<ChatMessageRecord | ChatGroupMessageRecord, 'id' | 'direction'>
): string {
	return `${msg.direction}:${msg.id}`
}

export interface ForwardTranscriptEntry {
	sender: string
	timeLabel: string
	body: string
}

function truncateToUtf8Bytes(text: string, maxBytes: number): string {
	if (maxBytes <= 0) return ''
	if (getUtf8ByteLength(text) <= maxBytes) return text
	const ellipsis = '…'
	const ellipsisBytes = getUtf8ByteLength(ellipsis)
	const budget = Math.max(0, maxBytes - ellipsisBytes)
	let out = ''
	let used = 0
	for (const ch of text) {
		const chBytes = getUtf8ByteLength(ch)
		if (used + chBytes > budget) break
		out += ch
		used += chBytes
	}
	return out ? `${out}${ellipsis}` : ''
}

export function buildSelectedMessagesCopyText(
	entries: readonly ForwardTranscriptEntry[]
): string {
	if (entries.length === 0) return ''
	if (entries.length === 1) return entries[0].body
	return entries
		.map((entry) => {
			const prefix = entry.timeLabel
				? `${entry.sender} (${entry.timeLabel})`
				: entry.sender
			return `${prefix}:\n${entry.body}`
		})
		.join('\n\n')
}

export function buildMergedForwardChunks(params: {
	header: string
	entries: readonly ForwardTranscriptEntry[]
	maxBytes?: number
}): string[] {
	const { header, entries, maxBytes = CHAT_MAX_TEXT_BYTES } = params
	if (entries.length === 0) return []

	const safeHeader = truncateToUtf8Bytes(header.trim(), Math.min(maxBytes, 512))
	const formattedBlocks = entries.map((entry) => {
		const prefix = entry.timeLabel
			? `${entry.sender} (${entry.timeLabel})`
			: entry.sender
		const body = entry.body.trim()
		return body.includes('\n') ? `${prefix}:\n${body}` : `${prefix}: ${body}`
	})

	const singleCombined = safeHeader
		? `${safeHeader}\n${formattedBlocks.join('\n')}`
		: formattedBlocks.join('\n')
	if (getUtf8ByteLength(singleCombined) <= maxBytes) {
		return [singleCombined]
	}

	// Reserve room for part suffix like " (10/10)\n"
	const partOverhead = 24
	const bodyBudget = Math.max(
		64,
		maxBytes - getUtf8ByteLength(safeHeader) - partOverhead
	)

	const rawParts: string[] = []
	let current = ''
	for (const rawBlock of formattedBlocks) {
		const block =
			getUtf8ByteLength(rawBlock) > bodyBudget
				? truncateToUtf8Bytes(rawBlock, bodyBudget)
				: rawBlock
		const candidate = current ? `${current}\n${block}` : block
		if (getUtf8ByteLength(candidate) <= bodyBudget) {
			current = candidate
		} else {
			if (current) rawParts.push(current)
			current = block
		}
	}
	if (current) rawParts.push(current)

	if (rawParts.length === 1) {
		return [
			truncateToUtf8Bytes(
				safeHeader ? `${safeHeader}\n${rawParts[0]}` : rawParts[0],
				maxBytes
			),
		]
	}

	const total = rawParts.length
	return rawParts.map((part, idx) => {
		const partHeader = safeHeader
			? `${safeHeader} (${idx + 1}/${total})`
			: `(${idx + 1}/${total})`
		return truncateToUtf8Bytes(`${partHeader}\n${part}`, maxBytes)
	})
}

export type ChatMessageBlock =
	| { type: 'text'; text: string }
	| { type: 'quote'; lines: string[] }
	| { type: 'code'; language: string | null; code: string }

/**
 * Parses a chat message into structured quote, fenced code, and plain text
 * blocks without ever emitting raw HTML.
 */
export function parseChatMessageBlocks(text: string): ChatMessageBlock[] {
	if (!text) return []
	const lines = text.replace(/\r\n/g, '\n').split('\n')
	const blocks: ChatMessageBlock[] = []
	let textBuffer: string[] = []
	let quoteBuffer: string[] = []
	let inCode = false
	let codeLanguage: string | null = null
	let codeBuffer: string[] = []

	const flushText = () => {
		if (textBuffer.length === 0) return
		// Trim only boundary blank lines that separate adjacent quote/code blocks.
		let start = 0
		let end = textBuffer.length
		if (blocks.length > 0) {
			while (start < end && textBuffer[start].trim() === '') start++
		}
		while (end > start && textBuffer[end - 1].trim() === '') end--
		if (start < end) {
			blocks.push({
				type: 'text',
				text: textBuffer.slice(start, end).join('\n'),
			})
		}
		textBuffer = []
	}

	const flushQuote = () => {
		if (quoteBuffer.length === 0) return
		blocks.push({ type: 'quote', lines: quoteBuffer })
		quoteBuffer = []
	}

	const flushCode = () => {
		blocks.push({
			type: 'code',
			language: codeLanguage,
			code: codeBuffer.join('\n'),
		})
		codeLanguage = null
		codeBuffer = []
		inCode = false
	}

	for (const line of lines) {
		if (inCode) {
			if (/^\s*```\s*$/.test(line)) {
				flushCode()
			} else {
				codeBuffer.push(line)
			}
			continue
		}

		const fenceMatch = line.match(/^\s*```([^\s`]*)\s*$/)
		if (fenceMatch) {
			flushQuote()
			flushText()
			inCode = true
			codeLanguage = fenceMatch[1] ? fenceMatch[1].trim() : null
			continue
		}

		const quoteMatch = line.match(/^>(?:\s?(.*))?$/)
		if (quoteMatch) {
			flushText()
			quoteBuffer.push(quoteMatch[1] ?? '')
			continue
		}

		if (quoteBuffer.length > 0) {
			flushQuote()
		}
		textBuffer.push(line)
	}

	if (inCode) {
		flushCode()
	}
	flushQuote()
	if (textBuffer.length > 0) {
		// Trailing blank lines after a non-text block should not emit an empty text block.
		const hasNonEmpty = textBuffer.some((l) => l.trim() !== '')
		if (hasNonEmpty) {
			flushText()
		} else {
			textBuffer = []
		}
	}

	return blocks
}

/**
 * Extracts a clean single-line excerpt for quote previews, stripping any
 * leading blockquote prefix so nested quotes stay readable.
 */
export function extractQuoteExcerpt(text: string, maxChars = 120): string {
	const normalized = text.replace(/\r\n/g, '\n').trim()
	if (!normalized) return ''

	const blocks = parseChatMessageBlocks(normalized)
	const nonQuoteParts: string[] = []
	for (const block of blocks) {
		if (block.type === 'text') {
			nonQuoteParts.push(block.text)
		} else if (block.type === 'code') {
			nonQuoteParts.push(
				block.language ? `[${block.language}] ${block.code}` : block.code
			)
		}
	}

	const candidate = (nonQuoteParts.join(' ').trim() || normalized)
		.replace(/^>\s?/gm, '')
		.replace(/\s+/g, ' ')
		.trim()

	if (maxChars <= 0) return ''
	const chars = Array.from(candidate)
	if (chars.length <= maxChars) return candidate
	if (maxChars === 1) return '…'
	return `${chars
		.slice(0, maxChars - 1)
		.join('')
		.trimEnd()}…`
}

/**
 * Formats a quoted reply using standard Markdown blockquote syntax so legacy
 * peers without quote rendering still display it cleanly.
 */
export function formatQuotedReplyText(params: {
	senderName: string
	excerpt: string
	replyText: string
}): string {
	const sender = params.senderName.trim()
	const excerptLines = params.excerpt.replace(/\r\n/g, '\n').trim().split('\n')
	const reply = params.replyText
	if (
		excerptLines.length === 0 ||
		(excerptLines.length === 1 && !excerptLines[0])
	) {
		return reply
	}
	const quotedHeader = excerptLines
		.map((line, index) => {
			if (index === 0 && sender) {
				return `> ${sender}: ${line}`
			}
			return line ? `> ${line}` : '>'
		})
		.join('\n')
	return `${quotedHeader}\n\n${reply}`
}

export interface ChatDateGroup<T> {
	dateKey: string
	kind: 'today' | 'yesterday' | 'date'
	timestampMs: number
	messages: T[]
}

function localDateKey(timestampMs: number): string {
	const d = new Date(timestampMs)
	const year = d.getFullYear()
	const month = String(d.getMonth() + 1).padStart(2, '0')
	const day = String(d.getDate()).padStart(2, '0')
	return `${year}-${month}-${day}`
}

/**
 * Groups consecutive messages by local calendar day and classifies each bucket
 * relative to `nowMs`.
 */
export function groupMessagesByDate<T extends { createdAt: number }>(
	messages: readonly T[],
	nowMs = Date.now()
): ChatDateGroup<T>[] {
	if (messages.length === 0) return []
	const now = new Date(nowMs)
	const todayKey = localDateKey(now.getTime())
	const yesterday = new Date(
		now.getFullYear(),
		now.getMonth(),
		now.getDate() - 1
	)
	const yesterdayKey = localDateKey(yesterday.getTime())

	const groups: ChatDateGroup<T>[] = []
	for (const msg of messages) {
		const dateKey = localDateKey(msg.createdAt)
		const last = groups[groups.length - 1]
		if (last && last.dateKey === dateKey) {
			last.messages.push(msg)
			continue
		}
		const kind: 'today' | 'yesterday' | 'date' =
			dateKey === todayKey
				? 'today'
				: dateKey === yesterdayKey
					? 'yesterday'
					: 'date'
		groups.push({
			dateKey,
			kind,
			timestampMs: msg.createdAt,
			messages: [msg],
		})
	}
	return groups
}

/**
 * Returns direction-scoped selection keys for messages whose text matches
 * `query` case-insensitively.
 */
export function findChatSearchMatches<
	T extends { id: string; direction: ChatDirection; text: string },
>(messages: readonly T[], query: string): string[] {
	const needle = query.trim().toLowerCase()
	if (!needle) return []
	const matches: string[] = []
	for (const msg of messages) {
		if (msg.text?.toLowerCase().includes(needle)) {
			matches.push(chatMessageSelectionKey(msg))
		}
	}
	return matches
}

/**
 * Matches Cmd+F (macOS) or Ctrl+F (Windows/Linux) without Alt or Shift.
 */
export function isChatSearchShortcut(event: KeyEventLike): boolean {
	if (!(event.metaKey || event.ctrlKey)) return false
	if (event.altKey || event.shiftKey) return false
	return event.key.toLowerCase() === 'f'
}

/**
 * Prepends an older page of messages onto the current list, deduplicating by
 * `(direction, id)` while preserving chronological order.
 */
export function mergeOlderMessagesPage<
	T extends { id: string; direction: ChatDirection },
>(existing: readonly T[], olderItems: readonly T[]): T[] {
	if (olderItems.length === 0) return [...existing]
	const existingKeys = new Set(existing.map(chatMessageSelectionKey))
	const uniqueOlder: T[] = []
	for (const item of olderItems) {
		const key = chatMessageSelectionKey(item)
		if (existingKeys.has(key)) continue
		existingKeys.add(key)
		uniqueOlder.push(item)
	}
	if (uniqueOlder.length === 0) return [...existing]
	return [...uniqueOlder, ...existing]
}
