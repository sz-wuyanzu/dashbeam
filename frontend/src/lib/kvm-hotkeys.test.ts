import assert from 'node:assert/strict'
import test from 'node:test'
import {
	DEFAULT_PANIC_HOTKEY,
	DEFAULT_QUICK_SWITCH_HOTKEY,
	eventMatchesHotkeyChord,
	formatHotkeyChordFromEvent,
	KVM_MAX_IMAGE_CLIPBOARD_BYTES,
	KVM_MAX_IMAGE_CLIPBOARD_MB,
	normalizeHotkeyKeyName,
	parseHotkeyChord,
	splitHotkeyTokens,
	validateHotkeyChord,
} from './kvm-hotkeys.js'

test('default hotkeys parse and validate cleanly without conflict', () => {
	const quick = validateHotkeyChord(
		DEFAULT_QUICK_SWITCH_HOTKEY,
		DEFAULT_PANIC_HOTKEY
	)
	assert.deepEqual(quick, {
		valid: true,
		canonical: 'Ctrl+Alt+S',
		chord: {
			ctrl: true,
			alt: true,
			shift: false,
			meta: false,
			key: 'S',
			canonical: 'Ctrl+Alt+S',
		},
	})

	const panic = validateHotkeyChord(
		DEFAULT_PANIC_HOTKEY,
		DEFAULT_QUICK_SWITCH_HOTKEY
	)
	assert.deepEqual(panic, {
		valid: true,
		canonical: 'Ctrl+Alt+Shift+Esc',
		chord: {
			ctrl: true,
			alt: true,
			shift: true,
			meta: false,
			key: 'Esc',
			canonical: 'Ctrl+Alt+Shift+Esc',
		},
	})
})

test('image clipboard limit constant matches 4 MiB protocol limit', () => {
	assert.equal(KVM_MAX_IMAGE_CLIPBOARD_BYTES, 4 * 1024 * 1024)
	assert.equal(KVM_MAX_IMAGE_CLIPBOARD_MB, 4)
})

test('normalizeHotkeyKeyName handles macOS/Windows codes and rejects modifiers', () => {
	// macOS Option+S yields key='ß' while code='KeyS'
	assert.equal(normalizeHotkeyKeyName({ code: 'KeyS', key: 'ß' }), 'S')
	assert.equal(normalizeHotkeyKeyName({ code: 'KeyA', key: 'a' }), 'A')
	assert.equal(normalizeHotkeyKeyName({ code: 'Digit1', key: '1' }), '1')
	assert.equal(normalizeHotkeyKeyName({ code: 'Digit0', key: ')' }), '0')
	assert.equal(normalizeHotkeyKeyName({ code: 'Escape', key: 'Escape' }), 'Esc')
	assert.equal(normalizeHotkeyKeyName({ code: 'Enter', key: 'Enter' }), 'Enter')
	assert.equal(
		normalizeHotkeyKeyName({ code: 'NumpadEnter', key: 'Enter' }),
		'Enter'
	)
	assert.equal(normalizeHotkeyKeyName({ code: 'Space', key: ' ' }), 'Space')
	assert.equal(normalizeHotkeyKeyName({ code: 'Tab', key: 'Tab' }), 'Tab')
	assert.equal(
		normalizeHotkeyKeyName({ code: 'Backspace', key: 'Backspace' }),
		'Backspace'
	)
	assert.equal(
		normalizeHotkeyKeyName({ code: 'Delete', key: 'Delete' }),
		'Delete'
	)
	assert.equal(
		normalizeHotkeyKeyName({ code: 'ArrowLeft', key: 'ArrowLeft' }),
		'Left'
	)
	assert.equal(
		normalizeHotkeyKeyName({ code: 'ArrowRight', key: 'ArrowRight' }),
		'Right'
	)
	assert.equal(
		normalizeHotkeyKeyName({ code: 'ArrowUp', key: 'ArrowUp' }),
		'Up'
	)
	assert.equal(
		normalizeHotkeyKeyName({ code: 'ArrowDown', key: 'ArrowDown' }),
		'Down'
	)
	assert.equal(normalizeHotkeyKeyName({ code: 'F1', key: 'F1' }), 'F1')
	assert.equal(normalizeHotkeyKeyName({ code: 'F12', key: 'F12' }), 'F12')

	// Fallback when code is absent or empty
	assert.equal(normalizeHotkeyKeyName({ key: ' ' }), 'Space')
	assert.equal(normalizeHotkeyKeyName({ code: '', key: 'k' }), 'K')
	assert.equal(normalizeHotkeyKeyName({ key: 'Escape' }), 'Esc')
	assert.equal(normalizeHotkeyKeyName({ key: 'Return' }), 'Enter')
	assert.equal(normalizeHotkeyKeyName({ key: 'del' }), 'Delete')

	// Standalone modifiers rejected
	for (const mod of [
		{ code: 'ControlLeft', key: 'Control' },
		{ code: 'ControlRight', key: 'Control' },
		{ code: 'ShiftLeft', key: 'Shift' },
		{ code: 'AltLeft', key: 'Alt' },
		{ code: 'MetaLeft', key: 'Meta' },
		{ code: 'OSLeft', key: 'OS' },
		{ code: 'CapsLock', key: 'CapsLock' },
		{ code: 'Unidentified', key: 'Dead' },
	]) {
		assert.equal(normalizeHotkeyKeyName(mod), null)
	}

	// Unsupported keys rejected
	assert.equal(normalizeHotkeyKeyName({ code: 'Comma', key: ',' }), null)
	assert.equal(normalizeHotkeyKeyName({ code: 'F13', key: 'F13' }), null)
	assert.equal(normalizeHotkeyKeyName({ code: 'Numpad1', key: '1' }), null)
	assert.equal(normalizeHotkeyKeyName({ code: 'Backquote', key: '`' }), null)
})

test('formatHotkeyChordFromEvent produces canonical Ctrl+Alt+Shift+Meta+<Key> order', () => {
	assert.equal(
		formatHotkeyChordFromEvent({
			code: 'KeyS',
			key: 'ß',
			metaKey: true,
			shiftKey: true,
			altKey: true,
			ctrlKey: true,
		}),
		'Ctrl+Alt+Shift+Meta+S'
	)
	assert.equal(
		formatHotkeyChordFromEvent({
			code: 'Escape',
			key: 'Escape',
			ctrlKey: true,
			altKey: true,
			shiftKey: true,
		}),
		'Ctrl+Alt+Shift+Esc'
	)
	assert.equal(
		formatHotkeyChordFromEvent({
			code: 'ControlLeft',
			key: 'Control',
			ctrlKey: true,
		}),
		null
	)
	assert.equal(
		formatHotkeyChordFromEvent({
			code: 'Comma',
			key: ',',
			ctrlKey: true,
		}),
		null
	)
	assert.equal(
		formatHotkeyChordFromEvent({
			code: 'KeyS',
			key: 's',
		}),
		'S'
	)
})

test('parseHotkeyChord mirrors Rust modifier and key aliases', () => {
	assert.deepEqual(parseHotkeyChord(' control + opt + cmd + return '), {
		ctrl: true,
		alt: true,
		shift: false,
		meta: true,
		key: 'Enter',
		canonical: 'Ctrl+Alt+Meta+Enter',
	})
	assert.deepEqual(parseHotkeyChord('win+option+del'), {
		ctrl: false,
		alt: true,
		shift: false,
		meta: true,
		key: 'Delete',
		canonical: 'Alt+Meta+Delete',
	})
	assert.equal(
		parseHotkeyChord('super+shift+escape')?.canonical,
		'Shift+Meta+Esc'
	)
	assert.equal(parseHotkeyChord('Ctrl+Alt'), null)
	assert.equal(parseHotkeyChord('Ctrl+Comma'), null)
	assert.equal(parseHotkeyChord('Ctrl+A+B'), null)
})

test('validateHotkeyChord returns typed error codes for invalid and conflicting specs', () => {
	assert.deepEqual(validateHotkeyChord('   '), {
		valid: false,
		error: 'empty',
	})
	assert.deepEqual(validateHotkeyChord(' + '), {
		valid: false,
		error: 'empty',
	})
	assert.deepEqual(validateHotkeyChord('Ctrl+Alt'), {
		valid: false,
		error: 'missing_key',
	})
	assert.deepEqual(validateHotkeyChord('S'), {
		valid: false,
		error: 'missing_modifier',
	})
	assert.deepEqual(validateHotkeyChord('Ctrl+Comma'), {
		valid: false,
		error: 'unsupported_key',
		token: 'Comma',
	})
	assert.deepEqual(validateHotkeyChord('Ctrl+A+B'), {
		valid: false,
		error: 'unsupported_key',
		token: 'B',
	})
	assert.deepEqual(validateHotkeyChord('control+option+s', 'Ctrl+Alt+S'), {
		valid: false,
		error: 'conflict',
	})
	assert.deepEqual(validateHotkeyChord('Cmd+Shift+Escape', 'Meta+Shift+Esc'), {
		valid: false,
		error: 'conflict',
	})
})

test('eventMatchesHotkeyChord and splitHotkeyTokens enforce exact modifiers', () => {
	assert.equal(
		eventMatchesHotkeyChord(
			{ code: 'KeyS', key: 'ß', ctrlKey: true, altKey: true },
			'Ctrl+Alt+S'
		),
		true
	)
	assert.equal(
		eventMatchesHotkeyChord(
			{ code: 'KeyS', key: 's', ctrlKey: true, altKey: true, shiftKey: true },
			'Ctrl+Alt+S'
		),
		false
	)
	assert.deepEqual(splitHotkeyTokens('control+option+shift+escape'), [
		'Ctrl',
		'Alt',
		'Shift',
		'Esc',
	])
})
