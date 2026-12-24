/**
 * Reading side of the transfer history the Rust shell records. Rows store raw
 * facts, never localized strings — this module decides what a row says and
 * leaves the wording to the caller's `t()`, so rows re-localize.
 */

export type TransferHistoryDirection = 'send' | 'receive'

export type TransferHistoryStatus =
	| 'inProgress'
	| 'completed'
	| 'failed'
	| 'cancelled'
	| 'interrupted'

export type TransferHistoryPathType = 'file' | 'directory'

/** Statuses a user can pick in the filter row, plus the unfiltered default. */
export type TransferStatusFilter = 'all' | TransferHistoryStatus

export const TRANSFER_STATUS_FILTERS: TransferStatusFilter[] = [
	'all',
	'completed',
	'failed',
	'cancelled',
	'interrupted',
]

export const TRANSFER_DIRECTION_FILTERS = ['all', 'send', 'receive'] as const
export type TransferDirectionFilter =
	(typeof TRANSFER_DIRECTION_FILTERS)[number]

export interface TransferHistoryFilterOptions {
	status: TransferStatusFilter
	direction: TransferDirectionFilter
	query: string
}

export type TransferHistoryDateGroupKind =
	| 'today'
	| 'yesterday'
	| 'thisWeek'
	| 'earlier'
	| 'month'

export interface TransferHistoryDateGroup {
	key: string
	kind: TransferHistoryDateGroupKind
	label?: string
	records: TransferRecord[]
}

export interface TransferHistoryPeer {
	endpointId: string
	displayName?: string
	deviceType?: string
}

export interface TransferRecord {
	id: string
	direction: TransferHistoryDirection
	status: TransferHistoryStatus
	startedAt: number
	endedAt?: number
	/** Engine-measured time on the wire, excluding setup and disk export. */
	durationMs?: number
	/** Receiver only: time spent writing the files out to disk. */
	exportMs?: number
	/** User payload only — protocol metadata is already excluded. */
	payloadBytes: number
	bytesTransferred: number
	avgSpeedBps?: number
	itemCount: number
	pathType?: TransferHistoryPathType
	rootName: string
	fileNames: string[]
	fileNamesTruncated: boolean
	blobHash?: string
	peer?: TransferHistoryPeer
	peerCount: number
	savePath?: string
	/** Android only: the SAF tree to reopen; `savePath` only reads well. */
	saveUri?: string
	conflictCount: number
	resumableStorePath?: string
	error?: string
}

/** Shape of a paired device as `list_paired_devices` returns it. */
interface KnownDevice {
	endpoint_id: string
	display_name: string
}

/**
 * Sent and received transfers share one chronological list — direction is a
 * property of each row, shown by its arrow, not a way to split the history.
 */
export function filterTransferHistory(
	records: TransferRecord[],
	status: TransferStatusFilter
): TransferRecord[] {
	return records.filter(
		(record) => status === 'all' || record.status === status
	)
}

/**
 * Filters history records by status, direction, and a case-insensitive trimmed
 * search query matching item names, resolved peer label, endpoint ID, or error.
 */
export function filterHistoryRecords(
	records: TransferRecord[],
	{ status, direction, query }: TransferHistoryFilterOptions,
	pairedDevices: KnownDevice[] = []
): TransferRecord[] {
	const normalizedQuery = query.trim().toLowerCase()

	return records.filter((record) => {
		if (status !== 'all' && record.status !== status) {
			return false
		}
		if (direction !== 'all' && record.direction !== direction) {
			return false
		}
		if (!normalizedQuery) {
			return true
		}

		if (record.rootName.toLowerCase().includes(normalizedQuery)) {
			return true
		}
		if (
			record.fileNames.some((name) =>
				name.toLowerCase().includes(normalizedQuery)
			)
		) {
			return true
		}
		const peerLabel = resolvePeerLabel(record, pairedDevices)
		if (peerLabel?.toLowerCase().includes(normalizedQuery)) {
			return true
		}
		if (record.peer?.endpointId.toLowerCase().includes(normalizedQuery)) {
			return true
		}
		if (record.error?.toLowerCase().includes(normalizedQuery)) {
			return true
		}
		return false
	})
}

const DATE_GROUP_ORDER: Record<TransferHistoryDateGroupKind, number> = {
	today: 0,
	yesterday: 1,
	thisWeek: 2,
	month: 3,
	earlier: 4,
}

/**
 * Groups transfer records into ordered local-calendar date buckets while
 * preserving the input order within each bucket. `thisWeek` covers the 5 local
 * calendar days preceding yesterday (a rolling 7-day window including today),
 * avoiding locale-specific week-start ambiguity. Older records fall into
 * descending calendar-month buckets.
 */
export function groupTransferHistoryByDate(
	records: TransferRecord[],
	nowMs: number = Date.now()
): TransferHistoryDateGroup[] {
	if (records.length === 0) {
		return []
	}

	const now = new Date(nowMs)
	const startOfToday = new Date(
		now.getFullYear(),
		now.getMonth(),
		now.getDate()
	).getTime()
	const startOfYesterday = new Date(
		now.getFullYear(),
		now.getMonth(),
		now.getDate() - 1
	).getTime()
	const startOfThisWeek = new Date(
		now.getFullYear(),
		now.getMonth(),
		now.getDate() - 6
	).getTime()

	const buckets = new Map<string, TransferHistoryDateGroup>()

	for (const record of records) {
		let key: string
		let kind: TransferHistoryDateGroupKind
		let label: string | undefined

		if (!Number.isFinite(record.startedAt)) {
			key = 'earlier'
			kind = 'earlier'
		} else {
			const started = new Date(record.startedAt)
			const recordDayStart = new Date(
				started.getFullYear(),
				started.getMonth(),
				started.getDate()
			).getTime()

			if (recordDayStart >= startOfToday) {
				key = 'today'
				kind = 'today'
			} else if (recordDayStart >= startOfYesterday) {
				key = 'yesterday'
				kind = 'yesterday'
			} else if (recordDayStart >= startOfThisWeek) {
				key = 'thisWeek'
				kind = 'thisWeek'
			} else {
				const year = started.getFullYear()
				const month = String(started.getMonth() + 1).padStart(2, '0')
				key = `month-${year}-${month}`
				kind = 'month'
				label = `${year}-${month}`
			}
		}

		const existing = buckets.get(key)
		if (existing) {
			existing.records.push(record)
		} else {
			buckets.set(key, {
				key,
				kind,
				...(label ? { label } : {}),
				records: [record],
			})
		}
	}

	return Array.from(buckets.values()).sort((a, b) => {
		const orderDiff = DATE_GROUP_ORDER[a.kind] - DATE_GROUP_ORDER[b.kind]
		if (orderDiff !== 0) {
			return orderDiff
		}
		if (a.kind === 'month' && b.kind === 'month') {
			return b.key.localeCompare(a.key)
		}
		return 0
	})
}

/**
 * Whether a transfer ended unsuccessfully and can surface a retry/resend entry
 * point. Transfer records do not persist original send source paths, so callers
 * route the user back to the transfer screen to re-select items.
 */
export function canRetryTransfer(record: TransferRecord): boolean {
	return (
		record.status === 'failed' ||
		record.status === 'cancelled' ||
		record.status === 'interrupted'
	)
}

/**
 * The device name to show for a row, or null when none is known. The current
 * paired-device name wins so a rename updates past rows; the transfer-time
 * snapshot covers devices since forgotten.
 */
export function resolvePeerLabel(
	record: TransferRecord,
	pairedDevices: KnownDevice[]
): string | null {
	const peer = record.peer
	if (!peer) {
		return null
	}

	const current = pairedDevices.find(
		(device) =>
			device.endpoint_id.toLowerCase() === peer.endpointId.toLowerCase()
	)

	return current?.display_name ?? peer.displayName ?? null
}

export type TransferItemSummary =
	| { kind: 'named'; name: string }
	| { kind: 'counted'; count: number }
	| { kind: 'unknown' }

/**
 * What a row should call the thing that moved. `counted` and `unknown` go to
 * the caller's `t()` — an interrupted transfer often dies before file names land.
 */
export function summarizeTransferItems(
	record: TransferRecord
): TransferItemSummary {
	if (record.itemCount === 1 && record.rootName) {
		return { kind: 'named', name: record.rootName }
	}
	if (record.itemCount > 1) {
		return { kind: 'counted', count: record.itemCount }
	}
	return record.rootName
		? { kind: 'named', name: record.rootName }
		: { kind: 'unknown' }
}

/**
 * Engine wire time, or null when the transfer never got far enough to measure —
 * null rather than a string so the caller can localize "not recorded".
 */
export function formatTransferDuration(ms: number | undefined): string | null {
	if (!ms || !Number.isFinite(ms) || ms <= 0) {
		return null
	}
	if (ms < 1000) {
		return `${ms}ms`
	}
	if (ms < 60_000) {
		return `${(ms / 1000).toFixed(1)}s`
	}
	const minutes = Math.floor(ms / 60_000)
	const seconds = ((ms % 60_000) / 1000).toFixed(1)
	return `${minutes}m ${seconds}s`
}

/** Average throughput, or null when it was never measured. */
export function formatTransferSpeed(
	bytesPerSecond: number | undefined
): string | null {
	if (
		!bytesPerSecond ||
		!Number.isFinite(bytesPerSecond) ||
		bytesPerSecond <= 0
	) {
		return null
	}
	const mbps = bytesPerSecond / (1024 * 1024)
	if (mbps >= 1) {
		return `${mbps.toFixed(2)} MB/s`
	}
	return `${(bytesPerSecond / 1024).toFixed(2)} KB/s`
}
