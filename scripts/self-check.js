import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, readdirSync, readFileSync, rmSync } from 'node:fs'
import { join } from 'node:path'

const args = new Set(process.argv.slice(2))
const hostsOnly = args.has('--hosts')
const fullMode = args.has('--full')

const pnpmCmd = process.platform === 'win32' ? 'pnpm.cmd' : 'pnpm'
const systemHostsPath =
	process.platform === 'win32'
		? join(
				process.env.SystemRoot || 'C:\\Windows',
				'System32',
				'drivers',
				'etc',
				'hosts'
			)
		: '/etc/hosts'

function sha256OfFile(filePath) {
	if (!existsSync(filePath)) return null
	try {
		return createHash('sha256').update(readFileSync(filePath)).digest('hex')
	} catch {
		return null
	}
}

function runCommand(command, commandArgs) {
	const result = spawnSync(command, commandArgs, {
		stdio: 'inherit',
		shell: false,
	})
	if (result.error) {
		throw result.error
	}
	return result.status ?? 1
}

function runHostsLibTests() {
	const outputDir = 'tmp/lib-test-dist'
	const tscBin = join('node_modules', 'typescript', 'bin', 'tsc')
	rmSync(outputDir, { recursive: true, force: true })

	const compileStatus = runCommand(process.execPath, [
		tscBin,
		'-p',
		'tsconfig.lib-test.json',
	])
	if (compileStatus !== 0) return compileStatus

	const libDir = join(outputDir, 'frontend/src/lib')
	const hostsTests = readdirSync(libDir)
		.filter((name) => name.startsWith('hosts-') && name.endsWith('.test.js'))
		.sort()
		.map((name) => join(libDir, name))

	if (hostsTests.length === 0) {
		console.error(`No hosts-*.test.js files found in ${libDir}`)
		return 1
	}

	return runCommand(process.execPath, ['--test', ...hostsTests])
}

const steps = hostsOnly
	? [
			{
				name: 'Format check (Biome + rustfmt)',
				run: () => runCommand(pnpmCmd, ['format:check']),
			},
			{
				name: 'Lint & TypeScript check',
				run: () => runCommand(pnpmCmd, ['lint']),
			},
			{
				name: 'Frontend Hosts unit, parity & i18n tests',
				run: runHostsLibTests,
			},
			{
				name: 'Rust Hosts unit, lifecycle, fault & IPC contract tests',
				run: () =>
					runCommand('cargo', [
						'test',
						'--manifest-path',
						'src-tauri/Cargo.toml',
						'--lib',
						'hosts::',
					]),
			},
		]
	: [
			{
				name: 'Format check (Biome + rustfmt)',
				run: () => runCommand(pnpmCmd, ['format:check']),
			},
			{
				name: 'Lint & TypeScript check',
				run: () => runCommand(pnpmCmd, ['lint']),
			},
			{
				name: 'Frontend lib & store tests (incl. Hosts parity & i18n)',
				run: () => runCommand(pnpmCmd, ['test:lib']),
			},
			{
				name: 'Rust Tauri backend tests (incl. Hosts suite)',
				run: () =>
					runCommand('cargo', [
						'test',
						'--manifest-path',
						'src-tauri/Cargo.toml',
						'--lib',
						// Public iroh relay e2e relies on external network access;
						// it stays covered by CI and can be run explicitly.
						'--',
						'--skip',
						'fetch_ticket_metadata_command_e2e',
					]),
			},
			{
				name: 'Rust engine core unit tests',
				run: () =>
					runCommand('cargo', [
						'test',
						'--manifest-path',
						'engine/Cargo.toml',
						'-p',
						'sendme-protocol',
						'-p',
						'sendme-native',
						'--lib',
						'--',
						'--skip',
						'test_fetch_metadata_e2e',
					]),
			},
			{
				name: 'Frontend production build (tsc -b && vite build)',
				run: () => runCommand(pnpmCmd, ['build']),
			},
			...(fullMode
				? [
						{
							name: 'Rust Tauri clippy check',
							run: () =>
								runCommand('cargo', [
									'clippy',
									'--manifest-path',
									'src-tauri/Cargo.toml',
									'--lib',
									'--tests',
								]),
						},
						{
							name: 'Rust engine full integration tests',
							run: () =>
								runCommand('cargo', [
									'test',
									'--manifest-path',
									'engine/Cargo.toml',
									'--',
									'--test-threads=1',
								]),
						},
					]
				: []),
		]

const hostsHashBefore = sha256OfFile(systemHostsPath)
const results = []
let failed = false

console.log(
	`\n=== DashBeam Self-Check (${hostsOnly ? 'hosts' : fullMode ? 'full' : 'standard'}) ===`
)
if (hostsHashBefore) {
	console.log(`System hosts guard (${systemHostsPath}): ${hostsHashBefore}`)
}

for (const step of steps) {
	const startedAt = Date.now()
	console.log(`\n--> ${step.name}`)
	const status = step.run()
	const elapsedSec = ((Date.now() - startedAt) / 1000).toFixed(2)
	const ok = status === 0
	results.push({ name: step.name, ok, elapsedSec })
	if (!ok) {
		failed = true
		console.error(`FAIL: ${step.name} (exit ${status}, ${elapsedSec}s)`)
		break
	}
	console.log(`PASS: ${step.name} (${elapsedSec}s)`)
}

const hostsHashAfter = sha256OfFile(systemHostsPath)
if (hostsHashBefore !== null && hostsHashBefore !== hostsHashAfter) {
	failed = true
	results.push({
		name: `System hosts integrity guard (${systemHostsPath})`,
		ok: false,
		elapsedSec: '0.00',
	})
	console.error(
		`\nFAIL: ${systemHostsPath} changed during self-check!\n  before: ${hostsHashBefore}\n  after:  ${hostsHashAfter}`
	)
} else if (hostsHashBefore !== null) {
	results.push({
		name: `System hosts untouched (${systemHostsPath})`,
		ok: true,
		elapsedSec: '0.00',
	})
}

console.log('\n=== Self-Check Summary ===')
for (const item of results) {
	console.log(
		`  [${item.ok ? 'PASS' : 'FAIL'}] ${item.name} (${item.elapsedSec}s)`
	)
}

if (failed) {
	process.exit(1)
}
