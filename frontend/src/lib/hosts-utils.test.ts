import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import {
	BLOCK_BEGIN,
	BLOCK_END,
	buildVerifyResultKeys,
	canonicalHost,
	countDraftChanges,
	countValidationErrors,
	deriveHostsActionState,
	deriveRemoteGroupName,
	diffHostsRows,
	extractSortedGroups,
	filterDraftRows,
	groupHostsRowsByIp,
	type HostsDraftRow,
	hasAnyValidationError,
	isReservedHostname,
	isValidHostname,
	isValidIp,
	isValidIpv4,
	isValidIpv6,
	MAX_HOSTS_LINE_LENGTH,
	MAX_HOSTS_PER_LINE,
	normalizeIpGroupKey,
	parseHostsCommandError,
	parseHostsSourceText,
	removeHostsRowsByIds,
	renderBlockPreviewLines,
	sanitizeSingleLine,
	serializeHostsToSource,
	summarizeHostsGroups,
	toDraftRows,
	toggleHostsGroup,
	toggleHostsRowsByIds,
	toSavableEntries,
	updateHostsRowsIp,
	validateAllRows,
	validateBatchAdd,
	validateRemoteHostsUrl,
} from './hosts-utils.js'

interface ParityFixture {
	ip: { input: string; valid: boolean }[]
	reservedHostname: { input: string; reserved: boolean }[]
	hostname: { input: string; valid: boolean }[]
	canonicalHost: { input: string; expected: string }[]
	sanitizeNote: { input: string; expected: string }[]
	commandErrorCodes: string[]
}

function findRepoRoot(): string {
	let current = dirname(fileURLToPath(import.meta.url))
	while (true) {
		if (
			existsSync(join(current, 'package.json')) &&
			existsSync(join(current, 'src-tauri'))
		) {
			return current
		}
		const parent = dirname(current)
		if (parent === current) {
			throw new Error('Could not locate repository root')
		}
		current = parent
	}
}

function loadParityFixture(): ParityFixture {
	const path = join(
		findRepoRoot(),
		'frontend/src/lib/hosts-parity-vectors.json'
	)
	return JSON.parse(readFileSync(path, 'utf8')) as ParityFixture
}

function row(
	id: string,
	ip: string,
	host: string,
	overrides: Partial<HostsDraftRow> = {}
): HostsDraftRow {
	return {
		id,
		ip,
		host,
		note: '',
		group: '',
		enabled: true,
		imported: false,
		...overrides,
	}
}

test('matches shared Rust <-> TypeScript parity vectors 1-to-1', () => {
	const fixture = loadParityFixture()

	for (const tc of fixture.ip) {
		assert.equal(
			isValidIp(tc.input),
			tc.valid,
			`isValidIp(${JSON.stringify(tc.input)})`
		)
	}

	for (const tc of fixture.reservedHostname) {
		assert.equal(
			isReservedHostname(tc.input),
			tc.reserved,
			`isReservedHostname(${JSON.stringify(tc.input)})`
		)
	}

	for (const tc of fixture.hostname) {
		assert.equal(
			isValidHostname(tc.input),
			tc.valid,
			`isValidHostname(${JSON.stringify(tc.input)})`
		)
	}

	for (const tc of fixture.canonicalHost) {
		assert.equal(
			canonicalHost(tc.input),
			tc.expected,
			`canonicalHost(${JSON.stringify(tc.input)})`
		)
	}

	for (const tc of fixture.sanitizeNote) {
		assert.equal(
			sanitizeSingleLine(tc.input),
			tc.expected,
			`sanitizeSingleLine(${JSON.stringify(tc.input)})`
		)
	}

	for (const code of fixture.commandErrorCodes) {
		const parsed = parseHostsCommandError({
			code,
			message: `msg:${code}`,
			value: 'v',
		})
		assert.equal(parsed.code, code)
		assert.equal(parsed.message, `msg:${code}`)
		assert.equal(parsed.value, 'v')
	}
})

test('validates IPv4 and IPv6 addresses strictly', () => {
	assert.equal(isValidIpv4('127.0.0.1'), true)
	assert.equal(isValidIpv4('0.0.0.0'), true)
	assert.equal(isValidIpv4('255.255.255.255'), true)
	assert.equal(isValidIpv4('01.2.3.4'), false)
	assert.equal(isValidIpv4('999.0.0.1'), false)
	assert.equal(isValidIpv4('127.0.0'), false)

	assert.equal(isValidIpv6('::1'), true)
	assert.equal(isValidIpv6('::'), true)
	assert.equal(isValidIpv6('2001:db8::1'), true)
	assert.equal(isValidIpv6('::ffff:192.0.2.128'), true)
	assert.equal(isValidIpv6('fe80::1%lo0'), false)
	assert.equal(isValidIpv6('2001::db8::1'), false)
	assert.equal(isValidIpv6('1:2:3:4:5:6:7:8:9'), false)

	assert.equal(isValidIp('127.0.0.1'), true)
	assert.equal(isValidIp('::1'), true)
	assert.equal(isValidIp('not-an-ip'), false)
})

test('rejects reserved system hostnames including localhost subdomains', () => {
	assert.equal(isReservedHostname('localhost'), true)
	assert.equal(isReservedHostname('LOCALHOST.'), true)
	assert.equal(isReservedHostname('app.localhost'), true)
	assert.equal(isReservedHostname('broadcasthost'), true)
	assert.equal(isReservedHostname('ip6-loopback'), true)
	assert.equal(isReservedHostname('0.0.0.0'), true)

	assert.equal(isReservedHostname('app.local.test'), false)
	assert.equal(isReservedHostname('localhost.example.com'), false)
})

test('validates hostnames matching Rust hosts rules', () => {
	assert.equal(isValidHostname('app.local.test'), true)
	assert.equal(isValidHostname('api_v2.corp.example'), true)
	assert.equal(isValidHostname('APP.EXAMPLE.'), true)

	assert.equal(isValidHostname('localhost'), false)
	assert.equal(isValidHostname('singlelabel'), false)
	assert.equal(isValidHostname('-bad.example'), false)
	assert.equal(isValidHostname('bad-.example'), false)
	assert.equal(isValidHostname('bad.123'), false)
	assert.equal(isValidHostname('bad.a'), false)
	assert.equal(isValidHostname('has space.example'), false)
})

test('validateAllRows flags IP, reserved, invalid, duplicate, and outside conflicts', () => {
	const rows = [
		row('1', '999.1.1.1', 'badip.example'),
		row('2', '127.0.0.1', 'localhost'),
		row('3', '127.0.0.1', 'app.localhost'),
		row('4', '127.0.0.1', 'not valid'),
		row('5', '127.0.0.1', 'dup.example', { enabled: true }),
		row('6', '10.0.0.1', 'DUP.EXAMPLE.', { enabled: false }),
		row('7', '127.0.0.1', 'outside.example'),
		row('8', '::1', 'ok.example'),
		row('9', 'not-an-ip', 'also invalid'),
		row('10', '127.0.0.1', 'triple.example', { enabled: false }),
		row('11', '127.0.0.1', 'TRIPLE.EXAMPLE', { enabled: false }),
		row('12', '127.0.0.1', 'triple.example.', { enabled: true }),
	]
	const result = validateAllRows(rows, ['OUTSIDE.EXAMPLE.'])

	assert.equal(result.get('1')?.ipError, 'invalid_address')
	assert.equal(result.get('1')?.hostError, null)

	assert.equal(result.get('2')?.hostError, 'reserved_hostname')
	assert.equal(result.get('3')?.hostError, 'reserved_hostname')
	assert.equal(result.get('4')?.hostError, 'invalid_hostname')

	assert.equal(result.get('5')?.hostError, 'duplicate_in_list')
	assert.equal(result.get('5')?.duplicateEnabled, false)
	assert.equal(result.get('6')?.hostError, 'duplicate_in_list')
	assert.equal(result.get('6')?.duplicateEnabled, true)

	assert.equal(result.get('7')?.hostError, 'defined_outside_block')

	assert.equal(result.get('8')?.ipError, null)
	assert.equal(result.get('8')?.hostError, null)

	// Row with both IP and host error records both fields cleanly.
	assert.equal(result.get('9')?.ipError, 'invalid_address')
	assert.equal(result.get('9')?.hostError, 'invalid_hostname')

	// Three-way duplicates report accurate enabled state of conflicting siblings.
	assert.equal(result.get('10')?.hostError, 'duplicate_in_list')
	assert.equal(result.get('10')?.duplicateEnabled, true)
	assert.equal(result.get('12')?.hostError, 'duplicate_in_list')
	assert.equal(result.get('12')?.duplicateEnabled, false)

	// Row 8 is the only valid row among the 12 rows (row 9 has both IP + host error, counted once).
	assert.equal(hasAnyValidationError(result), true)
	assert.equal(countValidationErrors(result), 11)

	const clean = validateAllRows([row('ok', '127.0.0.1', 'clean.example')], [])
	assert.equal(hasAnyValidationError(clean), false)
	assert.equal(countValidationErrors(clean), 0)
})

test('validateBatchAdd handles multi-line additions, edge errors, and precedence', () => {
	const existing = [
		row('1', '127.0.0.1', 'existing.example', { enabled: true }),
		row('2', '127.0.0.1', 'disabled.example', { enabled: false }),
	]

	const ok = validateBatchAdd(
		' 127.0.0.1 ',
		'app.local.test\n API.LOCAL.TEST.  admin.local.test\tweb.local.test \n',
		existing,
		['other.example']
	)
	assert.deepEqual(ok, {
		ok: true,
		ip: '127.0.0.1',
		hosts: [
			'app.local.test',
			'api.local.test',
			'admin.local.test',
			'web.local.test',
		],
	})

	const badIp = validateBatchAdd('999.0.0.1', 'valid.example', existing, [])
	assert.deepEqual(badIp, {
		ok: false,
		code: 'invalid_address',
		value: '999.0.0.1',
	})

	const emptyHosts = validateBatchAdd('127.0.0.1', '   \n\t  ', existing, [])
	assert.deepEqual(emptyHosts, { ok: false, code: 'empty_hosts' })

	const reserved = validateBatchAdd('127.0.0.1', 'localhost', existing, [])
	assert.equal(reserved.ok, false)
	if (!reserved.ok) assert.equal(reserved.code, 'reserved_hostname')

	const invalidHost = validateBatchAdd('127.0.0.1', 'singlelabel', existing, [])
	assert.equal(invalidHost.ok, false)
	if (!invalidHost.ok) {
		assert.equal(invalidHost.code, 'invalid_hostname')
		assert.equal(invalidHost.value, 'singlelabel')
	}

	const batchDup = validateBatchAdd(
		'127.0.0.1',
		'same.example\nSAME.EXAMPLE.',
		existing,
		[]
	)
	assert.equal(batchDup.ok, false)
	if (!batchDup.ok) assert.equal(batchDup.code, 'duplicate_in_batch')

	const existingEnabledDup = validateBatchAdd(
		'127.0.0.1',
		'existing.example',
		existing,
		[]
	)
	assert.deepEqual(existingEnabledDup, {
		ok: false,
		code: 'duplicate_in_list',
		value: 'existing.example',
		duplicateEnabled: true,
	})

	const existingDisabledDup = validateBatchAdd(
		'127.0.0.1',
		'disabled.example',
		existing,
		[]
	)
	assert.deepEqual(existingDisabledDup, {
		ok: false,
		code: 'duplicate_in_list',
		value: 'disabled.example',
		duplicateEnabled: false,
	})

	const outside = validateBatchAdd('127.0.0.1', 'other.example', existing, [
		'OTHER.EXAMPLE',
	])
	assert.equal(outside.ok, false)
	if (!outside.ok) assert.equal(outside.code, 'defined_outside_block')
})

test('countDraftChanges and toSavableEntries normalize fields cleanly', () => {
	const base = toDraftRows([
		{
			ip: '127.0.0.1',
			host: 'a.example',
			note: 'alpha',
			group: 'dev',
			enabled: true,
			imported: false,
		},
		{
			ip: '10.0.0.1',
			host: 'b.example',
			note: '',
			group: 'corp',
			enabled: false,
			imported: true,
		},
	])

	assert.equal(countDraftChanges(base, base), 0)

	// Whitespace/casing/trailing-dot differences normalize to 0 changes.
	const padded = [
		{ ...base[0], ip: ' 127.0.0.1 ', host: 'A.EXAMPLE.', note: ' alpha\n' },
		base[1],
	]
	assert.equal(countDraftChanges(padded, base), 0)

	// Edit one, delete one, add one => 3 changes.
	const edited = [
		{ ...base[0], note: 'updated\tline\x00' },
		row('new-1', ' ::1 ', ' C.EXAMPLE. ', { group: ' local\n' }),
	]
	assert.equal(countDraftChanges(edited, base), 3)

	const savable = toSavableEntries(edited)
	assert.deepEqual(savable, [
		{
			ip: '127.0.0.1',
			host: 'a.example',
			note: 'updated line',
			group: 'dev',
			enabled: true,
			imported: false,
		},
		{
			ip: '::1',
			host: 'c.example',
			note: '',
			group: 'local',
			enabled: true,
			imported: false,
		},
	])
})

test('renderBlockPreviewLines orders enabled first, aligns IPv6, and uses custom row keys', () => {
	assert.deepEqual(renderBlockPreviewLines([]), [])

	const lines = renderBlockPreviewLines([
		row('r-off', '10.20.30.40', 'off.example', {
			note: 'disabled\nentry',
			enabled: false,
		}),
		row('r-on', '127.0.0.1', 'ON.EXAMPLE', {
			note: 'active',
			enabled: true,
		}),
		row('r-v6', '2001:db8:85a3::8a2e:370:7334', 'v6.example', {
			note: '',
			enabled: true,
		}),
	])

	assert.deepEqual(lines, [
		{
			key: 'r-on',
			text: '127.0.0.1                     on.example   # active',
			disabled: false,
		},
		{
			key: 'r-v6',
			text: '2001:db8:85a3::8a2e:370:7334  v6.example',
			disabled: false,
		},
		{
			key: 'r-off',
			text: '# 10.20.30.40                   off.example   # disabled entry',
			disabled: true,
		},
	])
})

test('extractSortedGroups and filterDraftRows work with search and group filters', () => {
	const rows = [
		row('1', '127.0.0.1', 'app.local.test', {
			group: '商城',
			note: '前端联调',
		}),
		row('2', '10.0.0.5', 'git.corp.example', {
			group: '公司',
			note: '内网仓库',
		}),
		row('3', '192.168.1.9', 'nas.home.example', { group: '' }),
		row('4', '10.0.0.6', 'ci.corp.example', { group: ' 公司 ' }),
	]

	assert.deepEqual(extractSortedGroups(rows), ['公司', '商城'])
	assert.equal(filterDraftRows(rows, '', '商城').length, 1)
	assert.equal(filterDraftRows(rows, '', '公司').length, 2)
	assert.equal(filterDraftRows(rows, '联调', '').length, 1)
	assert.equal(filterDraftRows(rows, '192.168', '').length, 1)
	assert.equal(filterDraftRows(rows, 'git', '商城').length, 0)
})

test('parseHostsCommandError parses structured, JSON-stringified, Error, and unknown inputs', () => {
	assert.deepEqual(
		parseHostsCommandError({
			code: 'cancelled',
			message: 'Administrator authorization was cancelled.',
		}),
		{
			code: 'cancelled',
			message: 'Administrator authorization was cancelled.',
			value: undefined,
		}
	)

	assert.deepEqual(
		parseHostsCommandError(
			JSON.stringify({
				code: 'reserved_hostname',
				message: '"localhost" is reserved',
				value: 'localhost',
			})
		),
		{
			code: 'reserved_hostname',
			message: '"localhost" is reserved',
			value: 'localhost',
		}
	)

	// Unknown error code falls back to generic `error` safely.
	assert.deepEqual(
		parseHostsCommandError({ code: 'future_unknown_code', message: 'oops' }),
		{ code: 'error', message: '[object Object]' }
	)

	assert.deepEqual(parseHostsCommandError(new Error('network failure')), {
		code: 'error',
		message: 'network failure',
	})

	assert.deepEqual(parseHostsCommandError('plain failure'), {
		code: 'error',
		message: 'plain failure',
	})

	assert.deepEqual(parseHostsCommandError(null), {
		code: 'error',
		message: 'null',
	})
})

test('deriveHostsActionState covers synced, dirty, out-of-sync, errors, busy, and unsupported states', () => {
	// Clean synced state on supported OS.
	assert.deepEqual(
		deriveHostsActionState({
			supported: true,
			isDirty: false,
			externalModified: false,
			hasErrors: false,
			busy: false,
		}),
		{
			footerStatus: 'synced',
			needsApply: false,
			canSave: false,
			canRevert: false,
			canImport: true,
			canFlushDns: true,
			verifyHasUnsavedChanges: false,
		}
	)

	// External modification (after clicking "Keep current list") must enable Save even when isDirty is false.
	assert.deepEqual(
		deriveHostsActionState({
			supported: true,
			isDirty: false,
			externalModified: true,
			hasErrors: false,
			busy: false,
		}),
		{
			footerStatus: 'out_of_sync',
			needsApply: true,
			canSave: true,
			canRevert: false,
			canImport: true,
			canFlushDns: true,
			verifyHasUnsavedChanges: true,
		}
	)

	// Dirty valid state enables Save & Revert, disables Import until saved/reverted.
	assert.deepEqual(
		deriveHostsActionState({
			supported: true,
			isDirty: true,
			externalModified: false,
			hasErrors: false,
			busy: false,
		}),
		{
			footerStatus: 'dirty',
			needsApply: true,
			canSave: true,
			canRevert: true,
			canImport: false,
			canFlushDns: true,
			verifyHasUnsavedChanges: true,
		}
	)

	// Validation errors block Save while allowing Revert and Flush DNS.
	assert.deepEqual(
		deriveHostsActionState({
			supported: true,
			isDirty: true,
			externalModified: true,
			hasErrors: true,
			busy: false,
		}),
		{
			footerStatus: 'errors',
			needsApply: true,
			canSave: false,
			canRevert: true,
			canImport: false,
			canFlushDns: true,
			verifyHasUnsavedChanges: true,
		}
	)

	// Busy state locks all mutating/OS actions.
	assert.deepEqual(
		deriveHostsActionState({
			supported: true,
			isDirty: true,
			externalModified: false,
			hasErrors: false,
			busy: true,
		}),
		{
			footerStatus: 'dirty',
			needsApply: true,
			canSave: false,
			canRevert: false,
			canImport: false,
			canFlushDns: false,
			verifyHasUnsavedChanges: true,
		}
	)

	// Unsupported OS disables Save, Import, and Flush DNS.
	assert.deepEqual(
		deriveHostsActionState({
			supported: false,
			isDirty: true,
			externalModified: false,
			hasErrors: false,
			busy: false,
		}),
		{
			footerStatus: 'dirty',
			needsApply: true,
			canSave: false,
			canRevert: true,
			canImport: false,
			canFlushDns: false,
			verifyHasUnsavedChanges: true,
		}
	)
})

test('buildVerifyResultKeys produces unique deterministic keys even for duplicate draft hosts', () => {
	const keyed = buildVerifyResultKeys([
		{ host: 'dup.example', expected_ip: '127.0.0.1' },
		{ host: 'unique.example', expected_ip: '::1' },
		{ host: 'dup.example', expected_ip: '127.0.0.1' },
		{ host: 'dup.example', expected_ip: '127.0.0.1' },
		{ host: 'dup.example', expected_ip: '10.0.0.1' },
	])

	assert.deepEqual(
		keyed.map((k) => k.key),
		[
			'dup.example-127.0.0.1',
			'unique.example-::1',
			'dup.example-127.0.0.1#2',
			'dup.example-127.0.0.1#3',
			'dup.example-10.0.0.1',
		]
	)
})

test('summarizeHostsGroups sorts named groups cleanly and places ungrouped last', () => {
	const summary = summarizeHostsGroups([
		row('1', '127.0.0.1', 'a.local', { group: 'staging', enabled: true }),
		row('2', '127.0.0.1', 'b.local', { group: '', enabled: false }),
		row('3', '127.0.0.1', 'c.local', { group: 'dev', enabled: true }),
		row('4', '127.0.0.1', 'd.local', { group: 'dev', enabled: false }),
		row('5', '127.0.0.1', 'e.local', { group: '  dev  ', enabled: true }),
		row('6', '127.0.0.1', 'f.local', { group: '   ', enabled: true }),
	])

	assert.deepEqual(summary, [
		{ name: 'dev', total: 3, enabled: 2, disabled: 1 },
		{ name: 'staging', total: 1, enabled: 1, disabled: 0 },
		{ name: '', total: 2, enabled: 1, disabled: 1 },
	])

	assert.deepEqual(summarizeHostsGroups([]), [])
})

test('toggleHostsGroup toggles only matching group without mutating input', () => {
	const original = [
		row('1', '127.0.0.1', 'a.local', { group: 'dev', enabled: true }),
		row('2', '127.0.0.1', 'b.local', { group: 'dev', enabled: false }),
		row('3', '127.0.0.1', 'c.local', { group: 'prod', enabled: true }),
		row('4', '127.0.0.1', 'd.local', { group: '', enabled: true }),
	]
	const snapshot = structuredClone(original)

	const devDisabled = toggleHostsGroup(original, 'dev', false)
	assert.deepEqual(original, snapshot)
	assert.deepEqual(
		devDisabled.map((r) => r.enabled),
		[false, false, true, true]
	)

	const devEnabled = toggleHostsGroup(devDisabled, '  dev ', true)
	assert.deepEqual(
		devEnabled.map((r) => r.enabled),
		[true, true, true, true]
	)

	const ungroupedDisabled = toggleHostsGroup(devEnabled, '', false)
	assert.deepEqual(
		ungroupedDisabled.map((r) => r.enabled),
		[true, true, true, false]
	)
})

test('serializeHostsToSource round-trips cleanly through parseHostsSourceText', () => {
	const entries = [
		{
			ip: '127.0.0.1',
			host: 'root.local.test',
			note: 'ungrouped active',
			group: '',
			enabled: true,
			imported: false,
		},
		{
			ip: '::1',
			host: 'ipv6.local.test',
			note: 'disabled v6 note',
			group: '',
			enabled: false,
			imported: false,
		},
		{
			ip: '10.0.0.5',
			host: 'api.dev.test',
			note: 'primary api',
			group: 'Local dev',
			enabled: true,
			imported: false,
		},
		{
			ip: '10.0.0.6',
			host: 'admin.dev.test',
			note: '',
			group: 'Local dev',
			enabled: false,
			imported: false,
		},
		{
			ip: '192.168.1.20',
			host: 'stage.example.com',
			note: 'staging box',
			group: 'Staging',
			enabled: true,
			imported: false,
		},
	]

	const source = serializeHostsToSource(entries)
	assert.ok(source.includes('# group: Local dev'))
	assert.ok(source.includes('# group: Staging'))

	const parsed = parseHostsSourceText(source)
	assert.deepEqual(parsed.errors, [])
	assert.deepEqual(parsed.skippedLines, [])
	assert.deepEqual(parsed.rows, entries)

	assert.equal(serializeHostsToSource([]), '')
})

test('parseHostsSourceText handles @group, group:, disabled lines, multi-host, IPv6, comments, markers, and errors', () => {
	const raw = [
		'',
		BLOCK_BEGIN,
		'# general comment header',
		'# @group Alpha',
		'127.0.0.1   one.test   two.test   # shared note',
		'# 2001:db8::1   disabled.v6.test   # paused',
		'# 127.0.0.1',
		'# group: Beta',
		'10.0.0.1   beta.test',
		'10.0.0.2   BETA.TEST.',
		'not-an-ip  bad.test',
		'127.0.0.1',
		'127.0.0.1  localhost',
		'127.0.0.1  singlelabel',
		'# group:',
		'127.0.0.1  top.level.test',
		BLOCK_END,
		'',
	].join('\n')

	const parsed = parseHostsSourceText(raw)
	assert.deepEqual(parsed.skippedLines, [
		BLOCK_BEGIN,
		'# general comment header',
		'# 127.0.0.1',
		BLOCK_END,
	])
	assert.deepEqual(parsed.rows, [
		{
			ip: '127.0.0.1',
			host: 'one.test',
			note: 'shared note',
			group: 'Alpha',
			enabled: true,
			imported: false,
		},
		{
			ip: '127.0.0.1',
			host: 'two.test',
			note: 'shared note',
			group: 'Alpha',
			enabled: true,
			imported: false,
		},
		{
			ip: '2001:db8::1',
			host: 'disabled.v6.test',
			note: 'paused',
			group: 'Alpha',
			enabled: false,
			imported: false,
		},
		{
			ip: '10.0.0.1',
			host: 'beta.test',
			note: '',
			group: 'Beta',
			enabled: true,
			imported: false,
		},
		{
			ip: '127.0.0.1',
			host: 'top.level.test',
			note: '',
			group: '',
			enabled: true,
			imported: false,
		},
	])
	assert.deepEqual(
		parsed.errors.map((e) => [e.line, e.code, e.value]),
		[
			[10, 'duplicate_hostname', 'beta.test'],
			[11, 'invalid_address', 'not-an-ip'],
			[12, 'missing_host', undefined],
			[13, 'reserved_hostname', 'localhost'],
			[14, 'invalid_hostname', 'singlelabel'],
		]
	)
})

test('diffHostsRows computes added, removed, toggled, modified, and unchanged accurately', () => {
	const current = [
		row('1', '127.0.0.1', 'same.test', { group: 'dev', enabled: true }),
		row('2', '127.0.0.1', 'toggle.test', { group: 'dev', enabled: true }),
		row('3', '127.0.0.1', 'mod.test', {
			group: 'dev',
			note: 'old',
			enabled: true,
		}),
		row('4', '127.0.0.1', 'gone.test', { group: 'dev', enabled: true }),
	]
	const next = [
		row('1', '127.0.0.1', 'SAME.TEST.', { group: 'dev', enabled: true }),
		row('2', '127.0.0.1', 'toggle.test', { group: 'dev', enabled: false }),
		row('3', '10.0.0.9', 'mod.test', {
			group: 'dev',
			note: 'new',
			enabled: false,
		}),
		row('5', '::1', 'added.test', { group: 'dev', enabled: true }),
	]

	const diff = diffHostsRows(current, next)
	assert.equal(diff.added, 1)
	assert.equal(diff.removed, 1)
	assert.equal(diff.toggled, 1)
	assert.equal(diff.modified, 1)
	assert.equal(diff.unchanged, 1)
	assert.deepEqual(
		diff.entries.map((e) => [e.kind, e.after?.host ?? e.before?.host]),
		[
			['toggled', 'toggle.test'],
			['modified', 'mod.test'],
			['removed', 'gone.test'],
			['added', 'added.test'],
		]
	)
})

test('validateRemoteHostsUrl enforces https and blocks local, private, credentialed, and non-https URLs', () => {
	const valid = validateRemoteHostsUrl(
		'https://raw.githubusercontent.com/a/b/hosts'
	)
	assert.equal(valid.ok, true)
	if (valid.ok) {
		assert.equal(valid.hostname, 'raw.githubusercontent.com')
	}
	assert.equal(
		deriveRemoteGroupName('https://raw.githubusercontent.com/a/b/hosts'),
		'raw.githubusercontent.com'
	)
	assert.equal(deriveRemoteGroupName('http://bad.example/hosts'), 'remote')

	assert.deepEqual(validateRemoteHostsUrl(''), { ok: false, code: 'empty' })
	assert.deepEqual(validateRemoteHostsUrl('   '), { ok: false, code: 'empty' })
	assert.deepEqual(validateRemoteHostsUrl('https://example.com/a b'), {
		ok: false,
		code: 'invalid_url',
	})
	assert.deepEqual(validateRemoteHostsUrl('not a url'), {
		ok: false,
		code: 'invalid_url',
	})

	for (const url of [
		'http://example.com/hosts',
		'file:///etc/hosts',
		'data:text/plain,127.0.0.1%20a.b',
		'javascript:alert(1)',
	]) {
		assert.deepEqual(
			validateRemoteHostsUrl(url),
			{ ok: false, code: 'unsupported_scheme' },
			url
		)
	}

	for (const url of [
		'https://user:pass@example.com/hosts',
		'https://token@example.com/hosts',
	]) {
		assert.deepEqual(
			validateRemoteHostsUrl(url),
			{ ok: false, code: 'credentials_not_allowed' },
			url
		)
	}

	for (const url of [
		'https://localhost/hosts',
		'https://app.localhost/hosts',
		'https://127.0.0.1/hosts',
		'https://127.42.0.9/hosts',
		'https://0.0.0.0/hosts',
		'https://[::1]/hosts',
		'https://[::]/hosts',
		'https://[fe80::1]/hosts',
		'https://[fd00::1]/hosts',
		'https://[::ffff:127.0.0.1]/hosts',
		'https://169.254.169.254/latest/meta-data',
		'https://10.0.0.1/hosts',
		'https://172.16.0.1/hosts',
		'https://192.168.1.1/hosts',
	]) {
		assert.deepEqual(
			validateRemoteHostsUrl(url),
			{ ok: false, code: 'blocked_host' },
			url
		)
	}
})

test('normalizeIpGroupKey trims and lowercases IPv6 addresses', () => {
	assert.equal(normalizeIpGroupKey('  127.0.0.1 '), '127.0.0.1')
	assert.equal(normalizeIpGroupKey('2001:DB8::1'), '2001:db8::1')
	assert.equal(normalizeIpGroupKey('   '), '__empty__')
})

test('groupHostsRowsByIp preserves first-seen order and aggregates counts and profiles', () => {
	const rows = [
		row('1', '127.0.0.1', 'api.dev.test', { group: 'dev', enabled: true }),
		row('2', '2001:DB8::1', 'v6a.test', { group: 'staging', enabled: false }),
		row('3', '127.0.0.1', 'web.dev.test', { group: 'web', enabled: false }),
		row('4', '2001:db8::1', 'v6b.test', { group: 'staging', enabled: false }),
		row('5', '127.0.0.1', 'admin.dev.test', { group: 'dev', enabled: true }),
		row('6', '10.0.0.5', 'solo.test', { group: '', enabled: true }),
	]

	const groups = groupHostsRowsByIp(rows)
	assert.deepEqual(
		groups.map((g) => g.key),
		['127.0.0.1', '2001:db8::1', '10.0.0.5']
	)
	assert.equal(groups[0].totalCount, 3)
	assert.equal(groups[0].enabledCount, 2)
	assert.equal(groups[0].allEnabled, false)
	assert.equal(groups[0].noneEnabled, false)
	assert.deepEqual(groups[0].groups, ['dev', 'web'])
	assert.deepEqual(
		groups[0].rows.map((r) => r.id),
		['1', '3', '5']
	)

	assert.equal(groups[1].totalCount, 2)
	assert.equal(groups[1].enabledCount, 0)
	assert.equal(groups[1].allEnabled, false)
	assert.equal(groups[1].noneEnabled, true)
	assert.deepEqual(groups[1].groups, ['staging'])

	assert.equal(groups[2].totalCount, 1)
	assert.equal(groups[2].enabledCount, 1)
	assert.equal(groups[2].allEnabled, true)
	assert.equal(groups[2].noneEnabled, false)
	assert.deepEqual(groups[2].groups, [])
})

test('updateHostsRowsIp, toggleHostsRowsByIds, and removeHostsRowsByIds operate immutably by id set', () => {
	const original = [
		row('1', '127.0.0.1', 'a.test', { enabled: true }),
		row('2', '127.0.0.1', 'b.test', { enabled: false }),
		row('3', '10.0.0.2', 'c.test', { enabled: true }),
	]
	const snapshot = structuredClone(original)
	const ids = new Set(['1', '2'])

	const renamed = updateHostsRowsIp(original, ids, '  192.168.1.9  ')
	assert.deepEqual(original, snapshot)
	assert.deepEqual(
		renamed.map((r) => r.ip),
		['192.168.1.9', '192.168.1.9', '10.0.0.2']
	)

	const toggled = toggleHostsRowsByIds(renamed, ids, true)
	assert.deepEqual(
		toggled.map((r) => r.enabled),
		[true, true, true]
	)

	const removed = removeHostsRowsByIds(toggled, ids)
	assert.deepEqual(
		removed.map((r) => r.id),
		['3']
	)
})

test('serializeHostsToSource compactByIp chunks by host count and line length, preserves notes, and round-trips losslessly', () => {
	const entries = [
		...Array.from({ length: MAX_HOSTS_PER_LINE + 2 }, (_, idx) => ({
			ip: '127.0.0.1',
			host: `svc-${idx + 1}.local.test`,
			note: 'shared local',
			group: 'Local dev',
			enabled: true,
			imported: false,
		})),
		{
			ip: '127.0.0.1',
			host: 'special.local.test',
			note: 'distinct note',
			group: 'Local dev',
			enabled: true,
			imported: false,
		},
		{
			ip: '127.0.0.1',
			host: 'paused.local.test',
			note: 'shared local',
			group: 'Local dev',
			enabled: false,
			imported: false,
		},
		{
			ip: '2001:DB8::1',
			host: 'v6-one.local.test',
			note: '',
			group: 'Local dev',
			enabled: true,
			imported: false,
		},
		{
			ip: '2001:db8::1',
			host: 'v6-two.local.test',
			note: '',
			group: 'Local dev',
			enabled: true,
			imported: false,
		},
		...Array.from({ length: 5 }, (_, idx) => ({
			ip: '10.20.30.40',
			host: `${'a'.repeat(45)}-long-${idx + 1}.example.test`,
			note: '',
			group: 'Length cap',
			enabled: true,
			imported: false,
		})),
	]

	const compact = serializeHostsToSource(entries, { compactByIp: true })
	const lines = compact
		.split('\n')
		.filter((line) => line.length > 0 && !line.startsWith('# group:'))

	// First chunk has MAX_HOSTS_PER_LINE hosts; remaining 2 wrap to the next line.
	assert.ok(
		lines[0].includes('svc-1.local.test') &&
			lines[0].includes(`svc-${MAX_HOSTS_PER_LINE}.local.test`)
	)
	assert.ok(!lines[0].includes(`svc-${MAX_HOSTS_PER_LINE + 1}.local.test`))
	assert.ok(
		lines[1].includes(`svc-${MAX_HOSTS_PER_LINE + 1}.local.test`) &&
			lines[1].includes(`svc-${MAX_HOSTS_PER_LINE + 2}.local.test`)
	)
	assert.ok(lines[0].endsWith('# shared local'))
	assert.ok(lines[1].endsWith('# shared local'))
	// Distinct note and disabled entry stay on separate lines.
	assert.ok(
		lines.some(
			(l) => l.includes('special.local.test') && l.endsWith('# distinct note')
		)
	)
	assert.ok(
		lines.some(
			(l) => l.startsWith('# 127.0.0.1') && l.includes('paused.local.test')
		)
	)
	// Case-insensitive IPv6 entries merge onto one line.
	assert.ok(
		lines.some(
			(l) => l.includes('v6-one.local.test') && l.includes('v6-two.local.test')
		)
	)
	// Every generated compact line respects MAX_HOSTS_LINE_LENGTH.
	for (const line of lines) {
		assert.ok(
			line.length <= MAX_HOSTS_LINE_LENGTH,
			`line exceeded cap (${line.length}): ${line}`
		)
	}

	// Lossless round-trip through parseHostsSourceText (normalized IPv6 casing preserved as first-seen).
	const parsed = parseHostsSourceText(compact)
	assert.deepEqual(parsed.errors, [])
	assert.deepEqual(parsed.skippedLines, [])
	assert.equal(parsed.rows.length, entries.length)
	assert.deepEqual(
		parsed.rows.map((r) => [
			normalizeIpGroupKey(r.ip),
			r.host,
			r.note,
			r.group,
			r.enabled,
		]),
		entries.map((e) => [
			normalizeIpGroupKey(e.ip),
			e.host,
			e.note,
			e.group,
			e.enabled,
		])
	)
})
