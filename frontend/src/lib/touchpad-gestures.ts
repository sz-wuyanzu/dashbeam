import type { KvmInputEvent } from '@/lib/kvm-mobile-api'
import type { KvmOs } from '@/lib/kvm-types'

export const KVM_MAX_TEXT_INPUT_BYTES = 1024

const utf8Encoder = new TextEncoder()

export function utf8ByteLength(text: string): number {
	return utf8Encoder.encode(text).length
}

/**
 * Splits a string into UTF-8 chunks bounded by `maxBytes` without splitting
 * surrogate pairs, for `KvmInputEvent::TextInput` (1024-byte protocol cap).
 */
export function chunkUtf8Text(
	text: string,
	maxBytes = KVM_MAX_TEXT_INPUT_BYTES
): string[] {
	if (!text) return []
	if (utf8ByteLength(text) <= maxBytes) return [text]
	const chunks: string[] = []
	let current = ''
	let currentBytes = 0
	for (const char of text) {
		const charBytes = utf8ByteLength(char)
		if (currentBytes + charBytes > maxBytes && current.length > 0) {
			chunks.push(current)
			current = char
			currentBytes = charBytes
		} else {
			current += char
			currentBytes += charBytes
		}
	}
	if (current.length > 0) {
		chunks.push(current)
	}
	return chunks
}

/** USB HID Usage Page 0x07 codes matching `src-tauri/src/kvm/keymap.rs`. */
export const HID_USAGE = {
	A: 0x04,
	C: 0x06,
	D: 0x07,
	F: 0x09,
	L: 0x0f,
	Q: 0x14,
	S: 0x16,
	V: 0x19,
	W: 0x1a,
	X: 0x1b,
	Z: 0x1d,
	DIGIT_4: 0x21,
	ENTER: 0x28,
	ESCAPE: 0x29,
	BACKSPACE: 0x2a,
	TAB: 0x2b,
	SPACE: 0x2c,
	F11: 0x44,
	HOME: 0x4a,
	PAGE_UP: 0x4b,
	DELETE: 0x4c,
	END: 0x4d,
	PAGE_DOWN: 0x4e,
	ARROW_RIGHT: 0x4f,
	ARROW_LEFT: 0x50,
	ARROW_DOWN: 0x51,
	ARROW_UP: 0x52,
	LCTRL: 0xe0,
	LSHIFT: 0xe1,
	LALT: 0xe2,
	LGUI: 0xe3,
} as const

export type StickyModifierKey = 'primary' | 'ctrl' | 'alt' | 'shift'
export type StickyModifierMode = 'off' | 'oneshot' | 'locked'
export type StickyModifierState = Record<StickyModifierKey, StickyModifierMode>

export const INITIAL_STICKY_MODIFIERS: StickyModifierState = {
	primary: 'off',
	ctrl: 'off',
	alt: 'off',
	shift: 'off',
}

export function cycleStickyModifier(
	current: StickyModifierMode
): StickyModifierMode {
	if (current === 'off') return 'oneshot'
	if (current === 'oneshot') return 'locked'
	return 'off'
}

export function resolveModifierHidUsage(
	key: StickyModifierKey,
	targetOs: KvmOs | null
): number {
	switch (key) {
		case 'primary':
			return targetOs === 'macos' ? HID_USAGE.LGUI : HID_USAGE.LCTRL
		case 'ctrl':
			return HID_USAGE.LCTRL
		case 'alt':
			return HID_USAGE.LALT
		case 'shift':
			return HID_USAGE.LSHIFT
	}
}

export function hasActiveModifiers(state: StickyModifierState): boolean {
	return (
		state.primary !== 'off' ||
		state.ctrl !== 'off' ||
		state.alt !== 'off' ||
		state.shift !== 'off'
	)
}

export function activeModifierHidUsages(
	state: StickyModifierState,
	targetOs: KvmOs | null
): number[] {
	const order: StickyModifierKey[] = ['primary', 'ctrl', 'alt', 'shift']
	const seen = new Set<number>()
	const result: number[] = []
	for (const key of order) {
		if (state[key] === 'off') continue
		const hid = resolveModifierHidUsage(key, targetOs)
		if (seen.has(hid)) continue
		seen.add(hid)
		result.push(hid)
	}
	return result
}

export function consumeOneShotModifiers(
	state: StickyModifierState
): StickyModifierState {
	return {
		primary: state.primary === 'oneshot' ? 'off' : state.primary,
		ctrl: state.ctrl === 'oneshot' ? 'off' : state.ctrl,
		alt: state.alt === 'oneshot' ? 'off' : state.alt,
		shift: state.shift === 'oneshot' ? 'off' : state.shift,
	}
}

export function buildKeyTapEvents(
	hidUsage: number,
	modifiers: StickyModifierState,
	targetOs: KvmOs | null
): { events: KvmInputEvent[]; nextModifiers: StickyModifierState } {
	const heldMods = activeModifierHidUsages(modifiers, targetOs).filter(
		(m) => m !== hidUsage
	)
	const events: KvmInputEvent[] = [
		...heldMods.map(
			(m): KvmInputEvent => ({
				kind: 'key',
				hid_usage: m,
				pressed: true,
				repeat: false,
			})
		),
		{ kind: 'key', hid_usage: hidUsage, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: hidUsage, pressed: false, repeat: false },
		...heldMods.reverse().map(
			(m): KvmInputEvent => ({
				kind: 'key',
				hid_usage: m,
				pressed: false,
				repeat: false,
			})
		),
	]
	return {
		events,
		nextModifiers: consumeOneShotModifiers(modifiers),
	}
}

export type TouchpadQuickShortcut =
	| 'copy'
	| 'paste'
	| 'cut'
	| 'undo'
	| 'selectAll'
	| 'appSwitch'

function buildKeyComboEvents(
	mods: readonly number[],
	key: number
): KvmInputEvent[] {
	const events: KvmInputEvent[] = [
		...mods.map(
			(m): KvmInputEvent => ({
				kind: 'key',
				hid_usage: m,
				pressed: true,
				repeat: false,
			})
		),
		{ kind: 'key', hid_usage: key, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: key, pressed: false, repeat: false },
		...[...mods].reverse().map(
			(m): KvmInputEvent => ({
				kind: 'key',
				hid_usage: m,
				pressed: false,
				repeat: false,
			})
		),
	]
	return events
}

export function buildShortcutComboEvents(
	targetOs: KvmOs | null,
	shortcut: TouchpadQuickShortcut
): KvmInputEvent[] {
	const primaryHid = targetOs === 'macos' ? HID_USAGE.LGUI : HID_USAGE.LCTRL
	let mod: number = primaryHid
	let key: number
	switch (shortcut) {
		case 'copy':
			key = HID_USAGE.C
			break
		case 'paste':
			key = HID_USAGE.V
			break
		case 'cut':
			key = HID_USAGE.X
			break
		case 'undo':
			key = HID_USAGE.Z
			break
		case 'selectAll':
			key = HID_USAGE.A
			break
		case 'appSwitch':
			mod = targetOs === 'macos' ? HID_USAGE.LGUI : HID_USAGE.LALT
			key = HID_USAGE.TAB
			break
	}
	return buildKeyComboEvents([mod], key)
}

/**
 * Builds modifier+wheel events for two-finger pinch-to-zoom.
 * `delta > 0` zooms in (scroll up); `delta < 0` zooms out (scroll down).
 */
export function buildPinchZoomEvents(
	delta: number,
	targetOs: KvmOs | null
): KvmInputEvent[] {
	if (!Number.isFinite(delta) || delta === 0) return []
	const mod = targetOs === 'macos' ? HID_USAGE.LGUI : HID_USAGE.LCTRL
	const sign = delta > 0 ? 1 : -1
	const dy =
		targetOs === 'macos'
			? sign * Math.min(6, Math.max(1, Math.round(Math.abs(delta) / 10)))
			: sign * Math.min(240, Math.max(60, Math.round(Math.abs(delta) * 4)))
	return [
		{ kind: 'key', hid_usage: mod, pressed: true, repeat: false },
		{ kind: 'wheel', dx: 0, dy, precise: false },
		{ kind: 'key', hid_usage: mod, pressed: false, repeat: false },
	]
}

export type TouchpadThreeFingerDirection = 'up' | 'down' | 'left' | 'right'

export type TouchpadThreeFingerAction =
	| 'missionControl'
	| 'appWindows'
	| 'spaceLeft'
	| 'spaceRight'

export function mapThreeFingerDirectionToAction(
	direction: TouchpadThreeFingerDirection
): TouchpadThreeFingerAction {
	switch (direction) {
		case 'up':
			return 'missionControl'
		case 'down':
			return 'appWindows'
		case 'left':
			return 'spaceLeft'
		case 'right':
			return 'spaceRight'
	}
}

/**
 * Builds OS-native shortcut events for a three-finger swipe gesture.
 * All emitted HID usages are verified present in `src-tauri/src/kvm/keymap.rs`.
 */
export function buildThreeFingerGestureEvents(
	direction: TouchpadThreeFingerDirection,
	targetOs: KvmOs | null
): KvmInputEvent[] {
	if (targetOs === 'macos') {
		switch (direction) {
			case 'up':
				return buildKeyComboEvents([HID_USAGE.LCTRL], HID_USAGE.ARROW_UP)
			case 'down':
				return buildKeyComboEvents([HID_USAGE.LCTRL], HID_USAGE.ARROW_DOWN)
			case 'left':
				return buildKeyComboEvents([HID_USAGE.LCTRL], HID_USAGE.ARROW_LEFT)
			case 'right':
				return buildKeyComboEvents([HID_USAGE.LCTRL], HID_USAGE.ARROW_RIGHT)
		}
	}
	switch (direction) {
		case 'up':
			return buildKeyComboEvents([HID_USAGE.LGUI], HID_USAGE.TAB)
		case 'down':
			return buildKeyComboEvents([HID_USAGE.LGUI], HID_USAGE.D)
		case 'left':
			return buildKeyComboEvents(
				[HID_USAGE.LCTRL, HID_USAGE.LGUI],
				HID_USAGE.ARROW_LEFT
			)
		case 'right':
			return buildKeyComboEvents(
				[HID_USAGE.LCTRL, HID_USAGE.LGUI],
				HID_USAGE.ARROW_RIGHT
			)
	}
}

export type TouchpadSystemKeyId =
	| 'esc'
	| 'tab'
	| 'space'
	| 'home'
	| 'end'
	| 'pageUp'
	| 'pageDown'
	| 'delete'
	| 'fullscreen'
	| 'search'
	| 'screenshot'
	| 'lock'

export interface TouchpadSystemKeyDef {
	id: TouchpadSystemKeyId
	category: 'nav' | 'playback' | 'system'
}

/**
 * Ordered descriptors for the collapsible quick system/navigation key strip.
 * Note: USB Consumer Page media keys (play/pause, volume, mute, next/prev) are
 * not mapped in `src-tauri/src/kvm/keymap.rs`, so only verified Page 0x07
 * usages are included here (`space` toggles play/pause in most players).
 */
export const TOUCHPAD_SYSTEM_KEYS: readonly TouchpadSystemKeyDef[] = [
	{ id: 'esc', category: 'nav' },
	{ id: 'tab', category: 'nav' },
	{ id: 'space', category: 'playback' },
	{ id: 'home', category: 'nav' },
	{ id: 'end', category: 'nav' },
	{ id: 'pageUp', category: 'nav' },
	{ id: 'pageDown', category: 'nav' },
	{ id: 'delete', category: 'nav' },
	{ id: 'fullscreen', category: 'system' },
	{ id: 'search', category: 'system' },
	{ id: 'screenshot', category: 'system' },
	{ id: 'lock', category: 'system' },
] as const

export function buildSystemKeyEvents(
	keyId: TouchpadSystemKeyId,
	targetOs: KvmOs | null
): KvmInputEvent[] {
	switch (keyId) {
		case 'esc':
			return buildKeyComboEvents([], HID_USAGE.ESCAPE)
		case 'tab':
			return buildKeyComboEvents([], HID_USAGE.TAB)
		case 'space':
			return buildKeyComboEvents([], HID_USAGE.SPACE)
		case 'home':
			return buildKeyComboEvents([], HID_USAGE.HOME)
		case 'end':
			return buildKeyComboEvents([], HID_USAGE.END)
		case 'pageUp':
			return buildKeyComboEvents([], HID_USAGE.PAGE_UP)
		case 'pageDown':
			return buildKeyComboEvents([], HID_USAGE.PAGE_DOWN)
		case 'delete':
			return buildKeyComboEvents([], HID_USAGE.DELETE)
		case 'fullscreen':
			return targetOs === 'macos'
				? buildKeyComboEvents([HID_USAGE.LCTRL, HID_USAGE.LGUI], HID_USAGE.F)
				: buildKeyComboEvents([], HID_USAGE.F11)
		case 'search':
			return targetOs === 'macos'
				? buildKeyComboEvents([HID_USAGE.LGUI], HID_USAGE.SPACE)
				: buildKeyComboEvents([], HID_USAGE.LGUI)
		case 'screenshot':
			return targetOs === 'macos'
				? buildKeyComboEvents(
						[HID_USAGE.LGUI, HID_USAGE.LSHIFT],
						HID_USAGE.DIGIT_4
					)
				: buildKeyComboEvents([HID_USAGE.LGUI, HID_USAGE.LSHIFT], HID_USAGE.S)
		case 'lock':
			return targetOs === 'macos'
				? buildKeyComboEvents([HID_USAGE.LCTRL, HID_USAGE.LGUI], HID_USAGE.Q)
				: buildKeyComboEvents([HID_USAGE.LGUI], HID_USAGE.L)
	}
}

export type TouchpadHapticKind =
	| 'tap'
	| 'rightClick'
	| 'drag'
	| 'gesture'
	| 'key'

export function getHapticPattern(kind: TouchpadHapticKind): number | number[] {
	switch (kind) {
		case 'tap':
			return 8
		case 'key':
			return 10
		case 'drag':
			return 14
		case 'rightClick':
			return [10, 20, 10]
		case 'gesture':
			return [12, 24, 18]
	}
}

/**
 * Fires subtle tactile feedback when supported by the host WebView/browser.
 * Never throws on iOS Safari, desktop WebViews, or non-browser environments.
 */
export function triggerTouchpadHaptic(
	kind: TouchpadHapticKind,
	enabled = true
): boolean {
	if (!enabled) return false
	if (typeof navigator === 'undefined') return false
	if (typeof navigator.vibrate !== 'function') return false
	try {
		return Boolean(navigator.vibrate(getHapticPattern(kind)))
	} catch {
		return false
	}
}

export type TouchpadGestureAction =
	| { kind: 'pinch'; delta: number }
	| {
			kind: 'three-finger-swipe'
			direction: TouchpadThreeFingerDirection
			action: TouchpadThreeFingerAction
	  }

export interface TouchpadGestureStep {
	events: KvmInputEvent[]
	gesture: TouchpadGestureAction | null
}

export interface TouchpadGestureConfig {
	sensitivity: number
	scrollSpeed: number
	naturalScroll: boolean
	targetOs: KvmOs | null
	pinchZoomEnabled: boolean
	threeFingerGesturesEnabled: boolean
}

export const DEFAULT_TOUCHPAD_GESTURE_CONFIG: TouchpadGestureConfig = {
	sensitivity: 1.2,
	scrollSpeed: 1.0,
	naturalScroll: true,
	targetOs: 'macos',
	pinchZoomEnabled: true,
	threeFingerGesturesEnabled: true,
}

interface TrackedPointer {
	id: number
	x: number
	y: number
	startX: number
	startY: number
	maxTravelPx: number
}

type GesturePhase =
	| 'idle'
	| 'one-candidate'
	| 'one-move'
	| 'one-drag'
	| 'two-candidate'
	| 'two-scroll'
	| 'two-pinch'
	| 'three-candidate'
	| 'suppressed'

const TAP_MAX_DURATION_MS = 230
const TAP_MAX_TRAVEL_PX = 10
const MOVE_START_THRESHOLD_PX = 5
const DOUBLE_TAP_WINDOW_MS = 280
const DOUBLE_TAP_RADIUS_PX = 30
const TWO_FINGER_TAP_MAX_DURATION_MS = 280
const TWO_FINGER_TAP_MAX_TRAVEL_PX = 16
const SCROLL_START_THRESHOLD_PX = 6
const PINCH_MIN_FINGER_TRAVEL_PX = 4
const PINCH_START_THRESHOLD_PX = 14
const PINCH_STEP_THRESHOLD_PX = 4
const THREE_FINGER_SWIPE_THRESHOLD_PX = 36

export function clampSensitivity(value: number): number {
	if (!Number.isFinite(value)) return 1.2
	return Math.round(Math.min(3.0, Math.max(0.5, value)) * 10) / 10
}

export function clampScrollSpeed(value: number): number {
	if (!Number.isFinite(value)) return 1.0
	return Math.round(Math.min(3.0, Math.max(0.5, value)) * 10) / 10
}

/**
 * Smooth pointer acceleration curve: preserves fine pixel control at low finger
 * velocity while allowing single-swipe traversal across large desktop monitors.
 */
export function computePointerGain(
	speedPxPerMs: number,
	sensitivity: number
): number {
	const base = clampSensitivity(sensitivity)
	const safeSpeed = Number.isFinite(speedPxPerMs)
		? Math.max(0, speedPxPerMs)
		: 0
	const accel = 0.85 + Math.min(1.55, safeSpeed * 1.15)
	return base * accel
}

export class TouchpadGestureEngine {
	private config: TouchpadGestureConfig
	private pointers = new Map<number, TrackedPointer>()
	private phase: GesturePhase = 'idle'
	private gestureStartedAtMs = 0
	private lastMoveAtMs = 0
	private lastTap: { atMs: number; x: number; y: number } | null = null
	private fracMoveX = 0
	private fracMoveY = 0
	private fracScrollX = 0
	private fracScrollY = 0
	private twoFingerAccumX = 0
	private twoFingerAccumY = 0
	private twoFingerLiftedCount = 0
	private twoFingerStartDist = 0
	private twoFingerLastEmittedDist = 0
	private threeFingerAccumX = 0
	private threeFingerAccumY = 0

	constructor(config: Partial<TouchpadGestureConfig> = {}) {
		this.config = {
			...DEFAULT_TOUCHPAD_GESTURE_CONFIG,
			...config,
			sensitivity: clampSensitivity(
				config.sensitivity ?? DEFAULT_TOUCHPAD_GESTURE_CONFIG.sensitivity
			),
			scrollSpeed: clampScrollSpeed(
				config.scrollSpeed ?? DEFAULT_TOUCHPAD_GESTURE_CONFIG.scrollSpeed
			),
		}
	}

	updateConfig(partial: Partial<TouchpadGestureConfig>): void {
		this.config = {
			...this.config,
			...partial,
			sensitivity: clampSensitivity(
				partial.sensitivity ?? this.config.sensitivity
			),
			scrollSpeed: clampScrollSpeed(
				partial.scrollSpeed ?? this.config.scrollSpeed
			),
		}
	}

	get isDragging(): boolean {
		return this.phase === 'one-drag'
	}

	pointerDown(
		id: number,
		x: number,
		y: number,
		nowMs: number
	): KvmInputEvent[] {
		const events: KvmInputEvent[] = []
		this.pointers.set(id, {
			id,
			x,
			y,
			startX: x,
			startY: y,
			maxTravelPx: 0,
		})

		const count = this.pointers.size
		if (count >= 4) {
			if (this.phase === 'one-drag') {
				events.push({ kind: 'mouse-button', button: 'left', pressed: false })
			}
			this.phase = 'suppressed'
			this.lastTap = null
			this.resetAccumulators()
			return events
		}

		if (count === 3) {
			if (this.phase === 'one-drag') {
				events.push({ kind: 'mouse-button', button: 'left', pressed: false })
			}
			this.lastTap = null
			this.resetAccumulators()
			if (!this.config.threeFingerGesturesEnabled) {
				this.phase = 'suppressed'
				return events
			}
			this.phase = 'three-candidate'
			this.gestureStartedAtMs = nowMs
			this.lastMoveAtMs = nowMs
			for (const p of this.pointers.values()) {
				p.startX = p.x
				p.startY = p.y
				p.maxTravelPx = 0
			}
			return events
		}

		if (count === 1) {
			this.resetAccumulators()
			this.gestureStartedAtMs = nowMs
			this.lastMoveAtMs = nowMs
			const canDoubleTapDrag =
				this.lastTap !== null &&
				nowMs - this.lastTap.atMs <= DOUBLE_TAP_WINDOW_MS &&
				Math.hypot(x - this.lastTap.x, y - this.lastTap.y) <=
					DOUBLE_TAP_RADIUS_PX
			if (canDoubleTapDrag) {
				this.lastTap = null
				this.phase = 'one-drag'
				events.push({ kind: 'mouse-button', button: 'left', pressed: true })
			} else {
				this.phase = 'one-candidate'
			}
			return events
		}

		// 2nd finger landed
		if (this.phase === 'one-drag') {
			events.push({ kind: 'mouse-button', button: 'left', pressed: false })
		}
		if (
			this.phase === 'one-move' &&
			this.maxTrackedTravel() > TWO_FINGER_TAP_MAX_TRAVEL_PX
		) {
			// Already actively moving with one finger -> suppress accidental scroll jump
			this.phase = 'suppressed'
			this.resetAccumulators()
			return events
		}

		this.phase = 'two-candidate'
		this.gestureStartedAtMs = nowMs
		this.lastMoveAtMs = nowMs
		this.resetAccumulators()
		for (const p of this.pointers.values()) {
			p.startX = p.x
			p.startY = p.y
			p.maxTravelPx = 0
		}
		const initialDist = this.twoFingerDistance()
		this.twoFingerStartDist = initialDist
		this.twoFingerLastEmittedDist = initialDist
		return events
	}

	/**
	 * Processes pointer movement and separates direct `KvmInputEvent`s from
	 * higher-level gesture actions (pinch-to-zoom, 3-finger swipe) so callers can
	 * display transient feedback HUDs and trigger haptics before dispatching.
	 */
	handlePointerMove(
		id: number,
		x: number,
		y: number,
		nowMs: number
	): TouchpadGestureStep {
		const ptr = this.pointers.get(id)
		if (!ptr) return { events: [], gesture: null }

		const rawDx = x - ptr.x
		const rawDy = y - ptr.y
		ptr.x = x
		ptr.y = y
		const travel = Math.hypot(x - ptr.startX, y - ptr.startY)
		if (travel > ptr.maxTravelPx) {
			ptr.maxTravelPx = travel
		}

		if (this.phase === 'suppressed' || this.phase === 'idle') {
			return { events: [], gesture: null }
		}

		const dtMs = Math.max(4, Math.min(80, nowMs - this.lastMoveAtMs))
		this.lastMoveAtMs = nowMs

		if (
			this.phase === 'one-candidate' ||
			this.phase === 'one-move' ||
			this.phase === 'one-drag'
		) {
			if (this.phase === 'one-candidate') {
				if (ptr.maxTravelPx < MOVE_START_THRESHOLD_PX) {
					return { events: [], gesture: null }
				}
				this.phase = 'one-move'
			}
			const dist = Math.hypot(rawDx, rawDy)
			if (dist === 0) return { events: [], gesture: null }
			const gain = computePointerGain(dist / dtMs, this.config.sensitivity)
			this.fracMoveX += rawDx * gain
			this.fracMoveY += rawDy * gain
			const dx = Math.trunc(this.fracMoveX)
			const dy = Math.trunc(this.fracMoveY)
			if (dx === 0 && dy === 0) return { events: [], gesture: null }
			this.fracMoveX -= dx
			this.fracMoveY -= dy
			return { events: [{ kind: 'pointer-delta', dx, dy }], gesture: null }
		}

		if (this.phase === 'three-candidate') {
			const count = Math.max(1, this.pointers.size)
			this.threeFingerAccumX += rawDx / count
			this.threeFingerAccumY += rawDy / count
			const dist = Math.hypot(this.threeFingerAccumX, this.threeFingerAccumY)
			if (dist < THREE_FINGER_SWIPE_THRESHOLD_PX) {
				return { events: [], gesture: null }
			}
			const direction: TouchpadThreeFingerDirection =
				Math.abs(this.threeFingerAccumX) >= Math.abs(this.threeFingerAccumY)
					? this.threeFingerAccumX < 0
						? 'left'
						: 'right'
					: this.threeFingerAccumY < 0
						? 'up'
						: 'down'
			const action = mapThreeFingerDirectionToAction(direction)
			// Fire once per 3-finger contact and suppress remaining motion until lift.
			this.phase = 'suppressed'
			this.resetAccumulators()
			return {
				events: [],
				gesture: { kind: 'three-finger-swipe', direction, action },
			}
		}

		if (this.phase === 'two-pinch') {
			if (this.pointers.size !== 2) return { events: [], gesture: null }
			const currDist = this.twoFingerDistance()
			const stepDelta = currDist - this.twoFingerLastEmittedDist
			if (Math.abs(stepDelta) < PINCH_STEP_THRESHOLD_PX) {
				return { events: [], gesture: null }
			}
			this.twoFingerLastEmittedDist = currDist
			return {
				events: [],
				gesture: { kind: 'pinch', delta: stepDelta },
			}
		}

		if (this.phase === 'two-candidate' || this.phase === 'two-scroll') {
			const count = Math.max(1, this.pointers.size)
			const avgDx = rawDx / count
			const avgDy = rawDy / count
			this.twoFingerAccumX += avgDx
			this.twoFingerAccumY += avgDy

			if (this.phase === 'two-candidate') {
				const centroidTravel = Math.hypot(
					this.twoFingerAccumX,
					this.twoFingerAccumY
				)
				if (this.config.pinchZoomEnabled && this.pointers.size === 2) {
					const currDist = this.twoFingerDistance()
					const distDelta = currDist - this.twoFingerStartDist
					if (
						this.minTrackedTravel() >= PINCH_MIN_FINGER_TRAVEL_PX &&
						Math.abs(distDelta) >= PINCH_START_THRESHOLD_PX &&
						Math.abs(distDelta) > centroidTravel * 1.15
					) {
						this.phase = 'two-pinch'
						this.twoFingerLastEmittedDist = currDist
						return {
							events: [],
							gesture: { kind: 'pinch', delta: distDelta },
						}
					}
				}

				if (centroidTravel < SCROLL_START_THRESHOLD_PX) {
					return { events: [], gesture: null }
				}
				this.phase = 'two-scroll'
			}

			const directionSign = this.config.naturalScroll ? 1 : -1
			const osScale = this.config.targetOs === 'windows' ? 4.5 : 1.0
			const factor = directionSign * this.config.scrollSpeed * osScale
			this.fracScrollX += avgDx * factor
			this.fracScrollY += avgDy * factor
			const sx = Math.trunc(this.fracScrollX)
			const sy = Math.trunc(this.fracScrollY)
			if (sx === 0 && sy === 0) return { events: [], gesture: null }
			this.fracScrollX -= sx
			this.fracScrollY -= sy
			return {
				events: [{ kind: 'wheel', dx: sx, dy: sy, precise: true }],
				gesture: null,
			}
		}

		return { events: [], gesture: null }
	}

	pointerMove(
		id: number,
		x: number,
		y: number,
		nowMs: number
	): KvmInputEvent[] {
		const step = this.handlePointerMove(id, x, y, nowMs)
		if (step.gesture?.kind === 'pinch') {
			return buildPinchZoomEvents(step.gesture.delta, this.config.targetOs)
		}
		if (step.gesture?.kind === 'three-finger-swipe') {
			return buildThreeFingerGestureEvents(
				step.gesture.direction,
				this.config.targetOs
			)
		}
		return step.events
	}

	pointerUp(id: number, x: number, y: number, nowMs: number): KvmInputEvent[] {
		const ptr = this.pointers.get(id)
		if (!ptr) return []
		ptr.x = x
		ptr.y = y
		const travel = Math.hypot(x - ptr.startX, y - ptr.startY)
		if (travel > ptr.maxTravelPx) {
			ptr.maxTravelPx = travel
		}
		const liftedTravel = ptr.maxTravelPx
		this.pointers.delete(id)

		const events: KvmInputEvent[] = []
		const remaining = this.pointers.size

		if (this.phase === 'one-drag') {
			events.push({ kind: 'mouse-button', button: 'left', pressed: false })
			if (remaining === 0) {
				this.phase = 'idle'
				this.resetAccumulators()
			} else {
				this.phase = 'suppressed'
			}
			return events
		}

		if (this.phase === 'one-candidate') {
			const elapsed = nowMs - this.gestureStartedAtMs
			if (elapsed <= TAP_MAX_DURATION_MS && liftedTravel < TAP_MAX_TRAVEL_PX) {
				this.lastTap = { atMs: nowMs, x, y }
				events.push(
					{ kind: 'mouse-button', button: 'left', pressed: true },
					{ kind: 'mouse-button', button: 'left', pressed: false }
				)
			}
			if (remaining === 0) {
				this.phase = 'idle'
				this.resetAccumulators()
			}
			return events
		}

		if (this.phase === 'two-candidate') {
			this.twoFingerLiftedCount += 1
			const elapsed = nowMs - this.gestureStartedAtMs
			if (liftedTravel >= TWO_FINGER_TAP_MAX_TRAVEL_PX) {
				this.phase = remaining === 0 ? 'idle' : 'suppressed'
				return events
			}
			if (remaining === 0) {
				if (
					this.twoFingerLiftedCount >= 2 &&
					elapsed <= TWO_FINGER_TAP_MAX_DURATION_MS
				) {
					this.lastTap = null
					events.push(
						{ kind: 'mouse-button', button: 'right', pressed: true },
						{ kind: 'mouse-button', button: 'right', pressed: false }
					)
				}
				this.phase = 'idle'
				this.resetAccumulators()
			}
			return events
		}

		if (
			this.phase === 'two-scroll' ||
			this.phase === 'two-pinch' ||
			this.phase === 'three-candidate' ||
			this.phase === 'one-move'
		) {
			if (remaining === 0) {
				this.phase = 'idle'
				this.resetAccumulators()
			} else {
				// Prevent cursor jumping or accidental secondary gestures when fingers lift
				this.phase = 'suppressed'
			}
			return events
		}

		if (remaining === 0) {
			this.phase = 'idle'
			this.resetAccumulators()
		}
		return events
	}

	cancelAll(): KvmInputEvent[] {
		const wasDragging = this.phase === 'one-drag'
		this.pointers.clear()
		this.phase = 'idle'
		this.lastTap = null
		this.resetAccumulators()
		if (wasDragging) {
			return [{ kind: 'mouse-button', button: 'left', pressed: false }]
		}
		return []
	}

	private twoFingerDistance(): number {
		if (this.pointers.size !== 2) return 0
		const [a, b] = this.pointers.values()
		return Math.hypot(a.x - b.x, a.y - b.y)
	}

	private maxTrackedTravel(): number {
		let max = 0
		for (const p of this.pointers.values()) {
			if (p.maxTravelPx > max) max = p.maxTravelPx
		}
		return max
	}

	private minTrackedTravel(): number {
		let min = Number.POSITIVE_INFINITY
		for (const p of this.pointers.values()) {
			if (p.maxTravelPx < min) min = p.maxTravelPx
		}
		return Number.isFinite(min) ? min : 0
	}

	private resetAccumulators(): void {
		this.fracMoveX = 0
		this.fracMoveY = 0
		this.fracScrollX = 0
		this.fracScrollY = 0
		this.twoFingerAccumX = 0
		this.twoFingerAccumY = 0
		this.twoFingerLiftedCount = 0
		this.twoFingerStartDist = 0
		this.twoFingerLastEmittedDist = 0
		this.threeFingerAccumX = 0
		this.threeFingerAccumY = 0
	}
}
