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

export interface HostsGroupSummary {
	name: string
	total: number
	enabled: number
	disabled: number
}

export function summarizeHostsGroups(
	rows: readonly Pick<HostsEntry, 'group' | 'enabled'>[]
): HostsGroupSummary[] {
	const map = new Map<string, HostsGroupSummary>()
	for (const row of rows) {
		const name = sanitizeSingleLine(row.group)
		let summary = map.get(name)
		if (!summary) {
			summary = { name, total: 0, enabled: 0, disabled: 0 }
			map.set(name, summary)
		}
		summary.total += 1
		if (row.enabled) {
			summary.enabled += 1
		} else {
			summary.disabled += 1
		}
	}

	const named: HostsGroupSummary[] = []
	let ungrouped: HostsGroupSummary | null = null
	for (const summary of map.values()) {
		if (summary.name === '') {
			ungrouped = summary
		} else {
			named.push(summary)
		}
	}
	named.sort((a, b) => a.name.localeCompare(b.name))
	return ungrouped ? [...named, ungrouped] : named
}

export function toggleHostsGroup<
	T extends Pick<HostsEntry, 'group' | 'enabled'>,
>(rows: readonly T[], groupName: string, enabled: boolean): T[] {
	const target = sanitizeSingleLine(groupName)
	return rows.map((row) => {
		if (sanitizeSingleLine(row.group) !== target || row.enabled === enabled) {
			return row
		}
		return { ...row, enabled }
	})
}

export const MAX_HOSTS_PER_LINE = 6
export const MAX_HOSTS_LINE_LENGTH = 255

export interface HostsIpGroup<T> {
	key: string
	ip: string
	rows: T[]
	enabledCount: number
	totalCount: number
	groups: string[]
	allEnabled: boolean
	noneEnabled: boolean
}

export function normalizeIpGroupKey(ip: string): string {
	const trimmed = ip.trim().toLowerCase()
	return trimmed || '__empty__'
}

export function groupHostsRowsByIp<
	T extends Pick<HostsEntry, 'ip' | 'enabled' | 'group'>,
>(rows: readonly T[]): HostsIpGroup<T>[] {
	const order: string[] = []
	const map = new Map<
		string,
		{
			ip: string
			rows: T[]
			enabledCount: number
			groupSet: Set<string>
		}
	>()

	for (const row of rows) {
		const trimmedIp = row.ip.trim()
		const key = normalizeIpGroupKey(trimmedIp)
		let bucket = map.get(key)
		if (!bucket) {
			bucket = {
				ip: trimmedIp,
				rows: [],
				enabledCount: 0,
				groupSet: new Set<string>(),
			}
			map.set(key, bucket)
			order.push(key)
		}
		bucket.rows.push(row)
		if (row.enabled) {
			bucket.enabledCount += 1
		}
		const groupName = sanitizeSingleLine(row.group)
		if (groupName) {
			bucket.groupSet.add(groupName)
		}
	}

	return order.map((key) => {
		const bucket = map.get(key)!
		const totalCount = bucket.rows.length
		return {
			key,
			ip: bucket.ip,
			rows: bucket.rows,
			enabledCount: bucket.enabledCount,
			totalCount,
			groups: [...bucket.groupSet].sort((a, b) => a.localeCompare(b)),
			allEnabled: bucket.enabledCount === totalCount,
			noneEnabled: bucket.enabledCount === 0,
		}
	})
}

export function updateHostsRowsIp<T extends { id: string; ip: string }>(
	rows: readonly T[],
	ids: ReadonlySet<string>,
	nextIp: string
): T[] {
	const cleaned = nextIp.trim()
	return rows.map((row) =>
		ids.has(row.id) && row.ip !== cleaned ? { ...row, ip: cleaned } : row
	)
}

export function toggleHostsRowsByIds<
	T extends { id: string; enabled: boolean },
>(rows: readonly T[], ids: ReadonlySet<string>, enabled: boolean): T[] {
	return rows.map((row) =>
		ids.has(row.id) && row.enabled !== enabled ? { ...row, enabled } : row
	)
}

export function removeHostsRowsByIds<T extends { id: string }>(
	rows: readonly T[],
	ids: ReadonlySet<string>
): T[] {
	return rows.filter((row) => !ids.has(row.id))
}

export interface SerializeHostsSourceOptions {
	compactByIp?: boolean
	maxHostsPerLine?: number
	maxLineLength?: number
}

export function serializeHostsToSource(
	rows: readonly HostsEntry[],
	options: SerializeHostsSourceOptions = {}
): string {
	if (rows.length === 0) return ''

	const compactByIp = options.compactByIp ?? false
	const maxHostsPerLine = Math.max(
		1,
		options.maxHostsPerLine ?? MAX_HOSTS_PER_LINE
	)
	const maxLineLength = Math.max(
		40,
		options.maxLineLength ?? MAX_HOSTS_LINE_LENGTH
	)

	const normalized = rows.map((entry) => normalizeEntry(entry))
	const width =
		normalized.reduce((max, entry) => Math.max(max, entry.ip.length), 9) + 2
	const padIp = (ip: string) => ip + ' '.repeat(Math.max(1, width - ip.length))

	const formatLine = (entry: HostsEntry): string => {
		const prefix = entry.enabled ? '' : '# '
		const noteSuffix = entry.note ? `  # ${entry.note}` : ''
		return `${prefix}${padIp(entry.ip)}${entry.host}${noteSuffix}`
	}

	const formatSection = (entries: readonly HostsEntry[]): string[] => {
		if (!compactByIp) {
			return entries.map(formatLine)
		}

		const bucketOrder: string[] = []
		const buckets = new Map<
			string,
			{ ip: string; enabled: boolean; note: string; hosts: string[] }
		>()
		for (const entry of entries) {
			const bucketKey = `${entry.enabled ? '1' : '0'}\0${normalizeIpGroupKey(entry.ip)}\0${entry.note}`
			let bucket = buckets.get(bucketKey)
			if (!bucket) {
				bucket = {
					ip: entry.ip,
					enabled: entry.enabled,
					note: entry.note,
					hosts: [],
				}
				buckets.set(bucketKey, bucket)
				bucketOrder.push(bucketKey)
			}
			bucket.hosts.push(entry.host)
		}

		const lines: string[] = []
		for (const key of bucketOrder) {
			const bucket = buckets.get(key)!
			const prefix = `${bucket.enabled ? '' : '# '}${padIp(bucket.ip)}`
			const noteSuffix = bucket.note ? `  # ${bucket.note}` : ''
			let chunk: string[] = []

			const flushChunk = () => {
				if (chunk.length === 0) return
				lines.push(`${prefix}${chunk.join(' ')}${noteSuffix}`)
				chunk = []
			}

			for (const host of bucket.hosts) {
				const candidateLen =
					prefix.length +
					(chunk.length > 0 ? chunk.join(' ').length + 1 : 0) +
					host.length +
					noteSuffix.length
				if (
					chunk.length > 0 &&
					(chunk.length >= maxHostsPerLine || candidateLen > maxLineLength)
				) {
					flushChunk()
				}
				chunk.push(host)
			}
			flushChunk()
		}

		return lines
	}

	const ungrouped: HostsEntry[] = []
	const groupOrder: string[] = []
	const byGroup = new Map<string, HostsEntry[]>()

	for (const entry of normalized) {
		if (!entry.group) {
			ungrouped.push(entry)
			continue
		}
		let list = byGroup.get(entry.group)
		if (!list) {
			list = []
			byGroup.set(entry.group, list)
			groupOrder.push(entry.group)
		}
		list.push(entry)
	}

	const sections: string[] = []
	if (ungrouped.length > 0) {
		sections.push(formatSection(ungrouped).join('\n'))
	}
	for (const name of groupOrder) {
		const entries = byGroup.get(name)
		if (!entries || entries.length === 0) continue
		sections.push([`# group: ${name}`, ...formatSection(entries)].join('\n'))
	}

	return sections.join('\n\n')
}

export type ParsedHostsLineErrorCode =
	| 'invalid_address'
	| 'missing_host'
	| 'reserved_hostname'
	| 'invalid_hostname'
	| 'duplicate_hostname'

export interface ParsedHostsLineError {
	line: number
	text: string
	code: ParsedHostsLineErrorCode
	value?: string
}

export interface ParseHostsSourceResult {
	rows: HostsEntry[]
	skippedLines: string[]
	errors: ParsedHostsLineError[]
}

const GROUP_HEADER_RE = /^#\s*(?:@group(?:\s+(.*)|$)|group\s*:(.*))$/i

function splitInlineComment(raw: string): { mapping: string; note: string } {
	const hashIdx = raw.indexOf('#')
	if (hashIdx === -1) {
		return { mapping: raw.trim(), note: '' }
	}
	return {
		mapping: raw.slice(0, hashIdx).trim(),
		note: sanitizeSingleLine(raw.slice(hashIdx + 1)),
	}
}

export function parseHostsSourceText(text: string): ParseHostsSourceResult {
	const lines = text.split(/\r?\n/)
	const rows: HostsEntry[] = []
	const skippedLines: string[] = []
	const errors: ParsedHostsLineError[] = []
	const seenHosts = new Set<string>()
	let currentGroup = ''

	const pushHostToken = (
		ip: string,
		rawHost: string,
		note: string,
		enabled: boolean,
		lineNo: number,
		lineText: string
	) => {
		const host = canonicalHost(rawHost)
		if (isReservedHostname(host)) {
			errors.push({
				line: lineNo,
				text: lineText,
				code: 'reserved_hostname',
				value: host,
			})
			return
		}
		if (!isValidHostname(host)) {
			errors.push({
				line: lineNo,
				text: lineText,
				code: 'invalid_hostname',
				value: host,
			})
			return
		}
		if (seenHosts.has(host)) {
			errors.push({
				line: lineNo,
				text: lineText,
				code: 'duplicate_hostname',
				value: host,
			})
			return
		}
		seenHosts.add(host)
		rows.push({
			ip: ip.trim(),
			host,
			note,
			group: currentGroup,
			enabled,
			imported: false,
		})
	}

	for (let i = 0; i < lines.length; i++) {
		const lineNo = i + 1
		const trimmed = lines[i].trim()
		if (!trimmed) continue

		if (trimmed === BLOCK_BEGIN || trimmed === BLOCK_END) {
			skippedLines.push(trimmed)
			continue
		}

		const groupMatch = trimmed.match(GROUP_HEADER_RE)
		if (groupMatch) {
			currentGroup = sanitizeSingleLine(groupMatch[1] ?? groupMatch[2] ?? '')
			continue
		}

		if (trimmed.startsWith('#')) {
			const uncommented = trimmed.slice(1).trim()
			const { mapping, note } = splitInlineComment(uncommented)
			const tokens = mapping.split(/\s+/).filter(Boolean)
			if (
				tokens.length >= 2 &&
				(isValidIpv4(tokens[0]) || isValidIpv6(tokens[0]))
			) {
				const ip = tokens[0]
				for (const rawHost of tokens.slice(1)) {
					pushHostToken(ip, rawHost, note, false, lineNo, trimmed)
				}
			} else {
				skippedLines.push(trimmed)
			}
			continue
		}

		const { mapping, note } = splitInlineComment(trimmed)
		const tokens = mapping.split(/\s+/).filter(Boolean)
		if (tokens.length === 0) continue

		const ip = tokens[0]
		if (!isValidIpv4(ip) && !isValidIpv6(ip)) {
			errors.push({
				line: lineNo,
				text: trimmed,
				code: 'invalid_address',
				value: ip,
			})
			continue
		}
		if (tokens.length < 2) {
			errors.push({
				line: lineNo,
				text: trimmed,
				code: 'missing_host',
			})
			continue
		}

		for (const rawHost of tokens.slice(1)) {
			pushHostToken(ip, rawHost, note, true, lineNo, trimmed)
		}
	}

	return { rows, skippedLines, errors }
}

export type HostsDiffKind = 'added' | 'removed' | 'toggled' | 'modified'

export interface HostsDiffEntry {
	key: string
	kind: HostsDiffKind
	before?: HostsEntry
	after?: HostsEntry
}

export interface HostsDiffResult {
	added: number
	removed: number
	toggled: number
	modified: number
	unchanged: number
	entries: HostsDiffEntry[]
}

export function hostsCanonicalKey(
	entry: Pick<HostsEntry, 'group' | 'host'>
): string {
	return `${sanitizeSingleLine(entry.group).toLowerCase()}\0${canonicalHost(entry.host)}`
}

export function diffHostsRows(
	currentRows: readonly HostsEntry[],
	nextRows: readonly HostsEntry[]
): HostsDiffResult {
	const currentMap = new Map<string, HostsEntry>()
	const nextMap = new Map<string, HostsEntry>()

	for (const row of currentRows) {
		const norm = normalizeEntry(row)
		currentMap.set(hostsCanonicalKey(norm), norm)
	}
	for (const row of nextRows) {
		const norm = normalizeEntry(row)
		nextMap.set(hostsCanonicalKey(norm), norm)
	}

	let added = 0
	let removed = 0
	let toggled = 0
	let modified = 0
	let unchanged = 0
	const entries: HostsDiffEntry[] = []

	for (const [key, before] of currentMap.entries()) {
		const after = nextMap.get(key)
		if (!after) {
			removed += 1
			entries.push({ key, kind: 'removed', before })
			continue
		}
		const contentChanged =
			before.ip !== after.ip ||
			before.note !== after.note ||
			before.group !== after.group
		if (contentChanged) {
			modified += 1
			entries.push({ key, kind: 'modified', before, after })
		} else if (before.enabled !== after.enabled) {
			toggled += 1
			entries.push({ key, kind: 'toggled', before, after })
		} else {
			unchanged += 1
		}
	}

	for (const [key, after] of nextMap.entries()) {
		if (!currentMap.has(key)) {
			added += 1
			entries.push({ key, kind: 'added', after })
		}
	}

	return { added, removed, toggled, modified, unchanged, entries }
}

export type RemoteHostsUrlErrorCode =
	| 'empty'
	| 'invalid_url'
	| 'unsupported_scheme'
	| 'credentials_not_allowed'
	| 'blocked_host'

export type RemoteHostsUrlValidation =
	| { ok: true; url: string; hostname: string }
	| { ok: false; code: RemoteHostsUrlErrorCode }

function isBlockedIpv4(ip: string): boolean {
	const parts = ip.split('.').map(Number)
	if (parts.length !== 4 || parts.some((n) => Number.isNaN(n))) return false
	const [a, b] = parts
	if (a === 0 || a === 127 || a === 10) return true
	if (a === 169 && b === 254) return true
	if (a === 172 && b >= 16 && b <= 31) return true
	if (a === 192 && b === 168) return true
	if (a >= 224) return true
	return false
}

function isBlockedIpv6(rawHost: string): boolean {
	const host = rawHost.toLowerCase()
	if (host === '::' || host === '::1') return true
	if (host === '0:0:0:0:0:0:0:0' || host === '0:0:0:0:0:0:0:1') return true
	// Link-local fe80::/10
	if (/^fe[89ab][0-9a-f]:/.test(host) || host.startsWith('fe80:')) return true
	// Unique local fc00::/7
	if (/^f[cd][0-9a-f]{2}:/.test(host)) return true
	// Multicast ff00::/8
	if (host.startsWith('ff')) return true
	// IPv4-mapped IPv6 ::ffff:a.b.c.d or normalized ::ffff:xxyy:zzww
	const mappedDotted = host.match(/^::ffff:(\d+\.\d+\.\d+\.\d+)$/)
	if (mappedDotted) return isBlockedIpv4(mappedDotted[1])
	const mappedHex = host.match(/^::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})$/)
	if (mappedHex) {
		const hi = Number.parseInt(mappedHex[1], 16)
		const lo = Number.parseInt(mappedHex[2], 16)
		const ipv4 = `${(hi >> 8) & 0xff}.${hi & 0xff}.${(lo >> 8) & 0xff}.${lo & 0xff}`
		return isBlockedIpv4(ipv4)
	}
	return false
}

function isBlockedRemoteHostname(rawHostname: string): boolean {
	const unbracketed = rawHostname
		.trim()
		.toLowerCase()
		.replace(/^\[|\]$/g, '')
		.replace(/\.$/, '')
	if (!unbracketed) return true
	if (unbracketed === 'localhost' || unbracketed.endsWith('.localhost')) {
		return true
	}
	if (isValidIpv4(unbracketed)) {
		return isBlockedIpv4(unbracketed)
	}
	if (unbracketed.includes(':')) {
		return isBlockedIpv6(unbracketed)
	}
	return false
}

export function validateRemoteHostsUrl(raw: string): RemoteHostsUrlValidation {
	const trimmed = raw.trim()
	if (!trimmed) {
		return { ok: false, code: 'empty' }
	}
	for (let i = 0; i < trimmed.length; i++) {
		const code = trimmed.charCodeAt(i)
		if (code <= 0x20 || code === 0x7f) {
			return { ok: false, code: 'invalid_url' }
		}
	}

	let parsed: URL
	try {
		parsed = new URL(trimmed)
	} catch {
		return { ok: false, code: 'invalid_url' }
	}

	if (parsed.protocol !== 'https:') {
		return { ok: false, code: 'unsupported_scheme' }
	}
	if (parsed.username || parsed.password) {
		return { ok: false, code: 'credentials_not_allowed' }
	}
	if (!parsed.hostname || isBlockedRemoteHostname(parsed.hostname)) {
		return { ok: false, code: 'blocked_host' }
	}

	return {
		ok: true,
		url: parsed.toString(),
		hostname: parsed.hostname,
	}
}

export function deriveRemoteGroupName(rawUrl: string): string {
	const check = validateRemoteHostsUrl(rawUrl)
	if (!check.ok) return 'remote'
	return sanitizeSingleLine(check.hostname) || 'remote'
}
