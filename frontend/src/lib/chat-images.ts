import type { PhotoPermissionStatus } from '@/plugins/nativeUtils'

export const MAX_CHAT_IMAGES_PER_BATCH = 9

export const CHAT_IMAGE_EXTENSIONS = [
	'png',
	'jpg',
	'jpeg',
	'webp',
	'gif',
	'bmp',
	'heic',
	'heif',
] as const

const CHAT_IMAGE_EXT_SET = new Set<string>(CHAT_IMAGE_EXTENSIONS)
const HEIC_EXT_SET = new Set<string>(['heic', 'heif'])

function extractExtension(path: string): string {
	const cleaned = path.split('?')[0]?.split('#')[0] ?? path
	const dot = cleaned.lastIndexOf('.')
	if (dot < 0 || dot === cleaned.length - 1) return ''
	const slash = Math.max(cleaned.lastIndexOf('/'), cleaned.lastIndexOf('\\'))
	if (dot < slash) return ''
	return cleaned.slice(dot + 1).toLowerCase()
}

export function isSupportedChatImagePath(path: string): boolean {
	return CHAT_IMAGE_EXT_SET.has(extractExtension(path))
}

export function isHeicImagePath(path: string): boolean {
	return HEIC_EXT_SET.has(extractExtension(path))
}

export function clampImageBatch<T>(
	existing: readonly unknown[],
	incoming: readonly T[],
	max = MAX_CHAT_IMAGES_PER_BATCH
): { accepted: T[]; droppedCount: number; remainingSlots: number } {
	const safeMax = Math.max(0, Math.floor(max))
	const available = Math.max(0, safeMax - existing.length)
	const accepted = incoming.slice(0, available)
	const droppedCount = Math.max(0, incoming.length - accepted.length)
	const remainingSlots = Math.max(0, available - accepted.length)
	return { accepted, droppedCount, remainingSlots }
}

export function dedupeImagePaths(
	existing: readonly string[],
	incoming: readonly string[]
): string[] {
	const seen = new Set(existing)
	const out: string[] = []
	for (const item of incoming) {
		if (!item || seen.has(item)) continue
		seen.add(item)
		out.push(item)
	}
	return out
}

export function formatBatchTotalBytes(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
	if (bytes < 1024) return `${Math.round(bytes)} B`
	if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
	if (bytes < 1024 * 1024 * 1024) {
		return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
	}
	return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
}

export function shouldShowPhotoRationale(
	status: PhotoPermissionStatus
): boolean {
	return status === 'prompt'
}
