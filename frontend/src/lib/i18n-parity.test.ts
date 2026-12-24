import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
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
	prefix = '',
	out: Map<string, string> = new Map()
): Map<string, string> {
	if (typeof node === 'string') {
		out.set(prefix, node)
		return out
	}
	if (node && typeof node === 'object' && !Array.isArray(node)) {
		for (const [k, v] of Object.entries(node as Record<string, unknown>)) {
			const nextKey = prefix ? `${prefix}.${k}` : k
			flattenLeaves(v, nextKey, out)
		}
		return out
	}
	throw new Error(
		`Unexpected non-string/non-object value at locale key ${prefix || '<root>'}`
	)
}

function extractPlaceholders(text: string): string[] {
	const matches = text.match(/\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g) ?? []
	return [...new Set(matches.map((m) => m.slice(2, -2).trim()))].sort()
}

function loadLocaleJson(root: string, locale: string): unknown {
	const path = join(root, 'frontend/src/locales', locale, 'common.json')
	return JSON.parse(readFileSync(path, 'utf8'))
}

test('all locale common.json files load cleanly and contain non-empty string leaves', () => {
	const root = findRepoRoot()

	for (const locale of LOCALES) {
		const json = loadLocaleJson(root, locale)
		assert.ok(
			json && typeof json === 'object' && !Array.isArray(json),
			`${locale}: common.json root must be an object`
		)
		const flat = flattenLeaves(json)
		assert.ok(flat.size > 0, `${locale}: common.json has no leaf keys`)
		for (const [key, value] of flat.entries()) {
			assert.equal(
				typeof value,
				'string',
				`${locale}: non-string translation at ${key}`
			)
			assert.ok(
				value.trim().length > 0,
				`${locale}: empty translation at ${key}`
			)
		}
	}
})

test('every en leaf key exists in zh-CN and zh-TW with identical placeholders', () => {
	const root = findRepoRoot()
	const localeMaps = new Map<string, Map<string, string>>()

	for (const locale of LOCALES) {
		localeMaps.set(locale, flattenLeaves(loadLocaleJson(root, locale)))
	}

	const enMap = localeMaps.get('en')!
	const enKeys = [...enMap.keys()].sort()

	for (const locale of LOCALES.slice(1)) {
		const map = localeMaps.get(locale)!
		const missing: string[] = []
		const empty: string[] = []
		const placeholderMismatches: string[] = []

		for (const key of enKeys) {
			if (!map.has(key)) {
				missing.push(key)
				continue
			}
			const value = map.get(key)!
			if (value.trim().length === 0) {
				empty.push(key)
				continue
			}
			const enPlaceholders = extractPlaceholders(enMap.get(key)!)
			const localePlaceholders = extractPlaceholders(value)
			if (
				enPlaceholders.length !== localePlaceholders.length ||
				enPlaceholders.some((token, i) => token !== localePlaceholders[i])
			) {
				placeholderMismatches.push(
					`${key} (en: [${enPlaceholders.join(', ')}], ${locale}: [${localePlaceholders.join(', ')}])`
				)
			}
		}

		assert.deepEqual(
			missing,
			[],
			`${locale}: missing ${missing.length} key(s) from en: ${missing.join(', ')}`
		)
		assert.deepEqual(
			empty,
			[],
			`${locale}: empty translation at key(s): ${empty.join(', ')}`
		)
		assert.deepEqual(
			placeholderMismatches,
			[],
			`${locale}: placeholder mismatch at ${placeholderMismatches.join('; ')}`
		)
	}
})
