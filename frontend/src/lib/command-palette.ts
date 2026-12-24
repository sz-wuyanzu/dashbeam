/**
 * Pure filtering, scoring, grouping, shortcut, and navigation helpers for the
 * global command palette. Intentionally free of React, DOM, and Tauri imports
 * so `pnpm test:lib` can execute unit tests directly under Node.
 */

export const COMMAND_PALETTE_OPEN_EVENT = 'dashbeam:open-command-palette'

export type CommandPaletteSection =
	| 'actions'
	| 'navigation'
	| 'otp'
	| 'devices'
	| 'chats'
	| 'history'
	| 'hosts'

export const COMMAND_PALETTE_SECTION_ORDER: readonly CommandPaletteSection[] = [
	'actions',
	'navigation',
	'otp',
	'devices',
	'chats',
	'history',
	'hosts',
]

export type CommandPaletteIconKey =
	| 'overview'
	| 'transfer'
	| 'receive'
	| 'chat'
	| 'group'
	| 'mailbox'
	| 'otp'
	| 'kvm'
	| 'kvm-release'
	| 'touchpad'
	| 'hosts'
	| 'history'
	| 'settings'
	| 'device'
	| 'clipboard'

export type CommandPaletteBadgeTone =
	| 'default'
	| 'online'
	| 'accent'
	| 'warning'
	| 'muted'

export type CommandPaletteAction =
	| { kind: 'navigate'; route: string; transferTab?: 'send' | 'receive' }
	| { kind: 'copy-otp'; otpId: string; service: string }
	| { kind: 'kvm-switch'; remoteId: string; name: string }
	| { kind: 'kvm-release' }
	| { kind: 'send-clipboard'; peerId?: string; peerName?: string }
	| { kind: 'open-chat'; chatKind: 'direct' | 'group'; id: string }
	| { kind: 'open-history-target'; recordId: string }
	| { kind: 'open-hosts'; query?: string }

export interface CommandPaletteItem {
	id: string
	section: CommandPaletteSection
	title: string
	subtitle?: string
	keywords: string[]
	shortcut?: string
	badge?: string
	badgeTone?: CommandPaletteBadgeTone
	priority?: number
	iconKey?: CommandPaletteIconKey
	action: CommandPaletteAction
}

export interface CommandPaletteGroup {
	value: CommandPaletteSection
	items: CommandPaletteItem[]
}

export type CommandPaletteSectionCaps = Partial<
	Record<CommandPaletteSection, number>
>

export const DEFAULT_EMPTY_SECTION_CAPS: Record<CommandPaletteSection, number> =
	{
		actions: 6,
		navigation: 9,
		otp: 2,
		devices: 6,
		chats: 5,
		history: 4,
		hosts: 4,
	}

export const DEFAULT_SEARCH_SECTION_CAPS: Record<
	CommandPaletteSection,
	number
> = {
	actions: 10,
	navigation: 10,
	otp: 5,
	devices: 10,
	chats: 10,
	history: 10,
	hosts: 10,
}

export interface PlatformNavigationFlags {
	isTauri: boolean
	isMailWatcherSupported: boolean
	showKvmSettings: boolean
	isHostsSupported: boolean
	isPairingCapable: boolean
	isKvmTouchpadSupported: boolean
}

export type NavigationRouteKey =
	| 'overview'
	| 'transfer'
	| 'chat'
	| 'mailbox'
	| 'history'
	| 'kvm'
	| 'touchpad'
	| 'hosts'
	| 'settings'

export interface CommandPaletteShortcutEvent {
	key: string
	metaKey?: boolean
	ctrlKey?: boolean
	altKey?: boolean
	shiftKey?: boolean
	isComposing?: boolean
	repeat?: boolean
	isMac?: boolean
}

const WORD_BOUNDARY_CHARS = new Set([' ', '-', '_', '/', '.', ':', '·', '('])

function normalizeText(value: string): string {
	return value.trim().toLowerCase()
}

function tokenizeQuery(query: string): string[] {
	return normalizeText(query)
		.split(/\s+/)
		.filter((token) => token.length > 0)
}

function matchIndexType(
	haystack: string,
	token: string
): 'prefix' | 'boundary' | 'substring' | 'none' {
	if (!haystack || !token) return 'none'
	if (haystack.startsWith(token)) return 'prefix'

	let fromIndex = 0
	let foundSubstring = false
	while (fromIndex < haystack.length) {
		const idx = haystack.indexOf(token, fromIndex)
		if (idx === -1) break
		foundSubstring = true
		if (idx === 0 || WORD_BOUNDARY_CHARS.has(haystack[idx - 1])) {
			return 'boundary'
		}
		fromIndex = idx + 1
	}

	return foundSubstring ? 'substring' : 'none'
}

/**
 * Returns a positive relevance score if every whitespace-separated token in
 * `query` matches `item.title`, `item.subtitle`, or `item.keywords`. Returns
 * `1` for an empty query and `0` when the item does not match.
 *
 * Precedence: exact prefix > word boundary > substring > subtitle > keyword.
 */
export function scoreCommandMatch(
	item: CommandPaletteItem,
	query: string
): number {
	const normalizedQuery = normalizeText(query)
	if (!normalizedQuery) return 1

	const tokens = tokenizeQuery(normalizedQuery)
	if (tokens.length === 0) return 1

	const title = normalizeText(item.title)
	const subtitle = item.subtitle ? normalizeText(item.subtitle) : ''
	const keywords = item.keywords.map(normalizeText).filter(Boolean)

	let score = 0

	if (title === normalizedQuery) {
		score += 200
	} else if (title.startsWith(normalizedQuery)) {
		score += 120
	} else if (matchIndexType(title, normalizedQuery) === 'boundary') {
		score += 75
	}

	for (const token of tokens) {
		const titleMatch = matchIndexType(title, token)
		if (titleMatch === 'prefix') {
			score += 80
			continue
		}
		if (titleMatch === 'boundary') {
			score += 60
			continue
		}
		if (titleMatch === 'substring') {
			score += 40
			continue
		}

		const subtitleMatch = matchIndexType(subtitle, token)
		if (subtitleMatch === 'prefix' || subtitleMatch === 'boundary') {
			score += 28
			continue
		}
		if (subtitleMatch === 'substring') {
			score += 18
			continue
		}

		let bestKeywordScore = 0
		for (const kw of keywords) {
			if (kw === token) {
				bestKeywordScore = 24
				break
			}
			const kwMatch = matchIndexType(kw, token)
			if (kwMatch === 'prefix') {
				bestKeywordScore = Math.max(bestKeywordScore, 16)
			} else if (kwMatch === 'boundary') {
				bestKeywordScore = Math.max(bestKeywordScore, 13)
			} else if (kwMatch === 'substring') {
				bestKeywordScore = Math.max(bestKeywordScore, 10)
			}
		}

		if (bestKeywordScore === 0) {
			return 0
		}
		score += bestKeywordScore
	}

	return score
}

export function matchesCommandQuery(
	item: CommandPaletteItem,
	query: string
): boolean {
	return scoreCommandMatch(item, query) > 0
}

function resolveCapForSection(
	section: CommandPaletteSection,
	hasQuery: boolean,
	maxPerSection?: number | CommandPaletteSectionCaps
): number {
	if (typeof maxPerSection === 'number') {
		return Math.max(0, maxPerSection)
	}
	const defaults = hasQuery
		? DEFAULT_SEARCH_SECTION_CAPS
		: DEFAULT_EMPTY_SECTION_CAPS
	const override = maxPerSection?.[section]
	return Math.max(0, override ?? defaults[section])
}

/**
 * Filters, scores, sorts, caps, and groups command items into non-empty
 * ordered sections. When searching, sections with the strongest match rise
 * to the top (breaking ties by `COMMAND_PALETTE_SECTION_ORDER`).
 */
export function filterAndGroupCommands(
	items: readonly CommandPaletteItem[],
	query: string,
	maxPerSection?: number | CommandPaletteSectionCaps
): CommandPaletteGroup[] {
	const hasQuery = tokenizeQuery(query).length > 0
	const buckets = new Map<
		CommandPaletteSection,
		Array<{ item: CommandPaletteItem; score: number; index: number }>
	>()

	for (let index = 0; index < items.length; index++) {
		const item = items[index]
		const score = hasQuery ? scoreCommandMatch(item, query) : 1
		if (score <= 0) continue
		const bucket = buckets.get(item.section)
		if (bucket) {
			bucket.push({ item, score, index })
		} else {
			buckets.set(item.section, [{ item, score, index }])
		}
	}

	const rankedGroups: Array<{
		group: CommandPaletteGroup
		bestScore: number
		sectionOrder: number
	}> = []

	for (let i = 0; i < COMMAND_PALETTE_SECTION_ORDER.length; i++) {
		const section = COMMAND_PALETTE_SECTION_ORDER[i]
		const bucket = buckets.get(section)
		if (!bucket || bucket.length === 0) continue

		const cap = resolveCapForSection(section, hasQuery, maxPerSection)
		if (cap <= 0) continue

		bucket.sort((a, b) => {
			if (hasQuery && b.score !== a.score) return b.score - a.score
			const priorityDiff = (b.item.priority ?? 0) - (a.item.priority ?? 0)
			if (priorityDiff !== 0) return priorityDiff
			if (hasQuery) return a.item.title.localeCompare(b.item.title)
			return a.index - b.index
		})

		const sliced = bucket.slice(0, cap)
		rankedGroups.push({
			group: {
				value: section,
				items: sliced.map((entry) => entry.item),
			},
			bestScore: sliced[0]?.score ?? 0,
			sectionOrder: i,
		})
	}

	if (hasQuery) {
		rankedGroups.sort((a, b) => {
			if (b.bestScore !== a.bestScore) return b.bestScore - a.bestScore
			return a.sectionOrder - b.sectionOrder
		})
	}

	return rankedGroups.map((entry) => entry.group)
}

export function isMacLikePlatform(platform?: string): boolean {
	if (!platform) return false
	return /mac|darwin|iphone|ipad/i.test(platform)
}

/**
 * Matches Cmd+K on macOS and Ctrl+K on Windows/Linux. Ignores IME composition
 * (`isComposing`), key auto-repeat, and extra Alt/Shift modifiers.
 */
export function isCommandPaletteShortcut(
	event: CommandPaletteShortcutEvent
): boolean {
	if (event.isComposing || event.repeat || event.altKey || event.shiftKey) {
		return false
	}
	if (event.key.toLowerCase() !== 'k') {
		return false
	}

	const meta = Boolean(event.metaKey)
	const ctrl = Boolean(event.ctrlKey)

	if (event.isMac === true) {
		return meta && !ctrl
	}
	if (event.isMac === false) {
		return ctrl && !meta
	}
	return (meta && !ctrl) || (ctrl && !meta)
}

/**
 * Returns a masked preview for a verification code so plaintext OTP values
 * are not placed directly into palette titles or searchable text.
 */
export function maskOtpCode(code: string): string {
	const trimmed = code.trim()
	if (trimmed.length <= 2) return '••'
	if (trimmed.length <= 4)
		return `${'•'.repeat(trimmed.length - 1)}${trimmed.slice(-1)}`
	return `${'•'.repeat(trimmed.length - 2)}${trimmed.slice(-2)}`
}

export function buildNavigationItems(
	flags: PlatformNavigationFlags,
	labels: Partial<Record<NavigationRouteKey, string>> = {}
): CommandPaletteItem[] {
	const items: CommandPaletteItem[] = []

	if (flags.isTauri) {
		items.push({
			id: 'nav:overview',
			section: 'navigation',
			title: labels.overview || 'Overview',
			subtitle: '/',
			keywords: [
				'home',
				'dashboard',
				'overview',
				'概览',
				'總覽',
				'首页',
				'首頁',
			],
			priority: 90,
			iconKey: 'overview',
			action: { kind: 'navigate', route: '/' },
		})
	}

	items.push({
		id: 'nav:transfer',
		section: 'navigation',
		title: labels.transfer || 'Transfer',
		subtitle: '/transfer',
		keywords: [
			'transfer',
			'send',
			'receive',
			'file',
			'share',
			'传输',
			'傳輸',
			'发送',
			'接收',
			'文件',
			'檔案',
		],
		priority: 85,
		iconKey: 'transfer',
		action: { kind: 'navigate', route: '/transfer' },
	})

	if (flags.isTauri || flags.isPairingCapable) {
		if (flags.isTauri) {
			items.push({
				id: 'nav:chat',
				section: 'navigation',
				title: labels.chat || 'Chat',
				subtitle: '/chat',
				keywords: [
					'chat',
					'message',
					'text',
					'group',
					'conversation',
					'聊天',
					'消息',
					'訊息',
					'对话',
					'對話',
					'群组',
				],
				priority: 80,
				iconKey: 'chat',
				action: { kind: 'navigate', route: '/chat' },
			})
		}
	}

	if (flags.isMailWatcherSupported) {
		items.push({
			id: 'nav:mailbox',
			section: 'navigation',
			title: labels.mailbox || 'Mailbox',
			subtitle: '/otp',
			keywords: [
				'mailbox',
				'mail',
				'email',
				'imap',
				'otp',
				'code',
				'verification',
				'邮箱',
				'信箱',
				'邮件',
				'验证码',
				'驗證碼',
			],
			priority: 75,
			iconKey: 'mailbox',
			action: { kind: 'navigate', route: '/otp' },
		})
	}

	items.push({
		id: 'nav:history',
		section: 'navigation',
		title: labels.history || 'History',
		subtitle: '/history',
		keywords: [
			'history',
			'recent',
			'records',
			'log',
			'downloads',
			'历史',
			'歷史',
			'记录',
			'紀錄',
			'传输记录',
		],
		priority: 70,
		iconKey: 'history',
		action: { kind: 'navigate', route: '/history' },
	})

	if (flags.showKvmSettings) {
		items.push({
			id: 'nav:kvm',
			section: 'navigation',
			title: labels.kvm || 'KVM',
			subtitle: '/kvm',
			keywords: [
				'kvm',
				'mouse',
				'keyboard',
				'screen',
				'control',
				'cross-screen',
				'跨屏',
				'键鼠',
				'鍵鼠',
				'控制',
			],
			priority: 65,
			iconKey: 'kvm',
			action: { kind: 'navigate', route: '/kvm' },
		})
	}

	if (flags.isKvmTouchpadSupported) {
		items.push({
			id: 'nav:touchpad',
			section: 'navigation',
			title: labels.touchpad || 'Touchpad',
			subtitle: '/touchpad',
			keywords: ['touchpad', 'trackpad', 'remote', '触控板', '觸控板'],
			priority: 60,
			iconKey: 'touchpad',
			action: { kind: 'navigate', route: '/touchpad' },
		})
	}

	if (flags.isHostsSupported) {
		items.push({
			id: 'nav:hosts',
			section: 'navigation',
			title: labels.hosts || 'Hosts',
			subtitle: '/hosts',
			keywords: ['hosts', 'dns', 'domain', 'ip', 'etc', '主机', '主機', '域名'],
			priority: 55,
			iconKey: 'hosts',
			action: { kind: 'navigate', route: '/hosts' },
		})
	}

	items.push({
		id: 'nav:settings',
		section: 'navigation',
		title: labels.settings || 'Settings',
		subtitle: '/settings',
		keywords: [
			'settings',
			'preferences',
			'theme',
			'network',
			'devices',
			'config',
			'设置',
			'設定',
			'偏好',
			'外观',
			'网络',
		],
		priority: 50,
		iconKey: 'settings',
		action: { kind: 'navigate', route: '/settings' },
	})

	return items
}
