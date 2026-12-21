import assert from 'node:assert/strict'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const LOCALES = ['en', 'zh-CN', 'zh-TW'] as const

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

function flattenLeaves(
	node: unknown,
	prefix: string,
	out: Map<string, string> = new Map()
): Map<string, string> {
	if (typeof node === 'string') {
		out.set(prefix, node)
		return out
	}
	if (node && typeof node === 'object' && !Array.isArray(node)) {
		for (const [k, v] of Object.entries(node as Record<string, unknown>)) {
			flattenLeaves(v, `${prefix}.${k}`, out)
		}
		return out
	}
	throw new Error(
		`Unexpected non-string/non-object value at locale key ${prefix}`
	)
}

function extractPlaceholders(text: string): string[] {
	const matches = text.match(/\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g) ?? []
	return [...new Set(matches.map((m) => m.slice(2, -2).trim()))].sort()
}

function loadLocaleJson(root: string, locale: string): Record<string, any> {
	const path = join(root, 'frontend/src/locales', locale, 'common.json')
	return JSON.parse(readFileSync(path, 'utf8')) as Record<string, any>
}

function collectHostsSourceFiles(root: string): string[] {
	const files = [join(root, 'frontend/src/routes/hosts.tsx')]
	const componentsDir = join(root, 'frontend/src/components/settings/hosts')
	for (const entry of readdirSync(componentsDir, { withFileTypes: true })) {
		if (
			entry.isFile() &&
			(entry.name.endsWith('.ts') || entry.name.endsWith('.tsx'))
		) {
			files.push(join(componentsDir, entry.name))
		}
	}
	return files
}

test('hosts i18n keys match 1-to-1 across en, zh-CN, and zh-TW with identical placeholders', () => {
	const root = findRepoRoot()
	const localeMaps = new Map<string, Map<string, string>>()

	for (const locale of LOCALES) {
		const json = loadLocaleJson(root, locale)
		const navHosts = json?.nav?.hosts
		assert.equal(typeof navHosts, 'string', `${locale}: missing nav.hosts`)
		assert.ok(navHosts.trim().length > 0, `${locale}: empty nav.hosts`)

		const hostsSection = json?.settings?.hosts
		assert.ok(
			hostsSection && typeof hostsSection === 'object',
			`${locale}: missing settings.hosts section`
		)

		const flat = flattenLeaves(hostsSection, 'settings.hosts')
		for (const [key, value] of flat.entries()) {
			assert.ok(
				value.trim().length > 0,
				`${locale}: empty translation at ${key}`
			)
		}
		localeMaps.set(locale, flat)
	}

	const enMap = localeMaps.get('en')!
	const enKeys = [...enMap.keys()].sort()

	for (const locale of LOCALES.slice(1)) {
		const map = localeMaps.get(locale)!
		const keys = [...map.keys()].sort()
		assert.deepEqual(
			keys,
			enKeys,
			`${locale}: settings.hosts keys drifted from en`
		)

		for (const key of enKeys) {
			const enPlaceholders = extractPlaceholders(enMap.get(key)!)
			const localePlaceholders = extractPlaceholders(map.get(key)!)
			assert.deepEqual(
				localePlaceholders,
				enPlaceholders,
				`${locale}: placeholder mismatch at ${key}`
			)
		}
	}
})

test('every hosts UI translation key exists and no orphaned hosts keys remain', () => {
	const root = findRepoRoot()
	const enJson = loadLocaleJson(root, 'en')
	const definedKeys = new Set(
		flattenLeaves(enJson.settings.hosts, 'settings.hosts').keys()
	)

	const referencedKeys = new Set<string>()
	const keyRegex = /['"`](settings\.hosts\.[a-zA-Z0-9_.]+)['"`]/g

	for (const filePath of collectHostsSourceFiles(root)) {
		const source = readFileSync(filePath, 'utf8')
		for (const match of source.matchAll(keyRegex)) {
			referencedKeys.add(match[1])
		}
	}

	const missing = [...referencedKeys].filter((k) => !definedKeys.has(k)).sort()
	const unused = [...definedKeys].filter((k) => !referencedKeys.has(k)).sort()

	assert.deepEqual(
		missing,
		[],
		`Missing hosts i18n keys: ${missing.join(', ')}`
	)
	assert.deepEqual(unused, [], `Unused hosts i18n keys: ${unused.join(', ')}`)
})

test('backups retention copy in all locales stays in sync with Rust BACKUPS_KEPT constant', () => {
	const root = findRepoRoot()
	const storeSource = readFileSync(
		join(root, 'src-tauri/src/hosts/store.rs'),
		'utf8'
	)
	const match = storeSource.match(
		/const\s+BACKUPS_KEPT\s*:\s*usize\s*=\s*(\d+)/
	)
	assert.ok(match, 'Could not find BACKUPS_KEPT constant in hosts/store.rs')
	const backupsKept = match[1]

	for (const locale of LOCALES) {
		const json = loadLocaleJson(root, locale)
		const desc: string = json.settings.hosts.backupsDialog.description
		assert.ok(
			desc.includes(backupsKept),
			`${locale}: settings.hosts.backupsDialog.description ("${desc}") must mention BACKUPS_KEPT=${backupsKept}`
		)
	}
})
