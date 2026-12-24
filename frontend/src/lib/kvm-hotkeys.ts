export const DEFAULT_QUICK_SWITCH_HOTKEY = 'Ctrl+Alt+S'
export const DEFAULT_PANIC_HOTKEY = 'Ctrl+Alt+Shift+Esc'

/**
 * Mirrors `KVM_MAX_IMAGE_CLIPBOARD_BYTES` in `engine/protocol/src/kvm.rs` (4 MiB).
 */
export const KVM_MAX_IMAGE_CLIPBOARD_BYTES = 4 * 1024 * 1024
export const KVM_MAX_IMAGE_CLIPBOARD_MB =
	KVM_MAX_IMAGE_CLIPBOARD_BYTES / (1024 * 1024)

export type HotkeyErrorCode =
	| 'empty'
	| 'missing_modifier'
	| 'missing_key'
	| 'unsupported_key'
	| 'conflict'

export interface ParsedHotkeyChord {
	ctrl: boolean
	alt: boolean
	shift: boolean
	meta: boolean
	key: string
	canonical: string
}

export type HotkeyValidationResult =
	| { valid: true; chord: ParsedHotkeyChord; canonical: string }
	| { valid: false; error: HotkeyErrorCode; token?: string }

export interface HotkeyKeyEventLike {
	key?: string
	code?: string
	ctrlKey?: boolean
	altKey?: boolean
	shiftKey?: boolean
	metaKey?: boolean
}

const STANDALONE_KEYS = new Set([
	'control',
	'controlleft',
	'controlright',
	'shift',
	'shiftleft',
	'shiftright',
	'alt',
	'altleft',
	'altright',
	'meta',
	'metaleft',
	'metaright',
	'os',
	'osleft',
	'osright',
	'capslock',
	'numlock',
	'scrolllock',
	'fn',
	'dead',
	'process',
	'unidentified',
])

const KEY_TOKEN_ALIASES: Record<string, string> = {
	esc: 'Esc',
	escape: 'Esc',
	enter: 'Enter',
	return: 'Enter',
	numpadenter: 'Enter',
	space: 'Space',
	' ': 'Space',
	tab: 'Tab',
	backspace: 'Backspace',
	delete: 'Delete',
	del: 'Delete',
	left: 'Left',
	right: 'Right',
	up: 'Up',
	down: 'Down',
	arrowleft: 'Left',
	arrowright: 'Right',
	arrowup: 'Up',
	arrowdown: 'Down',
}

/**
 * Mirrors Rust `parse_key_name_to_hid` in `src-tauri/src/kvm/keymap.rs`.
 */
function normalizeChordKeyToken(raw: string): string | null {
	const trimmed = raw.trim()
	if (trimmed.length === 0) {
		return raw === ' ' ? 'Space' : null
	}
	const lower = trimmed.toLowerCase()
	if (lower.length === 1) {
		const code = lower.charCodeAt(0)
		if (code >= 0x61 && code <= 0x7a) {
			return lower.toUpperCase()
		}
		if (code >= 0x30 && code <= 0x39) {
			return lower
		}
		return null
	}
	if (lower === 'esc' || lower === 'escape') return 'Esc'
	if (lower === 'enter' || lower === 'return') return 'Enter'
	if (lower === 'space') return 'Space'
	if (lower === 'tab') return 'Tab'
	if (lower === 'backspace') return 'Backspace'
	if (lower === 'delete' || lower === 'del') return 'Delete'
	if (lower === 'left') return 'Left'
	if (lower === 'right') return 'Right'
	if (lower === 'up') return 'Up'
	if (lower === 'down') return 'Down'

	const fnMatch = /^f([1-9]|1[0-2])$/.exec(lower)
	if (fnMatch) {
		return `F${fnMatch[1]}`
	}
	return null
}

function classifyModifierToken(
	lower: string
): 'ctrl' | 'alt' | 'shift' | 'meta' | null {
	switch (lower) {
		case 'ctrl':
		case 'control':
			return 'ctrl'
		case 'alt':
		case 'option':
		case 'opt':
			return 'alt'
		case 'shift':
			return 'shift'
		case 'cmd':
		case 'command':
		case 'meta':
		case 'super':
		case 'win':
			return 'meta'
		default:
			return null
	}
}

function formatCanonicalChord(
	ctrl: boolean,
	alt: boolean,
	shift: boolean,
	meta: boolean,
	key: string
): string {
	const parts: string[] = []
	if (ctrl) parts.push('Ctrl')
	if (alt) parts.push('Alt')
	if (shift) parts.push('Shift')
	if (meta) parts.push('Meta')
	parts.push(key)
	return parts.join('+')
}

/**
 * Converts a keyboard event (`code` first, falling back to `key` when `code` is
 * absent) into a Rust-compatible chord trigger key token.
 *
 * Returns `null` for standalone modifiers and unsupported keys.
 */
export function normalizeHotkeyKeyName(
	event: Pick<HotkeyKeyEventLike, 'key' | 'code'>
): string | null {
	const code = event.code?.trim() ?? ''
	const key = event.key ?? ''

	if (STANDALONE_KEYS.has(code.toLowerCase())) {
		return null
	}
	if (!code && STANDALONE_KEYS.has(key.trim().toLowerCase())) {
		return null
	}
	if (STANDALONE_KEYS.has(key.trim().toLowerCase())) {
		return null
	}

	if (code && code.toLowerCase() !== 'unidentified') {
		const keyMatch = /^Key([A-Z])$/.exec(code)
		if (keyMatch) return keyMatch[1]

		const digitMatch = /^Digit([0-9])$/.exec(code)
		if (digitMatch) return digitMatch[1]

		const fnMatch = /^F([1-9]|1[0-2])$/.exec(code)
		if (fnMatch) return `F${fnMatch[1]}`

		const codeAlias = KEY_TOKEN_ALIASES[code.toLowerCase()]
		if (codeAlias) return codeAlias

		return null
	}

	if (key === ' ') return 'Space'
	const keyAlias = KEY_TOKEN_ALIASES[key.trim().toLowerCase()]
	if (keyAlias) return keyAlias

	return normalizeChordKeyToken(key)
}

/**
 * Formats a keyboard event into canonical `Ctrl+Alt+Shift+Meta+<Key>` order.
 * Returns `null` if the event has no supported non-modifier trigger key.
 */
export function formatHotkeyChordFromEvent(
	event: HotkeyKeyEventLike
): string | null {
	const key = normalizeHotkeyKeyName(event)
	if (!key) return null
	return formatCanonicalChord(
		Boolean(event.ctrlKey),
		Boolean(event.altKey),
		Boolean(event.shiftKey),
		Boolean(event.metaKey),
		key
	)
}

/**
 * Parses a hotkey string using the same modifier aliases and key names as Rust
 * `HotkeyChord::parse` in `src-tauri/src/kvm/keymap.rs`.
 * Rejects specs containing unsupported keys or more than one trigger key.
 */
export function parseHotkeyChord(spec: string): ParsedHotkeyChord | null {
	const tokens = spec
		.split('+')
		.map((s) => s.trim())
		.filter((s) => s.length > 0)

	let ctrl = false
	let alt = false
	let shift = false
	let meta = false
	let key: string | null = null

	for (const token of tokens) {
		const mod = classifyModifierToken(token.toLowerCase())
		if (mod) {
			if (mod === 'ctrl') ctrl = true
			else if (mod === 'alt') alt = true
			else if (mod === 'shift') shift = true
			else meta = true
			continue
		}
		if (key !== null) {
			return null
		}
		const normalized = normalizeChordKeyToken(token)
		if (!normalized) {
			return null
		}
		key = normalized
	}

	if (!key) return null
	return {
		ctrl,
		alt,
		shift,
		meta,
		key,
		canonical: formatCanonicalChord(ctrl, alt, shift, meta, key),
	}
}

/**
 * Validates a hotkey spec for emptiness, supported trigger key, at least one
 * modifier, and optional conflict against another configured hotkey.
 */
export function validateHotkeyChord(
	spec: string,
	otherSpec?: string
): HotkeyValidationResult {
	const trimmed = spec.trim()
	if (trimmed.length === 0) {
		return { valid: false, error: 'empty' }
	}

	const tokens = trimmed
		.split('+')
		.map((s) => s.trim())
		.filter((s) => s.length > 0)

	if (tokens.length === 0) {
		return { valid: false, error: 'empty' }
	}

	let ctrl = false
	let alt = false
	let shift = false
	let meta = false
	let key: string | null = null

	for (const token of tokens) {
		const mod = classifyModifierToken(token.toLowerCase())
		if (mod) {
			if (mod === 'ctrl') ctrl = true
			else if (mod === 'alt') alt = true
			else if (mod === 'shift') shift = true
			else meta = true
			continue
		}
		if (key !== null) {
			return { valid: false, error: 'unsupported_key', token }
		}
		const normalized = normalizeChordKeyToken(token)
		if (!normalized) {
			return { valid: false, error: 'unsupported_key', token }
		}
		key = normalized
	}

	if (!key) {
		return { valid: false, error: 'missing_key' }
	}

	if (!ctrl && !alt && !shift && !meta) {
		return { valid: false, error: 'missing_modifier' }
	}

	const canonical = formatCanonicalChord(ctrl, alt, shift, meta, key)
	if (otherSpec) {
		const otherParsed = parseHotkeyChord(otherSpec)
		if (otherParsed && otherParsed.canonical === canonical) {
			return { valid: false, error: 'conflict' }
		}
	}

	return {
		valid: true,
		chord: { ctrl, alt, shift, meta, key, canonical },
		canonical,
	}
}

/**
 * Splits a hotkey string into displayable keycap tokens in canonical order
 * when valid, or trimmed non-empty raw tokens as fallback.
 */
export function splitHotkeyTokens(spec: string): string[] {
	const parsed = parseHotkeyChord(spec)
	const source = parsed ? parsed.canonical : spec
	return source
		.split('+')
		.map((s) => s.trim())
		.filter((s) => s.length > 0)
}

/**
 * Returns true when `event` matches the configured hotkey chord exactly.
 */
export function eventMatchesHotkeyChord(
	event: HotkeyKeyEventLike,
	spec: string
): boolean {
	const parsed = parseHotkeyChord(spec)
	if (!parsed) return false
	const key = normalizeHotkeyKeyName(event)
	if (!key || key !== parsed.key) return false
	return (
		Boolean(event.ctrlKey) === parsed.ctrl &&
		Boolean(event.altKey) === parsed.alt &&
		Boolean(event.shiftKey) === parsed.shift &&
		Boolean(event.metaKey) === parsed.meta
	)
}
