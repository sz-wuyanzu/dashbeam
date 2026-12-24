import { getCurrentWebview } from '@tauri-apps/api/webview'
import {
	BellOff,
	Check,
	Copy,
	FileCode2,
	Keyboard,
	Loader2,
	Mail,
	MessageSquare,
	Monitor,
	Plus,
	Send,
	Trash2,
	Upload,
} from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { DeviceAvatar } from '@/components/common/DeviceAvatar'
import {
	GroupAvatar,
	type GroupAvatarMember,
} from '@/components/common/GroupAvatar'
import { MailProxyBadge } from '@/components/otp/MailProxyBadge'
import { useReceiverContext } from '@/components/receiver/ReceiverProvider'
import { useSenderContext } from '@/components/sender/SenderProvider'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '@/components/ui/frame'
import { Input } from '@/components/ui/input'
import { Progress } from '@/components/ui/progress'
import {
	Select,
	SelectItem,
	SelectPopup,
	SelectTrigger,
	SelectValue,
} from '@/components/ui/select'
import { toastManager } from '@/components/ui/toast'
import { useTranslation } from '@/i18n'
import {
	computeAlertableChatTotalUnread,
	formatChatMessagePreview,
	formatChatTimestamp,
	isChatConversationMuted,
	shouldSendOnKeyDown,
	validateChatDraft,
} from '@/lib/chat'
import type { ChatGroupMessageRecord, ChatMessageRecord } from '@/lib/chat-api'
import { type HostsSnapshot, loadHosts } from '@/lib/hosts-api'
import {
	kvmGetState,
	kvmSendTextInput,
	onKvmSessionChanged,
	onKvmStateChanged,
} from '@/lib/kvm-api'
import type { KvmActiveSessionStatus } from '@/lib/kvm-types'
import { formatOtpCountdown, formatOtpReceivedTime } from '@/lib/otp'
import { copyOtpWithAutoClear } from '@/lib/otp-clipboard'
import { effectiveDisplayName, isPairedDeviceActive } from '@/lib/pairing-api'
import {
	IS_ANDROID,
	IS_HOSTS_SUPPORTED,
	IS_IOS,
	IS_MAIL_WATCHER_SUPPORTED,
	IS_TAURI,
	SHOW_KVM_SETTINGS,
} from '@/lib/platform'
import { openDialog, type UnlistenFn } from '@/lib/platform-api'
import { copyTextToClipboard } from '@/lib/utils'
import { selectSendDocument } from '@/plugins/nativeUtils'
import { useAppSettingStore } from '@/store/app-setting'
import { useChatStore } from '@/store/chat-store'
import { useOtpStore } from '@/store/otp-store'
import { usePairingDataStore } from '@/store/pairing-data-store'
import { useTransferTabStore } from '@/store/transfer-tab-store'

function statusDotClass(state?: string) {
	switch (state) {
		case 'listening':
		case 'polling':
			return 'bg-[#34c759] dark:bg-[#30d158]'
		case 'connecting':
			return 'bg-[#ff9500] dark:bg-[#ff9f0a] animate-pulse'
		case 'error':
			return 'bg-[#ff3b30] dark:bg-[#ff453a]'
		default:
			return 'bg-muted-foreground/40'
	}
}

export function OverviewPage() {
	const { t } = useTranslation()
	const navigate = useNavigate()
	const requestTab = useTransferTabStore((s) => s.requestTab)

	const items = useOtpStore((s) => s.items)
	const accounts = useOtpStore((s) => s.accounts)
	const statuses = useOtpStore((s) => s.statuses)
	const removeOtp = useOtpStore((s) => s.removeOtp)
	const clearOtps = useOtpStore((s) => s.clearOtps)

	const {
		isSharing,
		isTransporting,
		transferProgress,
		selectedPath,
		handleFilesSelect,
	} = useSenderContext()
	const {
		isReceiving,
		isTransporting: isRecvTransporting,
		transferProgress: recvProgress,
	} = useReceiverContext()

	const [copiedId, setCopiedId] = useState<string | null>(null)
	const [typedId, setTypedId] = useState<string | null>(null)
	const [copiedChatId, setCopiedChatId] = useState<string | null>(null)
	const [quickChatTarget, setQuickChatTarget] = useState<string>('')
	const [quickChatText, setQuickChatText] = useState('')
	const [isSendingQuickChat, setIsSendingQuickChat] = useState(false)
	const [kvmSession, setKvmSession] = useState<KvmActiveSessionStatus | null>(
		null
	)
	const [hostsSnapshot, setHostsSnapshot] = useState<HostsSnapshot | null>(null)
	const [isDragOver, setIsDragOver] = useState(false)

	useEffect(() => {
		if (!SHOW_KVM_SETTINGS || !IS_TAURI) return
		let disposed = false
		const stops: UnlistenFn[] = []
		const keep = (stop: UnlistenFn) => {
			if (disposed) stop()
			else stops.push(stop)
		}
		void kvmGetState()
			.then((s) => {
				if (!disposed) setKvmSession(s.session)
			})
			.catch(() => {})
		void onKvmStateChanged((s) => {
			if (!disposed) setKvmSession(s.session)
		})
			.then(keep)
			.catch(() => {})
		void onKvmSessionChanged((session) => {
			if (!disposed) setKvmSession(session)
		})
			.then(keep)
			.catch(() => {})
		return () => {
			disposed = true
			for (const stop of stops) stop()
		}
	}, [])

	useEffect(() => {
		if (!IS_HOSTS_SUPPORTED || !IS_TAURI) return
		let disposed = false
		void loadHosts()
			.then((snap) => {
				if (!disposed) setHostsSnapshot(snap)
			})
			.catch(() => {})
		return () => {
			disposed = true
		}
	}, [])

	const pairedDevices = usePairingDataStore((s) => s.devices)
	const thisDevice = usePairingDataStore((s) => s.thisDevice)
	const summariesByPeer = useChatStore((s) => s.summariesByPeer)
	const groupsById = useChatStore((s) => s.groupsById)
	const mutedChatConversations = useAppSettingStore(
		(s) => s.mutedChatConversations
	)
	const totalUnread = useMemo(
		() =>
			computeAlertableChatTotalUnread(
				summariesByPeer,
				groupsById,
				mutedChatConversations
			),
		[groupsById, mutedChatConversations, summariesByPeer]
	)
	const selectChatPeer = useChatStore((s) => s.selectPeer)
	const selectChatGroup = useChatStore((s) => s.selectGroup)
	const sendChat = useChatStore((s) => s.sendMessage)
	const sendGroupChat = useChatStore((s) => s.sendGroupMessage)

	const activeDevices = useMemo(
		() => pairedDevices.filter(isPairedDeviceActive),
		[pairedDevices]
	)
	const deviceById = useMemo(
		() => new Map(activeDevices.map((d) => [d.endpoint_id.toLowerCase(), d])),
		[activeDevices]
	)
	const sortedActiveDevices = useMemo(
		() =>
			[...activeDevices].sort((a, b) => Number(b.online) - Number(a.online)),
		[activeDevices]
	)
	const activeGroups = useMemo(
		() =>
			Object.values(groupsById)
				.filter((g) => !g.group.left)
				.sort(
					(a, b) =>
						Math.max(b.lastMessage?.createdAt ?? 0, b.group.updatedAt) -
						Math.max(a.lastMessage?.createdAt ?? 0, a.group.updatedAt)
				),
		[groupsById]
	)
	const activeGroupById = useMemo(
		() => new Map(activeGroups.map((g) => [g.group.id, g])),
		[activeGroups]
	)

	type RecentOverviewItem =
		| {
				kind: 'direct'
				targetKey: string
				peerEndpointId: string
				unreadCount: number
				lastMessage: ChatMessageRecord
		  }
		| {
				kind: 'group'
				targetKey: string
				groupId: string
				groupName: string
				members: GroupAvatarMember[]
				memberCount: number
				left: boolean
				unreadCount: number
				lastMessage: ChatGroupMessageRecord
		  }

	const selfEndpointId = thisDevice?.endpoint_id?.trim().toLowerCase() ?? ''

	const recentChats = useMemo<RecentOverviewItem[]>(() => {
		const directItems: RecentOverviewItem[] = Object.values(summariesByPeer)
			.filter((s): s is typeof s & { lastMessage: ChatMessageRecord } =>
				Boolean(s.lastMessage)
			)
			.map((s) => ({
				kind: 'direct',
				targetKey: `direct:${s.peerEndpointId}`,
				peerEndpointId: s.peerEndpointId,
				unreadCount: s.unreadCount,
				lastMessage: s.lastMessage,
			}))
		const groupItems: RecentOverviewItem[] = Object.values(groupsById)
			.filter((g): g is typeof g & { lastMessage: ChatGroupMessageRecord } =>
				Boolean(g.lastMessage)
			)
			.map((g) => ({
				kind: 'group',
				targetKey: `group:${g.group.id}`,
				groupId: g.group.id,
				groupName: g.group.name,
				members: g.group.members.map((m) => {
					const mKey = m.endpointId.toLowerCase()
					if (selfEndpointId && mKey === selfEndpointId) {
						return {
							endpointId: m.endpointId,
							displayName: thisDevice?.display_name || m.displayName,
						}
					}
					const matched = deviceById.get(mKey)
					return {
						endpointId: m.endpointId,
						displayName: matched
							? effectiveDisplayName(matched)
							: m.displayName,
					}
				}),
				memberCount: g.group.members.length,
				left: g.group.left,
				unreadCount: g.unreadCount,
				lastMessage: g.lastMessage,
			}))
		return [...directItems, ...groupItems]
			.sort((a, b) => b.lastMessage.createdAt - a.lastMessage.createdAt)
			.slice(0, 3)
	}, [
		deviceById,
		groupsById,
		selfEndpointId,
		summariesByPeer,
		thisDevice?.display_name,
	])

	useEffect(() => {
		const validTargets = new Set<string>([
			...sortedActiveDevices.map(
				(d) => `direct:${d.endpoint_id.toLowerCase()}`
			),
			...activeGroups.map((g) => `group:${g.group.id}`),
		])
		if (validTargets.size === 0) {
			if (quickChatTarget !== '') setQuickChatTarget('')
			return
		}
		if (!validTargets.has(quickChatTarget)) {
			const preferred =
				recentChats.find((c) => validTargets.has(c.targetKey))?.targetKey ??
				(sortedActiveDevices[0]
					? `direct:${sortedActiveDevices[0].endpoint_id.toLowerCase()}`
					: `group:${activeGroups[0].group.id}`)
			setQuickChatTarget(preferred)
		}
	}, [activeGroups, quickChatTarget, recentChats, sortedActiveDevices])

	const handleCopyChat = async (id: string, text: string) => {
		try {
			await copyTextToClipboard(text)
			setCopiedChatId(id)
			window.setTimeout(
				() => setCopiedChatId((cur) => (cur === id ? null : cur)),
				1500
			)
		} catch (error) {
			console.error('Failed to copy recent chat message:', error)
		}
	}

	const handleQuickChatSend = async () => {
		if (!quickChatTarget || isSendingQuickChat) return
		const check = validateChatDraft(quickChatText)
		if (!check.ok) return
		const text = quickChatText
		setIsSendingQuickChat(true)
		setQuickChatText('')
		try {
			const record = quickChatTarget.startsWith('group:')
				? await sendGroupChat(quickChatTarget.slice('group:'.length), text)
				: await sendChat(
						quickChatTarget.startsWith('direct:')
							? quickChatTarget.slice('direct:'.length)
							: quickChatTarget,
						text
					)
			if (record.status === 'failed') {
				toastManager.add({
					title: t('common:chat.sendFailedTitle'),
					description: record.error || t('common:chat.sendFailedDesc'),
					type: 'error',
				})
			}
		} catch (error) {
			setQuickChatText(text)
			toastManager.add({
				title: t('common:chat.sendFailedTitle'),
				description:
					error instanceof Error
						? error.message
						: t('common:chat.sendFailedDesc'),
				type: 'error',
			})
		} finally {
			setIsSendingQuickChat(false)
		}
	}

	const statusByAccount = new Map(statuses.map((s) => [s.accountId, s]))
	const runningCount = accounts.filter((acc) => {
		const st = statusByAccount.get(acc.id)?.state
		return (
			acc.enabled &&
			(st === 'listening' || st === 'polling' || st === 'connecting')
		)
	}).length

	const handleCopy = async (id: string, code: string) => {
		try {
			await copyOtpWithAutoClear(
				code,
				useAppSettingStore.getState().otpAutoClearClipboardSeconds
			)
			setCopiedId(id)
			window.setTimeout(
				() => setCopiedId((cur) => (cur === id ? null : cur)),
				1500
			)
		} catch (error) {
			console.error('Failed to copy OTP:', error)
		}
	}

	const handleTypeOtp = async (id: string, code: string) => {
		try {
			await kvmSendTextInput(code)
			setTypedId(id)
			window.setTimeout(
				() => setTypedId((cur) => (cur === id ? null : cur)),
				1500
			)
			toastManager.add({
				title: t('common:overview.otpCard.typedToKvm', {
					defaultValue: 'Code typed to remote screen',
				}),
				type: 'success',
			})
		} catch (error) {
			toastManager.add({
				title: t('common:overview.otpCard.typeToKvmFailed', {
					defaultValue: 'Failed to type code',
				}),
				description: error instanceof Error ? error.message : String(error),
				type: 'error',
			})
		}
	}

	const handleQuickPickFiles = async () => {
		if (IS_ANDROID || IS_IOS) {
			await selectSendDocument(
				() => {},
				() => {},
				(paths) => {
					if (paths.length === 0) return
					void handleFilesSelect(paths, 'file').then(() => {
						requestTab('send')
						navigate('/transfer')
					})
				},
				(message) => {
					toastManager.add({
						title: t('common:errors.fileDialogFailed'),
						description: message,
						type: 'error',
					})
				}
			)
			return
		}
		const selected = await openDialog({ multiple: true })
		if (!selected) return
		const paths = Array.isArray(selected) ? selected : [selected]
		if (paths.length === 0) return
		await handleFilesSelect(paths)
		requestTab('send')
		navigate('/transfer')
	}

	const handleOpenReceive = () => {
		requestTab('receive')
		navigate('/transfer')
	}

	const activeSend = isSharing || isTransporting
	const activeRecv = isReceiving || isRecvTransporting
	const isTransferIdle = !(activeSend || activeRecv)
	const isTransferIdleRef = useRef(isTransferIdle)
	isTransferIdleRef.current = isTransferIdle
	const handleFilesSelectRef = useRef(handleFilesSelect)
	handleFilesSelectRef.current = handleFilesSelect
	const requestTabRef = useRef(requestTab)
	requestTabRef.current = requestTab
	const navigateRef = useRef(navigate)
	navigateRef.current = navigate

	useEffect(() => {
		if (!IS_TAURI || IS_ANDROID || IS_IOS) return
		let active = true
		const stop = getCurrentWebview().onDragDropEvent(({ payload }) => {
			if (!active) return
			if (payload.type === 'enter' || payload.type === 'over') {
				if (isTransferIdleRef.current) setIsDragOver(true)
				return
			}
			if (payload.type === 'leave') {
				setIsDragOver(false)
				return
			}
			if (payload.type === 'drop') {
				setIsDragOver(false)
				if (isTransferIdleRef.current && payload.paths.length > 0) {
					void handleFilesSelectRef.current(payload.paths).then(() => {
						requestTabRef.current('send')
						navigateRef.current('/transfer')
					})
				}
			}
		})
		return () => {
			active = false
			void stop.then((unlisten) => unlisten()).catch(() => {})
		}
	}, [])

	const enabledHostsCount = hostsSnapshot
		? hostsSnapshot.entries.filter((e) => e.enabled).length
		: null

	return (
		<div className="mx-auto w-full max-w-5xl flex-1 overflow-y-auto pb-6 pt-[calc(1.25rem+var(--safe-area-top))] pl-[calc(1rem+var(--safe-area-left))] pr-[calc(1rem+var(--safe-area-right))] sm:pl-[calc(1.5rem+var(--safe-area-left))] sm:pr-[calc(1.5rem+var(--safe-area-right))] space-y-5">
			<div className="flex flex-wrap items-center justify-between gap-3">
				<div className="space-y-1.5">
					<h1 className="font-heading text-[22px] font-semibold tracking-[-0.02em] text-foreground">
						{t('common:overview.title')}
					</h1>
					<div className="flex flex-wrap items-center gap-2">
						<p className="text-[13px] text-muted-foreground">
							{t('common:overview.subtitle')}
						</p>
						{SHOW_KVM_SETTINGS && IS_TAURI ? (
							<Link
								to="/kvm"
								className="inline-flex items-center gap-1.5 rounded-full border border-border/75 bg-muted/40 px-2.5 py-0.5 text-[11.5px] font-medium text-foreground hover:border-primary/50 hover:bg-muted/65 transition-colors"
							>
								<Monitor className="h-3 w-3 text-muted-foreground" />
								<span
									className={`h-1.5 w-1.5 rounded-full ${
										kvmSession?.phase === 'controlling'
											? 'bg-primary'
											: kvmSession?.phase === 'controlled'
												? 'bg-[#34c759] dark:bg-[#30d158]'
												: kvmSession?.phase === 'connecting'
													? 'bg-[#ff9500] dark:bg-[#ff9f0a] animate-pulse'
													: 'bg-muted-foreground/40'
									}`}
								/>
								<span>
									{kvmSession?.phase === 'controlling'
										? t('common:overview.status.kvmControlling', {
												defaultValue: 'Controlling {{device}}',
												device: kvmSession.peerName || '',
											})
										: kvmSession?.phase === 'controlled'
											? t('common:overview.status.kvmControlled', {
													defaultValue: 'Controlled by {{device}}',
													device: kvmSession.peerName || '',
												})
											: kvmSession?.phase === 'connecting'
												? t('common:overview.status.kvmConnecting', {
														defaultValue: 'KVM connecting',
													})
												: `${t('common:nav.kvm')} · ${t(
														'common:overview.status.kvmIdle',
														{ defaultValue: 'Idle' }
													)}`}
								</span>
							</Link>
						) : null}
						{IS_HOSTS_SUPPORTED && IS_TAURI && hostsSnapshot ? (
							<Link
								to="/hosts"
								className="inline-flex items-center gap-1.5 rounded-full border border-border/75 bg-muted/40 px-2.5 py-0.5 text-[11.5px] font-medium text-foreground hover:border-primary/50 hover:bg-muted/65 transition-colors"
								title={
									hostsSnapshot.external_modified
										? t('common:overview.status.hostsModified', {
												defaultValue: 'Modified externally',
											})
										: undefined
								}
							>
								<FileCode2 className="h-3 w-3 text-muted-foreground" />
								<span>
									{`${t('common:nav.hosts')} · ${t(
										'common:overview.status.hostsCount',
										{
											defaultValue: '{{count}} active',
											count: enabledHostsCount ?? 0,
										}
									)}`}
								</span>
								{hostsSnapshot.external_modified ? (
									<>
										<span
											aria-hidden="true"
											className="h-1.5 w-1.5 rounded-full bg-[#ff9500] dark:bg-[#ff9f0a]"
										/>
										<span className="sr-only">
											{t('common:overview.status.hostsModified', {
												defaultValue: 'Modified externally',
											})}
										</span>
									</>
								) : null}
							</Link>
						) : null}
					</div>
				</div>
				<Button
					type="button"
					size="sm"
					onClick={() => {
						requestTab('send')
						navigate('/transfer')
					}}
				>
					<Plus className="h-4 w-4 mr-1" />
					{t('common:overview.quickSendButton')}
				</Button>
			</div>

			<div className="grid grid-cols-1 md:grid-cols-2 gap-4 items-stretch">
				{IS_MAIL_WATCHER_SUPPORTED ? (
					<Frame className="flex flex-col">
						<FrameHeader className="flex-row items-center justify-between gap-2">
							<div className="flex items-center gap-2.5 min-w-0">
								<div className="relative flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] bg-primary/[0.12] text-primary dark:bg-primary/[0.2] dark:text-[#409cff]">
									<Mail className="h-4 w-4" />
									<span
										className={`absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2 border-background ${
											runningCount > 0
												? 'bg-[#34c759] dark:bg-[#30d158]'
												: 'bg-muted-foreground/40'
										}`}
									/>
								</div>
								<div className="min-w-0">
									<FrameTitle>{t('common:overview.otpCard.title')}</FrameTitle>
									<FrameDescription>
										{accounts.length === 0
											? t('common:overview.otpCard.noAccounts')
											: t('common:overview.otpCard.activeSummary', {
													running: runningCount,
													total: accounts.length,
												})}
									</FrameDescription>
								</div>
							</div>
							<Link
								to="/otp"
								className="text-xs font-medium text-primary hover:underline shrink-0"
							>
								{t('common:overview.otpCard.manageLink')}
							</Link>
						</FrameHeader>
						<FramePanel className="flex-1 flex flex-col gap-3">
							{accounts.length > 0 ? (
								<div className="flex flex-wrap gap-1.5">
									{accounts.map((acc) => {
										const st = statusByAccount.get(acc.id)
										return (
											<Link
												key={acc.id}
												to="/otp"
												className="inline-flex items-center gap-1.5 rounded-full border border-border/75 bg-muted/40 px-2.5 py-0.5 text-[11.5px] font-medium hover:border-primary/50 hover:bg-muted/65 transition-colors"
												title={st?.lastError ?? acc.username}
											>
												<span
													className={`h-1.5 w-1.5 rounded-full ${statusDotClass(st?.state)}`}
												/>
												<span className="max-w-[120px] truncate">
													{acc.label}
												</span>
												<MailProxyBadge proxy={acc.proxy} status={st} />
											</Link>
										)
									})}
								</div>
							) : null}

							<div className="flex items-center justify-between text-xs text-muted-foreground">
								<span>{t('common:overview.otpCard.retentionHint')}</span>
								{items.length > 0 ? (
									<button
										type="button"
										onClick={clearOtps}
										className="text-primary/90 hover:text-primary font-medium cursor-pointer transition-colors"
									>
										{t('common:overview.otpCard.clearAll')}
									</button>
								) : null}
							</div>

							{items.length === 0 ? (
								<div className="flex flex-1 flex-col items-center justify-center rounded-[14px] border border-dashed border-border/80 bg-muted/20 px-4 py-6 text-center text-xs text-muted-foreground gap-2.5">
									<div className="flex h-10 w-10 items-center justify-center rounded-full bg-primary/[0.08] text-primary/70">
										<Mail className="h-4.5 w-4.5" />
									</div>
									<span>{t('common:overview.otpCard.empty')}</span>
									{accounts.length === 0 ? (
										<Button
											type="button"
											size="sm"
											variant="outline"
											onClick={() => navigate('/otp')}
										>
											{t('common:overview.otpCard.setupButton')}
										</Button>
									) : null}
								</div>
							) : (
								<div className="space-y-2 max-h-56 overflow-y-auto pr-0.5">
									{items.map((item) => (
										<div
											key={item.id}
											className="flex items-center justify-between gap-2.5 rounded-[14px] border border-border/70 bg-muted/30 px-3.5 py-2.5 transition-colors hover:bg-muted/45"
										>
											<div className="min-w-0 space-y-1">
												<div className="flex items-center gap-2">
													<span className="truncate text-xs font-medium text-foreground">
														{item.service}
													</span>
													<span className="rounded-[8px] bg-primary/[0.11] px-2 py-0.5 font-mono text-[14px] font-semibold tracking-[0.12em] tabular-nums text-primary dark:bg-primary/[0.2] dark:text-[#409cff]">
														{item.code}
													</span>
												</div>
												{item.senderEmail ? (
													<div
														className="truncate text-xs text-muted-foreground"
														title={item.senderEmail}
													>
														{t('common:otp.fromSender', {
															sender: item.senderEmail,
														})}
													</div>
												) : null}
												<div className="truncate text-[11px] text-muted-foreground">
													{t('common:otp.mailboxLabel', {
														mailbox: item.accountLabel,
													})}{' '}
													·{' '}
													<span className="font-mono tabular-nums">
														{t('common:otp.receivedAtLabel', {
															time: formatOtpReceivedTime(item.receivedAt),
														})}
													</span>{' '}
													·{' '}
													<span className="font-mono tabular-nums">
														{t('common:otp.expiresInLabel', {
															countdown: formatOtpCountdown(item.expiresAt),
														})}
													</span>
												</div>
											</div>
											<div className="flex items-center gap-1 shrink-0">
												{kvmSession?.phase === 'controlling' ? (
													<Button
														type="button"
														size="sm"
														variant="outline"
														onClick={() =>
															void handleTypeOtp(item.id, item.code)
														}
														title={t('common:overview.otpCard.typeToKvm', {
															defaultValue: 'Type to KVM',
														})}
													>
														{typedId === item.id ? (
															<Check className="h-3.5 w-3.5 mr-1" />
														) : (
															<Keyboard className="h-3.5 w-3.5 mr-1" />
														)}
														{t('common:overview.otpCard.typeToKvmShort', {
															defaultValue: 'Type',
														})}
													</Button>
												) : null}
												<Button
													type="button"
													size="sm"
													onClick={() => void handleCopy(item.id, item.code)}
												>
													{copiedId === item.id ? (
														<>
															<Check className="h-3.5 w-3.5 mr-1" />
															{t('common:otp.copied')}
														</>
													) : (
														<>
															<Copy className="h-3.5 w-3.5 mr-1" />
															{t('common:otp.copy')}
														</>
													)}
												</Button>
												<Button
													type="button"
													size="icon-sm"
													variant="ghost"
													onClick={() => removeOtp(item.id)}
													aria-label={t('common:close')}
												>
													<Trash2 className="h-3.5 w-3.5" />
												</Button>
											</div>
										</div>
									))}
								</div>
							)}
						</FramePanel>
					</Frame>
				) : null}

				<Frame className="flex flex-col">
					<FrameHeader className="flex-row items-center justify-between gap-2">
						<div className="flex items-center gap-2.5 min-w-0">
							<div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] bg-[#5856d6]/12 text-[#5856d6] dark:bg-[#5e5ce6]/22 dark:text-[#7d7aff]">
								<Upload className="h-4 w-4" />
							</div>
							<div className="min-w-0">
								<FrameTitle>
									{t('common:overview.transferCard.title')}
								</FrameTitle>
								<FrameDescription>
									{t('common:overview.transferCard.subtitle')}
								</FrameDescription>
							</div>
						</div>
						<div className="flex items-center gap-3 shrink-0">
							<Link
								to="/history"
								className="text-xs text-muted-foreground hover:text-foreground hover:underline"
							>
								{t('common:nav.history')}
							</Link>
							<Link
								to="/transfer"
								className="text-xs font-medium text-primary hover:underline"
							>
								{t('common:overview.transferCard.openLink')}
							</Link>
						</div>
					</FrameHeader>
					<FramePanel className="flex-1 flex flex-col justify-between gap-3">
						{activeSend || activeRecv ? (
							<div className="rounded-[14px] border border-border/70 bg-muted/30 p-4 space-y-2.5 flex-1 flex flex-col justify-center">
								<div className="flex items-center justify-between text-xs">
									<span className="font-medium truncate">
										{activeSend
											? selectedPath?.split(/[/\\]/).pop() ||
												t('common:overview.transferCard.sharingActive')
											: t('common:overview.transferCard.receivingActive')}
									</span>
									<span className="font-mono tabular-nums font-medium text-primary">
										{Math.round(
											(activeSend
												? transferProgress?.percentage
												: recvProgress?.percentage) ?? 0
										)}
										%
									</span>
								</div>
								<Progress
									value={
										(activeSend
											? transferProgress?.percentage
											: recvProgress?.percentage) ?? 0
									}
								/>
								<div className="flex justify-end">
									<Button
										type="button"
										size="sm"
										variant="outline"
										onClick={() => navigate('/transfer')}
									>
										{t('common:overview.transferCard.viewProgress')}
									</Button>
								</div>
							</div>
						) : (
							<div
								data-drag-over={isDragOver ? 'true' : undefined}
								onDragOver={(e) => {
									e.preventDefault()
									setIsDragOver(true)
								}}
								onDragLeave={() => setIsDragOver(false)}
								onDrop={(e) => {
									e.preventDefault()
									setIsDragOver(false)
								}}
								className={`flex-1 rounded-[14px] border border-dashed p-5 flex flex-col items-center justify-center text-center gap-3 transition-colors ${
									isDragOver
										? 'border-primary bg-primary/[0.06] ring-2 ring-primary/25'
										: 'border-border/80 bg-muted/20'
								}`}
							>
								<div className="flex h-12 w-12 items-center justify-center rounded-full bg-primary/[0.1] text-primary ring-1 ring-primary/15">
									<Upload className="h-5 w-5" />
								</div>
								<div className="space-y-1">
									<p className="text-[13px] font-medium text-foreground">
										{t('common:overview.transferCard.idleTitle')}
									</p>
									<p className="text-xs text-muted-foreground">
										{t('common:overview.transferCard.idleDesc')}
									</p>
								</div>
								<div className="flex flex-wrap items-center justify-center gap-2 pt-1">
									<Button
										type="button"
										size="sm"
										onClick={() => void handleQuickPickFiles()}
									>
										<Send className="h-3.5 w-3.5 mr-1" />
										{t('common:overview.transferCard.pickFiles')}
									</Button>
									<Button
										type="button"
										size="sm"
										variant="outline"
										onClick={handleOpenReceive}
									>
										{t('common:overview.transferCard.receiveTab')}
									</Button>
								</div>
							</div>
						)}
					</FramePanel>
				</Frame>
			</div>

			{IS_TAURI ? (
				<Frame className="flex flex-col">
					<FrameHeader className="flex-row items-center justify-between gap-2">
						<div className="flex items-center gap-2.5 min-w-0">
							<div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] bg-[#34c759]/14 text-[#248a3d] dark:bg-[#30d158]/20 dark:text-[#30d158]">
								<MessageSquare className="h-4 w-4" />
							</div>
							<div className="min-w-0">
								<div className="flex items-center gap-2">
									<FrameTitle>{t('common:overview.chatCard.title')}</FrameTitle>
									{totalUnread > 0 ? (
										<Badge className="bg-[#ff3b30] dark:bg-[#ff453a] text-white text-[11px] px-1.5 py-0">
											{t('common:overview.chatCard.unreadBadge', {
												count: totalUnread,
											})}
										</Badge>
									) : null}
								</div>
								<FrameDescription>
									{t('common:overview.chatCard.subtitle')}
								</FrameDescription>
							</div>
						</div>
						<Link
							to="/chat"
							className="text-xs font-medium text-primary hover:underline shrink-0"
						>
							{t('common:overview.chatCard.openLink')}
						</Link>
					</FrameHeader>
					<FramePanel className="space-y-3">
						{recentChats.length === 0 ? (
							<div className="rounded-[14px] border border-dashed border-border/80 bg-muted/20 px-4 py-5 text-center text-xs text-muted-foreground">
								{t('common:overview.chatCard.empty')}
							</div>
						) : (
							<div className="space-y-2">
								{recentChats.map((item) => {
									const last = item.lastMessage
									const isCopied = copiedChatId === last.id
									const previewText = formatChatMessagePreview(last, {
										imageLabel: t('common:chat.attachmentImageTag'),
										fileLabel: t('common:chat.attachmentFileTag'),
										multiName: (name, count) =>
											t('common:chat.attachmentMultiName', {
												name,
												count,
											}),
									})
									const isGroup = item.kind === 'group'
									const isMuted = isGroup
										? isChatConversationMuted(
												mutedChatConversations,
												'group',
												item.groupId
											)
										: isChatConversationMuted(
												mutedChatConversations,
												'direct',
												item.peerEndpointId
											)
									const peer = !isGroup
										? deviceById.get(item.peerEndpointId)
										: undefined
									const displayTitle = isGroup
										? item.groupName
										: peer
											? effectiveDisplayName(peer)
											: item.peerEndpointId.slice(0, 8)
									const groupSenderDevice =
										isGroup && 'senderEndpointId' in last
											? deviceById.get(last.senderEndpointId.toLowerCase())
											: undefined
									const groupSender =
										isGroup && 'senderEndpointId' in last
											? groupSenderDevice
												? effectiveDisplayName(groupSenderDevice)
												: last.senderName
											: ''
									return (
										<div
											key={item.targetKey}
											className="flex items-center justify-between gap-2.5 rounded-[14px] border border-border/70 bg-muted/30 px-3.5 py-2.5 transition-colors hover:bg-muted/45"
										>
											<button
												type="button"
												onClick={() => {
													if (isGroup) {
														void selectChatGroup(item.groupId)
													} else {
														void selectChatPeer(item.peerEndpointId)
													}
													navigate('/chat')
												}}
												className="flex min-w-0 flex-1 items-center gap-2.5 text-left cursor-pointer group"
											>
												{isGroup ? (
													<GroupAvatar members={item.members} size="sm" />
												) : (
													<DeviceAvatar
														endpointId={item.peerEndpointId}
														displayName={displayTitle}
														size="sm"
														online={peer?.online}
													/>
												)}
												<div className="min-w-0 flex-1">
													<div className="flex items-center gap-2">
														<span className="truncate text-[13px] font-medium group-hover:text-primary transition-colors">
															{displayTitle}
														</span>
														{isGroup ? (
															<span className="shrink-0 rounded-full bg-foreground/[0.06] dark:bg-white/[0.08] px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground">
																{t('common:chat.groupMemberCountShort', {
																	count: item.memberCount,
																})}
															</span>
														) : null}
														{isMuted ? (
															<BellOff
																className="h-3 w-3 shrink-0 text-muted-foreground/75"
																aria-label={t('common:chat.dndActiveBadge')}
															/>
														) : null}
														{item.unreadCount > 0 ? (
															<span
																className={
																	isMuted
																		? 'rounded-full bg-muted-foreground/25 px-1.5 py-0.5 text-[10px] font-semibold leading-none text-muted-foreground tabular-nums'
																		: 'rounded-full bg-[#ff3b30] dark:bg-[#ff453a] px-1.5 py-0.5 text-[10px] font-semibold leading-none text-white tabular-nums'
																}
															>
																{item.unreadCount}
															</span>
														) : null}
														<span className="font-mono text-[11px] tabular-nums text-muted-foreground">
															{formatChatTimestamp(last.createdAt)}
														</span>
													</div>
													<p className="mt-0.5 truncate text-xs text-muted-foreground">
														{isGroup &&
														last.direction === 'receive' &&
														groupSender
															? `${groupSender}: ${previewText}`
															: previewText}
													</p>
												</div>
											</button>
											{last.kind !== 'image' && last.kind !== 'file' ? (
												<Button
													type="button"
													size="sm"
													variant="outline"
													className="shrink-0"
													onClick={() =>
														void handleCopyChat(last.id, last.text)
													}
												>
													{isCopied ? (
														<>
															<Check className="h-3.5 w-3.5 mr-1" />
															{t('common:otp.copied')}
														</>
													) : (
														<>
															<Copy className="h-3.5 w-3.5 mr-1" />
															{t('common:otp.copy')}
														</>
													)}
												</Button>
											) : null}
										</div>
									)
								})}
							</div>
						)}

						{sortedActiveDevices.length > 0 || activeGroups.length > 0 ? (
							<div className="flex flex-wrap sm:flex-nowrap items-center gap-2 pt-2.5 border-t border-border/75">
								<Select
									value={quickChatTarget}
									onValueChange={(value) => {
										if (value) setQuickChatTarget(value)
									}}
								>
									<SelectTrigger className="w-full sm:w-48 shrink-0 text-xs">
										<SelectValue>
											{quickChatTarget.startsWith('group:')
												? `${t('common:chat.groupBadgePrefix')} ${
														activeGroupById.get(
															quickChatTarget.slice('group:'.length)
														)?.group.name ?? ''
													}`
												: (() => {
														const targetDevice = deviceById.get(
															quickChatTarget.startsWith('direct:')
																? quickChatTarget.slice('direct:'.length)
																: quickChatTarget
														)
														return targetDevice
															? effectiveDisplayName(targetDevice)
															: t('common:overview.chatCard.selectDevice')
													})()}
										</SelectValue>
									</SelectTrigger>
									<SelectPopup>
										{sortedActiveDevices.map((d) => {
											const name = effectiveDisplayName(d)
											return (
												<SelectItem
													key={`direct:${d.endpoint_id}`}
													value={`direct:${d.endpoint_id.toLowerCase()}`}
												>
													{d.online
														? name
														: `${name} (${t('common:chat.offline')})`}
												</SelectItem>
											)
										})}
										{activeGroups.map((g) => (
											<SelectItem
												key={`group:${g.group.id}`}
												value={`group:${g.group.id}`}
											>
												{`${t('common:chat.groupBadgePrefix')} ${g.group.name} (${g.group.members.length})`}
											</SelectItem>
										))}
									</SelectPopup>
								</Select>
								<Input
									value={quickChatText}
									onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
										setQuickChatText(e.target.value)
									}
									onKeyDown={(e: React.KeyboardEvent<HTMLInputElement>) => {
										if (shouldSendOnKeyDown(e)) {
											e.preventDefault()
											void handleQuickChatSend()
										}
									}}
									disabled={isSendingQuickChat}
									placeholder={
										quickChatTarget.startsWith('direct:') &&
										deviceById.get(quickChatTarget.slice('direct:'.length))
											?.online === false
											? t('common:chat.placeholderOffline')
											: t('common:overview.chatCard.quickInputPlaceholder')
									}
									className="flex-1 text-xs"
								/>
								<Button
									type="button"
									size="sm"
									disabled={
										isSendingQuickChat ||
										!quickChatTarget ||
										!validateChatDraft(quickChatText).ok
									}
									onClick={() => void handleQuickChatSend()}
									className="shrink-0"
								>
									{isSendingQuickChat ? (
										<Loader2 className="h-3.5 w-3.5 animate-spin" />
									) : (
										<>
											<Send className="h-3.5 w-3.5 mr-1" />
											{t('common:send')}
										</>
									)}
								</Button>
							</div>
						) : (
							<p className="text-xs text-muted-foreground pt-1 border-t border-border">
								{t('common:overview.chatCard.noOnlineDevices')}
							</p>
						)}
					</FramePanel>
				</Frame>
			) : null}
		</div>
	)
}
