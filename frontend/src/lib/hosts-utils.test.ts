import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import {
	buildVerifyResultKeys,
	canonicalHost,
	countDraftChanges,
	countValidationErrors,
	deriveHostsActionState,
	extractSortedGroups,
	filterDraftRows,
	type HostsDraftRow,
	hasAnyValidationError,
	isReservedHostname,
	isValidHostname,
	isValidIp,
	isValidIpv4,
	isValidIpv6,
	parseHostsCommandError,
	renderBlockPreviewLines,
	sanitizeSingleLine,
	toDraftRows,
	toSavableEntries,
	validateAllRows,
	validateBatchAdd,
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
