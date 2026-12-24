import assert from 'node:assert/strict'
import test from 'node:test'
import {
	applyMailProviderPreset,
	createOtpClipboardAutoClearController,
	DEFAULT_OTP_AUTO_CLEAR_SECONDS,
	detectMailProviderPreset,
	formatOtpCountdown,
	formatOtpReceivedTime,
	isCopyLatestOtpShortcut,
	MAIL_PROVIDER_PRESETS,
	normalizeOtpAutoClearSeconds,
	OTP_MAX_ITEMS,
	type OtpItem,
	pruneExpiredOtps,
	upsertOtpItem,
} from './otp.js'

function sampleOtp(id: string, expiresAt: number): OtpItem {
	return {
		id,
		accountId: 'acc-1',
		accountLabel: 'Work',
		senderEmail: 'noreply@github.com',
		service: 'GitHub',
		code: '482910',
		receivedAt: expiresAt - 600_000,
		expiresAt,
	}
}

test('pruneExpiredOtps drops expired items and keeps active ones', () => {
	const now = 1_000_000
	const kept = pruneExpiredOtps(
		[sampleOtp('expired', now), sampleOtp('active', now + 5000)],
		now
	)
	assert.deepEqual(
		kept.map((item) => item.id),
		['active']
	)
})

test('upsertOtpItem prepends newest, deduplicates by id, and caps length', () => {
	const now = 1_000
	let items: OtpItem[] = []
	for (let i = 0; i < OTP_MAX_ITEMS + 5; i++) {
		items = upsertOtpItem(items, sampleOtp(`id-${i}`, now + 60_000), now)
	}
	assert.equal(items.length, OTP_MAX_ITEMS)
	assert.equal(items[0]?.id, `id-${OTP_MAX_ITEMS + 4}`)

	items = upsertOtpItem(
		items,
		sampleOtp(`id-${OTP_MAX_ITEMS + 4}`, now + 70_000),
		now
	)
	assert.equal(items.length, OTP_MAX_ITEMS)
	assert.equal(items[0]?.expiresAt, now + 70_000)
})

test('formatOtpCountdown renders MM:SS and clamps at 00:00', () => {
	const now = 10_000
	assert.equal(formatOtpCountdown(now + 522_000, now), '08:42')
	assert.equal(formatOtpCountdown(now - 1000, now), '00:00')
})

test('formatOtpReceivedTime renders HH:MM:SS in local time and handles invalid input', () => {
	const sample = new Date(2026, 10, 26, 2, 4, 9).getTime()
	assert.equal(formatOtpReceivedTime(sample), '02:04:09')
	assert.equal(formatOtpReceivedTime(Number.NaN), '--:--:--')
})

test('MAIL_PROVIDER_PRESETS includes all expected IMAP providers', () => {
	const byId = new Map(MAIL_PROVIDER_PRESETS.map((p) => [p.id, p]))
	assert.deepEqual(byId.get('qq')?.imapHost, 'imap.qq.com')
	assert.deepEqual(byId.get('gmail')?.imapHost, 'imap.gmail.com')
	assert.deepEqual(byId.get('netease163')?.imapHost, 'imap.163.com')
	assert.deepEqual(byId.get('outlook')?.imapHost, 'outlook.office365.com')
	assert.deepEqual(byId.get('icloud')?.imapHost, 'imap.mail.me.com')
	for (const preset of MAIL_PROVIDER_PRESETS) {
		assert.equal(preset.imapPort, 993)
		assert.equal(preset.useTls, true)
	}
})

test('detectMailProviderPreset matches email domains and exact IMAP hosts case-insensitively', () => {
	assert.equal(detectMailProviderPreset('user@QQ.COM')?.id, 'qq')
	assert.equal(detectMailProviderPreset('me@foxmail.com')?.id, 'qq')
	assert.equal(detectMailProviderPreset('alice@googlemail.com')?.id, 'gmail')
	assert.equal(detectMailProviderPreset('bob@126.com')?.id, 'netease163')
	assert.equal(detectMailProviderPreset('carol@hotmail.com')?.id, 'outlook')
	assert.equal(detectMailProviderPreset('dave@ME.COM')?.id, 'icloud')
	assert.equal(detectMailProviderPreset('IMAP.GMAIL.COM')?.id, 'gmail')
	assert.equal(
		detectMailProviderPreset('  outlook.office365.com  ')?.id,
		'outlook'
	)
	assert.equal(detectMailProviderPreset('user@custom.org'), null)
	assert.equal(detectMailProviderPreset('imap.custom.org'), null)
	assert.equal(detectMailProviderPreset('user@'), null)
	assert.equal(detectMailProviderPreset(''), null)
})

test('applyMailProviderPreset fills empty label and preserves non-empty label', () => {
	const gmail =
		detectMailProviderPreset('gmail.com') ?? MAIL_PROVIDER_PRESETS[1]!
	const filled = applyMailProviderPreset(
		{ label: '   ', imapHost: '', imapPort: 143, useTls: false },
		gmail
	)
	assert.equal(filled.label, 'Gmail')
	assert.equal(filled.imapHost, 'imap.gmail.com')
	assert.equal(filled.imapPort, 993)
	assert.equal(filled.useTls, true)

	const preserved = applyMailProviderPreset(
		{
			label: 'Work Inbox',
			imapHost: 'imap.old.com',
			imapPort: 143,
			useTls: false,
		},
		gmail
	)
	assert.equal(preserved.label, 'Work Inbox')
	assert.equal(preserved.imapHost, 'imap.gmail.com')
	assert.equal(preserved.imapPort, 993)
	assert.equal(preserved.useTls, true)
})

test('normalizeOtpAutoClearSeconds keeps 0, accepts valid numbers, and falls back safely', () => {
	assert.equal(normalizeOtpAutoClearSeconds(0), 0)
	assert.equal(normalizeOtpAutoClearSeconds(15), 15)
	assert.equal(normalizeOtpAutoClearSeconds(30), 30)
	assert.equal(normalizeOtpAutoClearSeconds(120), 120)
	assert.equal(normalizeOtpAutoClearSeconds(600), 120)
	assert.equal(normalizeOtpAutoClearSeconds(0.4), 1)
	assert.equal(
		normalizeOtpAutoClearSeconds(-10),
		DEFAULT_OTP_AUTO_CLEAR_SECONDS
	)
	assert.equal(
		normalizeOtpAutoClearSeconds(Number.NaN),
		DEFAULT_OTP_AUTO_CLEAR_SECONDS
	)
	assert.equal(
		normalizeOtpAutoClearSeconds(Number.POSITIVE_INFINITY),
		DEFAULT_OTP_AUTO_CLEAR_SECONDS
	)
	assert.equal(
		normalizeOtpAutoClearSeconds('30'),
		DEFAULT_OTP_AUTO_CLEAR_SECONDS
	)
	assert.equal(
		normalizeOtpAutoClearSeconds(undefined),
		DEFAULT_OTP_AUTO_CLEAR_SECONDS
	)
})

test('isCopyLatestOtpShortcut matches Cmd+Shift+O on macOS and Ctrl+Shift+O elsewhere', () => {
	const base = {
		key: 'o',
		metaKey: false,
		ctrlKey: false,
		shiftKey: true,
		altKey: false,
	}
	assert.equal(isCopyLatestOtpShortcut({ ...base, metaKey: true }, true), true)
	assert.equal(
		isCopyLatestOtpShortcut({ ...base, key: 'O', metaKey: true }, true),
		true
	)
	assert.equal(isCopyLatestOtpShortcut({ ...base, ctrlKey: true }, true), false)
	assert.equal(isCopyLatestOtpShortcut({ ...base, ctrlKey: true }, false), true)
	assert.equal(
		isCopyLatestOtpShortcut({ ...base, metaKey: true }, false),
		false
	)
	assert.equal(
		isCopyLatestOtpShortcut({ ...base, metaKey: true, shiftKey: false }, true),
		false
	)
	assert.equal(
		isCopyLatestOtpShortcut({ ...base, metaKey: true, altKey: true }, true),
		false
	)
	assert.equal(
		isCopyLatestOtpShortcut({ ...base, key: 'k', metaKey: true }, true),
		false
	)
})

test('createOtpClipboardAutoClearController clears matching code safely', async () => {
	let scheduledCb: (() => void) | null = null
	let scheduledMs = 0
	const written: string[] = []
	const controller = createOtpClipboardAutoClearController({
		readText: async () => '482910',
		writeText: async (text) => {
			written.push(text)
		},
		setTimer: (cb, ms) => {
			scheduledCb = cb
			scheduledMs = ms
			return 1
		},
		clearTimer: () => {
			scheduledCb = null
		},
	})

	controller.schedule('482910', 30)
	assert.equal(scheduledMs, 30_000)
	assert.ok(scheduledCb)
	;(scheduledCb as () => void)()
	await new Promise((resolve) => setImmediate(resolve))
	assert.deepEqual(written, [''])
})

test('createOtpClipboardAutoClearController skips clearing when clipboard changed', async () => {
	let scheduledCb: (() => void) | null = null
	const written: string[] = []
	const controller = createOtpClipboardAutoClearController({
		readText: async () => 'unrelated secret text',
		writeText: async (text) => {
			written.push(text)
		},
		setTimer: (cb) => {
			scheduledCb = cb
			return 1
		},
		clearTimer: () => {
			scheduledCb = null
		},
	})

	controller.schedule('482910', 15)
	assert.ok(scheduledCb)
	;(scheduledCb as () => void)()
	await new Promise((resolve) => setImmediate(resolve))
	assert.deepEqual(written, [])
})

test('createOtpClipboardAutoClearController fails safe when readText throws', async () => {
	let scheduledCb: (() => void) | null = null
	const written: string[] = []
	const controller = createOtpClipboardAutoClearController({
		readText: async () => {
			throw new Error('Permission denied')
		},
		writeText: async (text) => {
			written.push(text)
		},
		setTimer: (cb) => {
			scheduledCb = cb
			return 1
		},
		clearTimer: () => {
			scheduledCb = null
		},
	})

	controller.schedule('482910', 15)
	assert.ok(scheduledCb)
	;(scheduledCb as () => void)()
	await new Promise((resolve) => setImmediate(resolve))
	assert.deepEqual(written, [])
})

test('createOtpClipboardAutoClearController cancels previous timer on re-schedule', async () => {
	let nextId = 1
	const timers = new Map<number, () => void>()
	const cleared: number[] = []
	let clipboardValue = '222222'
	const written: string[] = []
	const controller = createOtpClipboardAutoClearController({
		readText: async () => clipboardValue,
		writeText: async (text) => {
			written.push(text)
			clipboardValue = text
		},
		setTimer: (cb) => {
			const id = nextId++
			timers.set(id, cb)
			return id
		},
		clearTimer: (handle) => {
			const id = handle as number
			cleared.push(id)
			timers.delete(id)
		},
	})

	controller.schedule('111111', 30)
	const staleCb = timers.get(1)
	controller.schedule('222222', 60)

	assert.deepEqual(cleared, [1])
	assert.equal(timers.has(1), false)
	assert.equal(timers.has(2), true)

	// Even if a stale callback somehow fired, generation token blocks it.
	staleCb?.()
	await new Promise((resolve) => setImmediate(resolve))
	assert.deepEqual(written, [])

	timers.get(2)?.()
	await new Promise((resolve) => setImmediate(resolve))
	assert.deepEqual(written, [''])
})

test('createOtpClipboardAutoClearController no-ops when delaySeconds is 0', () => {
	let timerCount = 0
	const controller = createOtpClipboardAutoClearController({
		readText: async () => '482910',
		writeText: async () => {},
		setTimer: () => {
			timerCount += 1
			return timerCount
		},
		clearTimer: () => {},
	})

	controller.schedule('482910', 0)
	assert.equal(timerCount, 0)
})
