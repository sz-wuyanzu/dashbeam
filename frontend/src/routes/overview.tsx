import {
	Check,
	Copy,
	Loader2,
	Mail,
	MessageSquare,
	Plus,
	Send,
	Trash2,
	Upload,
} from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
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
	formatChatMessagePreview,
	formatChatTimestamp,
	shouldSendOnKeyDown,
	validateChatDraft,
} from '@/lib/chat'
import { formatOtpCountdown, formatOtpReceivedTime } from '@/lib/otp'
import { isPairedDeviceActive } from '@/lib/pairing-api'
import { IS_DESKTOP, IS_TAURI } from '@/lib/platform'
import { openDialog } from '@/lib/platform-api'
import { copyTextToClipboard } from '@/lib/utils'
import { useChatStore } from '@/store/chat-store'
import { useOtpStore } from '@/store/otp-store'
import { usePairingDataStore } from '@/store/pairing-data-store'
import { useTransferTabStore } from '@/store/transfer-tab-store'

function statusDotClass(state?: string) {
	switch (state) {
		case 'listening':
		case 'polling':
			return 'bg-emerald-500'
		case 'connecting':
			return 'bg-amber-500 animate-pulse'
		case 'error':
			return 'bg-destructive'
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
	const [copiedChatId, setCopiedChatId] = useState<string | null>(null)
	const [quickChatTarget, setQuickChatTarget] = useState<string>('')
	const [quickChatText, setQuickChatText] = useState('')
	const [isSendingQuickChat, setIsSendingQuickChat] = useState(false)

	const pairedDevices = usePairingDataStore((s) => s.devices)
	const summariesByPeer = useChatStore((s) => s.summariesByPeer)
	const totalUnread = useChatStore((s) => s.totalUnread)
	const selectChatPeer = useChatStore((s) => s.selectPeer)
	const sendChat = useChatStore((s) => s.sendMessage)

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
	const recentChats = useMemo(
		() =>
			Object.values(summariesByPeer)
				.filter((s) => Boolean(s.lastMessage))
				.sort(
					(a, b) =>
						(b.lastMessage?.createdAt ?? 0) - (a.lastMessage?.createdAt ?? 0)
				)
				.slice(0, 3),
		[summariesByPeer]
	)

	useEffect(() => {
		if (sortedActiveDevices.length === 0) {
			if (quickChatTarget !== '') setQuickChatTarget('')
			return
		}
		const stillValid = sortedActiveDevices.some(
			(d) => d.endpoint_id.toLowerCase() === quickChatTarget
		)
		if (!stillValid) {
			const preferred =
				recentChats.find((c) =>
					sortedActiveDevices.some(
						(d) => d.endpoint_id.toLowerCase() === c.peerEndpointId
					)
				)?.peerEndpointId ?? sortedActiveDevices[0].endpoint_id.toLowerCase()
			setQuickChatTarget(preferred)
		}
	}, [quickChatTarget, recentChats, sortedActiveDevices])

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
			const record = await sendChat(quickChatTarget, text)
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
			await copyTextToClipboard(code)
			setCopiedId(id)
			window.setTimeout(
				() => setCopiedId((cur) => (cur === id ? null : cur)),
				1500
			)
		} catch (error) {
			console.error('Failed to copy OTP:', error)
		}
	}

	const handleQuickPickFiles = async () => {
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

	return (
		<div className="mx-auto w-full max-w-5xl flex-1 overflow-y-auto px-4 py-5 sm:px-6 space-y-5">
			<div className="flex flex-wrap items-center justify-between gap-3">
				<div>
					<h1 className="text-lg font-semibold tracking-tight">
						{t('common:overview.title')}
					</h1>
					<p className="text-xs text-muted-foreground">
						{t('common:overview.subtitle')}
					</p>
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
				{IS_DESKTOP ? (
					<Frame className="flex flex-col">
						<FrameHeader className="flex-row items-center justify-between gap-2">
							<div className="flex items-center gap-2 min-w-0">
								<span
									className={`h-2.5 w-2.5 rounded-full shrink-0 ${
										runningCount > 0
											? 'bg-emerald-500'
											: 'bg-muted-foreground/40'
									}`}
								/>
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
								className="text-xs text-primary hover:underline shrink-0"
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
												className="inline-flex items-center gap-1.5 rounded-md border border-border bg-muted/40 px-2 py-0.5 text-xs hover:border-primary transition-colors"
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
										className="hover:text-foreground cursor-pointer"
									>
										{t('common:overview.otpCard.clearAll')}
									</button>
								) : null}
							</div>

							{items.length === 0 ? (
								<div className="flex flex-1 flex-col items-center justify-center rounded-lg border border-dashed border-border bg-muted/20 px-4 py-6 text-center text-xs text-muted-foreground gap-2">
									<Mail className="h-5 w-5 opacity-60" />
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
											className="flex items-center justify-between gap-2 rounded-lg border border-border bg-muted/35 px-3 py-2"
										>
											<div className="min-w-0 space-y-0.5">
												<div className="flex items-center gap-2">
													<span className="truncate text-xs font-medium">
														{item.service}
													</span>
													<span className="font-mono text-sm font-bold tracking-wider text-foreground">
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
													<span className="font-mono">
														{t('common:otp.receivedAtLabel', {
															time: formatOtpReceivedTime(item.receivedAt),
														})}
													</span>{' '}
													·{' '}
													<span className="font-mono">
														{t('common:otp.expiresInLabel', {
															countdown: formatOtpCountdown(item.expiresAt),
														})}
													</span>
												</div>
											</div>
											<div className="flex items-center gap-1.5 shrink-0">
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
													size="sm"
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
						<div>
							<FrameTitle>{t('common:overview.transferCard.title')}</FrameTitle>
							<FrameDescription>
								{t('common:overview.transferCard.subtitle')}
							</FrameDescription>
						</div>
						<Link
							to="/transfer"
							className="text-xs text-primary hover:underline shrink-0"
						>
							{t('common:overview.transferCard.openLink')}
						</Link>
					</FrameHeader>
					<FramePanel className="flex-1 flex flex-col justify-between gap-3">
						{activeSend || activeRecv ? (
							<div className="rounded-xl border border-border bg-muted/35 p-4 space-y-2.5 flex-1 flex flex-col justify-center">
								<div className="flex items-center justify-between text-xs">
									<span className="font-medium truncate">
										{activeSend
											? selectedPath?.split(/[/\\]/).pop() ||
												t('common:overview.transferCard.sharingActive')
											: t('common:overview.transferCard.receivingActive')}
									</span>
									<span className="font-mono text-muted-foreground">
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
							<div className="flex-1 rounded-xl border border-dashed border-border bg-muted/20 p-5 flex flex-col items-center justify-center text-center gap-3">
								<Upload className="h-6 w-6 text-muted-foreground" />
								<div className="space-y-1">
									<p className="text-xs font-medium">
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
						<div className="flex items-center gap-2 min-w-0">
							<MessageSquare className="h-4 w-4 text-muted-foreground shrink-0" />
							<div className="min-w-0">
								<div className="flex items-center gap-2">
									<FrameTitle>{t('common:overview.chatCard.title')}</FrameTitle>
									{totalUnread > 0 ? (
										<Badge className="text-[11px] px-1.5 py-0">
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
							className="text-xs text-primary hover:underline shrink-0"
						>
							{t('common:overview.chatCard.openLink')}
						</Link>
					</FrameHeader>
					<FramePanel className="space-y-3">
						{recentChats.length === 0 ? (
							<div className="rounded-lg border border-dashed border-border bg-muted/20 px-4 py-5 text-center text-xs text-muted-foreground">
								{t('common:overview.chatCard.empty')}
							</div>
						) : (
							<div className="space-y-2">
								{recentChats.map((summary) => {
									const last = summary.lastMessage
									if (!last) return null
									const peer = deviceById.get(summary.peerEndpointId)
									const peerName =
										peer?.display_name ?? summary.peerEndpointId.slice(0, 8)
									const isCopied = copiedChatId === last.id
									return (
										<div
											key={summary.peerEndpointId}
											className="flex items-center justify-between gap-2 rounded-lg border border-border bg-muted/35 px-3 py-2"
										>
											<button
												type="button"
												onClick={() => {
													void selectChatPeer(summary.peerEndpointId)
													navigate('/chat')
												}}
												className="min-w-0 flex-1 text-left cursor-pointer group"
											>
												<div className="flex items-center gap-2">
													<span
														className={`h-2 w-2 rounded-full shrink-0 ${
															peer?.online
																? 'bg-emerald-500'
																: 'bg-muted-foreground/40'
														}`}
													/>
													<span className="truncate text-xs font-medium group-hover:text-primary transition-colors">
														{peerName}
													</span>
													{summary.unreadCount > 0 ? (
														<span className="rounded-full bg-primary px-1.5 py-0.5 text-[10px] font-semibold leading-none text-primary-foreground">
															{summary.unreadCount}
														</span>
													) : null}
													<span className="font-mono text-[11px] text-muted-foreground">
														{formatChatTimestamp(last.createdAt)}
													</span>
												</div>
												<p className="mt-0.5 truncate text-xs text-muted-foreground">
													{formatChatMessagePreview(last, {
														imageLabel: t('common:chat.attachmentImageTag'),
														fileLabel: t('common:chat.attachmentFileTag'),
														multiName: (name, count) =>
															t('common:chat.attachmentMultiName', {
																name,
																count,
															}),
													})}
												</p>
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

						{sortedActiveDevices.length > 0 ? (
							<div className="flex flex-wrap sm:flex-nowrap items-center gap-2 pt-1 border-t border-border">
								<Select
									value={quickChatTarget}
									onValueChange={(value) => {
										if (value) setQuickChatTarget(value)
									}}
								>
									<SelectTrigger className="w-full sm:w-44 shrink-0 text-xs">
										<SelectValue>
											{deviceById.get(quickChatTarget)?.display_name ??
												t('common:overview.chatCard.selectDevice')}
										</SelectValue>
									</SelectTrigger>
									<SelectPopup>
										{sortedActiveDevices.map((d) => (
											<SelectItem
												key={d.endpoint_id}
												value={d.endpoint_id.toLowerCase()}
											>
												{d.online
													? d.display_name
													: `${d.display_name} (${t('common:chat.offline')})`}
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
										deviceById.get(quickChatTarget)?.online === false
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
