import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import {
	buildKeyTapEvents,
	buildPinchZoomEvents,
	buildShortcutComboEvents,
	buildSystemKeyEvents,
	buildThreeFingerGestureEvents,
	chunkUtf8Text,
	computePointerGain,
	cycleStickyModifier,
	getHapticPattern,
	HID_USAGE,
	INITIAL_STICKY_MODIFIERS,
	TOUCHPAD_SYSTEM_KEYS,
	TouchpadGestureEngine,
	triggerTouchpadHaptic,
	utf8ByteLength,
} from './touchpad-gestures.js'

test('1-finger tap emits left click on short stationary tap', () => {
	const engine = new TouchpadGestureEngine()
	assert.deepEqual(engine.pointerDown(1, 100, 100, 1000), [])
	assert.deepEqual(engine.pointerMove(1, 102, 101, 1040), [])
	assert.deepEqual(engine.pointerUp(1, 102, 101, 1120), [
		{ kind: 'mouse-button', button: 'left', pressed: true },
		{ kind: 'mouse-button', button: 'left', pressed: false },
	])
})

test('1-finger move emits scaled pointer-delta after start threshold', () => {
	const engine = new TouchpadGestureEngine({ sensitivity: 1.5 })
	assert.deepEqual(engine.pointerDown(1, 50, 50, 1000), [])
	const events = engine.pointerMove(1, 70, 55, 1016)
	assert.equal(events.length, 1)
	assert.equal(events[0].kind, 'pointer-delta')
	if (events[0].kind === 'pointer-delta') {
		assert.ok(events[0].dx > 20)
		assert.ok(events[0].dy > 0)
	}
	assert.deepEqual(engine.pointerUp(1, 70, 55, 1100), [])
})

test('double-tap-and-drag holds left mouse button until release or cancel', () => {
	const engine = new TouchpadGestureEngine()
	engine.pointerDown(1, 100, 100, 1000)
	const tapEvents = engine.pointerUp(1, 100, 100, 1080)
	assert.equal(tapEvents.length, 2)

	const dragStart = engine.pointerDown(2, 104, 102, 1200)
	assert.deepEqual(dragStart, [
		{ kind: 'mouse-button', button: 'left', pressed: true },
	])
	assert.equal(engine.isDragging, true)

	const dragMove = engine.pointerMove(2, 124, 112, 1230)
	assert.equal(dragMove.length, 1)
	assert.equal(dragMove[0].kind, 'pointer-delta')

	const dragEnd = engine.pointerUp(2, 124, 112, 1400)
	assert.deepEqual(dragEnd, [
		{ kind: 'mouse-button', button: 'left', pressed: false },
	])
	assert.equal(engine.isDragging, false)

	// Verify cancelAll releases drag cleanly
	engine.pointerDown(3, 50, 50, 2000)
	engine.pointerUp(3, 50, 50, 2050)
	engine.pointerDown(4, 52, 52, 2120)
	assert.deepEqual(engine.cancelAll(), [
		{ kind: 'mouse-button', button: 'left', pressed: false },
	])
	assert.equal(engine.isDragging, false)
})

test('2-finger tap emits right click and suppresses left click', () => {
	const engine = new TouchpadGestureEngine()
	assert.deepEqual(engine.pointerDown(1, 100, 100, 1000), [])
	assert.deepEqual(engine.pointerDown(2, 140, 102, 1020), [])
	assert.deepEqual(engine.pointerUp(1, 101, 101, 1110), [])
	assert.deepEqual(engine.pointerUp(2, 141, 103, 1130), [
		{ kind: 'mouse-button', button: 'right', pressed: true },
		{ kind: 'mouse-button', button: 'right', pressed: false },
	])
})

test('2-finger scroll respects natural vs traditional direction and OS scale', () => {
	const macNatural = new TouchpadGestureEngine({
		targetOs: 'macos',
		naturalScroll: true,
		scrollSpeed: 1.0,
	})
	macNatural.pointerDown(1, 100, 100, 1000)
	macNatural.pointerDown(2, 140, 100, 1010)
	const macEvents = macNatural.pointerMove(1, 100, 130, 1030)
	assert.deepEqual(macEvents, [{ kind: 'wheel', dx: 0, dy: 15, precise: true }])

	const winTraditional = new TouchpadGestureEngine({
		targetOs: 'windows',
		naturalScroll: false,
		scrollSpeed: 1.0,
	})
	winTraditional.pointerDown(1, 100, 100, 1000)
	winTraditional.pointerDown(2, 140, 100, 1010)
	const winEvents = winTraditional.pointerMove(1, 100, 130, 1030)
	assert.deepEqual(winEvents, [
		{ kind: 'wheel', dx: 0, dy: -67, precise: true },
	])
})

test('3+ fingers are suppressed when disabled and 4+ fingers are always suppressed', () => {
	const disabledEngine = new TouchpadGestureEngine({
		threeFingerGesturesEnabled: false,
	})
	disabledEngine.pointerDown(1, 100, 100, 1000)
	disabledEngine.pointerDown(2, 140, 100, 1010)
	assert.deepEqual(disabledEngine.pointerDown(3, 180, 100, 1020), [])
	assert.deepEqual(disabledEngine.pointerMove(1, 100, 160, 1040), [])
	assert.deepEqual(disabledEngine.pointerUp(1, 100, 160, 1100), [])
	assert.deepEqual(disabledEngine.pointerUp(2, 140, 160, 1110), [])
	assert.deepEqual(disabledEngine.pointerUp(3, 180, 160, 1120), [])

	const enabledEngine = new TouchpadGestureEngine({
		threeFingerGesturesEnabled: true,
	})
	enabledEngine.pointerDown(1, 100, 100, 1000)
	enabledEngine.pointerDown(2, 140, 100, 1010)
	enabledEngine.pointerDown(3, 180, 100, 1020)
	assert.deepEqual(enabledEngine.pointerDown(4, 220, 100, 1030), [])
	assert.deepEqual(enabledEngine.handlePointerMove(1, 100, 200, 1050), {
		events: [],
		gesture: null,
	})
	assert.deepEqual(enabledEngine.pointerUp(1, 100, 200, 1100), [])
	assert.deepEqual(enabledEngine.pointerUp(2, 140, 200, 1110), [])
	assert.deepEqual(enabledEngine.pointerUp(3, 180, 200, 1120), [])
	assert.deepEqual(enabledEngine.pointerUp(4, 220, 200, 1130), [])
})

test('2-finger pinch distinguishes zoom in/out from parallel scroll', () => {
	// Spread apart (zoom in)
	const zoomInEngine = new TouchpadGestureEngine({ pinchZoomEnabled: true })
	zoomInEngine.pointerDown(1, 100, 100, 1000)
	zoomInEngine.pointerDown(2, 140, 100, 1010)
	const step1 = zoomInEngine.handlePointerMove(1, 90, 100, 1025)
	assert.equal(step1.gesture, null)
	assert.deepEqual(step1.events, [])
	const step2 = zoomInEngine.handlePointerMove(2, 150, 100, 1026)
	assert.deepEqual(step2.events, [])
	assert.equal(step2.gesture?.kind, 'pinch')
	if (step2.gesture?.kind === 'pinch') {
		assert.ok(step2.gesture.delta > 0)
	}
	// Further spread continues emitting pinch steps without falling back to scroll
	const step3 = zoomInEngine.handlePointerMove(2, 160, 100, 1040)
	assert.deepEqual(step3.events, [])
	assert.equal(step3.gesture?.kind, 'pinch')
	if (step3.gesture?.kind === 'pinch') {
		assert.equal(step3.gesture.delta, 10)
	}
	// Lifting one finger suppresses remaining finger until all lift
	assert.deepEqual(zoomInEngine.pointerUp(1, 90, 100, 1080), [])
	assert.deepEqual(zoomInEngine.handlePointerMove(2, 200, 100, 1090), {
		events: [],
		gesture: null,
	})
	assert.deepEqual(zoomInEngine.pointerUp(2, 200, 100, 1100), [])

	// Pinch inward (zoom out)
	const zoomOutEngine = new TouchpadGestureEngine({ pinchZoomEnabled: true })
	zoomOutEngine.pointerDown(1, 100, 100, 2000)
	zoomOutEngine.pointerDown(2, 200, 100, 2010)
	zoomOutEngine.handlePointerMove(1, 110, 100, 2025)
	const pinchOut = zoomOutEngine.handlePointerMove(2, 190, 100, 2026)
	assert.equal(pinchOut.gesture?.kind, 'pinch')
	if (pinchOut.gesture?.kind === 'pinch') {
		assert.ok(pinchOut.gesture.delta < 0)
	}

	// Parallel scroll emits wheel and NOT pinch
	const scrollEngine = new TouchpadGestureEngine({
		pinchZoomEnabled: true,
		targetOs: 'macos',
		naturalScroll: true,
		scrollSpeed: 1.0,
	})
	scrollEngine.pointerDown(1, 100, 100, 3000)
	scrollEngine.pointerDown(2, 140, 100, 3010)
	const parallelStep1 = scrollEngine.handlePointerMove(1, 100, 112, 3025)
	const parallelStep2 = scrollEngine.handlePointerMove(2, 140, 112, 3026)
	assert.equal(parallelStep1.gesture, null)
	assert.equal(parallelStep2.gesture, null)
	assert.deepEqual(parallelStep1.events, [
		{ kind: 'wheel', dx: 0, dy: 6, precise: true },
	])
	assert.deepEqual(parallelStep2.events, [
		{ kind: 'wheel', dx: 0, dy: 6, precise: true },
	])

	// Disabled pinchZoomEnabled suppresses pinch detection
	const pinchOffEngine = new TouchpadGestureEngine({ pinchZoomEnabled: false })
	pinchOffEngine.pointerDown(1, 100, 100, 4000)
	pinchOffEngine.pointerDown(2, 140, 100, 4010)
	pinchOffEngine.handlePointerMove(1, 90, 100, 4025)
	const offStep = pinchOffEngine.handlePointerMove(2, 150, 100, 4026)
	assert.equal(offStep.gesture, null)
})

test('3-finger swipe recognizes all 4 directions, fires once per contact, and resets on lift', () => {
	const cases = [
		{ dx: 0, dy: -120, direction: 'up', action: 'missionControl' },
		{ dx: 0, dy: 120, direction: 'down', action: 'appWindows' },
		{ dx: -120, dy: 0, direction: 'left', action: 'spaceLeft' },
		{ dx: 120, dy: 0, direction: 'right', action: 'spaceRight' },
	] as const

	const engine = new TouchpadGestureEngine({ threeFingerGesturesEnabled: true })
	let t = 1000
	for (const c of cases) {
		engine.pointerDown(1, 100, 100, t)
		engine.pointerDown(2, 140, 100, t + 5)
		engine.pointerDown(3, 180, 100, t + 10)

		const g1 = engine.handlePointerMove(1, 100 + c.dx, 100 + c.dy, t + 30)
		assert.deepEqual(g1.gesture, {
			kind: 'three-finger-swipe',
			direction: c.direction,
			action: c.action,
		})
		assert.deepEqual(g1.events, [])

		// Single-fire hysteresis: further movement before lift is suppressed
		const g2 = engine.handlePointerMove(
			2,
			140 + c.dx * 2,
			100 + c.dy * 2,
			t + 45
		)
		assert.deepEqual(g2, { events: [], gesture: null })

		// Partial lift stays suppressed until all 3 fingers lift
		assert.deepEqual(engine.pointerUp(1, 100 + c.dx, 100 + c.dy, t + 60), [])
		assert.deepEqual(
			engine.handlePointerMove(3, 180 + c.dx * 2, 100 + c.dy * 2, t + 70),
			{ events: [], gesture: null }
		)
		assert.deepEqual(engine.pointerUp(2, 140 + c.dx, 100 + c.dy, t + 80), [])
		assert.deepEqual(engine.pointerUp(3, 180 + c.dx, 100 + c.dy, t + 90), [])
		t += 500
	}

	// Early lift before threshold cancels without right-click
	engine.pointerDown(1, 100, 100, t)
	engine.pointerDown(2, 140, 100, t + 5)
	engine.pointerDown(3, 180, 100, t + 10)
	assert.deepEqual(engine.pointerUp(3, 180, 100, t + 50), [])
	assert.deepEqual(engine.pointerUp(2, 140, 100, t + 60), [])
	assert.deepEqual(engine.pointerUp(1, 100, 100, t + 70), [])
})

test('buildPinchZoomEvents emits clamped OS-specific modifier + wheel combos', () => {
	assert.deepEqual(buildPinchZoomEvents(0, 'macos'), [])
	assert.deepEqual(buildPinchZoomEvents(Number.NaN, 'windows'), [])

	const macIn = buildPinchZoomEvents(25, 'macos')
	assert.deepEqual(macIn, [
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: true, repeat: false },
		{ kind: 'wheel', dx: 0, dy: 3, precise: false },
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: false, repeat: false },
	])

	const macOutClamped = buildPinchZoomEvents(-999, 'macos')
	assert.deepEqual(macOutClamped[1], {
		kind: 'wheel',
		dx: 0,
		dy: -6,
		precise: false,
	})

	const winIn = buildPinchZoomEvents(30, 'windows')
	assert.deepEqual(winIn, [
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: true, repeat: false },
		{ kind: 'wheel', dx: 0, dy: 120, precise: false },
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: false, repeat: false },
	])

	const winOutClamped = buildPinchZoomEvents(-500, 'windows')
	assert.deepEqual(winOutClamped[1], {
		kind: 'wheel',
		dx: 0,
		dy: -240,
		precise: false,
	})
})

test('buildThreeFingerGestureEvents maps macOS and Windows OS shortcuts', () => {
	assert.deepEqual(buildThreeFingerGestureEvents('up', 'macos'), [
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: true, repeat: false },
		{
			kind: 'key',
			hid_usage: HID_USAGE.ARROW_UP,
			pressed: true,
			repeat: false,
		},
		{
			kind: 'key',
			hid_usage: HID_USAGE.ARROW_UP,
			pressed: false,
			repeat: false,
		},
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: false, repeat: false },
	])
	assert.deepEqual(buildThreeFingerGestureEvents('down', 'macos'), [
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: true, repeat: false },
		{
			kind: 'key',
			hid_usage: HID_USAGE.ARROW_DOWN,
			pressed: true,
			repeat: false,
		},
		{
			kind: 'key',
			hid_usage: HID_USAGE.ARROW_DOWN,
			pressed: false,
			repeat: false,
		},
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: false, repeat: false },
	])
	assert.deepEqual(buildThreeFingerGestureEvents('left', 'macos')[1], {
		kind: 'key',
		hid_usage: HID_USAGE.ARROW_LEFT,
		pressed: true,
		repeat: false,
	})
	assert.deepEqual(buildThreeFingerGestureEvents('right', 'macos')[1], {
		kind: 'key',
		hid_usage: HID_USAGE.ARROW_RIGHT,
		pressed: true,
		repeat: false,
	})

	assert.deepEqual(buildThreeFingerGestureEvents('up', 'windows'), [
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.TAB, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.TAB, pressed: false, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: false, repeat: false },
	])
	assert.deepEqual(buildThreeFingerGestureEvents('down', 'windows'), [
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.D, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.D, pressed: false, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: false, repeat: false },
	])
	assert.deepEqual(buildThreeFingerGestureEvents('left', 'windows'), [
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: true, repeat: false },
		{
			kind: 'key',
			hid_usage: HID_USAGE.ARROW_LEFT,
			pressed: true,
			repeat: false,
		},
		{
			kind: 'key',
			hid_usage: HID_USAGE.ARROW_LEFT,
			pressed: false,
			repeat: false,
		},
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: false, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: false, repeat: false },
	])
	assert.deepEqual(buildThreeFingerGestureEvents('right', 'windows')[2], {
		kind: 'key',
		hid_usage: HID_USAGE.ARROW_RIGHT,
		pressed: true,
		repeat: false,
	})
})

test('TOUCHPAD_SYSTEM_KEYS emit balanced combos and use only verified keymap.rs HID usages', () => {
	const root = findRepoRoot()
	const keymapSrc = readFileSync(
		join(root, 'src-tauri/src/kvm/keymap.rs'),
		'utf8'
	)
	const mappedUsages = new Set<number>()
	for (const m of keymapSrc.matchAll(/^\s*\((0x[0-9a-fA-F]+),/gm)) {
		mappedUsages.add(Number.parseInt(m[1], 16))
	}
	for (const m of keymapSrc.matchAll(
		/pub const HID_\w+: u16 = (0x[0-9a-fA-F]+);/g
	)) {
		mappedUsages.add(Number.parseInt(m[1], 16))
	}

	const allUsagesUsed: number[] = []
	for (const os of ['macos', 'windows'] as const) {
		for (const def of TOUCHPAD_SYSTEM_KEYS) {
			const events = buildSystemKeyEvents(def.id, os)
			assert.ok(events.length >= 2)
			const pressed = events.filter((e) => e.kind === 'key' && e.pressed)
			const released = events.filter((e) => e.kind === 'key' && !e.pressed)
			assert.equal(pressed.length, released.length, `${def.id} on ${os}`)
			for (const ev of events) {
				if (ev.kind === 'key') allUsagesUsed.push(ev.hid_usage)
			}
		}
		for (const dir of ['up', 'down', 'left', 'right'] as const) {
			for (const ev of buildThreeFingerGestureEvents(dir, os)) {
				if (ev.kind === 'key') allUsagesUsed.push(ev.hid_usage)
			}
		}
		for (const ev of buildPinchZoomEvents(20, os)) {
			if (ev.kind === 'key') allUsagesUsed.push(ev.hid_usage)
		}
	}

	for (const usage of Object.values(HID_USAGE)) {
		assert.ok(
			mappedUsages.has(usage),
			`HID_USAGE 0x${usage.toString(16)} missing in keymap.rs`
		)
	}
	for (const usage of allUsagesUsed) {
		assert.ok(
			mappedUsages.has(usage),
			`Emitted HID usage 0x${usage.toString(16)} missing in keymap.rs`
		)
	}

	assert.deepEqual(buildSystemKeyEvents('fullscreen', 'windows'), [
		{ kind: 'key', hid_usage: HID_USAGE.F11, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.F11, pressed: false, repeat: false },
	])
	assert.deepEqual(buildSystemKeyEvents('lock', 'macos'), [
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.Q, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.Q, pressed: false, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: false, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LCTRL, pressed: false, repeat: false },
	])
	assert.deepEqual(buildSystemKeyEvents('lock', 'windows'), [
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.L, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.L, pressed: false, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: false, repeat: false },
	])
})

test('haptic helpers return expected patterns and fail safely when unavailable or throwing', () => {
	assert.equal(getHapticPattern('tap'), 8)
	assert.equal(getHapticPattern('key'), 10)
	assert.equal(getHapticPattern('drag'), 14)
	assert.deepEqual(getHapticPattern('rightClick'), [10, 20, 10])
	assert.deepEqual(getHapticPattern('gesture'), [12, 24, 18])

	// Disabled never calls vibrate
	const originalDesc = Object.getOwnPropertyDescriptor(globalThis, 'navigator')
	try {
		const calls: Array<number | number[]> = []
		Object.defineProperty(globalThis, 'navigator', {
			configurable: true,
			value: {
				vibrate: (pattern: number | number[]) => {
					calls.push(pattern)
					return true
				},
			},
		})
		assert.equal(triggerTouchpadHaptic('tap', false), false)
		assert.equal(calls.length, 0)
		assert.equal(triggerTouchpadHaptic('gesture', true), true)
		assert.deepEqual(calls, [[12, 24, 18]])

		// Throwing vibrate is swallowed safely
		Object.defineProperty(globalThis, 'navigator', {
			configurable: true,
			value: {
				vibrate: () => {
					throw new Error('blocked')
				},
			},
		})
		assert.equal(triggerTouchpadHaptic('tap', true), false)

		// Missing vibrate returns false
		Object.defineProperty(globalThis, 'navigator', {
			configurable: true,
			value: {},
		})
		assert.equal(triggerTouchpadHaptic('key', true), false)
	} finally {
		if (originalDesc) {
			Object.defineProperty(globalThis, 'navigator', originalDesc)
		} else {
			delete (globalThis as Record<string, unknown>).navigator
		}
	}
})

test('computePointerGain scales smoothly with velocity and clamps sensitivity', () => {
	const slow = computePointerGain(0.05, 1.0)
	const fast = computePointerGain(1.5, 1.0)
	assert.ok(fast > slow)
	assert.equal(computePointerGain(0, 99), computePointerGain(0, 3.0))
	assert.equal(computePointerGain(0, 0.1), computePointerGain(0, 0.5))
})

test('sticky modifiers wrap key taps, consume one-shot, and keep locked', () => {
	assert.equal(cycleStickyModifier('off'), 'oneshot')
	assert.equal(cycleStickyModifier('oneshot'), 'locked')
	assert.equal(cycleStickyModifier('locked'), 'off')

	const state = {
		...INITIAL_STICKY_MODIFIERS,
		primary: 'oneshot' as const,
		shift: 'locked' as const,
	}
	const { events, nextModifiers } = buildKeyTapEvents(
		HID_USAGE.TAB,
		state,
		'macos'
	)
	assert.deepEqual(events, [
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LSHIFT, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.TAB, pressed: true, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.TAB, pressed: false, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LSHIFT, pressed: false, repeat: false },
		{ kind: 'key', hid_usage: HID_USAGE.LGUI, pressed: false, repeat: false },
	])
	assert.equal(nextModifiers.primary, 'off')
	assert.equal(nextModifiers.shift, 'locked')
})

test('buildShortcutComboEvents uses Cmd on macOS and Ctrl/Alt on Windows', () => {
	const macCopy = buildShortcutComboEvents('macos', 'copy')
	assert.equal(
		macCopy[0].kind === 'key' && macCopy[0].hid_usage,
		HID_USAGE.LGUI
	)

	const winCopy = buildShortcutComboEvents('windows', 'copy')
	assert.equal(
		winCopy[0].kind === 'key' && winCopy[0].hid_usage,
		HID_USAGE.LCTRL
	)

	const winSwitch = buildShortcutComboEvents('windows', 'appSwitch')
	assert.equal(
		winSwitch[0].kind === 'key' && winSwitch[0].hid_usage,
		HID_USAGE.LALT
	)
})

test('chunkUtf8Text splits CJK and emoji safely within 1024 UTF-8 bytes without breaking surrogates', () => {
	const cjk = '你好世界'.repeat(150) // 1800 UTF-8 bytes
	const chunks = chunkUtf8Text(cjk)
	assert.ok(chunks.length >= 2)
	for (const chunk of chunks) {
		assert.ok(utf8ByteLength(chunk) <= 1024)
	}
	assert.equal(chunks.join(''), cjk)

	const emojis = '🚀'.repeat(300) // 1200 UTF-8 bytes, 2 code units each
	const emojiChunks = chunkUtf8Text(emojis)
	assert.ok(emojiChunks.length >= 2)
	for (const chunk of emojiChunks) {
		assert.ok(utf8ByteLength(chunk) <= 1024)
		// Valid UTF-16 code point boundaries round-trip losslessly
		assert.equal(Buffer.from(chunk, 'utf8').toString('utf8'), chunk)
	}
	assert.equal(emojiChunks.join(''), emojis)
})

function flattenLocaleLeaves(
	node: unknown,
	prefix: string,
	out: Map<string, string> = new Map()
): Map<string, string> {
	if (typeof node === 'string') {
		out.set(prefix, node)
		return out
	}
	if (node && typeof node === 'object' && !Array.isArray(node)) {
		for (const [k, v] of Object.entries(node as Record<string, unknown>)) {
			flattenLocaleLeaves(v, `${prefix}.${k}`, out)
		}
		return out
	}
	throw new Error(`Unexpected value at ${prefix}`)
}

function findRepoRoot(): string {
	let current = dirname(fileURLToPath(import.meta.url))
	while (true) {
		if (existsSync(join(current, 'package.json'))) return current
		const parent = dirname(current)
		if (parent === current) throw new Error('Repo root not found')
		current = parent
	}
}

test('touchpad & nav.touchpad i18n keys match 1-to-1 across en, zh-CN, and zh-TW', () => {
	const root = findRepoRoot()
	const locales = ['en', 'zh-CN', 'zh-TW'] as const
	const maps = new Map<string, Map<string, string>>()

	for (const locale of locales) {
		const raw = readFileSync(
			join(root, 'frontend/src/locales', locale, 'common.json'),
			'utf8'
		)
		const json = JSON.parse(raw) as Record<string, any>
		assert.equal(typeof json?.nav?.touchpad, 'string')
		assert.ok(json.nav.touchpad.trim().length > 0)
		assert.ok(json?.touchpad && typeof json.touchpad === 'object')
		maps.set(locale, flattenLocaleLeaves(json.touchpad, 'touchpad'))
	}

	const enMap = maps.get('en')!
	const enKeys = [...enMap.keys()].sort()
	for (const locale of locales.slice(1)) {
		const map = maps.get(locale)!
		assert.deepEqual([...map.keys()].sort(), enKeys)
		for (const key of enKeys) {
			const enPh = (enMap.get(key)!.match(/\{\{[^}]+\}\}/g) ?? []).sort()
			const locPh = (map.get(key)!.match(/\{\{[^}]+\}\}/g) ?? []).sort()
			assert.deepEqual(locPh, enPh, `${locale} placeholder mismatch at ${key}`)
		}
	}

	const source = readFileSync(
		join(root, 'frontend/src/routes/touchpad.tsx'),
		'utf8'
	)
	const usedKeys = new Set<string>()
	for (const m of source.matchAll(/common:(touchpad\.[a-zA-Z0-9_.]+)/g)) {
		usedKeys.add(m[1])
	}
	assert.deepEqual(
		[...usedKeys].filter((k) => !enMap.has(k)),
		[]
	)
	assert.deepEqual(
		enKeys.filter((k) => !usedKeys.has(k)),
		[]
	)
})
