import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import {
	buildKeyTapEvents,
	buildShortcutComboEvents,
	chunkUtf8Text,
	computePointerGain,
	cycleStickyModifier,
	HID_USAGE,
	INITIAL_STICKY_MODIFIERS,
	TouchpadGestureEngine,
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

test('3+ fingers are strictly suppressed to avoid OS screenshot gesture conflicts', () => {
	const engine = new TouchpadGestureEngine()
	engine.pointerDown(1, 100, 100, 1000)
	engine.pointerDown(2, 140, 100, 1010)
	assert.deepEqual(engine.pointerDown(3, 180, 100, 1020), [])
	assert.deepEqual(engine.pointerMove(1, 100, 160, 1040), [])
	assert.deepEqual(engine.pointerUp(1, 100, 160, 1100), [])
	assert.deepEqual(engine.pointerUp(2, 140, 160, 1110), [])
	assert.deepEqual(engine.pointerUp(3, 180, 160, 1120), [])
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
