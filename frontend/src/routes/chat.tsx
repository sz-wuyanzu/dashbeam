import {
	AlertCircle,
	ArrowLeft,
	Check,
	Clock,
	Copy,
	FileText,
	FolderOpen,
	Image as ImageIcon,
	Loader2,
	MessageSquare,
	Paperclip,
	RotateCcw,
	Send,
	ShieldCheck,
	Trash2,
	Upload,
	WifiOff,
} from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Link } from 'react-router-dom'
import { FileCopyProgressDialog } from '@/components/common/FileCopyProgressDialog'
import { useSenderContext } from '@/components/sender/SenderProvider'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from '@/components/ui/dialog'
import { toastManager } from '@/components/ui/toast'
import { useDragDrop } from '@/hooks/useDragDrop'
import { useTranslation } from '@/i18n'
import {
	CHAT_MAX_TEXT_BYTES,
	formatChatBytes,
	formatChatMessagePreview,
	formatChatTimestamp,
	shouldSendOnKeyDown,
	splitTextSegments,
	validateChatDraft,
} from '@/lib/chat'
import {
	type ChatMessageRecord,
	resolveChatAttachmentTarget,
	stageClipboardImage,
} from '@/lib/chat-api'
import { deviceTypeIcon } from '@/lib/device-icon'
import { handleExternalLinkClick } from '@/lib/openExternalUrl'
import {
	type ChatInviteAttachment,
	isPairedDeviceActive,
	isTrustedDevice,
	type PairedDevice,
} from '@/lib/pairing-api'
import { IS_ANDROID, IS_IOS, IS_MOBILE } from '@/lib/platform'
import { revealItemInDir } from '@/lib/platform-api'
import { cn, copyTextToClipboard, formatFileSize } from '@/lib/utils'
import { openDownloadFolder, openDownloadTarget } from '@/plugins/nativeUtils'
import { useChatStore } from '@/store/chat-store'
import { usePairingDataStore } from '@/store/pairing-data-store'
import { useSenderStore } from '@/store/sender-store'

function ChatMessageBody({ text }: { text: string }) {
	const keyedSegments = useMemo(() => {
		let offset = 0
		return splitTextSegments(text).map((seg) => {
			const item = { ...seg, key: `${offset}-${seg.type}` }
			offset += seg.value.length
			return item
		})
	}, [text])
	return (
		<div className="whitespace-pre-wrap break-words text-sm leading-relaxed select-text">
			{keyedSegments.map((seg) =>
				seg.type === 'url' ? (
					<a
						key={seg.key}
						href={seg.value}
						target="_blank"
						rel="noopener noreferrer"
						onClick={(e) => handleExternalLinkClick(e, seg.value)}
						className="underline underline-offset-2 decoration-current/60 hover:opacity-80 break-all"
					>
						{seg.value}
					</a>
				) : (
					<span key={seg.key}>{seg.value}</span>
				)
			)}
		</div>
	)
}

export function ChatPage() {
	const { t } = useTranslation()
	const pairedDevices = usePairingDataStore((s) => s.devices)
	const summariesByPeer = useChatStore((s) => s.summariesByPeer)
	const messagesByPeer = useChatStore((s) => s.messagesByPeer)
	const loadedPeers = useChatStore((s) => s.loadedPeers)
	const selectedPeerId = useChatStore((s) => s.selectedPeerId)
	const selectPeer = useChatStore((s) => s.selectPeer)
	const setActiveViewPeer = useChatStore((s) => s.setActiveViewPeer)
	const markRead = useChatStore((s) => s.markRead)
	const sendMessage = useChatStore((s) => s.sendMessage)
	const recordAttachmentMessage = useChatStore((s) => s.recordAttachmentMessage)
	const updateMessageStatus = useChatStore((s) => s.updateMessageStatus)
	const deleteMessage = useChatStore((s) => s.deleteMessage)
	const clearConversation = useChatStore((s) => s.clearConversation)

	const [draftByPeer, setDraftByPeer] = useState<Record<string, string>>({})
	const [isSending, setIsSending] = useState(false)
	const [isSendingFiles, setIsSendingFiles] = useState(false)
	const [retryingId, setRetryingId] = useState<string | null>(null)
	const [copiedId, setCopiedId] = useState<string | null>(null)
	const [mobileShowDetail, setMobileShowDetail] = useState(false)
	const [confirmClearOpen, setConfirmClearOpen] = useState(false)
	const [previewImage, setPreviewImage] = useState<{
		src: string
		title: string
		paths?: string[]
	} | null>(null)

	const {
		isSharing,
		isTransporting,
		isCompleted,
		transferProgress,
		selectedPath,
		handleFilesSelect,
		clearSelectedPath,
		stopSharing,
		resetForNewTransfer,
		sendToPairedDevice,
	} = useSenderContext()

	const messagesEndRef = useRef<HTMLDivElement | null>(null)

	const activeDevices = useMemo(() => {
		const active = pairedDevices.filter(isPairedDeviceActive)
		return [...active].sort((a, b) => {
			if (a.online !== b.online) return a.online ? -1 : 1
			const ta =
				summariesByPeer[a.endpoint_id.toLowerCase()]?.lastMessage?.createdAt ??
				0
			const tb =
				summariesByPeer[b.endpoint_id.toLowerCase()]?.lastMessage?.createdAt ??
				0
			if (ta !== tb) return tb - ta
			return a.display_name.localeCompare(b.display_name)
		})
	}, [pairedDevices, summariesByPeer])

	const selectedDevice: PairedDevice | null = useMemo(() => {
		if (!selectedPeerId) return null
		return (
			activeDevices.find(
				(d) => d.endpoint_id.toLowerCase() === selectedPeerId.toLowerCase()
			) ?? null
		)
	}, [activeDevices, selectedPeerId])

	const selectedKey = selectedDevice
		? selectedDevice.endpoint_id.toLowerCase()
		: null

	// On desktop, select the first active device automatically if nothing is selected.
	useEffect(() => {
		if (IS_MOBILE) return
		if (selectedDevice) return
		const first = activeDevices[0]
		if (first) {
			void selectPeer(first.endpoint_id)
		}
	}, [activeDevices, selectedDevice, selectPeer])

	// Track which conversation is actively visible on screen so incoming messages
	// auto-clear their unread counter instead of blinking a badge behind your eyes.
	useEffect(() => {
		const visiblePeer =
			selectedKey && (!IS_MOBILE || mobileShowDetail) ? selectedKey : null
		setActiveViewPeer(visiblePeer)
		if (visiblePeer) {
			void markRead(visiblePeer)
		}
		return () => {
			setActiveViewPeer(null)
		}
	}, [mobileShowDetail, markRead, selectedKey, setActiveViewPeer])

	useEffect(() => {
		const onVisibility = () => {
			if (document.visibilityState !== 'visible') return
			const visiblePeer =
				selectedKey && (!IS_MOBILE || mobileShowDetail) ? selectedKey : null
			if (visiblePeer) {
				void markRead(visiblePeer)
			}
		}
		document.addEventListener('visibilitychange', onVisibility)
		window.addEventListener('focus', onVisibility)
		return () => {
			document.removeEventListener('visibilitychange', onVisibility)
			window.removeEventListener('focus', onVisibility)
		}
	}, [markRead, mobileShowDetail, selectedKey])

	const messages = useMemo(
		() => (selectedKey ? (messagesByPeer[selectedKey] ?? []) : []),
		[messagesByPeer, selectedKey]
	)
	const isConversationLoaded = selectedKey
		? Boolean(loadedPeers[selectedKey])
		: false

	useEffect(() => {
		if (!selectedKey || messages.length === 0) return
		messagesEndRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' })
	}, [messages.length, selectedKey])

	const currentDraft = selectedKey ? (draftByPeer[selectedKey] ?? '') : ''
	const draftValidation = useMemo(
		() => validateChatDraft(currentDraft),
		[currentDraft]
	)

	const handleSelectDevice = useCallback(
		(device: PairedDevice) => {
			setMobileShowDetail(true)
			void selectPeer(device.endpoint_id)
		},
		[selectPeer]
	)

	const handleSend = useCallback(async () => {
		if (!selectedDevice || !selectedKey || isSending) {
			return
		}
		const text = draftByPeer[selectedKey] ?? ''
		const check = validateChatDraft(text)
		if (!check.ok) {
			if (check.reason === 'too_long') {
				toastManager.add({
					title: t('common:chat.tooLongTitle'),
					description: t('common:chat.tooLongDesc', {
						limit: formatChatBytes(CHAT_MAX_TEXT_BYTES),
					}),
					type: 'warning',
				})
			}
			return
		}

		setIsSending(true)
		setDraftByPeer((prev) => ({ ...prev, [selectedKey]: '' }))
		try {
			const record = await sendMessage(selectedDevice.endpoint_id, text)
			if (record.status === 'failed') {
				toastManager.add({
					title: t('common:chat.sendFailedTitle'),
					description: record.error || t('common:chat.sendFailedDesc'),
					type: 'error',
				})
			}
		} catch (error) {
			// Restore draft on pre-send rejection (e.g., device went offline right before send).
			setDraftByPeer((prev) => ({ ...prev, [selectedKey]: text }))
			toastManager.add({
				title: t('common:chat.sendFailedTitle'),
				description:
					error instanceof Error
						? error.message
						: t('common:chat.sendFailedDesc'),
				type: 'error',
			})
		} finally {
			setIsSending(false)
		}
	}, [draftByPeer, isSending, selectedDevice, selectedKey, sendMessage, t])

	const handleChatFilesSelected = useCallback(
		async (
			paths: string[],
			pathType?: 'file' | 'directory',
			existingMessageId?: string
		) => {
			if (paths.length === 0) return
			if (!selectedDevice?.online) {
				toastManager.add({
					title: t('common:chat.fileSendRequiresOnlineTitle'),
					description: t('common:chat.fileSendRequiresOnlineDesc'),
					type: 'warning',
				})
				return
			}
			if (isSharing || isTransporting || isSendingFiles) {
				toastManager.add({
					title: t('common:chat.fileTransferBusyTitle'),
					description: t('common:chat.fileTransferBusyDesc'),
					type: 'warning',
				})
				return
			}

			setIsSendingFiles(true)
			let recordedId = existingMessageId ?? null
			let recordedRecord: ChatMessageRecord | null = null
			let inviteDelivered = false
			const cleanupAbandonedShare = async () => {
				const senderState = useSenderStore.getState()
				if (
					senderState.viewState === 'SHARING' ||
					(Boolean(senderState.ticket) &&
						senderState.viewState !== 'TRANSPORTING')
				) {
					await stopSharing()
				} else {
					clearSelectedPath()
				}
			}
			try {
				if (recordedId) {
					recordedRecord = await updateMessageStatus(
						selectedDevice.endpoint_id,
						recordedId,
						'sending',
						null,
						'send'
					)
				} else {
					const created = await recordAttachmentMessage(
						selectedDevice.endpoint_id,
						paths,
						'sending',
						null
					)
					recordedId = created.id
					recordedRecord = created
				}

				if (isCompleted || useSenderStore.getState().ticket) {
					await resetForNewTransfer()
				}
				clearSelectedPath()
				await handleFilesSelect(paths, pathType)
				const chatAttachment: ChatInviteAttachment | undefined =
					recordedRecord?.attachment
						? {
								messageId: recordedRecord.id,
								kind: recordedRecord.kind === 'image' ? 'image' : 'file',
								name: recordedRecord.attachment.name,
								itemCount: recordedRecord.attachment.itemCount,
								totalBytes: recordedRecord.attachment.totalBytes,
								thumbnailDataUrl:
									recordedRecord.attachment.thumbnailDataUrl ?? null,
							}
						: undefined
				const ok = await sendToPairedDevice(selectedDevice.endpoint_id, {
					chatAttachment,
					suppressToast: true,
				})
				if (ok) {
					inviteDelivered = true
					if (recordedId) {
						await updateMessageStatus(
							selectedDevice.endpoint_id,
							recordedId,
							'delivered',
							null,
							'send'
						)
					}
					toastManager.add({
						title: t('common:chat.fileInviteSentTitle'),
						description: t('common:chat.fileInviteSentDesc', {
							name: selectedDevice.display_name,
							count: paths.length,
						}),
						type: 'success',
					})
				} else {
					if (recordedId) {
						await updateMessageStatus(
							selectedDevice.endpoint_id,
							recordedId,
							'failed',
							t('common:chat.fileSendFailedDesc'),
							'send'
						)
					}
					await cleanupAbandonedShare()
				}
			} catch (error) {
				const errMsg =
					error instanceof Error
						? error.message
						: t('common:chat.fileSendFailedDesc')
				if (recordedId) {
					await updateMessageStatus(
						selectedDevice.endpoint_id,
						recordedId,
						'failed',
						errMsg,
						'send'
					).catch(() => {})
				}
				if (!inviteDelivered) {
					await cleanupAbandonedShare().catch(() => {})
				}
				toastManager.add({
					title: t('common:chat.fileSendFailedTitle'),
					description: errMsg,
					type: 'error',
				})
			} finally {
				setIsSendingFiles(false)
			}
		},
		[
			clearSelectedPath,
			handleFilesSelect,
			isCompleted,
			isSendingFiles,
			isSharing,
			isTransporting,
			recordAttachmentMessage,
			resetForNewTransfer,
			selectedDevice,
			sendToPairedDevice,
			stopSharing,
			t,
			updateMessageStatus,
		]
	)

	const handleRetry = useCallback(
		async (msg: ChatMessageRecord) => {
			if (!selectedDevice || retryingId) return
			if (msg.kind === 'image' || msg.kind === 'file') {
				if (!selectedDevice.online) return
				const paths = msg.attachment?.paths ?? []
				if (paths.length === 0) return
				setRetryingId(msg.id)
				try {
					await handleChatFilesSelected(paths, undefined, msg.id)
				} finally {
					setRetryingId(null)
				}
				return
			}
			setRetryingId(msg.id)
			try {
				const updated = await sendMessage(
					selectedDevice.endpoint_id,
					msg.text,
					msg.id
				)
				if (updated.status === 'failed') {
					toastManager.add({
						title: t('common:chat.sendFailedTitle'),
						description: updated.error || t('common:chat.sendFailedDesc'),
						type: 'error',
					})
				}
			} catch (error) {
				toastManager.add({
					title: t('common:chat.sendFailedTitle'),
					description:
						error instanceof Error
							? error.message
							: t('common:chat.sendFailedDesc'),
					type: 'error',
				})
			} finally {
				setRetryingId(null)
			}
		},
		[handleChatFilesSelected, retryingId, selectedDevice, sendMessage, t]
	)

	const handleCopyMessage = useCallback(async (msg: ChatMessageRecord) => {
		try {
			await copyTextToClipboard(msg.text)
			setCopiedId(msg.id)
			window.setTimeout(() => {
				setCopiedId((cur) => (cur === msg.id ? null : cur))
			}, 1500)
		} catch (error) {
			console.error('Failed to copy chat message:', error)
		}
	}, [])

	const handleDeleteMessage = useCallback(
		async (msg: ChatMessageRecord) => {
			if (!selectedKey) return
			try {
				await deleteMessage(selectedKey, msg.id, msg.direction)
			} catch (error) {
				toastManager.add({
					title: t('common:chat.deleteFailed'),
					description: error instanceof Error ? error.message : undefined,
					type: 'error',
				})
			}
		},
		[deleteMessage, selectedKey, t]
	)

	const handleOpenAttachment = useCallback(
		async (paths: string[] | undefined) => {
			if (!paths?.length) return
			try {
				const target = await resolveChatAttachmentTarget(paths)
				if (!target) {
					toastManager.add({
						title: t('common:chat.attachmentMissingTitle'),
						description: t('common:chat.attachmentMissingDesc'),
						type: 'warning',
					})
					return
				}
				if (IS_ANDROID) {
					if (target.startsWith('content://')) {
						if (target.includes('/tree/')) {
							await openDownloadFolder(target)
						} else {
							await openDownloadTarget(target, '')
						}
					} else {
						await openDownloadTarget('', target)
					}
					return
				}
				if (IS_IOS) {
					await openDownloadTarget(target)
					return
				}
				await revealItemInDir(target)
			} catch (error) {
				toastManager.add({
					title: t('common:errors.openFolderFailed'),
					description: error instanceof Error ? error.message : undefined,
					type: 'error',
				})
			}
		},
		[t]
	)

	const handleClearConversation = useCallback(async () => {
		if (!selectedKey) return
		try {
			await clearConversation(selectedKey)
			setConfirmClearOpen(false)
		} catch (error) {
			toastManager.add({
				title: t('common:chat.clearFailed'),
				description: error instanceof Error ? error.message : undefined,
				type: 'error',
			})
		}
	}, [clearConversation, selectedKey, t])

	const handleChatSingleFile = useCallback(
		async (path: string, pathType?: 'file' | 'directory') => {
			await handleChatFilesSelected([path], pathType)
		},
		[handleChatFilesSelected]
	)

	const {
		isDragActive,
		isCopying,
		copyProgress,
		copyFileName,
		copyTotalBytes,
		cancelCopy,
		browseFile,
	} = useDragDrop(handleChatSingleFile, handleChatFilesSelected)

	const handlePaste = useCallback(
		(e: React.ClipboardEvent<HTMLTextAreaElement>) => {
			const items = Array.from(e.clipboardData?.items ?? [])
			const imageItem = items.find(
				(item) => item.kind === 'file' && item.type.startsWith('image/')
			)
			const imageFile =
				imageItem?.getAsFile() ??
				Array.from(e.clipboardData?.files ?? []).find((f) =>
					f.type.startsWith('image/')
				)
			if (!imageFile) return

			e.preventDefault()
			if (!selectedDevice?.online) {
				toastManager.add({
					title: t('common:chat.fileSendRequiresOnlineTitle'),
					description: t('common:chat.fileSendRequiresOnlineDesc'),
					type: 'warning',
				})
				return
			}
			if (imageFile.size > 20 * 1024 * 1024) {
				toastManager.add({
					title: t('common:chat.imageTooLargeTitle'),
					description: t('common:chat.imageTooLargeDesc'),
					type: 'warning',
				})
				return
			}

			void (async () => {
				try {
					const buf = await imageFile.arrayBuffer()
					const stagedPath = await stageClipboardImage(
						new Uint8Array(buf),
						imageFile.type
					)
					await handleChatFilesSelected([stagedPath], 'file')
				} catch (error) {
					toastManager.add({
						title: t('common:chat.fileSendFailedTitle'),
						description: error instanceof Error ? error.message : undefined,
						type: 'error',
					})
				}
			})()
		},
		[handleChatFilesSelected, selectedDevice, t]
	)

	const showListPane = !IS_MOBILE || !mobileShowDetail || !selectedDevice
	const showDetailPane =
		!IS_MOBILE || (mobileShowDetail && Boolean(selectedDevice))

	return (
		<div className="mx-auto flex h-full w-full max-w-6xl flex-1 min-h-0 flex-col px-3 py-3 sm:px-5 sm:py-4">
			{activeDevices.length === 0 ? (
				<div className="flex flex-1 items-center justify-center">
					<div className="max-w-md rounded-xl border border-border bg-card p-6 text-center space-y-3">
						<div className="mx-auto flex h-11 w-11 items-center justify-center rounded-full bg-muted text-muted-foreground">
							<MessageSquare className="h-5 w-5" />
						</div>
						<div className="space-y-1">
							<h2 className="text-base font-semibold">
								{t('common:chat.noDevicesTitle')}
							</h2>
							<p className="text-xs text-muted-foreground leading-relaxed">
								{t('common:chat.noDevicesDesc')}
							</p>
						</div>
						<div className="pt-1">
							<Link
								to="/settings/devices"
								className="inline-flex items-center justify-center rounded-lg bg-primary px-3.5 py-2 text-xs font-medium text-primary-foreground hover:opacity-90 transition"
							>
								{t('common:chat.pairDeviceLink')}
							</Link>
						</div>
					</div>
				</div>
			) : (
				<div className="grid flex-1 min-h-0 overflow-hidden rounded-xl border border-border bg-card md:grid-cols-[270px_minmax(0,1fr)]">
					{/* Device / Conversation List */}
					<aside
						className={cn(
							'flex min-h-0 flex-col border-border md:border-r',
							showListPane ? 'flex' : 'hidden md:flex'
						)}
					>
						<div className="flex items-center justify-between border-b border-border px-4 py-3">
							<div>
								<h1 className="text-sm font-semibold">
									{t('common:chat.title')}
								</h1>
								<p className="text-xs text-muted-foreground">
									{t('common:chat.subtitle')}
								</p>
							</div>
						</div>

						<div className="flex-1 overflow-y-auto p-2 space-y-1">
							{activeDevices.map((device) => {
								const key = device.endpoint_id.toLowerCase()
								const summary = summariesByPeer[key]
								const isSelected = selectedKey === key
								const unread = summary?.unreadCount ?? 0
								const Icon = deviceTypeIcon(device.device_type)
								const trusted = isTrustedDevice(device)

								return (
									<button
										key={device.endpoint_id}
										type="button"
										onClick={() => handleSelectDevice(device)}
										className={cn(
											'w-full rounded-lg px-3 py-2.5 text-left transition-colors cursor-pointer flex items-start gap-2.5',
											isSelected
												? 'bg-accent text-accent-foreground'
												: 'hover:bg-muted/60'
										)}
									>
										<div className="relative mt-0.5 shrink-0">
											<div className="flex h-8 w-8 items-center justify-center rounded-lg bg-background border border-border">
												<Icon className="h-4 w-4 text-muted-foreground" />
											</div>
											<span
												className={cn(
													'absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2 border-card',
													device.online
														? 'bg-emerald-500'
														: 'bg-muted-foreground/40'
												)}
											/>
										</div>

										<div className="min-w-0 flex-1">
											<div className="flex items-center justify-between gap-1.5">
												<span className="truncate text-sm font-medium">
													{device.display_name}
												</span>
												{unread > 0 ? (
													<span className="shrink-0 rounded-full bg-primary px-1.5 py-0.5 text-[10px] font-semibold leading-none text-primary-foreground">
														{unread > 99 ? '99+' : unread}
													</span>
												) : null}
											</div>

											<div className="mt-0.5 flex items-center gap-1.5 text-xs text-muted-foreground">
												<span className="truncate">
													{summary?.lastMessage
														? formatChatMessagePreview(summary.lastMessage, {
																imageLabel: t('common:chat.attachmentImageTag'),
																fileLabel: t('common:chat.attachmentFileTag'),
																multiName: (name, count) =>
																	t('common:chat.attachmentMultiName', {
																		name,
																		count,
																	}),
															})
														: device.online
															? t('common:chat.onlineReady')
															: t('common:chat.offline')}
												</span>
											</div>

											{trusted ? (
												<div className="mt-1 inline-flex items-center gap-1 text-[10px] text-emerald-600 dark:text-emerald-400">
													<ShieldCheck className="h-3 w-3" />
													<span>
														{t('common:transfer.pairedPanel.trusted')}
													</span>
												</div>
											) : null}
										</div>
									</button>
								)
							})}
						</div>
					</aside>

					{/* Active Conversation Pane */}
					<section
						className={cn(
							'relative flex min-h-0 flex-col bg-background/40',
							showDetailPane ? 'flex' : 'hidden md:flex'
						)}
					>
						{isDragActive && selectedDevice?.online ? (
							<div className="pointer-events-none absolute inset-2 z-20 flex flex-col items-center justify-center gap-2 rounded-xl border-2 border-dashed border-primary bg-background/85 backdrop-blur-xs text-center p-6">
								<Upload className="h-8 w-8 text-primary" />
								<p className="text-sm font-semibold text-foreground">
									{t('common:chat.dropToSendTitle', {
										name: selectedDevice.display_name,
									})}
								</p>
								<p className="text-xs text-muted-foreground">
									{t('common:chat.dropToSendDesc')}
								</p>
							</div>
						) : null}
						{selectedDevice ? (
							<>
								{/* Conversation Header */}
								<div className="flex items-center justify-between gap-3 border-b border-border bg-card/60 px-3 py-2.5 sm:px-4">
									<div className="flex min-w-0 items-center gap-2.5">
										{IS_MOBILE ? (
											<Button
												type="button"
												variant="ghost"
												size="sm"
												className="h-8 w-8 p-0 shrink-0"
												onClick={() => setMobileShowDetail(false)}
												aria-label={t('common:notFound.goBack')}
											>
												<ArrowLeft className="h-4 w-4" />
											</Button>
										) : null}

										<div className="min-w-0">
											<div className="flex items-center gap-2">
												<h2 className="truncate text-sm font-semibold">
													{selectedDevice.display_name}
												</h2>
												<Badge
													variant={
														selectedDevice.online ? 'default' : 'secondary'
													}
													className="text-[11px]"
												>
													{selectedDevice.online
														? t('common:chat.online')
														: t('common:chat.offline')}
												</Badge>
											</div>
											<p className="text-xs text-muted-foreground truncate">
												{t('common:chat.directHint')}
											</p>
										</div>
									</div>

									{messages.length > 0 ? (
										<Button
											type="button"
											variant="ghost"
											size="sm"
											onClick={() => setConfirmClearOpen(true)}
											className="shrink-0 text-xs text-muted-foreground hover:text-destructive"
										>
											<Trash2 className="h-3.5 w-3.5 mr-1" />
											{t('common:chat.clearButton')}
										</Button>
									) : null}
								</div>

								{/* Message Timeline */}
								<div className="flex-1 overflow-y-auto px-3 py-4 sm:px-4 space-y-3">
									{!isConversationLoaded && messages.length === 0 ? (
										<div className="flex h-full items-center justify-center text-xs text-muted-foreground">
											<Loader2 className="h-4 w-4 animate-spin mr-2" />
											{t('common:loading')}
										</div>
									) : messages.length === 0 ? (
										<div className="flex h-full flex-col items-center justify-center text-center px-4 space-y-2">
											<MessageSquare className="h-8 w-8 text-muted-foreground/40" />
											<p className="text-sm font-medium text-foreground">
												{t('common:chat.emptyTitle', {
													name: selectedDevice.display_name,
												})}
											</p>
											<p className="max-w-sm text-xs text-muted-foreground">
												{t('common:chat.emptyDesc')}
											</p>
										</div>
									) : (
										messages.map((msg) => {
											const isOutgoing = msg.direction === 'send'
											const isCopied = copiedId === msg.id
											return (
												<div
													key={`${msg.direction}-${msg.id}`}
													className={cn(
														'flex flex-col gap-1',
														isOutgoing ? 'items-end' : 'items-start'
													)}
												>
													<div
														className={cn(
															'group relative max-w-[85%] sm:max-w-[75%] rounded-2xl px-3.5 py-2.5 shadow-2xs border',
															isOutgoing
																? 'bg-primary text-primary-foreground border-primary/80 rounded-br-sm'
																: 'bg-card text-foreground border-border rounded-bl-sm'
														)}
													>
														{msg.kind === 'image' && msg.attachment ? (
															<div className="space-y-1.5">
																{msg.attachment.thumbnailDataUrl ? (
																	<button
																		type="button"
																		onClick={() =>
																			setPreviewImage({
																				src:
																					msg.attachment?.thumbnailDataUrl ??
																					'',
																				title: msg.attachment?.name ?? '',
																				paths: msg.attachment?.paths,
																			})
																		}
																		className="block overflow-hidden rounded-xl border border-black/10 dark:border-white/10 bg-black/5 cursor-zoom-in"
																	>
																		<img
																			src={msg.attachment.thumbnailDataUrl}
																			alt={msg.attachment.name}
																			className="max-h-60 max-w-[260px] sm:max-w-[320px] object-contain"
																		/>
																	</button>
																) : (
																	<div className="flex items-center gap-2 rounded-lg bg-black/10 dark:bg-white/10 px-3 py-2 text-xs">
																		<ImageIcon className="h-4 w-4 shrink-0" />
																		<span className="truncate font-medium">
																			{msg.attachment.name}
																		</span>
																	</div>
																)}
																<div
																	className={cn(
																		'flex items-center justify-between gap-2 text-[11px]',
																		isOutgoing
																			? 'text-primary-foreground/80'
																			: 'text-muted-foreground'
																	)}
																>
																	<span className="truncate max-w-[200px]">
																		{msg.attachment.name}
																	</span>
																	{msg.attachment.totalBytes > 0 ? (
																		<span className="font-mono shrink-0">
																			{formatFileSize(
																				msg.attachment.totalBytes
																			)}
																		</span>
																	) : null}
																</div>
															</div>
														) : msg.kind === 'file' && msg.attachment ? (
															<div className="flex items-center gap-2.5 rounded-xl bg-black/10 dark:bg-white/10 px-3 py-2">
																<FileText className="h-5 w-5 shrink-0 opacity-85" />
																<div className="min-w-0 flex-1">
																	<div className="truncate text-sm font-medium">
																		{msg.attachment.itemCount > 1
																			? t('common:chat.attachmentMultiName', {
																					name: msg.attachment.name,
																					count: msg.attachment.itemCount,
																				})
																			: msg.attachment.name}
																	</div>
																	{msg.attachment.totalBytes > 0 ? (
																		<div
																			className={cn(
																				'text-[11px] font-mono',
																				isOutgoing
																					? 'text-primary-foreground/75'
																					: 'text-muted-foreground'
																			)}
																		>
																			{formatFileSize(
																				msg.attachment.totalBytes
																			)}
																		</div>
																	) : null}
																</div>
															</div>
														) : (
															<ChatMessageBody text={msg.text} />
														)}

														<div
															className={cn(
																'mt-1.5 flex flex-wrap items-center gap-2 text-[11px]',
																isOutgoing
																	? 'text-primary-foreground/75 justify-end'
																	: 'text-muted-foreground justify-start'
															)}
														>
															<span className="font-mono">
																{formatChatTimestamp(msg.createdAt)}
															</span>

															{isOutgoing && msg.status === 'queued' ? (
																<span className="inline-flex items-center gap-1">
																	<Clock className="h-3 w-3" />
																	{t('common:chat.statusQueued')}
																</span>
															) : null}

															{isOutgoing && msg.status === 'sending' ? (
																<span className="inline-flex items-center gap-1">
																	<Loader2 className="h-3 w-3 animate-spin" />
																	{t('common:chat.statusSending')}
																</span>
															) : null}

															{isOutgoing && msg.status === 'delivered' ? (
																<span className="inline-flex items-center gap-0.5">
																	<Check className="h-3 w-3" />
																	{msg.kind === 'image' || msg.kind === 'file'
																		? t('common:chat.statusSentAttachment')
																		: t('common:chat.statusDelivered')}
																</span>
															) : null}

															{isOutgoing && msg.status === 'failed' ? (
																<button
																	type="button"
																	disabled={
																		((msg.kind === 'image' ||
																			msg.kind === 'file') &&
																			!selectedDevice.online) ||
																		retryingId === msg.id
																	}
																	onClick={() => void handleRetry(msg)}
																	className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 bg-red-600 hover:bg-red-700 text-white font-medium cursor-pointer transition-colors disabled:opacity-75 disabled:cursor-not-allowed"
																	title={msg.error ?? undefined}
																>
																	{retryingId === msg.id ? (
																		<Loader2 className="h-3 w-3 animate-spin" />
																	) : (
																		<RotateCcw className="h-3 w-3" />
																	)}
																	{t('common:chat.retry')}
																</button>
															) : null}

															{!isOutgoing &&
															(msg.kind === 'image' || msg.kind === 'file') &&
															msg.status === 'sending' ? (
																<span className="inline-flex items-center gap-1">
																	<Loader2 className="h-3 w-3 animate-spin" />
																	{t('common:chat.statusReceiving')}
																</span>
															) : null}

															{!isOutgoing &&
															(msg.kind === 'image' || msg.kind === 'file') &&
															msg.status === 'failed' ? (
																<span className="inline-flex items-center gap-1 text-destructive font-medium">
																	<AlertCircle className="h-3 w-3" />
																	{t('common:chat.statusReceiveFailed')}
																</span>
															) : null}

															{(msg.kind === 'image' || msg.kind === 'file') &&
															msg.status === 'delivered' &&
															(msg.attachment?.paths?.length ?? 0) > 0 ? (
																<button
																	type="button"
																	onClick={() =>
																		void handleOpenAttachment(
																			msg.attachment?.paths
																		)
																	}
																	className={cn(
																		'inline-flex items-center gap-1 rounded px-1.5 py-0.5 transition cursor-pointer',
																		isOutgoing
																			? 'hover:bg-primary-foreground/15'
																			: 'hover:bg-muted'
																	)}
																>
																	<FolderOpen className="h-3 w-3" />
																	<span>{t('common:chat.openAttachment')}</span>
																</button>
															) : null}

															{msg.kind !== 'image' && msg.kind !== 'file' ? (
																<button
																	type="button"
																	onClick={() => void handleCopyMessage(msg)}
																	className={cn(
																		'inline-flex items-center gap-1 rounded px-1.5 py-0.5 transition cursor-pointer',
																		isOutgoing
																			? 'hover:bg-primary-foreground/15'
																			: 'hover:bg-muted'
																	)}
																>
																	{isCopied ? (
																		<>
																			<Check className="h-3 w-3" />
																			<span>{t('common:otp.copied')}</span>
																		</>
																	) : (
																		<>
																			<Copy className="h-3 w-3" />
																			<span>{t('common:otp.copy')}</span>
																		</>
																	)}
																</button>
															) : null}

															<button
																type="button"
																onClick={() => void handleDeleteMessage(msg)}
																className={cn(
																	'inline-flex items-center rounded p-0.5 transition cursor-pointer opacity-75 hover:opacity-100',
																	isOutgoing
																		? 'hover:bg-primary-foreground/15'
																		: 'hover:bg-muted'
																)}
																aria-label={t('common:chat.deleteMessage')}
																title={t('common:chat.deleteMessage')}
															>
																<Trash2 className="h-3 w-3" />
															</button>
														</div>
													</div>

													{msg.status === 'failed' && msg.error ? (
														<span className="inline-flex items-center gap-1 text-[11px] text-destructive px-1">
															<AlertCircle className="h-3 w-3" />
															{msg.error}
														</span>
													) : null}
												</div>
											)
										})
									)}
									<div ref={messagesEndRef} />
								</div>

								{/* Bottom Composer */}
								<div className="border-t border-border bg-card/70 p-3 space-y-2">
									{isSharing || isTransporting ? (
										<div className="flex items-center justify-between gap-2 rounded-lg border border-border bg-muted/50 px-3 py-1.5 text-xs">
											<span className="truncate text-muted-foreground">
												{t('common:chat.activeFileTransfer', {
													name:
														selectedPath?.split(/[/\\]/).pop() ??
														t('common:overview.transferCard.sharingActive'),
													pct: Math.round(transferProgress?.percentage ?? 0),
												})}
											</span>
											<Link
												to="/transfer"
												className="shrink-0 font-medium text-primary hover:underline"
											>
												{t('common:overview.transferCard.viewProgress')}
											</Link>
										</div>
									) : null}

									{!selectedDevice.online ? (
										<div className="flex items-center gap-2 rounded-lg border border-border bg-muted/60 px-3 py-2 text-xs text-muted-foreground">
											<WifiOff className="h-4 w-4 shrink-0" />
											<span>{t('common:chat.offlineComposerNotice')}</span>
										</div>
									) : null}

									<div className="flex items-end gap-2">
										<Button
											type="button"
											variant="outline"
											size="icon"
											disabled={
												!selectedDevice.online ||
												isSendingFiles ||
												isSharing ||
												isTransporting
											}
											onClick={() => void browseFile()}
											className="shrink-0 h-10 w-10"
											title={t('common:chat.sendFileButton')}
											aria-label={t('common:chat.sendFileButton')}
										>
											{isSendingFiles ? (
												<Loader2 className="h-4 w-4 animate-spin" />
											) : (
												<Paperclip className="h-4 w-4" />
											)}
										</Button>
										<textarea
											rows={2}
											disabled={isSending}
											value={currentDraft}
											onChange={(e) => {
												if (!selectedKey) return
												const val = e.target.value
												setDraftByPeer((prev) => ({
													...prev,
													[selectedKey]: val,
												}))
											}}
											onPaste={handlePaste}
											onKeyDown={(e) => {
												if (shouldSendOnKeyDown(e)) {
													e.preventDefault()
													void handleSend()
												}
											}}
											placeholder={
												selectedDevice.online
													? IS_MOBILE
														? t('common:chat.placeholderMobile')
														: t('common:chat.placeholderDesktop')
													: t('common:chat.placeholderOffline')
											}
											className="flex-1 resize-none rounded-lg border border-border bg-background px-3 py-2 text-sm text-foreground placeholder:text-muted-foreground focus:outline-none focus:ring-2 focus:ring-ring disabled:cursor-not-allowed disabled:opacity-50 max-h-36"
										/>
										<Button
											type="button"
											disabled={isSending || !draftValidation.ok}
											onClick={() => void handleSend()}
											className="shrink-0 h-10 px-4"
										>
											{isSending ? (
												<Loader2 className="h-4 w-4 animate-spin" />
											) : (
												<>
													<Send className="h-4 w-4 mr-1.5" />
													{t('common:send')}
												</>
											)}
										</Button>
									</div>

									<div className="flex items-center justify-between text-[11px] text-muted-foreground px-0.5">
										<span>
											{IS_MOBILE
												? t('common:chat.limitHint', {
														limit: formatChatBytes(CHAT_MAX_TEXT_BYTES),
													})
												: t('common:chat.shortcutHintWithFile')}
										</span>
										<span
											className={cn(
												'font-mono tabular-nums',
												!draftValidation.ok &&
													draftValidation.reason === 'too_long'
													? 'text-destructive font-medium'
													: ''
											)}
										>
											{formatChatBytes(draftValidation.bytes)} /{' '}
											{formatChatBytes(CHAT_MAX_TEXT_BYTES)}
										</span>
									</div>
								</div>
							</>
						) : (
							<div className="flex flex-1 flex-col items-center justify-center text-center p-6 space-y-2">
								<MessageSquare className="h-8 w-8 text-muted-foreground/40" />
								<p className="text-sm font-medium">
									{t('common:chat.selectDevicePrompt')}
								</p>
							</div>
						)}
					</section>
				</div>
			)}

			<Dialog open={confirmClearOpen} onOpenChange={setConfirmClearOpen}>
				<DialogContent>
					<DialogHeader>
						<DialogTitle>{t('common:chat.clearConfirmTitle')}</DialogTitle>
						<DialogDescription>
							{t('common:chat.clearConfirmDesc', {
								name: selectedDevice?.display_name ?? '',
							})}
						</DialogDescription>
					</DialogHeader>
					<DialogFooter>
						<Button
							type="button"
							variant="outline"
							size="sm"
							onClick={() => setConfirmClearOpen(false)}
						>
							{t('common:cancel')}
						</Button>
						<Button
							type="button"
							variant="destructive"
							size="sm"
							onClick={() => void handleClearConversation()}
						>
							{t('common:chat.clearButton')}
						</Button>
					</DialogFooter>
				</DialogContent>
			</Dialog>

			<FileCopyProgressDialog
				open={isCopying}
				fileName={copyFileName}
				progress={copyProgress}
				totalBytes={copyTotalBytes}
				onCancel={cancelCopy}
			/>

			<Dialog
				open={Boolean(previewImage)}
				onOpenChange={(open) => {
					if (!open) setPreviewImage(null)
				}}
			>
				<DialogContent className="max-w-3xl">
					<DialogHeader>
						<DialogTitle className="truncate pr-6">
							{previewImage?.title}
						</DialogTitle>
					</DialogHeader>
					{previewImage ? (
						<div className="space-y-3">
							<div className="flex items-center justify-center rounded-lg bg-black/5 dark:bg-black/30 p-2 max-h-[70vh] overflow-auto">
								<img
									src={previewImage.src}
									alt={previewImage.title}
									className="max-h-[65vh] w-auto rounded object-contain"
								/>
							</div>
							{previewImage.paths?.length ? (
								<DialogFooter>
									<Button
										type="button"
										variant="outline"
										size="sm"
										onClick={() =>
											void handleOpenAttachment(previewImage.paths)
										}
									>
										<FolderOpen className="h-3.5 w-3.5 mr-1.5" />
										{t('common:chat.openAttachment')}
									</Button>
								</DialogFooter>
							) : null}
						</div>
					) : null}
				</DialogContent>
			</Dialog>
		</div>
	)
}
