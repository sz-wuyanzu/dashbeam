import type { KvmOs, KvmTransportPath } from '@/lib/kvm-types'
import { invoke, listen, type UnlistenFn } from '@/lib/platform-api'

export {
	chunkUtf8Text,
	KVM_MAX_TEXT_INPUT_BYTES,
	utf8ByteLength,
} from '@/lib/touchpad-gestures'

export const KVM_MAX_CLIPBOARD_BYTES = 256 * 1024
export const KVM_MAX_INPUT_BATCH_LEN = 128

export type MobileKvmPhase = 'idle' | 'connecting' | 'connected' | 'error'

export interface MobileKvmTarget {
	id: string
	name: string
	os: 'macos' | 'windows'
	online: boolean
	transport: KvmTransportPath
	latencyMs: number | null
	fingerprint: string
}

export interface MobileKvmScreenMetrics {
	widthPx: number
	heightPx: number
	scaleFactor: number
}

export interface MobileKvmState {
	phase: MobileKvmPhase
	peerId: string | null
	peerName: string | null
	peerOs: KvmOs | null
	peerScreen: MobileKvmScreenMetrics | null
	transport: KvmTransportPath
	latencyMs: number | null
	error: string | null
}

export interface MobileKvmClipboardEvent {
	text: string
	sha256: string
	byteLen: number
}

export type KvmMouseButton = 'left' | 'right' | 'middle' | 'back' | 'forward'

export type KvmInputEvent =
	| { kind: 'pointer-delta'; dx: number; dy: number }
	| { kind: 'pointer-move-abs'; norm_x: number; norm_y: number }
	| { kind: 'mouse-button'; button: KvmMouseButton; pressed: boolean }
	| { kind: 'wheel'; dx: number; dy: number; precise: boolean }
	| { kind: 'key'; hid_usage: number; pressed: boolean; repeat: boolean }
	| { kind: 'text-input'; text: string }
	| { kind: 'release-all' }

export const INITIAL_MOBILE_KVM_STATE: MobileKvmState = {
	phase: 'idle',
	peerId: null,
	peerName: null,
	peerOs: null,
	peerScreen: null,
	transport: 'offline',
	latencyMs: null,
	error: null,
}

export function kvmMobileListTargets(): Promise<MobileKvmTarget[]> {
	return invoke<MobileKvmTarget[]>('kvm_mobile_list_targets')
}

export function kvmMobileConnect(
	peerId: string,
	allowRelay: boolean
): Promise<MobileKvmState> {
	return invoke<MobileKvmState>('kvm_mobile_connect', {
		peerId,
		allowRelay,
	})
}

export function kvmMobileDisconnect(): Promise<MobileKvmState> {
	return invoke<MobileKvmState>('kvm_mobile_disconnect')
}

export async function kvmMobileSendInput(
	events: readonly KvmInputEvent[]
): Promise<void> {
	if (events.length === 0) return
	if (events.length <= KVM_MAX_INPUT_BATCH_LEN) {
		await invoke<void>('kvm_mobile_send_input', { events })
		return
	}
	for (let i = 0; i < events.length; i += KVM_MAX_INPUT_BATCH_LEN) {
		await invoke<void>('kvm_mobile_send_input', {
			events: events.slice(i, i + KVM_MAX_INPUT_BATCH_LEN),
		})
	}
}

export function kvmMobilePushClipboard(text: string): Promise<boolean> {
	return invoke<boolean>('kvm_mobile_push_clipboard', { text })
}

export function kvmMobileRequestClipboard(): Promise<string | null> {
	return invoke<string | null>('kvm_mobile_request_clipboard')
}

export function kvmMobileGetState(): Promise<MobileKvmState> {
	return invoke<MobileKvmState>('kvm_mobile_get_state')
}

export function onMobileKvmStateChanged(
	cb: (state: MobileKvmState) => void
): Promise<UnlistenFn> {
	return listen<MobileKvmState>('kvm-mobile-state-changed', (e) =>
		cb(e.payload)
	)
}

export function onMobileKvmClipboard(
	cb: (event: MobileKvmClipboardEvent) => void
): Promise<UnlistenFn> {
	return listen<MobileKvmClipboardEvent>('kvm-mobile-clipboard', (e) =>
		cb(e.payload)
	)
}

const utf8Encoder = new TextEncoder()

/**
 * Computes lowercase SHA-256 hex when WebCrypto is available, falling back
 * gracefully in insecure browser preview contexts.
 */
export async function computeClipboardDigest(text: string): Promise<string> {
	const bytes = utf8Encoder.encode(text)
	if (globalThis.crypto?.subtle) {
		try {
			const digest = await globalThis.crypto.subtle.digest('SHA-256', bytes)
			return Array.from(new Uint8Array(digest))
				.map((b) => b.toString(16).padStart(2, '0'))
				.join('')
		} catch {
			// Fall back below if subtle.digest fails in a restricted WebView.
		}
	}
	let h1 = 0x811c9dc5
	let h2 = 0x811c9dc5
	for (let i = 0; i < bytes.length; i++) {
		h1 ^= bytes[i]
		h1 = Math.imul(h1, 0x01000193)
		h2 ^= bytes[bytes.length - 1 - i]
		h2 = Math.imul(h2, 0x01000193)
	}
	return `fnv:${bytes.length}:${(h1 >>> 0).toString(16)}:${(h2 >>> 0).toString(16)}`
}
