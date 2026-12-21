/** Data shared with the two local floating webviews. Never include tickets,
 * mailbox credentials, full chat records or source paths in this snapshot. */
export interface Snapshot {
	devices: { id: string; name: string; online: boolean; queued: number }[]
	invite: { id: string; sender: string; count: number; size: number } | null
	otp: { id: string; code: string; service: string; expiresAt: number } | null
	otpActive: boolean
	chat: {
		peer: string
		groupId?: string
		sender: string
		preview: string
		count: number
	} | null
	transfer: {
		direction: 'send' | 'receive'
		name: string
		percent: number
		speed: number
		eta: number | null
		/** Start of this phase (active or completed), in epoch milliseconds. */
		startedAt: number
		done: boolean
	} | null
	feedback: { text: string; until: number; actionError?: boolean } | null
	/** Active Cross-Screen KVM session (peer display name only, no ids). */
	kvm: {
		role: 'controlling' | 'controlled'
		peerName: string
		latencyMs: number | null
		transport: 'direct' | 'relay'
	} | null
}

export const emptySnapshot: Snapshot = {
	devices: [],
	invite: null,
	otp: null,
	otpActive: false,
	chat: null,
	transfer: null,
	feedback: null,
	kvm: null,
}

export type FloatRoute = '/' | '/chat' | '/otp' | '/transfer' | '/settings'
export type FloatingAction =
	| { type: 'navigate'; route: FloatRoute; peer?: string; groupId?: string }
	| { type: 'invite'; id: string; accept: boolean }
	| { type: 'copy-otp'; id: string }
	| { type: 'files'; paths: string[]; peer?: string }
	| { type: 'clipboard'; peer?: string }
	| { type: 'cancel'; direction: 'send' | 'receive' }
	| { type: 'open-location' }
	| { type: 'kvm-release' }

export const TRANSFER_INTRO_MS = 2000
export const COMPLETION_CAPSULE_MS = 6000
export function selectCapsule(
	s: Snapshot,
	mainFocused: boolean,
	hover: boolean,
	now: number
) {
	// A rejected click must get a visible answer even when the invite that
	// triggered it is still pending. The invite returns when the error expires.
	if (s.feedback?.actionError && s.feedback.until > now) return 'feedback'
	if (!mainFocused) {
		if (s.invite) return 'invite'
		if (s.otpActive && s.otp && s.otp.expiresAt > now) return 'otp'
		if (s.chat && s.chat.count > 0) return 'chat'
	}
	if (s.feedback && s.feedback.until > now) return 'feedback'
	const transfer = s.transfer
	if (transfer) {
		const duration = transfer.done ? COMPLETION_CAPSULE_MS : TRANSFER_INTRO_MS
		const withinWindow = now < transfer.startedAt + duration
		if (
			(!mainFocused && withinWindow) ||
			(hover && (!transfer.done || withinWindow || !s.kvm))
		) {
			return transfer.done ? 'done' : 'transfer'
		}
	}
	// Active KVM stays in floating-ball form by default and expands to the
	// status capsule only when hovered so it doesn't obstruct the screen.
	if (s.kvm && hover) return 'kvm'
	return null
}

export function maskOtpCode(code: string) {
	return (
		code
			.replace(/\s/g, '')
			.replace(/./gu, '•')
			.match(/.{1,3}/gu)
			?.join(' ') ?? ''
	)
}

export interface FloatConfig {
	enabled: boolean
	mode: 'orb' | 'strip'
	privacy: boolean
}

/** Native configuration is a whole snapshot, while each control changes one
 * field. Resolve each patch *after* the previous IPC + store write settles. */
export function floatingConfigWriter(
	read: () => FloatConfig,
	write: (config: FloatConfig) => Promise<void>
) {
	let pending = Promise.resolve()
	return (patch: Partial<FloatConfig>) => {
		const result = pending.then(() => write({ ...read(), ...patch }))
		pending = result.catch(() => {}) // a failed change cannot block the next click
		return result
	}
}
