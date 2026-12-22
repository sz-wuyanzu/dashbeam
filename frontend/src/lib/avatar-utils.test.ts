import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { describe, it } from 'node:test'
import { fileURLToPath } from 'node:url'
import {
	CHAT_MESSAGE_GROUP_WINDOW_MS,
	clampAvatarCropOffset,
	estimateBase64DecodedBytes,
	getAvatarGradient,
	getAvatarMonogram,
	normalizeEndpointId,
	shouldGroupConsecutiveChatMessage,
	stripDataUrlPrefix,
} from './avatar-utils.js'

const LOCALES = ['en', 'zh-CN', 'zh-TW'] as const

const NEW_DEVICE_PROFILE_KEYS = [
	'avatarUpload',
	'avatarChange',
	'avatarReset',
	'avatarDialogTitle',
	'avatarDialogDesc',
	'avatarCropArea',
	'avatarCropHint',
	'avatarFormatHint',
	'avatarChooseAnother',
	'avatarSave',
	'avatarSaved',
	'avatarSaveFailed',
	'avatarResetSuccess',
	'avatarInvalidType',
	'avatarFileTooLarge',
	'avatarLoadFailed',
	'avatarZoom',
	'avatarZoomIn',
	'avatarZoomOut',
	'avatarRecenter',
	'syncedNameBadge',
	'syncedNameHint',
	'clearAlias',
	'aliasCleared',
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

function extractPlaceholders(text: string): string[] {
	const matches = text.match(/\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g) ?? []
	return [...new Set(matches.map((m) => m.slice(2, -2).trim()))].sort()
}

describe('avatar-utils', () => {
	it('normalizes endpoint ids consistently', () => {
		assert.equal(normalizeEndpointId('  AbCdEf12  '), 'abcdef12')
		assert.equal(normalizeEndpointId(null), '')
		assert.equal(normalizeEndpointId(undefined), '')
	})

	it('generates clean monograms for CJK, Latin, emoji, and empty names', () => {
		assert.equal(getAvatarMonogram('张三的电脑'), '张')
		assert.equal(getAvatarMonogram('MacBook Pro'), 'MP')
		assert.equal(getAvatarMonogram('work_laptop'), 'WL')
		assert.equal(getAvatarMonogram('iPhone'), 'I')
		assert.equal(getAvatarMonogram('   '), '?')
		assert.equal(getAvatarMonogram(null), '?')
		assert.equal(getAvatarMonogram('🚀 Rocket'), '🚀')
	})

	it('returns deterministic gradient palette entries for identical seeds', () => {
		const a = getAvatarGradient('ABCDEF0123')
		const b = getAvatarGradient('abcdef0123')
		assert.deepEqual(a, b)
		assert.ok(a.from.startsWith('#'))
		assert.ok(a.to.startsWith('#'))
	})

	it('groups consecutive chat messages within 2 minutes on the same side and day', () => {
		const base = new Date(2026, 5, 10, 14, 30, 0, 0).getTime()
		const prev = {
			senderKey: 'AAAA',
			direction: 'receive' as const,
			createdAtMs: base,
		}

		// Same sender, 1 second later -> grouped
		assert.equal(
			shouldGroupConsecutiveChatMessage(prev, {
				senderKey: 'aaaa',
				direction: 'receive',
				createdAtMs: base + 1_000,
			}),
			true
		)

		// Exactly at 2-minute boundary -> grouped
		assert.equal(
			shouldGroupConsecutiveChatMessage(prev, {
				senderKey: 'aaaa',
				direction: 'receive',
				createdAtMs: base + CHAT_MESSAGE_GROUP_WINDOW_MS,
			}),
			true
		)

		// 1 ms past 2-minute boundary -> NOT grouped
		assert.equal(
			shouldGroupConsecutiveChatMessage(prev, {
				senderKey: 'aaaa',
				direction: 'receive',
				createdAtMs: base + CHAT_MESSAGE_GROUP_WINDOW_MS + 1,
			}),
			false
		)

		// Different sender -> NOT grouped
		assert.equal(
			shouldGroupConsecutiveChatMessage(prev, {
				senderKey: 'bbbb',
				direction: 'receive',
				createdAtMs: base + 5_000,
			}),
			false
		)

		// Different direction -> NOT grouped
		assert.equal(
			shouldGroupConsecutiveChatMessage(prev, {
				senderKey: 'aaaa',
				direction: 'send',
				createdAtMs: base + 5_000,
			}),
			false
		)

		// Backward timestamp -> NOT grouped
		assert.equal(
			shouldGroupConsecutiveChatMessage(prev, {
				senderKey: 'aaaa',
				direction: 'receive',
				createdAtMs: base - 1_000,
			}),
			false
		)

		// Crossing local midnight within 2 minutes -> NOT grouped
		const beforeMidnight = new Date(2026, 5, 10, 23, 59, 30, 0).getTime()
		const afterMidnight = new Date(2026, 5, 11, 0, 0, 15, 0).getTime()
		assert.equal(
			shouldGroupConsecutiveChatMessage(
				{
					senderKey: 'aaaa',
					direction: 'send',
					createdAtMs: beforeMidnight,
				},
				{
					senderKey: 'aaaa',
					direction: 'send',
					createdAtMs: afterMidnight,
				}
			),
			false
		)
	})

	it('clamps avatar crop offsets within image bounds', () => {
		// 400x200 landscape image in 200x200 viewport at scale 1 -> display 400x200 -> maxOffsetX=100, maxOffsetY=0
		const clamped = clampAvatarCropOffset(400, 200, 200, 1, 999, -50)
		assert.equal(clamped.displayWidth, 400)
		assert.equal(clamped.displayHeight, 200)
		assert.equal(clamped.offsetX, 100)
		assert.equal(clamped.offsetY, 0)

		// At scale 2 -> display 800x400 -> maxOffsetX=300, maxOffsetY=100
		const zoomed = clampAvatarCropOffset(400, 200, 200, 2, -500, 150)
		assert.equal(zoomed.offsetX, -300)
		assert.equal(zoomed.offsetY, 100)
	})

	it('strips data URL prefixes and estimates decoded base64 byte lengths accurately', () => {
		assert.equal(
			stripDataUrlPrefix('data:image/webp;base64,UklGRg=='),
			'UklGRg=='
		)
		assert.equal(stripDataUrlPrefix('UklGRg=='), 'UklGRg==')
		assert.equal(estimateBase64DecodedBytes(''), 0)
		assert.equal(estimateBase64DecodedBytes('AAAA'), 3)
		assert.equal(estimateBase64DecodedBytes('AAA='), 2)
		assert.equal(estimateBase64DecodedBytes('AA=='), 1)
	})

	it('has complete 3-locale parity for all new device avatar and alias i18n keys', () => {
		const root = findRepoRoot()
		const devicesByLocale = new Map<string, Record<string, unknown>>()

		for (const locale of LOCALES) {
			const path = join(root, 'frontend/src/locales', locale, 'common.json')
			const json = JSON.parse(readFileSync(path, 'utf8')) as {
				settings?: { devices?: Record<string, unknown> }
			}
			const devices = json.settings?.devices
			assert.ok(devices, `Missing settings.devices in ${locale}/common.json`)
			devicesByLocale.set(locale, devices)
		}

		const enDevices = devicesByLocale.get('en')!
		for (const key of NEW_DEVICE_PROFILE_KEYS) {
			const enVal = enDevices[key]
			assert.equal(
				typeof enVal,
				'string',
				`Missing or non-string settings.devices.${key} in en`
			)
			assert.ok(
				(enVal as string).trim().length > 0,
				`Empty settings.devices.${key} in en`
			)
			const enPlaceholders = extractPlaceholders(enVal as string)

			for (const locale of LOCALES) {
				if (locale === 'en') continue
				const val = devicesByLocale.get(locale)?.[key]
				assert.equal(
					typeof val,
					'string',
					`Missing or non-string settings.devices.${key} in ${locale}`
				)
				assert.ok(
					(val as string).trim().length > 0,
					`Empty settings.devices.${key} in ${locale}`
				)
				assert.deepEqual(
					extractPlaceholders(val as string),
					enPlaceholders,
					`Placeholder mismatch for settings.devices.${key} in ${locale}`
				)
			}
		}
	})
})
