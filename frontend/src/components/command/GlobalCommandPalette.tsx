import {
	Clipboard,
	CornerDownLeft,
	Download,
	Globe,
	History,
	KeyRound,
	Laptop,
	LayoutGrid,
	Loader2,
	Mail,
	MessageSquare,
	Monitor,
	Power,
	Send,
	Settings,
	Touchpad,
	Users,
} from 'lucide-react'
import { Fragment, useCallback, useEffect, useMemo, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import {
	Command,
	CommandCollection,
	CommandDialog,
	CommandDialogPopup,
	CommandEmpty,
	CommandFooter,
	CommandGroup,
	CommandGroupLabel,
	CommandInput,
	CommandItem,
	CommandList,
	CommandSeparator,
	CommandShortcut,
} from '@/components/ui/command'
import { toastManager } from '@/components/ui/toast'
import { useTranslation } from '@/i18n'
import {
	CHAT_MAX_TEXT_BYTES,
	formatChatBytes,
	formatChatMessagePreview,
	validateChatDraft,
} from '@/lib/chat'
import {
	buildNavigationItems,
	COMMAND_PALETTE_OPEN_EVENT,
	type CommandPaletteBadgeTone,
	type CommandPaletteGroup,
	type CommandPaletteIconKey,
	type CommandPaletteItem,
	type CommandPaletteSection,
	filterAndGroupCommands,
	isCommandPaletteShortcut,
	isMacLikePlatform,
	maskOtpCode,
} from '@/lib/command-palette'
import { loadHosts } from '@/lib/hosts-api'
import type { HostsEntry } from '@/lib/hosts-utils'
import {
	kvmGetState,
	kvmReleaseControl,
	kvmSwitchToRemote,
} from '@/lib/kvm-api'
import type { KvmStateSnapshot } from '@/lib/kvm-types'
import { copyOtpWithAutoClear } from '@/lib/otp-clipboard'
import {
	deviceSubtitle,
	effectiveDisplayName,
	isPairedDeviceActive,
	sortPairedDevicesForList,
} from '@/lib/pairing-api'
import {
	IS_DESKTOP,
	IS_HOSTS_SUPPORTED,
	IS_KVM_TOUCHPAD_SUPPORTED,
	IS_MAIL_WATCHER_SUPPORTED,
	IS_PAIRING_CAPABLE,
	IS_TAURI,
	SHOW_KVM_SETTINGS,
} from '@/lib/platform'
import { invoke } from '@/lib/platform-api'
import {
	resolvePeerLabel,
	summarizeTransferItems,
	type TransferRecord,
} from '@/lib/transfer-history'
import { listTransferHistory } from '@/lib/transfer-history-api'
import { cn } from '@/lib/utils'
import { useAppSettingStore } from '@/store/app-setting'
import { useChatStore } from '@/store/chat-store'
import { useOtpStore } from '@/store/otp-store'
import { usePairingDataStore } from '@/store/pairing-data-store'
import { useTransferTabStore } from '@/store/transfer-tab-store'

const MAX_HISTORY_FETCH_ITEMS = 40
const MAX_HOSTS_FETCH_ITEMS = 80

function detectIsMac(): boolean {
	if (typeof navigator === 'undefined') return false
	const uaDataPlatform = (
		navigator as Navigator & { userAgentData?: { platform?: string } }
	).userAgentData?.platform
	return isMacLikePlatform(
		uaDataPlatform || navigator.platform || navigator.userAgent
	)
}

function renderItemIcon(iconKey?: CommandPaletteIconKey) {
	switch (iconKey) {
		case 'overview':
			return <LayoutGrid className="size-4" />
		case 'transfer':
			return <Send className="size-4" />
		case 'receive':
			return <Download className="size-4" />
		case 'chat':
			return <MessageSquare className="size-4" />
		case 'group':
			return <Users className="size-4" />
		case 'mailbox':
			return <Mail className="size-4" />
		case 'otp':
			return <KeyRound className="size-4" />
		case 'kvm':
			return <Monitor className="size-4" />
		case 'kvm-release':
			return <Power className="size-4" />
		case 'touchpad':
			return <Touchpad className="size-4" />
		case 'hosts':
			return <Globe className="size-4" />
		case 'history':
			return <History className="size-4" />
		case 'settings':
			return <Settings className="size-4" />
		case 'device':
			return <Laptop className="size-4" />
		case 'clipboard':
			return <Clipboard className="size-4" />
		default:
			return <CornerDownLeft className="size-4" />
	}
}

function badgeToneClassName(tone?: CommandPaletteBadgeTone): string {
	switch (tone) {
		case 'online':
			return 'bg-emerald-500/14 text-emerald-700 dark:bg-emerald-400/18 dark:text-emerald-300'
		case 'accent':
			return 'bg-primary/14 text-primary dark:bg-primary/22'
		case 'warning':
			return 'bg-amber-500/16 text-amber-800 dark:bg-amber-400/18 dark:text-amber-200'
		case 'muted':
			return 'bg-foreground/[0.06] text-muted-foreground dark:bg-foreground/[0.1]'
		default:
			return 'bg-foreground/[0.06] text-foreground/80 dark:bg-foreground/[0.1]'
	}
}

async function readClipboardPlainText(): Promise<string | null> {
	if (IS_DESKTOP) {
		try {
			const payload = await invoke<
				| { kind: 'text'; text: string }
				| { kind: 'files'; paths: string[] }
				| { kind: 'image'; path: string }
				| { kind: 'empty' }
				| { kind: 'fallback' }
			>('floating_ball_read_clipboard', { plainTextOnly: true })
			if (payload.kind === 'text') return payload.text
			if (payload.kind === 'empty') return ''
		} catch {
			// Fall back to the Web Clipboard API below.
		}
	}

	if (globalThis.navigator?.clipboard?.readText) {
		return globalThis.navigator.clipboard.readText()
	}

	return null
}

/**
 * Global Raycast/Spotlight-style command palette (Cmd+K / Ctrl+K).
 * Mount once inside `RootLayout` so it shares router & provider context.
 */
export function GlobalCommandPalette() {
	const { t } = useTranslation()
	const navigate = useNavigate()
	const [open, setOpen] = useState(false)
	const [query, setQuery] = useState('')
	const [historyRecords, setHistoryRecords] = useState<TransferRecord[]>([])
	const [hostsEntries, setHostsEntries] = useState<HostsEntry[]>([])
	const [kvmState, setKvmState] = useState<KvmStateSnapshot | null>(null)
	const [isLoadingSources, setIsLoadingSources] = useState(false)

	const devices = usePairingDataStore((s) => s.devices)
	const summariesByPeer = useChatStore((s) => s.summariesByPeer)
	const groupsById = useChatStore((s) => s.groupsById)
	const otpItems = useOtpStore((s) => s.items)
	const requestTransferTab = useTransferTabStore((s) => s.requestTab)

	const isMac = useMemo(() => detectIsMac(), [])
	const shortcutHint = isMac ? '⌘K' : 'Ctrl+K'

	const handleOpenChange = useCallback((nextOpen: boolean) => {
		setOpen(nextOpen)
		if (!nextOpen) {
			setQuery('')
		}
	}, [])

	// Global keyboard shortcut + custom window event trigger.
	useEffect(() => {
		const onKeyDown = (event: KeyboardEvent) => {
			if (
				!isCommandPaletteShortcut({
					key: event.key,
					metaKey: event.metaKey,
					ctrlKey: event.ctrlKey,
					altKey: event.altKey,
					shiftKey: event.shiftKey,
					isComposing: event.isComposing,
					repeat: event.repeat,
					isMac,
				})
			) {
				return
			}
			event.preventDefault()
			setOpen((prev) => {
				const next = !prev
				if (!next) setQuery('')
				return next
			})
		}

		const onCustomOpen = () => {
			setOpen(true)
		}

		window.addEventListener('keydown', onKeyDown)
		window.addEventListener(COMMAND_PALETTE_OPEN_EVENT, onCustomOpen)
		return () => {
			window.removeEventListener('keydown', onKeyDown)
			window.removeEventListener(COMMAND_PALETTE_OPEN_EVENT, onCustomOpen)
		}
	}, [isMac])

	// Lazily load heavy/IPC-backed sources whenever the palette opens,
	// isolating errors so a single failing source never breaks the palette.
	useEffect(() => {
		if (!open) return

		let cancelled = false
		useOtpStore.getState().pruneExpired()

		const tasks: Array<Promise<void>> = []

		if (IS_TAURI) {
			tasks.push(
				listTransferHistory()
					.then((records) => {
						if (!cancelled && Array.isArray(records)) {
							setHistoryRecords(records.slice(0, MAX_HISTORY_FETCH_ITEMS))
						}
					})
					.catch(() => {
						if (!cancelled) setHistoryRecords([])
					})
			)
		}

		if (IS_HOSTS_SUPPORTED) {
			tasks.push(
				loadHosts()
					.then((snapshot) => {
						if (!cancelled && snapshot?.entries) {
							setHostsEntries(snapshot.entries.slice(0, MAX_HOSTS_FETCH_ITEMS))
						}
					})
					.catch(() => {
						if (!cancelled) setHostsEntries([])
					})
			)
		}

		if (SHOW_KVM_SETTINGS) {
			tasks.push(
				kvmGetState()
					.then((snapshot) => {
						if (!cancelled) setKvmState(snapshot)
					})
					.catch(() => {
						if (!cancelled) setKvmState(null)
					})
			)
		}

		if (tasks.length === 0) {
			setIsLoadingSources(false)
			return
		}

		setIsLoadingSources(true)
		void Promise.allSettled(tasks).finally(() => {
			if (!cancelled) setIsLoadingSources(false)
		})

		return () => {
			cancelled = true
		}
	}, [open])

	const allItems = useMemo<CommandPaletteItem[]>(() => {
		if (!open) return []

		const now = Date.now()
		const items: CommandPaletteItem[] = []
		const activeOtps = otpItems.filter((item) => item.expiresAt > now)
		const sortedDevices = sortPairedDevicesForList(devices)
		const onlineActiveDevices = sortedDevices.filter(
			(device) => isPairedDeviceActive(device) && device.online
		)

		// --- Quick Actions ---
		const latestOtp = activeOtps[0]
		if (latestOtp) {
			items.push({
				id: `action:copy-otp:${latestOtp.id}`,
				section: 'actions',
				title: t('common:commandPalette.copyLatestOtp', {
					defaultValue: 'Copy latest verification code',
				}),
				subtitle: `${latestOtp.service} · ${maskOtpCode(latestOtp.code)}`,
				keywords: [
					'copy',
					'otp',
					'code',
					'verification',
					latestOtp.service,
					latestOtp.accountLabel,
					'复制',
					'複製',
					'验证码',
					'驗證碼',
				],
				badge: latestOtp.service,
				badgeTone: 'accent',
				priority: 120,
				iconKey: 'otp',
				action: {
					kind: 'copy-otp',
					otpId: latestOtp.id,
					service: latestOtp.service,
				},
			})
		}

		const kvmPhase = kvmState?.session.phase
		if (kvmPhase === 'controlling' || kvmPhase === 'controlled') {
			const peerName = kvmState?.session.peerName ?? ''
			items.push({
				id: 'action:kvm-release',
				section: 'actions',
				title: t('common:commandPalette.releaseKvm', {
					defaultValue: 'Release KVM control',
				}),
				subtitle: peerName || undefined,
				keywords: [
					'kvm',
					'release',
					'disconnect',
					'stop',
					peerName,
					'释放',
					'釋放',
					'断开',
					'斷開',
					'跨屏',
				],
				badge:
					kvmPhase === 'controlling'
						? t('common:floatingBall.capsule.kvmRelease', {
								defaultValue: 'Release',
							})
						: t('common:floatingBall.capsule.kvmDisconnect', {
								defaultValue: 'Disconnect',
							}),
				badgeTone: 'warning',
				priority: 115,
				iconKey: 'kvm-release',
				action: { kind: 'kvm-release' },
			})
		}

		if (IS_PAIRING_CAPABLE && onlineActiveDevices.length > 0) {
			const singleTarget =
				onlineActiveDevices.length === 1 ? onlineActiveDevices[0] : null
			const singleName = singleTarget ? effectiveDisplayName(singleTarget) : ''
			items.push({
				id: 'action:send-clipboard',
				section: 'actions',
				title: singleTarget
					? t('common:commandPalette.sendClipboardTo', {
							defaultValue: 'Send clipboard to {{name}}',
							name: singleName,
						})
					: t('common:commandPalette.sendClipboard', {
							defaultValue: 'Send clipboard to device',
						}),
				subtitle: singleTarget
					? deviceSubtitle(singleTarget)
					: t('common:commandPalette.chooseDeviceHint', {
							defaultValue: 'Choose an online paired device in Chat',
						}),
				keywords: [
					'clipboard',
					'send',
					'paste',
					'text',
					singleName,
					'剪贴板',
					'剪貼簿',
					'发送',
					'傳送',
				],
				priority: 105,
				iconKey: 'clipboard',
				action: {
					kind: 'send-clipboard',
					peerId: singleTarget?.endpoint_id,
					peerName: singleTarget ? singleName : undefined,
				},
			})
		}

		items.push({
			id: 'action:quick-send',
			section: 'actions',
			title: t('common:commandPalette.quickSend', {
				defaultValue: 'Send files',
			}),
			subtitle: t('common:nav.transfer'),
			keywords: [
				'send',
				'share',
				'file',
				'upload',
				'transfer',
				'发送文件',
				'傳送檔案',
				'快速发送',
			],
			priority: 100,
			iconKey: 'transfer',
			action: { kind: 'navigate', route: '/transfer', transferTab: 'send' },
		})

		items.push({
			id: 'action:quick-receive',
			section: 'actions',
			title: t('common:commandPalette.quickReceive', {
				defaultValue: 'Receive files',
			}),
			subtitle: t('common:nav.transfer'),
			keywords: [
				'receive',
				'download',
				'ticket',
				'transfer',
				'接收文件',
				'接收檔案',
			],
			priority: 95,
			iconKey: 'receive',
			action: { kind: 'navigate', route: '/transfer', transferTab: 'receive' },
		})

		items.push({
			id: 'action:open-settings',
			section: 'actions',
			title: t('common:commandPalette.openSettings', {
				defaultValue: 'Open settings',
			}),
			subtitle: '/settings',
			keywords: [
				'settings',
				'preferences',
				'theme',
				'appearance',
				'config',
				'打开设置',
				'開啟設定',
				'偏好',
			],
			priority: 80,
			iconKey: 'settings',
			action: { kind: 'navigate', route: '/settings' },
		})

		// --- Navigation ---
		items.push(
			...buildNavigationItems(
				{
					isTauri: IS_TAURI,
					isMailWatcherSupported: IS_MAIL_WATCHER_SUPPORTED,
					showKvmSettings: SHOW_KVM_SETTINGS,
					isHostsSupported: IS_HOSTS_SUPPORTED,
					isPairingCapable: IS_PAIRING_CAPABLE,
					isKvmTouchpadSupported: IS_KVM_TOUCHPAD_SUPPORTED,
				},
				{
					overview: t('common:nav.overview'),
					transfer: t('common:nav.transfer'),
					chat: t('common:nav.chat'),
					mailbox: t('common:nav.mailbox'),
					history: t('common:nav.history'),
					kvm: t('common:nav.kvm'),
					touchpad: t('common:nav.touchpad'),
					hosts: t('common:nav.hosts'),
					settings: t('common:nav.settings'),
				}
			)
		)

		// --- Additional active OTP items (never store raw OTP code in searchable fields) ---
		for (const otp of activeOtps.slice(1)) {
			items.push({
				id: `otp:${otp.id}`,
				section: 'otp',
				title: `${otp.service} · ${maskOtpCode(otp.code)}`,
				subtitle: otp.accountLabel || otp.senderEmail || undefined,
				keywords: [
					'otp',
					'code',
					'verification',
					otp.service,
					otp.accountLabel,
					otp.senderEmail ?? '',
					'验证码',
					'驗證碼',
				],
				iconKey: 'otp',
				action: { kind: 'copy-otp', otpId: otp.id, service: otp.service },
			})
		}

		// --- Paired Devices (+ optional direct KVM switch) ---
		const canSwitchKvm =
			Boolean(kvmState?.preferences.enabled) &&
			kvmState?.preferences.role === 'controller'
		const onlineKvmRemoteById = new Map(
			(kvmState?.remotes ?? [])
				.filter(
					(remote) => remote.online && remote.authorized && remote.enabled
				)
				.map((remote) => [remote.id.toLowerCase(), remote])
		)

		for (const device of sortedDevices) {
			const displayName = effectiveDisplayName(device) || device.endpoint_id
			const active = isPairedDeviceActive(device)
			const online = active && device.online
			const statusLabel = online
				? t('common:sender.pairedDevices.statusOnline', {
						defaultValue: 'Online',
					})
				: active
					? t('common:sender.pairedDevices.statusOffline', {
							defaultValue: 'Offline',
						})
					: t('common:sender.pairedDevices.statusUnpaired', {
							defaultValue: 'Unpaired',
						})

			items.push({
				id: `device:${device.endpoint_id}`,
				section: 'devices',
				title: displayName,
				subtitle: deviceSubtitle(device),
				keywords: [
					device.display_name,
					device.local_alias ?? '',
					device.endpoint_id,
					device.os,
					device.device_type,
					online ? 'online 在线 在線' : 'offline 离线 離線',
					'device',
					'chat',
					'设备',
					'裝置',
				],
				badge: statusLabel,
				badgeTone: online ? 'online' : 'muted',
				priority: online ? 100 : active ? 50 : 10,
				iconKey: 'device',
				action: {
					kind: 'open-chat',
					chatKind: 'direct',
					id: device.endpoint_id,
				},
			})

			const kvmRemote = onlineKvmRemoteById.get(
				device.endpoint_id.toLowerCase()
			)
			if (canSwitchKvm && online && kvmRemote) {
				items.push({
					id: `action:kvm-switch:${kvmRemote.id}`,
					section: 'actions',
					title: t('common:commandPalette.switchKvmTo', {
						defaultValue: 'Switch KVM to {{name}}',
						name: displayName,
					}),
					subtitle: deviceSubtitle(device),
					keywords: [
						'kvm',
						'switch',
						'control',
						displayName,
						device.display_name,
						device.local_alias ?? '',
						'切换',
						'切換',
						'跨屏',
						'控制',
					],
					badge: 'KVM',
					badgeTone: 'accent',
					priority: 108,
					iconKey: 'kvm',
					action: {
						kind: 'kvm-switch',
						remoteId: kvmRemote.id,
						name: displayName,
					},
				})
			}
		}

		// --- Conversations (Direct + Group sorted by recency) ---
		if (IS_PAIRING_CAPABLE) {
			const previewLabels = {
				imageLabel: t('common:chat.attachmentImageTag'),
				fileLabel: t('common:chat.attachmentFileTag'),
				multiName: (name: string, count: number) =>
					t('common:chat.attachmentMultiName', { name, count }),
			}
			const deviceById = new Map(
				devices.map((device) => [device.endpoint_id.toLowerCase(), device])
			)

			const conversationEntries: Array<{
				ts: number
				item: CommandPaletteItem
			}> = []

			for (const summary of Object.values(summariesByPeer)) {
				const peerId = summary.peerEndpointId
				const device = deviceById.get(peerId.toLowerCase())
				const name = device ? effectiveDisplayName(device) : peerId.slice(0, 12)
				const preview = summary.lastMessage
					? formatChatMessagePreview(summary.lastMessage, previewLabels)
					: undefined
				const ts = summary.lastMessage?.createdAt ?? 0

				conversationEntries.push({
					ts,
					item: {
						id: `chat:direct:${peerId}`,
						section: 'chats',
						title: name,
						subtitle: preview || undefined,
						keywords: [
							name,
							device?.display_name ?? '',
							device?.local_alias ?? '',
							peerId,
							'chat',
							'message',
							'聊天',
							'对话',
							'對話',
						],
						badge:
							summary.unreadCount > 0 ? String(summary.unreadCount) : undefined,
						badgeTone: summary.unreadCount > 0 ? 'accent' : undefined,
						iconKey: 'chat',
						action: { kind: 'open-chat', chatKind: 'direct', id: peerId },
					},
				})
			}

			for (const groupSummary of Object.values(groupsById)) {
				const { group, lastMessage, unreadCount } = groupSummary
				const preview = lastMessage
					? formatChatMessagePreview(lastMessage, previewLabels)
					: undefined
				const ts = lastMessage?.createdAt ?? group.updatedAt ?? 0

				conversationEntries.push({
					ts,
					item: {
						id: `chat:group:${group.id}`,
						section: 'chats',
						title: group.name,
						subtitle: preview || undefined,
						keywords: [
							group.name,
							group.id,
							'group',
							'chat',
							'群组',
							'群組',
							'聊天',
						],
						badge: unreadCount > 0 ? String(unreadCount) : undefined,
						badgeTone: unreadCount > 0 ? 'accent' : undefined,
						iconKey: 'group',
						action: { kind: 'open-chat', chatKind: 'group', id: group.id },
					},
				})
			}

			conversationEntries.sort((a, b) => b.ts - a.ts)
			for (let idx = 0; idx < conversationEntries.length; idx++) {
				const entry = conversationEntries[idx]
				entry.item.priority = conversationEntries.length - idx
				items.push(entry.item)
			}
		}

		// --- Transfer History (lazy loaded) ---
		for (let idx = 0; idx < historyRecords.length; idx++) {
			const record = historyRecords[idx]
			const summary = summarizeTransferItems(record)
			const title =
				summary.kind === 'named'
					? summary.name
					: summary.kind === 'counted'
						? t('common:history.row.items', {
								count: summary.count,
								defaultValue: '{{count}} items',
							})
						: t('common:history.row.unknownItem', {
								defaultValue: 'Unknown item',
							})
			const peerLabel = resolvePeerLabel(record, devices)
			const directionLabel =
				record.direction === 'send'
					? t('common:history.row.directionSent', { defaultValue: 'Sent' })
					: t('common:history.row.directionReceived', {
							defaultValue: 'Received',
						})
			const subtitleParts = [directionLabel]
			if (peerLabel) subtitleParts.push(peerLabel)

			items.push({
				id: `history:${record.id}`,
				section: 'history',
				title,
				subtitle: subtitleParts.join(' · '),
				keywords: [
					record.rootName,
					...record.fileNames.slice(0, 8),
					peerLabel ?? '',
					record.peer?.endpointId ?? '',
					record.direction,
					record.status,
					directionLabel,
					'history',
					'transfer',
					'历史',
					'歷史',
					'记录',
				],
				badge: t(`common:history.status.${record.status}`, {
					defaultValue: record.status,
				}),
				badgeTone:
					record.status === 'completed'
						? 'online'
						: record.status === 'failed'
							? 'warning'
							: 'muted',
				priority: historyRecords.length - idx,
				iconKey: 'history',
				action: { kind: 'open-history-target', recordId: record.id },
			})
		}

		// --- Hosts Entries (desktop only, lazy loaded) ---
		if (IS_HOSTS_SUPPORTED) {
			for (const entry of hostsEntries) {
				const subtitleParts = [entry.ip]
				if (entry.group.trim()) subtitleParts.push(entry.group.trim())
				if (entry.note.trim()) subtitleParts.push(entry.note.trim())

				items.push({
					id: `host:${entry.host}:${entry.ip}`,
					section: 'hosts',
					title: entry.host,
					subtitle: subtitleParts.join(' · '),
					keywords: [
						entry.host,
						entry.ip,
						entry.group,
						entry.note,
						entry.enabled ? 'enabled active 启用 啟用' : 'disabled 禁用 停用',
						'hosts',
						'dns',
						'主机',
						'主機',
					],
					badge: entry.enabled
						? t('common:commandPalette.enabled', { defaultValue: 'Enabled' })
						: t('common:commandPalette.disabled', { defaultValue: 'Disabled' }),
					badgeTone: entry.enabled ? 'online' : 'muted',
					priority: entry.enabled ? 20 : 10,
					iconKey: 'hosts',
					action: { kind: 'open-hosts', query: entry.host },
				})
			}
		}

		return items
	}, [
		devices,
		groupsById,
		historyRecords,
		hostsEntries,
		kvmState,
		open,
		otpItems,
		summariesByPeer,
		t,
	])

	const groups = useMemo<CommandPaletteGroup[]>(
		() => filterAndGroupCommands(allItems, query),
		[allItems, query]
	)

	const sectionLabel = useCallback(
		(section: CommandPaletteSection): string => {
			switch (section) {
				case 'actions':
					return t('common:commandPalette.sections.actions', {
						defaultValue: 'Quick Actions',
					})
				case 'navigation':
					return t('common:commandPalette.sections.navigation', {
						defaultValue: 'Navigation',
					})
				case 'otp':
					return t('common:commandPalette.sections.otp', {
						defaultValue: 'Verification Codes',
					})
				case 'devices':
					return t('common:commandPalette.sections.devices', {
						defaultValue: 'Paired Devices',
					})
				case 'chats':
					return t('common:commandPalette.sections.chats', {
						defaultValue: 'Conversations',
					})
				case 'history':
					return t('common:commandPalette.sections.history', {
						defaultValue: 'Transfer History',
					})
				case 'hosts':
					return t('common:commandPalette.sections.hosts', {
						defaultValue: 'Hosts',
					})
			}
		},
		[t]
	)

	const executeItem = useCallback(
		async (item: CommandPaletteItem) => {
			handleOpenChange(false)
			const { action } = item

			switch (action.kind) {
				case 'navigate': {
					if (action.transferTab) {
						requestTransferTab(action.transferTab)
					}
					navigate(action.route)
					return
				}
				case 'copy-otp': {
					const store = useOtpStore.getState()
					const liveOtp = store.items.find(
						(entry) => entry.id === action.otpId && entry.expiresAt > Date.now()
					)
					if (!liveOtp) {
						store.pruneExpired()
						toastManager.add({
							title: t('common:commandPalette.otpExpired', {
								defaultValue: 'Verification code expired',
							}),
							type: 'warning',
						})
						return
					}
					try {
						await copyOtpWithAutoClear(
							liveOtp.code,
							useAppSettingStore.getState().otpAutoClearClipboardSeconds
						)
						toastManager.add({
							title: t('common:floatingBall.feedback.otpCopied', {
								defaultValue: 'Code copied',
							}),
							description: action.service,
							type: 'success',
						})
					} catch (error) {
						toastManager.add({
							title: t('common:commandPalette.actionFailed', {
								defaultValue: 'Action failed',
							}),
							description:
								error instanceof Error ? error.message : String(error),
							type: 'error',
						})
					}
					return
				}
				case 'kvm-switch': {
					try {
						await kvmSwitchToRemote(action.remoteId)
						toastManager.add({
							title: t('common:commandPalette.kvmSwitched', {
								defaultValue: 'Switched KVM to {{name}}',
								name: action.name,
							}),
							type: 'success',
						})
					} catch (error) {
						toastManager.add({
							title: t('common:commandPalette.actionFailed', {
								defaultValue: 'Action failed',
							}),
							description:
								error instanceof Error ? error.message : String(error),
							type: 'error',
						})
					}
					return
				}
				case 'kvm-release': {
					try {
						await kvmReleaseControl()
						toastManager.add({
							title: t('common:floatingBall.feedback.kvmReleased', {
								defaultValue: 'KVM control released',
							}),
							type: 'success',
						})
					} catch (error) {
						toastManager.add({
							title: t('common:commandPalette.actionFailed', {
								defaultValue: 'Action failed',
							}),
							description:
								error instanceof Error ? error.message : String(error),
							type: 'error',
						})
					}
					return
				}
				case 'send-clipboard': {
					if (!action.peerId) {
						navigate('/chat')
						toastManager.add({
							title: t('common:overview.chatCard.selectDevice', {
								defaultValue: 'Select paired device',
							}),
							type: 'info',
						})
						return
					}
					try {
						const text = await readClipboardPlainText()
						if (text === null) {
							navigate('/chat')
							return
						}
						const validation = validateChatDraft(text)
						if (!validation.ok) {
							toastManager.add({
								title:
									validation.reason === 'empty'
										? t('common:floatingBall.feedback.clipboardEmpty', {
												defaultValue: 'Clipboard is empty',
											})
										: t('common:chat.tooLongDesc', {
												defaultValue: 'Message exceeds {{limit}} limit',
												limit: formatChatBytes(CHAT_MAX_TEXT_BYTES),
											}),
								type: 'warning',
							})
							return
						}
						const record = await useChatStore
							.getState()
							.sendMessage(action.peerId, text)
						if (record.status === 'failed') {
							throw new Error(
								record.error ||
									t('common:chat.sendFailedDesc', {
										defaultValue: 'Failed to send message',
									})
							)
						}
						const name = action.peerName ?? action.peerId
						toastManager.add({
							title: t(
								record.status === 'queued'
									? 'common:floatingBall.feedback.queued'
									: 'common:floatingBall.feedback.textSent',
								{ name }
							),
							type: 'success',
						})
					} catch (error) {
						toastManager.add({
							title: t('common:commandPalette.actionFailed', {
								defaultValue: 'Action failed',
							}),
							description:
								error instanceof Error ? error.message : String(error),
							type: 'error',
						})
					}
					return
				}
				case 'open-chat': {
					const chatStore = useChatStore.getState()
					if (action.chatKind === 'group') {
						void chatStore.selectGroup(action.id)
					} else {
						void chatStore.selectPeer(action.id)
					}
					navigate('/chat')
					return
				}
				case 'open-history-target': {
					navigate('/history')
					return
				}
				case 'open-hosts': {
					navigate('/hosts')
					return
				}
			}
		},
		[handleOpenChange, navigate, requestTransferTab, t]
	)

	return (
		<CommandDialog open={open} onOpenChange={handleOpenChange}>
			<CommandDialogPopup className="max-h-[min(32rem,78vh)] overflow-hidden">
				<Command
					mode="none"
					items={groups}
					value={query}
					onValueChange={(nextValue, details) => {
						if (details.reason !== 'item-press') {
							setQuery(nextValue)
						}
					}}
					itemToStringValue={(item: unknown) =>
						typeof item === 'object' && item !== null && 'title' in item
							? String((item as CommandPaletteItem).title)
							: String(item ?? '')
					}
				>
					<CommandInput
						placeholder={t('common:commandPalette.placeholder', {
							defaultValue: 'Search actions, pages, devices, chats, hosts…',
						})}
					/>
					<CommandList className="max-h-[min(22rem,56vh)] border-t border-border/60">
						<CommandEmpty>
							{t('common:commandPalette.empty', {
								defaultValue: 'No matching commands found.',
							})}
						</CommandEmpty>
						{groups.map((group, index) => (
							<Fragment key={group.value}>
								{index > 0 ? <CommandSeparator /> : null}
								<CommandGroup items={group.items}>
									<CommandGroupLabel>
										{sectionLabel(group.value)}
									</CommandGroupLabel>
									<CommandCollection>
										{(item: CommandPaletteItem) => (
											<CommandItem
												key={item.id}
												value={item}
												onClick={() => void executeItem(item)}
												className="gap-2.5 rounded-xl px-2.5 py-2"
											>
												<span className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-foreground/[0.045] text-foreground/80 dark:bg-foreground/[0.08]">
													{renderItemIcon(item.iconKey)}
												</span>
												<span className="flex min-w-0 flex-1 flex-col">
													<span className="truncate font-medium text-sm leading-tight">
														{item.title}
													</span>
													{item.subtitle ? (
														<span className="truncate text-muted-foreground text-xs leading-snug">
															{item.subtitle}
														</span>
													) : null}
												</span>
												{item.badge ? (
													<span
														className={cn(
															'shrink-0 rounded-full px-2 py-0.5 font-medium text-[11px] leading-tight tabular-nums',
															badgeToneClassName(item.badgeTone)
														)}
													>
														{item.badge}
													</span>
												) : null}
												{item.shortcut ? (
													<CommandShortcut>{item.shortcut}</CommandShortcut>
												) : null}
											</CommandItem>
										)}
									</CommandCollection>
								</CommandGroup>
							</Fragment>
						))}
					</CommandList>
					<CommandFooter className="border-border/60 px-4 py-2.5 text-[11px]">
						<div className="flex flex-wrap items-center gap-3">
							<span className="inline-flex items-center gap-1">
								<kbd className="rounded border border-border/70 bg-foreground/[0.04] px-1.5 py-0.5 font-sans text-[10px]">
									↑↓
								</kbd>
								{t('common:commandPalette.hintNavigate', {
									defaultValue: 'Navigate',
								})}
							</span>
							<span className="inline-flex items-center gap-1">
								<kbd className="rounded border border-border/70 bg-foreground/[0.04] px-1.5 py-0.5 font-sans text-[10px]">
									↵
								</kbd>
								{t('common:commandPalette.hintSelect', {
									defaultValue: 'Open',
								})}
							</span>
							<span className="inline-flex items-center gap-1">
								<kbd className="rounded border border-border/70 bg-foreground/[0.04] px-1.5 py-0.5 font-sans text-[10px]">
									Esc
								</kbd>
								{t('common:commandPalette.hintClose', {
									defaultValue: 'Close',
								})}
							</span>
						</div>
						<div className="flex items-center gap-2">
							{isLoadingSources ? (
								<Loader2 className="size-3 animate-spin text-muted-foreground" />
							) : null}
							<kbd className="rounded border border-border/70 bg-foreground/[0.04] px-1.5 py-0.5 font-sans text-[10px] tracking-wide">
								{shortcutHint}
							</kbd>
						</div>
					</CommandFooter>
				</Command>
			</CommandDialogPopup>
		</CommandDialog>
	)
}
