import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
	buildNavigationItems,
	type CommandPaletteItem,
	filterAndGroupCommands,
	isCommandPaletteShortcut,
	isMacLikePlatform,
	maskOtpCode,
	matchesCommandQuery,
	scoreCommandMatch,
} from './command-palette.js'

const SAMPLE_ITEMS: CommandPaletteItem[] = [
	{
		id: 'nav:settings',
		section: 'navigation',
		title: 'Settings',
		subtitle: '/settings',
		keywords: ['preferences', 'theme', '设置', '設定'],
		action: { kind: 'navigate', route: '/settings' },
	},
	{
		id: 'nav:chat',
		section: 'navigation',
		title: 'Chat',
		subtitle: '/chat',
		keywords: ['message', 'group', '聊天', '訊息'],
		action: { kind: 'navigate', route: '/chat' },
	},
	{
		id: 'dev:macbook',
		section: 'devices',
		title: 'MacBook Pro Studio',
		subtitle: 'Laptop macOS · Online',
		keywords: ['dev-1', 'online', 'studio'],
		action: { kind: 'open-chat', chatKind: 'direct', id: 'dev-1' },
	},
	{
		id: 'dev:win',
		section: 'devices',
		title: 'My MacBook Helper',
		subtitle: 'Desktop Windows · Offline',
		keywords: ['dev-2', 'offline'],
		action: { kind: 'open-chat', chatKind: 'direct', id: 'dev-2' },
	},
	{
		id: 'dev:mini',
		section: 'devices',
		title: 'Supermacbook',
		subtitle: 'Desktop macOS · Online',
		keywords: ['dev-3', 'online'],
		action: { kind: 'open-chat', chatKind: 'direct', id: 'dev-3' },
	},
	{
		id: 'host:api',
		section: 'hosts',
		title: 'api.internal.local',
		subtitle: '127.0.0.1 · dev',
		keywords: ['staging', 'macbook'],
		action: { kind: 'open-hosts', query: 'api.internal.local' },
	},
]

describe('scoreCommandMatch and matchesCommandQuery', () => {
	it('supports case-insensitive multi-token AND matching', () => {
		const macbook = SAMPLE_ITEMS[2]
		assert.equal(matchesCommandQuery(macbook, 'macbook online'), true)
		assert.equal(matchesCommandQuery(macbook, 'STUDIO   MACOS'), true)
		assert.equal(matchesCommandQuery(macbook, 'macbook windows'), false)
	})

	it('ranks prefix > word boundary > substring > keyword', () => {
		const prefix = SAMPLE_ITEMS[2] // "MacBook Pro Studio"
		const boundary = SAMPLE_ITEMS[3] // "My MacBook Helper"
		const substring = SAMPLE_ITEMS[4] // "Supermacbook"
		const keyword = SAMPLE_ITEMS[5] // keyword "macbook"

		const prefixScore = scoreCommandMatch(prefix, 'macbook')
		const boundaryScore = scoreCommandMatch(boundary, 'macbook')
		const substringScore = scoreCommandMatch(substring, 'macbook')
		const keywordScore = scoreCommandMatch(keyword, 'macbook')

		assert.ok(prefixScore > boundaryScore)
		assert.ok(boundaryScore > substringScore)
		assert.ok(substringScore > keywordScore)
		assert.ok(keywordScore > 0)
	})

	it('matches Chinese and English keywords', () => {
		const settings = SAMPLE_ITEMS[0]
		const chat = SAMPLE_ITEMS[1]
		assert.equal(matchesCommandQuery(settings, '设置'), true)
		assert.equal(matchesCommandQuery(settings, '設定'), true)
		assert.equal(matchesCommandQuery(settings, 'preferences'), true)
		assert.equal(matchesCommandQuery(chat, '聊天'), true)
		assert.equal(matchesCommandQuery(chat, '訊息'), true)
	})
})

describe('filterAndGroupCommands', () => {
	it('caps sections cleanly when query is empty and omits empty sections', () => {
		const manyDevices: CommandPaletteItem[] = Array.from(
			{ length: 10 },
			(_, idx) => ({
				id: `dev:${idx}`,
				section: 'devices',
				title: `Device ${idx}`,
				keywords: ['device'],
				action: { kind: 'open-chat', chatKind: 'direct', id: `dev-${idx}` },
			})
		)
		const groups = filterAndGroupCommands(manyDevices, '')
		assert.equal(groups.length, 1)
		assert.equal(groups[0].value, 'devices')
		assert.equal(groups[0].items.length, 6)
	})

	it('respects explicit per-section cap overrides', () => {
		const groups = filterAndGroupCommands(SAMPLE_ITEMS, '', { devices: 2 })
		const devicesGroup = groups.find((g) => g.value === 'devices')
		assert.ok(devicesGroup)
		assert.equal(devicesGroup.items.length, 2)
	})

	it('bubbles the strongest matching section to the top when searching', () => {
		const groups = filterAndGroupCommands(SAMPLE_ITEMS, 'api.internal')
		assert.equal(groups.length, 1)
		assert.equal(groups[0].value, 'hosts')
		assert.equal(groups[0].items[0].id, 'host:api')
	})

	it('orders matched items within a section by score descending', () => {
		const groups = filterAndGroupCommands(SAMPLE_ITEMS, 'macbook')
		const devicesGroup = groups.find((g) => g.value === 'devices')
		assert.ok(devicesGroup)
		assert.deepEqual(
			devicesGroup.items.map((item) => item.id),
			['dev:macbook', 'dev:win', 'dev:mini']
		)
	})
})

describe('isCommandPaletteShortcut', () => {
	it('matches Cmd+K on macOS and rejects Ctrl+K on macOS', () => {
		assert.equal(
			isCommandPaletteShortcut({ key: 'k', metaKey: true, isMac: true }),
			true
		)
		assert.equal(
			isCommandPaletteShortcut({ key: 'K', metaKey: true, isMac: true }),
			true
		)
		assert.equal(
			isCommandPaletteShortcut({ key: 'k', ctrlKey: true, isMac: true }),
			false
		)
	})

	it('matches Ctrl+K on Windows/Linux and rejects Cmd+K', () => {
		assert.equal(
			isCommandPaletteShortcut({ key: 'k', ctrlKey: true, isMac: false }),
			true
		)
		assert.equal(
			isCommandPaletteShortcut({ key: 'k', metaKey: true, isMac: false }),
			false
		)
	})

	it('ignores composing, repeat, extra modifiers, and wrong keys', () => {
		assert.equal(
			isCommandPaletteShortcut({
				key: 'k',
				metaKey: true,
				isMac: true,
				isComposing: true,
			}),
			false
		)
		assert.equal(
			isCommandPaletteShortcut({
				key: 'k',
				metaKey: true,
				isMac: true,
				repeat: true,
			}),
			false
		)
		assert.equal(
			isCommandPaletteShortcut({
				key: 'k',
				metaKey: true,
				shiftKey: true,
				isMac: true,
			}),
			false
		)
		assert.equal(
			isCommandPaletteShortcut({
				key: 'k',
				ctrlKey: true,
				altKey: true,
				isMac: false,
			}),
			false
		)
		assert.equal(
			isCommandPaletteShortcut({ key: 'p', metaKey: true, isMac: true }),
			false
		)
	})

	it('detects mac-like platform strings', () => {
		assert.equal(isMacLikePlatform('MacIntel'), true)
		assert.equal(isMacLikePlatform('darwin'), true)
		assert.equal(isMacLikePlatform('Win32'), false)
		assert.equal(isMacLikePlatform('Linux x86_64'), false)
	})
})

describe('buildNavigationItems and secret hygiene', () => {
	it('gates routes strictly by platform capability flags', () => {
		const webItems = buildNavigationItems({
			isTauri: false,
			isMailWatcherSupported: false,
			showKvmSettings: false,
			isHostsSupported: false,
			isPairingCapable: false,
			isKvmTouchpadSupported: false,
		})
		assert.deepEqual(
			webItems.map((item) => item.id),
			['nav:transfer', 'nav:history', 'nav:settings']
		)

		const desktopItems = buildNavigationItems({
			isTauri: true,
			isMailWatcherSupported: true,
			showKvmSettings: true,
			isHostsSupported: true,
			isPairingCapable: true,
			isKvmTouchpadSupported: false,
		})
		assert.deepEqual(
			desktopItems.map((item) => item.id),
			[
				'nav:overview',
				'nav:transfer',
				'nav:chat',
				'nav:mailbox',
				'nav:history',
				'nav:kvm',
				'nav:hosts',
				'nav:settings',
			]
		)

		const mobileTouchpadItems = buildNavigationItems({
			isTauri: true,
			isMailWatcherSupported: true,
			showKvmSettings: false,
			isHostsSupported: false,
			isPairingCapable: true,
			isKvmTouchpadSupported: true,
		})
		assert.ok(mobileTouchpadItems.some((item) => item.id === 'nav:touchpad'))
		assert.ok(!mobileTouchpadItems.some((item) => item.id === 'nav:kvm'))
		assert.ok(!mobileTouchpadItems.some((item) => item.id === 'nav:hosts'))
	})

	it('never emits sensitive credential terms or raw OTP codes in helpers', () => {
		const navItems = buildNavigationItems({
			isTauri: true,
			isMailWatcherSupported: true,
			showKvmSettings: true,
			isHostsSupported: true,
			isPairingCapable: true,
			isKvmTouchpadSupported: true,
		})
		for (const item of navItems) {
			const serialized = JSON.stringify(item).toLowerCase()
			assert.equal(serialized.includes('password'), false)
			assert.equal(serialized.includes('secret'), false)
			assert.equal(serialized.includes('apppassword'), false)
		}

		assert.equal(maskOtpCode('482913'), '••••13')
		assert.equal(maskOtpCode('1234'), '•••4')
		assert.equal(maskOtpCode('42'), '••')
	})
})
