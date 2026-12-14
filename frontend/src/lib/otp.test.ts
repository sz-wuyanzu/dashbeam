import assert from 'node:assert/strict'
import test from 'node:test'
import {
	formatOtpCountdown,
	formatOtpReceivedTime,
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
