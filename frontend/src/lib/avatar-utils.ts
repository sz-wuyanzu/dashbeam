export const AVATAR_TARGET_SIZE = 256
export const AVATAR_MAX_BYTES = 64 * 1024
export const CHAT_MESSAGE_GROUP_WINDOW_MS = 120_000
export const AVATAR_ACCEPTED_MIME_TYPES = [
	'image/png',
	'image/jpeg',
	'image/webp',
] as const

export interface AvatarGradient {
	id: string
	from: string
	to: string
	textColor: string
}

const AVATAR_GRADIENTS: readonly AvatarGradient[] = [
	{ id: 'blue', from: '#3B82F6', to: '#2563EB', textColor: '#FFFFFF' },
	{ id: 'indigo', from: '#6366F1', to: '#4F46E5', textColor: '#FFFFFF' },
	{ id: 'violet', from: '#8B5CF6', to: '#7C3AED', textColor: '#FFFFFF' },
	{ id: 'rose', from: '#F43F5E', to: '#E11D48', textColor: '#FFFFFF' },
	{ id: 'amber', from: '#F59E0B', to: '#D97706', textColor: '#FFFFFF' },
	{ id: 'emerald', from: '#10B981', to: '#059669', textColor: '#FFFFFF' },
	{ id: 'teal', from: '#14B8A6', to: '#0D9488', textColor: '#FFFFFF' },
	{ id: 'cyan', from: '#06B6D4', to: '#0284C7', textColor: '#FFFFFF' },
]

export function normalizeEndpointId(
	endpointId: string | null | undefined
): string {
	return (endpointId ?? '').trim().toLowerCase()
}

type IntlSegmenterCtor = new (
	locales?: string | string[],
	options?: { granularity: 'grapheme' | 'word' | 'sentence' }
) => { segment: (input: string) => Iterable<{ segment: string }> }

function splitGraphemes(input: string): string[] {
	const Segmenter = (Intl as unknown as { Segmenter?: IntlSegmenterCtor })
		.Segmenter
	if (typeof Segmenter === 'function') {
		const segmenter = new Segmenter(undefined, {
			granularity: 'grapheme',
		})
		return Array.from(segmenter.segment(input), (item) => item.segment)
	}
	return Array.from(input)
}

const CJK_REGEX =
	/[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\uac00-\ud7af]/
const LATIN_WORD_REGEX = /^[A-Za-z0-9]/

/**
 * Generates a crisp 1-2 character monogram suitable for circular avatars.
 * - CJK names -> first grapheme (e.g. "张三的电脑" -> "张")
 * - Multi-word Latin names -> initials of first 2 words (e.g. "MacBook Pro" -> "MP")
 * - Single-word Latin names -> first character uppercased (e.g. "iPhone" -> "I")
 * - Emoji / symbols -> first grapheme
 */
export function getAvatarMonogram(
	displayName: string | null | undefined
): string {
	const trimmed = (displayName ?? '').trim()
	if (!trimmed) return '?'

	const graphemes = splitGraphemes(trimmed)
	if (graphemes.length === 0) return '?'

	const first = graphemes[0]
	if (CJK_REGEX.test(first)) {
		return first
	}

	if (LATIN_WORD_REGEX.test(first)) {
		const words = trimmed
			.split(/[\s._-]+/)
			.map((w) => w.trim())
			.filter((w) => w.length > 0 && LATIN_WORD_REGEX.test(w))
		if (words.length >= 2) {
			const a = splitGraphemes(words[0])[0] ?? ''
			const b = splitGraphemes(words[1])[0] ?? ''
			return `${a}${b}`.toUpperCase()
		}
		return first.toUpperCase()
	}

	return first
}

/** Deterministic FNV-1a palette selection keyed by endpoint id (or fallback seed). */
export function getAvatarGradient(
	seed: string | null | undefined
): AvatarGradient {
	const normalized = normalizeEndpointId(seed)
	if (!normalized) return AVATAR_GRADIENTS[0]
	let hash = 0x811c9dc5
	for (let i = 0; i < normalized.length; i += 1) {
		hash ^= normalized.charCodeAt(i)
		hash = Math.imul(hash, 0x01000193)
	}
	const index = (hash >>> 0) % AVATAR_GRADIENTS.length
	return AVATAR_GRADIENTS[index] ?? AVATAR_GRADIENTS[0]
}

export interface GroupableChatMessage {
	senderKey: string
	direction: 'send' | 'receive'
	createdAtMs: number
}

function isSameLocalCalendarDay(aMs: number, bMs: number): boolean {
	const a = new Date(aMs)
	const b = new Date(bMs)
	return (
		a.getFullYear() === b.getFullYear() &&
		a.getMonth() === b.getMonth() &&
		a.getDate() === b.getDate()
	)
}

/**
 * Returns true when `curr` should visually collapse its avatar + nickname header
 * into `prev`'s message group (same sender, same side, same calendar day, and
 * within 2 minutes).
 */
export function shouldGroupConsecutiveChatMessage(
	prev: GroupableChatMessage | null | undefined,
	curr: GroupableChatMessage,
	windowMs: number = CHAT_MESSAGE_GROUP_WINDOW_MS
): boolean {
	if (!prev) return false
	if (prev.direction !== curr.direction) return false
	const prevSender = normalizeEndpointId(prev.senderKey)
	const currSender = normalizeEndpointId(curr.senderKey)
	if (!prevSender || prevSender !== currSender) return false
	const delta = curr.createdAtMs - prev.createdAtMs
	if (delta < 0 || delta > windowMs) return false
	return isSameLocalCalendarDay(prev.createdAtMs, curr.createdAtMs)
}

export function stripDataUrlPrefix(dataUrl: string): string {
	const commaIdx = dataUrl.indexOf(',')
	return commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : dataUrl
}

export function estimateBase64DecodedBytes(base64: string): number {
	const cleaned = base64.replace(/\s+/g, '')
	if (cleaned.length === 0) return 0
	const padding = cleaned.endsWith('==') ? 2 : cleaned.endsWith('=') ? 1 : 0
	return Math.max(0, Math.floor((cleaned.length * 3) / 4) - padding)
}

export function clampAvatarCropOffset(
	naturalWidth: number,
	naturalHeight: number,
	viewportSize: number,
	scale: number,
	offsetX: number,
	offsetY: number
): {
	offsetX: number
	offsetY: number
	baseScale: number
	displayWidth: number
	displayHeight: number
} {
	const safeW = Math.max(1, naturalWidth)
	const safeH = Math.max(1, naturalHeight)
	const safeViewport = Math.max(1, viewportSize)
	const safeScale = Math.max(1, scale)
	const baseScale = Math.max(safeViewport / safeW, safeViewport / safeH)
	const displayWidth = safeW * baseScale * safeScale
	const displayHeight = safeH * baseScale * safeScale
	const maxOffsetX = Math.max(0, (displayWidth - safeViewport) / 2)
	const maxOffsetY = Math.max(0, (displayHeight - safeViewport) / 2)

	return {
		offsetX: Math.min(maxOffsetX, Math.max(-maxOffsetX, offsetX)) || 0,
		offsetY: Math.min(maxOffsetY, Math.max(-maxOffsetY, offsetY)) || 0,
		baseScale,
		displayWidth,
		displayHeight,
	}
}

export interface CroppedAvatarResult {
	base64: string
	dataUrl: string
	mimeType: 'image/webp' | 'image/jpeg'
	byteLength: number
	dimension: number
}

function encodeCanvasVariant(
	image: HTMLImageElement,
	viewportSize: number,
	scale: number,
	offsetX: number,
	offsetY: number,
	dimension: number,
	mimeType: 'image/webp' | 'image/jpeg',
	quality: number
): CroppedAvatarResult | null {
	const canvas = document.createElement('canvas')
	canvas.width = dimension
	canvas.height = dimension
	const ctx = canvas.getContext('2d')
	if (!ctx) return null

	if (mimeType === 'image/jpeg') {
		// Prevent transparent PNG edges from turning solid black in JPEG.
		ctx.fillStyle = '#FFFFFF'
		ctx.fillRect(0, 0, dimension, dimension)
	}

	ctx.imageSmoothingEnabled = true
	ctx.imageSmoothingQuality = 'high'

	const clamped = clampAvatarCropOffset(
		image.naturalWidth,
		image.naturalHeight,
		viewportSize,
		scale,
		offsetX,
		offsetY
	)
	const ratio = dimension / viewportSize
	const imgLeft = (viewportSize - clamped.displayWidth) / 2 + clamped.offsetX
	const imgTop = (viewportSize - clamped.displayHeight) / 2 + clamped.offsetY

	ctx.drawImage(
		image,
		imgLeft * ratio,
		imgTop * ratio,
		clamped.displayWidth * ratio,
		clamped.displayHeight * ratio
	)

	const dataUrl = canvas.toDataURL(mimeType, quality)
	// Some browsers silently fall back to PNG if WebP encoding isn't supported.
	if (!dataUrl.startsWith(`data:${mimeType};base64,`)) {
		return null
	}

	const base64 = stripDataUrlPrefix(dataUrl)
	const byteLength = estimateBase64DecodedBytes(base64)
	return {
		base64,
		dataUrl,
		mimeType,
		byteLength,
		dimension,
	}
}

/**
 * Crops the image using the interactive 1:1 viewport coordinates, strips EXIF
 * via canvas re-encoding, and adaptively compresses to <= 64 KiB (WebP first,
 * falling back to JPEG).
 */
export function cropAndCompressAvatar(
	image: HTMLImageElement,
	params: {
		viewportSize: number
		scale: number
		offsetX: number
		offsetY: number
	}
): CroppedAvatarResult {
	const { viewportSize, scale, offsetX, offsetY } = params

	const attempts: Array<{
		dimension: number
		mimeType: 'image/webp' | 'image/jpeg'
		qualities: number[]
	}> = [
		{
			dimension: AVATAR_TARGET_SIZE,
			mimeType: 'image/webp',
			qualities: [0.86, 0.78, 0.68, 0.56, 0.44],
		},
		{
			dimension: AVATAR_TARGET_SIZE,
			mimeType: 'image/jpeg',
			qualities: [0.86, 0.76, 0.66, 0.54, 0.42],
		},
		{
			dimension: 192,
			mimeType: 'image/jpeg',
			qualities: [0.72, 0.58, 0.46],
		},
		{
			dimension: 128,
			mimeType: 'image/jpeg',
			qualities: [0.72, 0.56],
		},
	]

	for (const attempt of attempts) {
		for (const quality of attempt.qualities) {
			const result = encodeCanvasVariant(
				image,
				viewportSize,
				scale,
				offsetX,
				offsetY,
				attempt.dimension,
				attempt.mimeType,
				quality
			)
			if (result && result.byteLength <= AVATAR_MAX_BYTES) {
				return result
			}
		}
	}

	throw new Error('Avatar image could not be compressed within 64 KiB')
}
