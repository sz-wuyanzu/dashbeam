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
export function shouldSendOnKeyDown(event: KeyEventLike): boolean {
	if (event.key !== 'Enter') return false
	if (event.isComposing || event.nativeEvent?.isComposing) return false
	if (event.shiftKey || event.ctrlKey || event.metaKey || event.altKey) {
		return false
	}
	return true
}
