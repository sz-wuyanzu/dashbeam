import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

const LOCALES = ['en', 'zh-CN', 'zh-TW'] as const

const CHAT_SOURCE_FILES = [
	'frontend/src/routes/chat.tsx',
	'frontend/src/routes/overview.tsx',
	'frontend/src/components/chat/ChatMessageBody.tsx',
	'frontend/src/components/chat/ChatPendingImagesStrip.tsx',
	'frontend/src/components/chat/ChatPhotoPermissionDialog.tsx',
	'frontend/src/components/chat/ChatSearchBar.tsx',
	'frontend/src/components/chat/GroupChatDialogs.tsx',
	'frontend/src/components/chat/ForwardMessagesDialog.tsx',
	'frontend/src/components/chat/ChatGlobalSync.tsx',
	'frontend/src/components/pairing/PairedInviteDialog.tsx',
	'frontend/src/components/floating/useFloatingDelivery.ts',
	'frontend/src/components/floating/FloatingBallBridge.tsx',
] as const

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

test('chat and overview i18n keys match 1-to-1 across en, zh-CN, and zh-TW with identical placeholders', () => {
	const root = findRepoRoot()
	const localeMaps = new Map<string, Map<string, string>>()

	for (const locale of LOCALES) {
		const json = loadLocaleJson(root, locale)
		const flat = new Map<string, string>()

		for (const section of ['chat', 'overview'] as const) {
			const block = json?.[section]
			assert.ok(
				block && typeof block === 'object',
				`${locale}: missing ${section} section`
			)
			flattenLeaves(block, section, flat)
		}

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
			`${locale}: chat/overview keys drifted from en`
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

test('every chat and overview UI translation key exists and no orphaned chat/overview keys remain', () => {
	const root = findRepoRoot()
	const enJson = loadLocaleJson(root, 'en')
	const definedKeys = new Set<string>([
		...flattenLeaves(enJson.chat, 'chat').keys(),
		...flattenLeaves(enJson.overview, 'overview').keys(),
	])

	const referencedKeys = new Set<string>()
	const keyRegex = /['"`](?:common:)?((?:chat|overview)\.[a-zA-Z0-9_.]+)['"`]/g

	for (const relPath of CHAT_SOURCE_FILES) {
		const source = readFileSync(join(root, relPath), 'utf8')
		for (const match of source.matchAll(keyRegex)) {
			referencedKeys.add(match[1])
		}
	}

	const missing = [...referencedKeys].filter((k) => !definedKeys.has(k)).sort()
	const unused = [...definedKeys].filter((k) => !referencedKeys.has(k)).sort()

	assert.deepEqual(
		missing,
		[],
		`Missing chat/overview i18n keys: ${missing.join(', ')}`
	)
	assert.deepEqual(
		unused,
		[],
		`Unused chat/overview i18n keys: ${unused.join(', ')}`
	)
})
