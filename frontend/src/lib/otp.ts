/**
 * Pure helpers and types for in-memory OTP retention (10-minute TTL).
 * Kept free of runtime Tauri/WASM imports so `pnpm test:lib` can run directly.
 */

export const OTP_RETENTION_MS = 10 * 60 * 1000
export const OTP_MAX_ITEMS = 50

export interface OtpItem {
	id: string
	accountId: string
	accountLabel: string
	senderEmail?: string
	service: string
	code: string
	receivedAt: number
	expiresAt: number
}

export function pruneExpiredOtps(
	items: OtpItem[],
	nowMs: number = Date.now()
): OtpItem[] {
	return items.filter((item) => item.expiresAt > nowMs)
}

export function upsertOtpItem(
	items: OtpItem[],
	incoming: OtpItem,
	nowMs: number = Date.now()
): OtpItem[] {
	if (incoming.expiresAt <= nowMs) {
		return pruneExpiredOtps(items, nowMs)
	}
	const active = pruneExpiredOtps(items, nowMs).filter(
		(item) => item.id !== incoming.id
	)
	return [incoming, ...active].slice(0, OTP_MAX_ITEMS)
}

export function formatOtpCountdown(
	expiresAt: number,
	nowMs: number = Date.now()
): string {
	const totalSecs = Math.max(0, Math.floor((expiresAt - nowMs) / 1000))
	const mins = String(Math.floor(totalSecs / 60)).padStart(2, '0')
	const secs = String(totalSecs % 60).padStart(2, '0')
	return `${mins}:${secs}`
}

export function formatOtpReceivedTime(receivedAt: number): string {
	const d = new Date(receivedAt)
	if (Number.isNaN(d.getTime())) return '--:--:--'
	const hh = String(d.getHours()).padStart(2, '0')
	const mm = String(d.getMinutes()).padStart(2, '0')
	const ss = String(d.getSeconds()).padStart(2, '0')
	return `${hh}:${mm}:${ss}`
}
