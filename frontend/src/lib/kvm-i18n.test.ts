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

function collectKvmSourceFiles(root: string): string[] {
	const files = [join(root, 'frontend/src/routes/kvm.tsx')]
	const componentsDir = join(root, 'frontend/src/components/settings/kvm')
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

test('kvm i18n keys match 1-to-1 across en, zh-CN, and zh-TW with identical placeholders', () => {
	const root = findRepoRoot()
	const localeMaps = new Map<string, Map<string, string>>()

	for (const locale of LOCALES) {
		const json = loadLocaleJson(root, locale)
		const navKvm = json?.nav?.kvm
		assert.equal(typeof navKvm, 'string', `${locale}: missing nav.kvm`)
		assert.ok(navKvm.trim().length > 0, `${locale}: empty nav.kvm`)

		const kvmSection = json?.settings?.kvm
		assert.ok(
			kvmSection && typeof kvmSection === 'object',
			`${locale}: missing settings.kvm section`
		)

		const flat = flattenLeaves(kvmSection, 'settings.kvm')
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
			`${locale}: settings.kvm keys drifted from en`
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

test('every kvm UI translation key exists and no orphaned kvm keys remain', () => {
	const root = findRepoRoot()
	const enJson = loadLocaleJson(root, 'en')
	const definedKeys = new Set(
		flattenLeaves(enJson.settings.kvm, 'settings.kvm').keys()
	)

	const referencedKeys = new Set<string>()
	const keyRegex = /['"`](settings\.kvm\.[a-zA-Z0-9_.]+)['"`]/g

	for (const filePath of collectKvmSourceFiles(root)) {
		const source = readFileSync(filePath, 'utf8')
		for (const match of source.matchAll(keyRegex)) {
			referencedKeys.add(match[1])
		}
	}

	// Dynamic edge lookup `settings.kvm.edges.${edge}` references all 4 edges
	for (const edge of ['left', 'right', 'top', 'bottom']) {
		referencedKeys.add(`settings.kvm.edges.${edge}`)
	}

	const missing = [...referencedKeys].filter((k) => !definedKeys.has(k)).sort()
	const unused = [...definedKeys].filter((k) => !referencedKeys.has(k)).sort()

	assert.deepEqual(missing, [], `Missing kvm i18n keys: ${missing.join(', ')}`)
	assert.deepEqual(unused, [], `Unused kvm i18n keys: ${unused.join(', ')}`)
})
