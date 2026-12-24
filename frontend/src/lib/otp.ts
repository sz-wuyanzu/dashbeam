/**
 * Pure helpers and types for in-memory OTP retention (10-minute TTL),
 * IMAP provider presets, clipboard auto-clear scheduling, and shortcuts.
 * Kept free of runtime Tauri/DOM/React imports so `pnpm test:lib` can run directly.
 */

export const OTP_RETENTION_MS = 10 * 60 * 1000
export const OTP_MAX_ITEMS = 50

export const OTP_AUTO_CLEAR_OPTIONS = [0, 15, 30, 60, 120] as const
export const DEFAULT_OTP_AUTO_CLEAR_SECONDS = 30
const MAX_OTP_AUTO_CLEAR_SECONDS = 120

export type MailProviderId =
	| 'qq'
	| 'gmail'
	| 'netease163'
	| 'outlook'
	| 'icloud'

export interface MailProviderPreset {
	id: MailProviderId
	defaultLabel: string
	imapHost: string
	imapPort: number
	useTls: boolean
	domains: readonly string[]
}

export const MAIL_PROVIDER_PRESETS: readonly MailProviderPreset[] = [
	{
		id: 'qq',
		defaultLabel: 'QQ Mail',
		imapHost: 'imap.qq.com',
		imapPort: 993,
		useTls: true,
		domains: ['qq.com', 'foxmail.com'],
	},
	{
		id: 'gmail',
		defaultLabel: 'Gmail',
		imapHost: 'imap.gmail.com',
		imapPort: 993,
		useTls: true,
		domains: ['gmail.com', 'googlemail.com'],
	},
	{
		id: 'netease163',
		defaultLabel: '163 Mail',
		imapHost: 'imap.163.com',
		imapPort: 993,
		useTls: true,
		domains: ['163.com', '126.com', 'yeah.net'],
	},
	{
		id: 'outlook',
		defaultLabel: 'Outlook',
		imapHost: 'outlook.office365.com',
		imapPort: 993,
		useTls: true,
		domains: [
			'outlook.com',
			'hotmail.com',
			'live.com',
			'office365.com',
			'msn.com',
		],
	},
	{
		id: 'icloud',
		defaultLabel: 'iCloud Mail',
		imapHost: 'imap.mail.me.com',
		imapPort: 993,
		useTls: true,
		domains: ['icloud.com', 'me.com', 'mac.com'],
	},
]

export function detectMailProviderPreset(
	emailOrHost: string
): MailProviderPreset | null {
	const normalized = emailOrHost.trim().toLowerCase()
	if (!normalized) return null

	const atIndex = normalized.lastIndexOf('@')
	if (atIndex >= 0) {
		const domain = normalized.slice(atIndex + 1).trim()
		if (!domain) return null
		return (
			MAIL_PROVIDER_PRESETS.find((preset) => preset.domains.includes(domain)) ??
			null
		)
	}

	return (
		MAIL_PROVIDER_PRESETS.find(
			(preset) => preset.imapHost.toLowerCase() === normalized
		) ?? null
	)
}

export function applyMailProviderPreset<
	T extends {
		label: string
		imapHost: string
		imapPort?: number
		useTls?: boolean
	},
>(form: T, preset: MailProviderPreset): T {
	return {
		...form,
		label: form.label.trim() ? form.label : preset.defaultLabel,
		imapHost: preset.imapHost,
		imapPort: preset.imapPort,
		useTls: true,
	}
}

export function normalizeOtpAutoClearSeconds(value: unknown): number {
	if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) {
		return DEFAULT_OTP_AUTO_CLEAR_SECONDS
	}
	if (value === 0) return 0
	return Math.min(Math.max(Math.round(value), 1), MAX_OTP_AUTO_CLEAR_SECONDS)
}

export function isCopyLatestOtpShortcut(
	event: {
		key: string
		metaKey: boolean
		ctrlKey: boolean
		shiftKey: boolean
		altKey: boolean
	},
	isMac: boolean
): boolean {
	if (event.altKey || !event.shiftKey) return false
	if (event.key.toLowerCase() !== 'o') return false
	return isMac
		? event.metaKey && !event.ctrlKey
		: event.ctrlKey && !event.metaKey
}

export interface OtpClipboardAutoClearDeps {
	readText?: () => Promise<string>
	writeText: (text: string) => Promise<void>
	setTimer: (cb: () => void, ms: number) => unknown
	clearTimer: (handle: unknown) => void
}

export interface OtpClipboardAutoClearController {
	schedule: (code: string, delaySeconds: number) => void
	cancel: () => void
}

export function createOtpClipboardAutoClearController(
	deps: OtpClipboardAutoClearDeps
): OtpClipboardAutoClearController {
	let timerHandle: unknown = null
	let hasTimer = false
	let generation = 0

	const cancel = () => {
		generation += 1
		if (hasTimer) {
			deps.clearTimer(timerHandle)
			timerHandle = null
			hasTimer = false
		}
	}

	const schedule = (code: string, delaySeconds: number) => {
		cancel()
		const normalizedSeconds = normalizeOtpAutoClearSeconds(delaySeconds)
		if (normalizedSeconds <= 0 || !code) return

		const token = generation
		hasTimer = true
		timerHandle = deps.setTimer(() => {
			if (token !== generation) return
			timerHandle = null
			hasTimer = false

			void (async () => {
				if (deps.readText) {
					let current: string
					try {
						current = await deps.readText()
					} catch {
						// Fail safe: never blindly overwrite unrelated clipboard contents.
						return
					}
					if (token !== generation || current !== code) return
				}
				if (token !== generation) return
				try {
					await deps.writeText('')
				} catch {
					// Ignore clipboard clear failures (e.g. unfocused window or denied permission).
				}
			})()
		}, normalizedSeconds * 1000)
	}

	return { schedule, cancel }
}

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
