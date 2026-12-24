import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import type { TransferRecord } from './transfer-history.js'
import {
	canRetryTransfer,
	filterHistoryRecords,
	filterTransferHistory,
	formatTransferDuration,
	formatTransferSpeed,
	groupTransferHistoryByDate,
	resolvePeerLabel,
	summarizeTransferItems,
} from './transfer-history.js'

function record(overrides: Partial<TransferRecord> = {}): TransferRecord {
	return {
		id: 'id-1',
		direction: 'send',
		status: 'completed',
		startedAt: 1_000,
		payloadBytes: 1_024,
		bytesTransferred: 1_024,
		itemCount: 1,
		rootName: 'report.pdf',
		fileNames: [],
		fileNamesTruncated: false,
		peerCount: 1,
		conflictCount: 0,
		...overrides,
	}
}

describe('filterTransferHistory', () => {
	it('keeps both directions in one list', () => {
		const sent = record({ id: 'sent', direction: 'send' })
		const received = record({ id: 'received', direction: 'receive' })

		const result = filterTransferHistory([sent, received], 'all')

		assert.deepEqual(
			result.map((r) => r.id),
			['sent', 'received']
		)
	})

	it('keeps only the requested status', () => {
		const done = record({ id: 'done', status: 'completed' })
		const broken = record({ id: 'broken', status: 'interrupted' })

		const result = filterTransferHistory([done, broken], 'interrupted')

		assert.deepEqual(
			result.map((r) => r.id),
			['broken']
		)
	})

	it('filters by status across both directions at once', () => {
		const records = [
			record({ id: 'a', direction: 'send', status: 'failed' }),
			record({ id: 'b', direction: 'receive', status: 'failed' }),
			record({ id: 'c', direction: 'send', status: 'completed' }),
		]

		const result = filterTransferHistory(records, 'failed')

		assert.deepEqual(
			result.map((r) => r.id),
			['a', 'b']
		)
	})

	it('passes every status through when no status is selected', () => {
		const records = [
			record({ id: 'a', status: 'completed' }),
			record({ id: 'b', status: 'failed' }),
			record({ id: 'c', status: 'cancelled' }),
		]

		const result = filterTransferHistory(records, 'all')

		assert.equal(result.length, 3)
	})
})

describe('resolvePeerLabel', () => {
	const paired = [{ endpoint_id: 'ABC123', display_name: 'Tony’s Laptop' }]

	it('prefers the current device name over the name stored at transfer time', () => {
		const row = record({
			peer: { endpointId: 'abc123', displayName: 'Old Name' },
		})

		assert.equal(resolvePeerLabel(row, paired), 'Tony’s Laptop')
	})

	it('falls back to the stored name once the device is forgotten', () => {
		const row = record({
			peer: { endpointId: 'deadbeef', displayName: 'Retired Phone' },
		})

		assert.equal(resolvePeerLabel(row, paired), 'Retired Phone')
	})

	it('returns null when the peer was never named', () => {
		const row = record({ peer: { endpointId: 'deadbeef' } })

		assert.equal(resolvePeerLabel(row, paired), null)
	})

	it('returns null for a broadcast share, which had no single peer', () => {
		const row = record({ peer: undefined, peerCount: 3 })

		assert.equal(resolvePeerLabel(row, paired), null)
	})
})

describe('summarizeTransferItems', () => {
	it('names a single file', () => {
		const summary = summarizeTransferItems(
			record({ itemCount: 1, pathType: 'file', rootName: 'report.pdf' })
		)

		assert.deepEqual(summary, { kind: 'named', name: 'report.pdf' })
	})

	it('names a single folder', () => {
		const summary = summarizeTransferItems(
			record({ itemCount: 1, pathType: 'directory', rootName: 'Photos' })
		)

		assert.deepEqual(summary, { kind: 'named', name: 'Photos' })
	})

	it('counts several items rather than naming one of them', () => {
		const summary = summarizeTransferItems(
			record({ itemCount: 4, rootName: '' })
		)

		assert.deepEqual(summary, { kind: 'counted', count: 4 })
	})

	it('reports nothing nameable for a transfer that died before it learned', () => {
		const summary = summarizeTransferItems(
			record({ itemCount: 0, rootName: '' })
		)

		assert.deepEqual(summary, { kind: 'unknown' })
	})
})

describe('formatTransferDuration', () => {
	it('reports sub-second transfers in milliseconds', () => {
		assert.equal(formatTransferDuration(420), '420ms')
	})

	it('reports seconds below a minute', () => {
		assert.equal(formatTransferDuration(2500), '2.5s')
	})

	it('reports minutes and seconds above a minute', () => {
		assert.equal(formatTransferDuration(95_000), '1m 35.0s')
	})

	it('has nothing to report without a measured duration', () => {
		assert.equal(formatTransferDuration(undefined), null)
		assert.equal(formatTransferDuration(0), null)
	})
})

describe('formatTransferSpeed', () => {
	it('reports megabytes per second for fast transfers', () => {
		assert.equal(formatTransferSpeed(5 * 1024 * 1024), '5.00 MB/s')
	})

	it('reports kilobytes per second for slow transfers', () => {
		assert.equal(formatTransferSpeed(2048), '2.00 KB/s')
	})

	it('has nothing to report without a measured speed', () => {
		assert.equal(formatTransferSpeed(undefined), null)
		assert.equal(formatTransferSpeed(0), null)
	})
})

describe('filterHistoryRecords', () => {
	const paired = [{ endpoint_id: 'EP-MAC-01', display_name: 'Studio Mac' }]

	const records = [
		record({
			id: 'send-pdf',
			direction: 'send',
			status: 'completed',
			rootName: 'Invoice_2026.pdf',
			fileNames: ['Invoice_2026.pdf'],
			peer: { endpointId: 'ep-mac-01', displayName: 'Old Mac' },
		}),
		record({
			id: 'recv-archive',
			direction: 'receive',
			status: 'failed',
			rootName: 'Photos',
			fileNames: ['beach.jpg', 'sunset_raw.dng'],
			peer: { endpointId: 'DEAD-BEEF-99', displayName: 'Pixel Phone' },
			error: 'Connection reset by peer',
		}),
		record({
			id: 'send-cancelled',
			direction: 'send',
			status: 'cancelled',
			rootName: 'deck.key',
			fileNames: [],
			peer: { endpointId: 'CAFE-BABE-01' },
		}),
	]

	it('returns all records when filters are default and query is blank', () => {
		const result = filterHistoryRecords(
			records,
			{ status: 'all', direction: 'all', query: '   ' },
			paired
		)

		assert.deepEqual(
			result.map((r) => r.id),
			['send-pdf', 'recv-archive', 'send-cancelled']
		)
	})

	it('filters by direction and status together', () => {
		const result = filterHistoryRecords(
			records,
			{ status: 'failed', direction: 'receive', query: '' },
			paired
		)

		assert.deepEqual(
			result.map((r) => r.id),
			['recv-archive']
		)
	})

	it('matches trimmed case-insensitive query against rootName and fileNames', () => {
		assert.deepEqual(
			filterHistoryRecords(
				records,
				{ status: 'all', direction: 'all', query: '  invoice_2026 ' },
				paired
			).map((r) => r.id),
			['send-pdf']
		)

		assert.deepEqual(
			filterHistoryRecords(
				records,
				{ status: 'all', direction: 'all', query: 'SUNSET_RAW' },
				paired
			).map((r) => r.id),
			['recv-archive']
		)
	})

	it('matches resolved peer label, endpointId, and error message', () => {
		// Current paired display_name overrides the transfer-time snapshot.
		assert.deepEqual(
			filterHistoryRecords(
				records,
				{ status: 'all', direction: 'all', query: 'studio mac' },
				paired
			).map((r) => r.id),
			['send-pdf']
		)

		assert.deepEqual(
			filterHistoryRecords(
				records,
				{ status: 'all', direction: 'all', query: 'cafe-babe' },
				paired
			).map((r) => r.id),
			['send-cancelled']
		)

		assert.deepEqual(
			filterHistoryRecords(
				records,
				{ status: 'all', direction: 'all', query: 'connection reset' },
				paired
			).map((r) => r.id),
			['recv-archive']
		)
	})

	it('returns empty array when no record matches all active criteria', () => {
		const result = filterHistoryRecords(
			records,
			{ status: 'completed', direction: 'receive', query: 'invoice' },
			paired
		)

		assert.deepEqual(result, [])
	})
})

describe('groupTransferHistoryByDate', () => {
	// Fixed local reference: Thursday, Dec 24, 2026 15:30:00 local time.
	const now = new Date(2026, 11, 24, 15, 30, 0).getTime()

	it('returns empty array for empty input', () => {
		assert.deepEqual(groupTransferHistoryByDate([], now), [])
	})

	it('buckets records into today, yesterday, thisWeek, and descending month groups', () => {
		const todayLate = record({
			id: 'today-late',
			startedAt: new Date(2026, 11, 24, 14, 0).getTime(),
		})
		const todayEarly = record({
			id: 'today-early',
			startedAt: new Date(2026, 11, 24, 0, 5).getTime(),
		})
		const yesterdayLate = record({
			id: 'yesterday-late',
			startedAt: new Date(2026, 11, 23, 23, 59).getTime(),
		})
		const threeDaysAgo = record({
			id: 'three-days-ago',
			startedAt: new Date(2026, 11, 21, 9, 0).getTime(),
		})
		const sixDaysAgo = record({
			id: 'six-days-ago',
			startedAt: new Date(2026, 11, 18, 0, 0).getTime(),
		})
		const earlierThisMonth = record({
			id: 'dec-10',
			startedAt: new Date(2026, 11, 10, 12, 0).getTime(),
		})
		const november = record({
			id: 'nov-15',
			startedAt: new Date(2026, 10, 15, 12, 0).getTime(),
		})
		const lastYear = record({
			id: 'dec-2025',
			startedAt: new Date(2025, 11, 31, 18, 0).getTime(),
		})

		const groups = groupTransferHistoryByDate(
			[
				todayLate,
				yesterdayLate,
				todayEarly,
				threeDaysAgo,
				sixDaysAgo,
				lastYear,
				earlierThisMonth,
				november,
			],
			now
		)

		assert.deepEqual(
			groups.map((g) => ({
				key: g.key,
				kind: g.kind,
				ids: g.records.map((r) => r.id),
			})),
			[
				{ key: 'today', kind: 'today', ids: ['today-late', 'today-early'] },
				{ key: 'yesterday', kind: 'yesterday', ids: ['yesterday-late'] },
				{
					key: 'thisWeek',
					kind: 'thisWeek',
					ids: ['three-days-ago', 'six-days-ago'],
				},
				{ key: 'month-2026-12', kind: 'month', ids: ['dec-10'] },
				{ key: 'month-2026-11', kind: 'month', ids: ['nov-15'] },
				{ key: 'month-2025-12', kind: 'month', ids: ['dec-2025'] },
			]
		)
	})

	it('preserves input order within each bucket', () => {
		const first = record({
			id: 'first',
			startedAt: new Date(2026, 11, 24, 8, 0).getTime(),
		})
		const second = record({
			id: 'second',
			startedAt: new Date(2026, 11, 24, 12, 0).getTime(),
		})
		const third = record({
			id: 'third',
			startedAt: new Date(2026, 11, 24, 10, 0).getTime(),
		})

		const groups = groupTransferHistoryByDate([first, second, third], now)

		assert.equal(groups.length, 1)
		assert.deepEqual(
			groups[0].records.map((r) => r.id),
			['first', 'second', 'third']
		)
	})

	it('places non-finite timestamps into earlier bucket', () => {
		const valid = record({
			id: 'valid',
			startedAt: new Date(2026, 11, 24, 10, 0).getTime(),
		})
		const invalid = record({ id: 'invalid', startedAt: Number.NaN })

		const groups = groupTransferHistoryByDate([invalid, valid], now)

		assert.deepEqual(
			groups.map((g) => ({
				key: g.key,
				kind: g.kind,
				ids: g.records.map((r) => r.id),
			})),
			[
				{ key: 'today', kind: 'today', ids: ['valid'] },
				{ key: 'earlier', kind: 'earlier', ids: ['invalid'] },
			]
		)
	})
})

describe('canRetryTransfer', () => {
	it('allows retry for failed, cancelled, and interrupted records', () => {
		assert.equal(canRetryTransfer(record({ status: 'failed' })), true)
		assert.equal(canRetryTransfer(record({ status: 'cancelled' })), true)
		assert.equal(canRetryTransfer(record({ status: 'interrupted' })), true)
	})

	it('disallows retry for completed and inProgress records', () => {
		assert.equal(canRetryTransfer(record({ status: 'completed' })), false)
		assert.equal(canRetryTransfer(record({ status: 'inProgress' })), false)
	})
})
