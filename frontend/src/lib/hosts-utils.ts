export const BLOCK_BEGIN = '# >>> DashBeam hosts >>>'
export const BLOCK_END = '# <<< DashBeam hosts <<<'

export interface HostsEntry {
	ip: string
	host: string
	note: string
	group: string
	enabled: boolean
	imported: boolean
}

export interface HostsDraftRow extends HostsEntry {
	id: string
}

export type EntryFieldErrorCode =
	| 'invalid_address'
	| 'reserved_hostname'
	| 'invalid_hostname'
	| 'duplicate_in_list'
	| 'defined_outside_block'

export interface RowValidation {
	ipError: 'invalid_address' | null
	hostError: Exclude<EntryFieldErrorCode, 'invalid_address'> | null
	duplicateEnabled?: boolean
}

export interface PreviewLine {
	key: string
	text: string
	disabled: boolean
}

export type BatchAddValidationResult =
	| {
			ok: true
			ip: string
			hosts: string[]
	  }
	| {
			ok: false
			code: EntryFieldErrorCode | 'empty_hosts' | 'duplicate_in_batch'
			value?: string
			duplicateEnabled?: boolean
	  }

const RESERVED_EXACT = new Set([
	'localhost',
	'localhost.localdomain',
	'localhost4',
	'localhost4.localdomain4',
	'localhost6',
	'localhost6.localdomain6',
	'broadcasthost',
	'ip6-localhost',
	'ip6-loopback',
	'ip6-localnet',
	'ip6-mcastprefix',
	'ip6-allnodes',
	'ip6-allrouters',
	'ip6-allhosts',
	'0.0.0.0',
])

const IPV4_PART = /^(?:0|[1-9]\d{0,2})$/
const HEX_GROUP = /^[0-9a-fA-F]{1,4}$/
const HOST_LABEL = /^[a-zA-Z0-9_-]{1,63}$/
const TLD_LABEL = /^[a-zA-Z]{2,63}$/

export function canonicalHost(host: string): string {
	return host.trim().toLowerCase().replace(/\.$/, '')
}

export function sanitizeSingleLine(value: string): string {
	let out = ''
	for (let i = 0; i < value.length; i++) {
		const code = value.charCodeAt(i)
		out += code <= 0x1f || code === 0x7f ? ' ' : value[i]
	}
	return out.trim()
}

export function isValidIpv4(raw: string): boolean {
	const value = raw.trim()
	const parts = value.split('.')
	if (parts.length !== 4) return false
	for (const part of parts) {
		if (!IPV4_PART.test(part)) return false
		const num = Number(part)
		if (num < 0 || num > 255) return false
	}
	return true
}

export function isValidIpv6(raw: string): boolean {
	const value = raw.trim()
	if (!value?.includes(':') || value.includes('%')) return false

	const doubleColonIndex = value.indexOf('::')
	if (
		doubleColonIndex !== -1 &&
		value.indexOf('::', doubleColonIndex + 2) !== -1
	) {
		return false
	}

	const [leftRaw, rightRaw] =
		doubleColonIndex === -1
			? [value, null]
			: [value.slice(0, doubleColonIndex), value.slice(doubleColonIndex + 2)]

	const parseSide = (side: string, allowIpv4Tail: boolean): number | null => {
		if (side === '') return 0
		const tokens = side.split(':')
		let count = 0
		for (let i = 0; i < tokens.length; i++) {
			const token = tokens[i]
			if (!token) return null
			if (token.includes('.')) {
				if (!allowIpv4Tail || i !== tokens.length - 1 || !isValidIpv4(token)) {
					return null
				}
				count += 2
			} else if (HEX_GROUP.test(token)) {
				count += 1
			} else {
				return null
			}
		}
		return count
	}

	if (rightRaw === null) {
		const count = parseSide(leftRaw, true)
		return count === 8
	}

	const leftCount = parseSide(leftRaw, false)
	const rightCount = parseSide(rightRaw, true)
	if (leftCount === null || rightCount === null) return false
	return leftCount + rightCount < 8
}

export function isValidIp(raw: string): boolean {
	const value = raw.trim()
	if (!value) return false
	return isValidIpv4(value) || isValidIpv6(value)
}

export function isReservedHostname(raw: string): boolean {
	const h = canonicalHost(raw)
	return RESERVED_EXACT.has(h) || h.endsWith('.localhost')
}

export function isValidHostname(raw: string): boolean {
	const host = canonicalHost(raw)
	if (host.length === 0 || host.length > 253) return false
	const labels = host.split('.')
	if (labels.length < 2) return false

	for (const label of labels) {
		if (
			!HOST_LABEL.test(label) ||
			label.startsWith('-') ||
			label.endsWith('-')
		) {
			return false
		}
	}

	const tld = labels[labels.length - 1]
	return TLD_LABEL.test(tld)
}

export function normalizeEntry(entry: HostsEntry): HostsEntry {
	return {
		ip: entry.ip.trim(),
		host: canonicalHost(entry.host),
		note: sanitizeSingleLine(entry.note),
		group: sanitizeSingleLine(entry.group),
		enabled: entry.enabled,
		imported: entry.imported,
	}
}

export function toDraftRows(
	entries: HostsEntry[],
	idPrefix = 'row'
): HostsDraftRow[] {
	return entries.map((entry, idx) => ({
		...entry,
		id: `${idPrefix}-${idx}`,
	}))
}

export function toSavableEntries(rows: HostsDraftRow[]): HostsEntry[] {
	return rows.map(({ id: _id, ...entry }) => normalizeEntry(entry))
}

export function validateRow(
	row: Pick<HostsDraftRow, 'id' | 'ip' | 'host'>,
	allRows: Pick<HostsDraftRow, 'id' | 'host' | 'enabled'>[],
	outsideHosts: ReadonlySet<string>
): RowValidation {
	const ipError = isValidIp(row.ip) ? null : 'invalid_address'
	const host = canonicalHost(row.host)

	if (isReservedHostname(host)) {
		return { ipError, hostError: 'reserved_hostname' }
	}
	if (!isValidHostname(host)) {
		return { ipError, hostError: 'invalid_hostname' }
	}
	const duplicates = allRows.filter(
		(other) => other.id !== row.id && canonicalHost(other.host) === host
	)
	if (duplicates.length > 0) {
		return {
			ipError,
			hostError: 'duplicate_in_list',
			duplicateEnabled: duplicates.some((other) => other.enabled),
		}
	}
	if (outsideHosts.has(host)) {
		return { ipError, hostError: 'defined_outside_block' }
	}

	return { ipError, hostError: null }
}

export function validateAllRows(
	rows: HostsDraftRow[],
	outsideHosts: readonly string[]
): Map<string, RowValidation> {
	const outsideSet = new Set(outsideHosts.map(canonicalHost))
	const map = new Map<string, RowValidation>()
	for (const row of rows) {
		map.set(row.id, validateRow(row, rows, outsideSet))
	}
	return map
}

export function hasAnyValidationError(
	validations: ReadonlyMap<string, RowValidation>
): boolean {
	for (const v of validations.values()) {
		if (v.ipError !== null || v.hostError !== null) {
			return true
		}
	}
	return false
}

export function countValidationErrors(
	validations: ReadonlyMap<string, RowValidation>
): number {
	let count = 0
	for (const v of validations.values()) {
		if (v.ipError !== null || v.hostError !== null) {
			count += 1
		}
	}
	return count
}

export function validateBatchAdd(
	rawIp: string,
	rawHostsText: string,
	existingRows: Pick<HostsDraftRow, 'id' | 'host' | 'enabled'>[],
	outsideHosts: readonly string[]
): BatchAddValidationResult {
	const ip = rawIp.trim()
	if (!isValidIp(ip)) {
		return { ok: false, code: 'invalid_address', value: ip }
	}

	const rawLines = rawHostsText
		.split(/\s+/)
		.map((token) => token.trim())
		.filter(Boolean)

	if (rawLines.length === 0) {
		return { ok: false, code: 'empty_hosts' }
	}

	const outsideSet = new Set(outsideHosts.map(canonicalHost))
	const seenInBatch = new Set<string>()
	const hosts: string[] = []

	for (const rawHost of rawLines) {
		const host = canonicalHost(rawHost)
		if (isReservedHostname(host)) {
			return { ok: false, code: 'reserved_hostname', value: rawHost }
		}
		if (!isValidHostname(host)) {
			return { ok: false, code: 'invalid_hostname', value: rawHost }
		}
		if (seenInBatch.has(host)) {
			return { ok: false, code: 'duplicate_in_batch', value: host }
		}
		const duplicate = existingRows.find(
			(existing) => canonicalHost(existing.host) === host
		)
		if (duplicate) {
			return {
				ok: false,
				code: 'duplicate_in_list',
				value: host,
				duplicateEnabled: duplicate.enabled,
			}
		}
		if (outsideSet.has(host)) {
			return { ok: false, code: 'defined_outside_block', value: host }
		}
		seenInBatch.add(host)
		hosts.push(host)
	}

	return { ok: true, ip, hosts }
}

function entriesEqual(a: HostsEntry, b: HostsEntry): boolean {
	const na = normalizeEntry(a)
	const nb = normalizeEntry(b)
	return (
		na.ip === nb.ip &&
		na.host === nb.host &&
		na.note === nb.note &&
		na.group === nb.group &&
		na.enabled === nb.enabled &&
		na.imported === nb.imported
	)
}

export function countDraftChanges(
	rows: HostsDraftRow[],
	baseline: HostsDraftRow[]
): number {
	const baselineById = new Map(baseline.map((row) => [row.id, row]))
	const currentIds = new Set<string>()
	let changes = 0

	for (const row of rows) {
		currentIds.add(row.id)
		const prev = baselineById.get(row.id)
		if (!prev || !entriesEqual(row, prev)) {
			changes += 1
		}
	}

	for (const prev of baseline) {
		if (!currentIds.has(prev.id)) {
			changes += 1
		}
	}

	return changes
}

export function renderBlockPreviewLines(
	entries: readonly (HostsEntry & { id?: string })[]
): PreviewLine[] {
	const normalized = entries.map((entry, idx) => ({
		...normalizeEntry(entry),
		key: entry.id ?? `line-${idx}`,
	}))
	const width =
		normalized.reduce((max, entry) => Math.max(max, entry.ip.length), 9) + 2

	const padIp = (ip: string) => ip + ' '.repeat(Math.max(1, width - ip.length))

	const formatEntry = (
		entry: HostsEntry & { key: string },
		disabled: boolean
	): PreviewLine => {
		const prefix = disabled ? '# ' : ''
		const noteSuffix = entry.note ? `   # ${entry.note}` : ''
		return {
			key: entry.key,
			text: `${prefix}${padIp(entry.ip)}${entry.host}${noteSuffix}`,
			disabled,
		}
	}

	const enabled = normalized.filter((e) => e.enabled)
	const disabled = normalized.filter((e) => !e.enabled)

	return [
		...enabled.map((e) => formatEntry(e, false)),
		...disabled.map((e) => formatEntry(e, true)),
	]
}

export function extractSortedGroups(
	entries: readonly Pick<HostsEntry, 'group'>[]
): string[] {
	const groups = new Set<string>()
	for (const entry of entries) {
		const g = entry.group.trim()
		if (g) groups.add(g)
	}
	return [...groups].sort((a, b) => a.localeCompare(b))
}

export function filterDraftRows(
	rows: HostsDraftRow[],
	searchQuery: string,
	groupFilter: string
): HostsDraftRow[] {
	const q = searchQuery.trim().toLowerCase()
	return rows.filter((row) => {
		if (groupFilter && row.group.trim() !== groupFilter) {
			return false
		}
		if (!q) return true
		return (
			row.host.toLowerCase().includes(q) ||
			row.ip.toLowerCase().includes(q) ||
			row.note.toLowerCase().includes(q) ||
			row.group.toLowerCase().includes(q)
		)
	})
}

export type HostsCommandErrorCode =
	| 'cancelled'
	| 'needs_elevation'
	| 'unsupported'
	| 'invalid_address'
	| 'reserved_hostname'
	| 'invalid_hostname'
	| 'duplicate_in_list'
	| 'defined_outside_block'
	| 'error'

export interface HostsCommandError {
	code: HostsCommandErrorCode
	message: string
	value?: string
}

const KNOWN_ERROR_CODES = new Set<string>([
	'cancelled',
	'needs_elevation',
	'unsupported',
	'invalid_address',
	'reserved_hostname',
	'invalid_hostname',
	'duplicate_in_list',
	'defined_outside_block',
	'error',
])

export function parseHostsCommandError(err: unknown): HostsCommandError {
	if (err && typeof err === 'object') {
		const candidate = err as Record<string, unknown>
		if (
			typeof candidate.code === 'string' &&
			KNOWN_ERROR_CODES.has(candidate.code) &&
			typeof candidate.message === 'string'
		) {
			return {
				code: candidate.code as HostsCommandErrorCode,
				message: candidate.message,
				value:
					typeof candidate.value === 'string' ? candidate.value : undefined,
			}
		}
		if (err instanceof Error) {
			return { code: 'error', message: err.message }
		}
	}

	if (typeof err === 'string') {
		try {
			const parsed = JSON.parse(err)
			if (parsed && typeof parsed === 'object') {
				return parseHostsCommandError(parsed)
			}
		} catch {
			// Plain string error message.
		}
		return { code: 'error', message: err }
	}

	return { code: 'error', message: String(err) }
}

export type HostsFooterStatus = 'errors' | 'dirty' | 'out_of_sync' | 'synced'

export interface HostsActionState {
	footerStatus: HostsFooterStatus
	needsApply: boolean
	canSave: boolean
	canRevert: boolean
	canImport: boolean
	canFlushDns: boolean
	verifyHasUnsavedChanges: boolean
}

export function deriveHostsActionState(input: {
	supported: boolean
	isDirty: boolean
	externalModified: boolean
	hasErrors: boolean
	busy: boolean
}): HostsActionState {
	const needsApply = input.isDirty || input.externalModified
	const footerStatus: HostsFooterStatus = input.hasErrors
		? 'errors'
		: input.isDirty
			? 'dirty'
			: input.externalModified
				? 'out_of_sync'
				: 'synced'
	return {
		footerStatus,
		needsApply,
		canSave: input.supported && needsApply && !input.hasErrors && !input.busy,
		canRevert: input.isDirty && !input.busy,
		canImport: input.supported && !input.isDirty && !input.busy,
		canFlushDns: input.supported && !input.busy,
		verifyHasUnsavedChanges: needsApply,
	}
}

export interface KeyedVerifyResult<
	T extends { host: string; expected_ip: string },
> {
	key: string
	item: T
}

export function buildVerifyResultKeys<
	T extends { host: string; expected_ip: string },
>(results: readonly T[]): KeyedVerifyResult<T>[] {
	const seenKeys = new Map<string, number>()
	return results.map((item) => {
		const base = `${item.host}-${item.expected_ip}`
		const count = (seenKeys.get(base) ?? 0) + 1
		seenKeys.set(base, count)
		return {
			key: count === 1 ? base : `${base}#${count}`,
			item,
		}
	})
}
