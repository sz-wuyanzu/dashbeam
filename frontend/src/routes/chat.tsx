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
	Plus,
	RotateCcw,
	Send,
	Settings2,
	ShieldCheck,
	Trash2,
	Upload,
	Users,
	WifiOff,
} from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Link } from 'react-router-dom'
import {
	CreateGroupDialog,
	ManageGroupDialog,
} from '@/components/chat/GroupChatDialogs'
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
import {
	Popover,
	PopoverContent,
	PopoverTrigger,
} from '@/components/ui/popover'
import { toastManager } from '@/components/ui/toast'
import { useDragDrop } from '@/hooks/useDragDrop'
import { useTranslation } from '@/i18n'
import {
	CHAT_MAX_TEXT_BYTES,
	formatChatBytes,
	formatChatMessagePreview,
	formatChatTimestamp,
	getGroupDeliveryCounts,
	shouldSendOnKeyDown,
	splitTextSegments,
	validateChatDraft,
} from '@/lib/chat'
import {
	type ChatGroupMessageRecord,
	type ChatGroupRecord,
	type ChatGroupSummary,
	type ChatMessageRecord,
	type GroupMemberDelivery,
	type GroupMemberDeliveryStatus,
	resolveChatAttachmentTarget,
	stageClipboardImage,
} from '@/lib/chat-api'
import { deviceTypeIcon } from '@/lib/device-icon'
import { handleExternalLinkClick } from '@/lib/openExternalUrl'
import {
	type ChatInviteAttachment,
	getDeviceInfo,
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

type ChatListFilter = 'all' | 'groups' | 'direct'

function getGroupDeliveryBadgeVariant(
	status: GroupMemberDeliveryStatus
): 'success' | 'info' | 'warning' | 'error' | 'secondary' {
	switch (status) {
		case 'delivered':
			return 'success'
		case 'sending':
			return 'info'
		case 'queued':
			return 'warning'
		case 'failed':
			return 'error'
		case 'unpaired':
			return 'secondary'
	}
}

function getGroupDeliveryLabelKey(
	status: GroupMemberDeliveryStatus,
	isAttachment: boolean
): string {
	switch (status) {
		case 'delivered':
			return isAttachment
				? 'common:chat.statusSentAttachment'
				: 'common:chat.statusDelivered'
		case 'sending':
			return 'common:chat.statusSending'
		case 'queued':
			return 'common:chat.statusQueued'
		case 'failed':
			return 'common:chat.statusFailed'
		case 'unpaired':
			return 'common:chat.statusUnpaired'
	}
}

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
	const groupsById = useChatStore((s) => s.groupsById)
	const groupMessagesById = useChatStore((s) => s.groupMessagesById)
	const loadedGroups = useChatStore((s) => s.loadedGroups)
	const selectedConversation = useChatStore((s) => s.selectedConversation)
	const selectPeer = useChatStore((s) => s.selectPeer)
	const selectGroup = useChatStore((s) => s.selectGroup)
	const setActiveViewPeer = useChatStore((s) => s.setActiveViewPeer)
	const setActiveViewGroup = useChatStore((s) => s.setActiveViewGroup)
	const markRead = useChatStore((s) => s.markRead)
	const markGroupRead = useChatStore((s) => s.markGroupRead)
	const sendMessage = useChatStore((s) => s.sendMessage)
	const sendGroupMessage = useChatStore((s) => s.sendGroupMessage)
	const createGroup = useChatStore((s) => s.createGroup)
	const renameGroup = useChatStore((s) => s.renameGroup)
	const addGroupMembers = useChatStore((s) => s.addGroupMembers)
	const leaveGroup = useChatStore((s) => s.leaveGroup)
	const deleteGroup = useChatStore((s) => s.deleteGroup)
	const recordAttachmentMessage = useChatStore((s) => s.recordAttachmentMessage)
	const recordGroupAttachmentMessage = useChatStore(
		(s) => s.recordGroupAttachmentMessage
	)
	const updateMessageStatus = useChatStore((s) => s.updateMessageStatus)
	const updateGroupMemberStatus = useChatStore((s) => s.updateGroupMemberStatus)
	const deleteMessage = useChatStore((s) => s.deleteMessage)
	const deleteGroupMessage = useChatStore((s) => s.deleteGroupMessage)
	const clearConversation = useChatStore((s) => s.clearConversation)
	const clearGroupConversation = useChatStore((s) => s.clearGroupConversation)

	const [selfEndpointId, setSelfEndpointId] = useState('')
	const [listFilter, setListFilter] = useState<ChatListFilter>('all')
	const [draftByConversation, setDraftByConversation] = useState<
		Record<string, string>
	>({})
	const [createGroupOpen, setCreateGroupOpen] = useState(false)
	const [manageGroupOpen, setManageGroupOpen] = useState(false)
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
		sendToPairedGroup,
	} = useSenderContext()

	const messagesEndRef = useRef<HTMLDivElement | null>(null)

	useEffect(() => {
		let cancelled = false
		void getDeviceInfo()
			.then((info) => {
				if (!cancelled && info?.endpoint_id) {
					setSelfEndpointId(info.endpoint_id.trim().toLowerCase())
				}
			})
			.catch(() => {})
		return () => {
			cancelled = true
		}
	}, [])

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

	const deviceById = useMemo(
		() => new Map(activeDevices.map((d) => [d.endpoint_id.toLowerCase(), d])),
		[activeDevices]
	)

	const sortedGroups: ChatGroupSummary[] = useMemo(() => {
		return Object.values(groupsById).sort((a, b) => {
			const ta = a.lastMessage?.createdAt ?? a.group.updatedAt
			const tb = b.lastMessage?.createdAt ?? b.group.updatedAt
			if (ta !== tb) return tb - ta
			return a.group.name.localeCompare(b.group.name)
		})
	}, [groupsById])

	const selectedDevice: PairedDevice | null = useMemo(() => {
		if (selectedConversation?.kind !== 'direct') return null
		return (
			activeDevices.find(
				(d) =>
					d.endpoint_id.toLowerCase() === selectedConversation.id.toLowerCase()
			) ?? null
		)
	}, [activeDevices, selectedConversation])

	const selectedKey = selectedDevice
		? selectedDevice.endpoint_id.toLowerCase()
		: null

	const selectedGroupSummary: ChatGroupSummary | null = useMemo(() => {
		if (selectedConversation?.kind !== 'group') return null
		return groupsById[selectedConversation.id] ?? null
	}, [groupsById, selectedConversation])

	const selectedGroup: ChatGroupRecord | null =
		selectedGroupSummary?.group ?? null

	const draftKey = selectedGroup
		? `group:${selectedGroup.id}`
		: selectedKey
			? `direct:${selectedKey}`
			: null

	const groupPeerMembers = useMemo(() => {
		if (!selectedGroup) return []
		return selectedGroup.members.filter(
			(m) => m.endpointId.toLowerCase() !== selfEndpointId
		)
	}, [selectedGroup, selfEndpointId])

	const groupOnlinePeerMembers = useMemo(
		() =>
			groupPeerMembers.filter(
				(m) => deviceById.get(m.endpointId.toLowerCase())?.online
			),
		[deviceById, groupPeerMembers]
	)

	const groupUnpairedMembers = useMemo(
		() =>
			groupPeerMembers.filter(
				(m) => !deviceById.has(m.endpointId.toLowerCase())
			),
		[deviceById, groupPeerMembers]
	)

	const groupMemberById = useMemo(() => {
		if (!selectedGroup) return new Map<string, string>()
		return new Map(
			selectedGroup.members.map((m) => [
				m.endpointId.toLowerCase(),
				m.displayName,
			])
		)
	}, [selectedGroup])

	// On desktop, auto-select the first available conversation matching the filter.
	useEffect(() => {
		if (IS_MOBILE) return
		if (selectedDevice || selectedGroup) return
		if (listFilter === 'groups') {
			if (sortedGroups[0]) {
				void selectGroup(sortedGroups[0].group.id)
			}
			return
		}
		if (listFilter === 'direct') {
			if (activeDevices[0]) {
				void selectPeer(activeDevices[0].endpoint_id)
			}
			return
		}
		const firstGroup = sortedGroups[0]
		const firstDevice = activeDevices[0]
		if (firstGroup && firstDevice) {
			const groupTs =
				firstGroup.lastMessage?.createdAt ?? firstGroup.group.updatedAt
			const deviceTs =
				summariesByPeer[firstDevice.endpoint_id.toLowerCase()]?.lastMessage
					?.createdAt ?? 0
			if (groupTs > deviceTs) {
				void selectGroup(firstGroup.group.id)
			} else {
				void selectPeer(firstDevice.endpoint_id)
			}
			return
		}
		if (firstDevice) {
			void selectPeer(firstDevice.endpoint_id)
		} else if (firstGroup) {
			void selectGroup(firstGroup.group.id)
		}
	}, [
		activeDevices,
		listFilter,
		selectGroup,
		selectPeer,
		selectedDevice,
		selectedGroup,
		sortedGroups,
		summariesByPeer,
	])

	// Track which conversation is actively visible on screen so incoming messages
	// auto-clear their unread counter instead of blinking a badge behind your eyes.
	useEffect(() => {
		const isVisible = !IS_MOBILE || mobileShowDetail
		const visiblePeer = isVisible && selectedKey ? selectedKey : null
		const visibleGroup = isVisible && selectedGroup ? selectedGroup.id : null
		setActiveViewPeer(visiblePeer)
		setActiveViewGroup(visibleGroup)
		if (visiblePeer) {
			void markRead(visiblePeer)
		} else if (visibleGroup) {
			void markGroupRead(visibleGroup)
		}
		return () => {
			setActiveViewPeer(null)
			setActiveViewGroup(null)
		}
	}, [
		markGroupRead,
		markRead,
		mobileShowDetail,
		selectedGroup,
		selectedKey,
		setActiveViewGroup,
		setActiveViewPeer,
	])

	useEffect(() => {
		const onVisibility = () => {
			if (document.visibilityState !== 'visible') return
			const isVisible = !IS_MOBILE || mobileShowDetail
			if (!isVisible) return
			if (selectedKey) {
				void markRead(selectedKey)
			} else if (selectedGroup) {
				void markGroupRead(selectedGroup.id)
			}
		}
		document.addEventListener('visibilitychange', onVisibility)
		window.addEventListener('focus', onVisibility)
		return () => {
			document.removeEventListener('visibilitychange', onVisibility)
			window.removeEventListener('focus', onVisibility)
		}
	}, [markGroupRead, markRead, mobileShowDetail, selectedGroup, selectedKey])

	const directMessages = useMemo(
		() => (selectedKey ? (messagesByPeer[selectedKey] ?? []) : []),
		[messagesByPeer, selectedKey]
	)

	const groupMessages: ChatGroupMessageRecord[] = useMemo(
		() => (selectedGroup ? (groupMessagesById[selectedGroup.id] ?? []) : []),
		[groupMessagesById, selectedGroup]
	)

	const activeMessages = selectedGroup ? groupMessages : directMessages

	const isConversationLoaded = selectedGroup
		? Boolean(loadedGroups[selectedGroup.id])
		: selectedKey
			? Boolean(loadedPeers[selectedKey])
			: false

	useEffect(() => {
		if (!draftKey || activeMessages.length === 0) return
		messagesEndRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' })
	}, [activeMessages.length, draftKey])

	const currentDraft = draftKey ? (draftByConversation[draftKey] ?? '') : ''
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

	const handleSelectGroup = useCallback(
		(groupId: string) => {
			setMobileShowDetail(true)
			void selectGroup(groupId)
		},
		[selectGroup]
	)

	const handleSend = useCallback(async () => {
		if (!draftKey || isSending) {
			return
		}
		if (selectedGroup?.left) {
			return
		}
		if (!selectedDevice && !selectedGroup) {
			return
		}
		const text = draftByConversation[draftKey] ?? ''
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
		setDraftByConversation((prev) => ({ ...prev, [draftKey]: '' }))
		try {
			const record = selectedGroup
				? await sendGroupMessage(selectedGroup.id, text)
				: await sendMessage(selectedDevice!.endpoint_id, text)
			if (record.status === 'failed') {
				toastManager.add({
					title: t('common:chat.sendFailedTitle'),
					description: record.error || t('common:chat.sendFailedDesc'),
					type: 'error',
				})
			}
		} catch (error) {
			// Restore draft on pre-send rejection (e.g., device went offline right before send).
			setDraftByConversation((prev) => ({ ...prev, [draftKey]: text }))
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
	}, [
		draftByConversation,
		draftKey,
		isSending,
		selectedDevice,
		selectedGroup,
		sendGroupMessage,
		sendMessage,
		t,
	])

	const canSendFiles = selectedGroup
		? !selectedGroup.left && groupOnlinePeerMembers.length > 0
		: Boolean(selectedDevice?.online)

	const handleChatFilesSelected = useCallback(
		async (
			paths: string[],
			pathType?: 'file' | 'directory',
			existingMessageId?: string
		) => {
			if (paths.length === 0) return
			const targetGroup = selectedGroup
			const targetDevice = targetGroup ? null : selectedDevice
			if (!targetGroup && !targetDevice) return

			if (targetGroup) {
				if (targetGroup.left || groupOnlinePeerMembers.length === 0) {
					toastManager.add({
						title: t('common:chat.fileSendRequiresOnlineTitle'),
						description: t('common:chat.groupAttachmentRequiresOnlineDesc'),
						type: 'warning',
					})
					return
				}
			} else if (!targetDevice?.online) {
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
			let attachmentMeta: ChatMessageRecord['attachment'] | null = null
			let attachmentKind: ChatMessageRecord['kind'] = 'file'
			let targetMemberIds: string[] = []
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
				if (targetGroup) {
					const onlineIds = groupOnlinePeerMembers.map((m) =>
						m.endpointId.toLowerCase()
					)
					if (recordedId) {
						const existingMsg = groupMessages.find(
							(m) => m.id === recordedId && m.direction === 'send'
						)
						targetMemberIds = existingMsg
							? onlineIds.filter((id) => {
									const d = existingMsg.deliveries.find(
										(item) => item.endpointId.toLowerCase() === id
									)
									return d?.status !== 'delivered'
								})
							: onlineIds
						if (targetMemberIds.length === 0) {
							return
						}
						attachmentMeta = existingMsg?.attachment ?? null
						attachmentKind = existingMsg?.kind ?? 'file'
						await Promise.all(
							targetMemberIds.map((memberId) =>
								updateGroupMemberStatus(
									targetGroup.id,
									recordedId!,
									memberId,
									'sending',
									null
								)
							)
						)
					} else {
						const created = await recordGroupAttachmentMessage(
							targetGroup.id,
							paths,
							null
						)
						recordedId = created.id
						attachmentMeta = created.attachment ?? null
						attachmentKind = created.kind ?? 'file'
						targetMemberIds = onlineIds
					}
				} else if (targetDevice) {
					if (recordedId) {
						const updated = await updateMessageStatus(
							targetDevice.endpoint_id,
							recordedId,
							'sending',
							null,
							'send'
						)
						attachmentMeta = updated?.attachment ?? null
						attachmentKind = updated?.kind ?? 'file'
					} else {
						const created = await recordAttachmentMessage(
							targetDevice.endpoint_id,
							paths,
							'sending',
							null
						)
						recordedId = created.id
						attachmentMeta = created.attachment ?? null
						attachmentKind = created.kind ?? 'file'
					}
				}

				if (isCompleted || useSenderStore.getState().ticket) {
					await resetForNewTransfer()
				}
				clearSelectedPath()
				await handleFilesSelect(paths, pathType)
				const chatAttachment: ChatInviteAttachment | undefined = attachmentMeta
					? {
							messageId: recordedId ?? '',
							kind: attachmentKind === 'image' ? 'image' : 'file',
							name: attachmentMeta.name,
							itemCount: attachmentMeta.itemCount,
							totalBytes: attachmentMeta.totalBytes,
							thumbnailDataUrl: attachmentMeta.thumbnailDataUrl ?? null,
							...(targetGroup
								? {
										groupId: targetGroup.id,
										groupName: targetGroup.name,
									}
								: {}),
						}
					: undefined

				if (targetGroup) {
					const outcomes = await sendToPairedGroup(targetMemberIds, {
						chatAttachment,
						suppressToast: true,
					})
					if (recordedId) {
						await Promise.all(
							targetMemberIds.map((memberId) =>
								updateGroupMemberStatus(
									targetGroup.id,
									recordedId!,
									memberId,
									outcomes[memberId] ? 'delivered' : 'failed',
									outcomes[memberId]
										? null
										: t('common:chat.fileSendFailedDesc')
								)
							)
						)
					}
					const sentCount = Object.values(outcomes).filter(Boolean).length
					if (sentCount > 0) {
						inviteDelivered = true
						toastManager.add({
							title: t('common:chat.fileInviteSentTitle'),
							description: t('common:chat.groupFileInviteSentDesc', {
								sent: sentCount,
								total: targetMemberIds.length,
								count: attachmentMeta?.itemCount ?? paths.length,
							}),
							type: 'success',
						})
					} else {
						await cleanupAbandonedShare()
					}
				} else if (targetDevice) {
					const ok = await sendToPairedDevice(targetDevice.endpoint_id, {
						chatAttachment,
						suppressToast: true,
					})
					if (ok) {
						inviteDelivered = true
						if (recordedId) {
							await updateMessageStatus(
								targetDevice.endpoint_id,
								recordedId,
								'delivered',
								null,
								'send'
							)
						}
						toastManager.add({
							title: t('common:chat.fileInviteSentTitle'),
							description: t('common:chat.fileInviteSentDesc', {
								name: targetDevice.display_name,
								count: paths.length,
							}),
							type: 'success',
						})
					} else {
						if (recordedId) {
							await updateMessageStatus(
								targetDevice.endpoint_id,
								recordedId,
								'failed',
								t('common:chat.fileSendFailedDesc'),
								'send'
							)
						}
						await cleanupAbandonedShare()
					}
				}
			} catch (error) {
				const errMsg =
					error instanceof Error
						? error.message
						: t('common:chat.fileSendFailedDesc')
				if (recordedId) {
					if (targetGroup && targetMemberIds.length > 0) {
						await Promise.all(
							targetMemberIds.map((memberId) =>
								updateGroupMemberStatus(
									targetGroup.id,
									recordedId!,
									memberId,
									'failed',
									errMsg
								).catch(() => {})
							)
						)
					} else if (targetDevice) {
						await updateMessageStatus(
							targetDevice.endpoint_id,
							recordedId,
							'failed',
							errMsg,
							'send'
						).catch(() => {})
					}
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
			groupMessages,
			groupOnlinePeerMembers,
			handleFilesSelect,
			isCompleted,
			isSendingFiles,
			isSharing,
			isTransporting,
			recordAttachmentMessage,
			recordGroupAttachmentMessage,
			resetForNewTransfer,
			selectedDevice,
			selectedGroup,
			sendToPairedDevice,
			sendToPairedGroup,
			stopSharing,
			t,
			updateGroupMemberStatus,
			updateMessageStatus,
		]
	)

	const handleRetry = useCallback(
		async (msg: ChatMessageRecord | ChatGroupMessageRecord) => {
			if (retryingId) return
			if (selectedGroup) {
				if (selectedGroup.left) return
				if (msg.kind === 'image' || msg.kind === 'file') {
					if (groupOnlinePeerMembers.length === 0) return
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
					const updated = await sendGroupMessage(
						selectedGroup.id,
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
				return
			}

			if (!selectedDevice) return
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
		[
			groupOnlinePeerMembers.length,
			handleChatFilesSelected,
			retryingId,
			selectedDevice,
			selectedGroup,
			sendGroupMessage,
			sendMessage,
			t,
		]
	)

	const handleCopyMessage = useCallback(
		async (msg: ChatMessageRecord | ChatGroupMessageRecord) => {
			try {
				await copyTextToClipboard(msg.text)
				setCopiedId(msg.id)
				window.setTimeout(() => {
					setCopiedId((cur) => (cur === msg.id ? null : cur))
				}, 1500)
			} catch (error) {
				console.error('Failed to copy chat message:', error)
			}
		},
		[]
	)

	const handleDeleteMessage = useCallback(
		async (msg: ChatMessageRecord | ChatGroupMessageRecord) => {
			try {
				if (selectedGroup) {
					await deleteGroupMessage(selectedGroup.id, msg.id, msg.direction)
				} else if (selectedKey) {
					await deleteMessage(selectedKey, msg.id, msg.direction)
				}
			} catch (error) {
				toastManager.add({
					title: t('common:chat.deleteFailed'),
					description: error instanceof Error ? error.message : undefined,
					type: 'error',
				})
			}
		},
		[deleteGroupMessage, deleteMessage, selectedGroup, selectedKey, t]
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
		try {
			if (selectedGroup) {
				await clearGroupConversation(selectedGroup.id)
				setConfirmClearOpen(false)
			} else if (selectedKey) {
				await clearConversation(selectedKey)
				setConfirmClearOpen(false)
			}
		} catch (error) {
			toastManager.add({
				title: t('common:chat.clearFailed'),
				description: error instanceof Error ? error.message : undefined,
				type: 'error',
			})
		}
	}, [clearConversation, clearGroupConversation, selectedGroup, selectedKey, t])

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
			if (!canSendFiles) {
				toastManager.add({
					title: t('common:chat.fileSendRequiresOnlineTitle'),
					description: selectedGroup
						? t('common:chat.groupAttachmentRequiresOnlineDesc')
						: t('common:chat.fileSendRequiresOnlineDesc'),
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
		[canSendFiles, handleChatFilesSelected, selectedGroup, t]
	)

	const hasSelectedConversation = Boolean(selectedDevice || selectedGroup)
	const showListPane =
		!IS_MOBILE || !mobileShowDetail || !hasSelectedConversation
	const showDetailPane =
		!IS_MOBILE || (mobileShowDetail && hasSelectedConversation)

	return (
		<div className="mx-auto flex h-full w-full max-w-6xl flex-1 min-h-0 flex-col pb-3 pt-[calc(0.75rem+var(--safe-area-top))] pl-[calc(0.75rem+var(--safe-area-left))] pr-[calc(0.75rem+var(--safe-area-right))] sm:pb-4 sm:pt-[calc(1rem+var(--safe-area-top))] sm:pl-[calc(1.25rem+var(--safe-area-left))] sm:pr-[calc(1.25rem+var(--safe-area-right))]">
			{activeDevices.length === 0 && sortedGroups.length === 0 ? (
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
				<div className="grid flex-1 min-h-0 overflow-hidden rounded-[20px] border border-border/75 bg-card apple-card md:grid-cols-[276px_minmax(0,1fr)]">
					{/* Device / Conversation List */}
					<aside
						className={cn(
							'flex min-h-0 flex-col border-border/70 bg-muted/25 dark:bg-white/[0.015] md:border-r',
							showListPane ? 'flex' : 'hidden md:flex'
						)}
					>
						<div className="flex items-center justify-between gap-2 border-b border-border/70 px-4 py-3.5">
							<div className="min-w-0">
								<h1 className="font-heading text-[16px] font-semibold tracking-[-0.015em] truncate">
									{t('common:chat.title')}
								</h1>
								<p className="text-[11.5px] text-muted-foreground truncate">
									{t('common:chat.subtitle')}
								</p>
							</div>
							<Button
								type="button"
								variant="outline"
								size="sm"
								disabled={activeDevices.length === 0}
								onClick={() => setCreateGroupOpen(true)}
								className="h-7 shrink-0 gap-1 rounded-full px-2.5 text-xs"
								title={t('common:chat.newGroupButton')}
								aria-label={t('common:chat.newGroupButton')}
							>
								<Plus className="h-3.5 w-3.5" />
								<span>{t('common:chat.newGroupButton')}</span>
							</Button>
						</div>

						<div className="border-b border-border/60 px-3 py-2">
							<div className="grid grid-cols-3 gap-0.5 rounded-[10px] bg-foreground/[0.06] dark:bg-white/[0.08] p-[3px]">
								{(
									[
										['all', t('common:chat.filterAll')],
										['groups', t('common:chat.filterGroups')],
										['direct', t('common:chat.filterDirect')],
									] as const
								).map(([key, label]) => (
									<button
										key={key}
										type="button"
										onClick={() => setListFilter(key)}
										className={cn(
											'rounded-[7px] px-2 py-1 text-[12px] font-medium transition-all duration-150 cursor-pointer truncate',
											listFilter === key
												? 'bg-card text-foreground shadow-[0_1px_2px_rgba(0,0,0,0.08)] dark:bg-white/[0.16]'
												: 'text-muted-foreground hover:text-foreground'
										)}
									>
										{label}
									</button>
								))}
							</div>
						</div>

						<div className="flex-1 overflow-y-auto p-2 space-y-1">
							{listFilter !== 'direct'
								? sortedGroups.map((summary) => {
										const group = summary.group
										const isSelected = selectedGroup?.id === group.id
										const unread = summary.unreadCount
										const hasOnlinePeer =
											!group.left &&
											group.members.some(
												(m) =>
													m.endpointId.toLowerCase() !== selfEndpointId &&
													Boolean(
														deviceById.get(m.endpointId.toLowerCase())?.online
													)
											)
										const lastMsg = summary.lastMessage
										const preview = lastMsg
											? formatChatMessagePreview(lastMsg, {
													imageLabel: t('common:chat.attachmentImageTag'),
													fileLabel: t('common:chat.attachmentFileTag'),
													multiName: (name, count) =>
														t('common:chat.attachmentMultiName', {
															name,
															count,
														}),
												})
											: null
										const lastSenderName = lastMsg
											? (deviceById.get(lastMsg.senderEndpointId.toLowerCase())
													?.display_name ?? lastMsg.senderName)
											: null

										return (
											<button
												key={`group-${group.id}`}
												type="button"
												onClick={() => handleSelectGroup(group.id)}
												className={cn(
													'w-full rounded-[12px] px-2.5 py-2.5 text-left transition-colors cursor-pointer flex items-start gap-2.5',
													isSelected
														? 'bg-primary/[0.12] dark:bg-primary/[0.2] text-foreground'
														: 'hover:bg-foreground/[0.04] dark:hover:bg-white/[0.05]'
												)}
											>
												<div className="relative mt-0.5 shrink-0">
													<div className="flex h-9 w-9 items-center justify-center rounded-[10px] bg-primary/[0.1] text-primary border border-primary/15">
														<Users className="h-4 w-4" />
													</div>
													{!group.left ? (
														<span
															className={cn(
																'absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2 border-card',
																hasOnlinePeer
																	? 'bg-[#34c759] dark:bg-[#30d158]'
																	: 'bg-muted-foreground/40'
															)}
														/>
													) : null}
												</div>

												<div className="min-w-0 flex-1">
													<div className="flex items-center justify-between gap-1.5">
														<div className="flex min-w-0 items-center gap-1.5">
															<span className="truncate text-[13.5px] font-medium">
																{group.name}
															</span>
															{group.left ? (
																<Badge
																	variant="secondary"
																	className="h-4 px-1 text-[10px] shrink-0"
																>
																	{t('common:chat.groupLeftBadge')}
																</Badge>
															) : null}
														</div>
														{unread > 0 ? (
															<span className="shrink-0 rounded-full bg-[#ff3b30] dark:bg-[#ff453a] px-1.5 py-0.5 text-[10px] font-semibold leading-none text-white tabular-nums">
																{unread > 99 ? '99+' : unread}
															</span>
														) : null}
													</div>

													<div className="mt-0.5 flex items-center gap-1.5 text-xs text-muted-foreground">
														<span className="truncate">
															{preview
																? lastMsg?.direction === 'receive' &&
																	lastSenderName
																	? `${lastSenderName}: ${preview}`
																	: preview
																: t('common:chat.groupMemberCountShort', {
																		count: group.members.length,
																	})}
														</span>
													</div>
												</div>
											</button>
										)
									})
								: null}

							{listFilter === 'groups' && sortedGroups.length === 0 ? (
								<div className="px-3 py-8 text-center space-y-2">
									<Users className="mx-auto h-6 w-6 text-muted-foreground/40" />
									<p className="text-xs text-muted-foreground">
										{t('common:chat.noGroupsTitle')}
									</p>
									{activeDevices.length > 0 ? (
										<Button
											type="button"
											variant="outline"
											size="sm"
											onClick={() => setCreateGroupOpen(true)}
											className="h-7 text-xs"
										>
											<Plus className="h-3.5 w-3.5 mr-1" />
											{t('common:chat.newGroupButton')}
										</Button>
									) : null}
								</div>
							) : null}

							{listFilter !== 'groups'
								? activeDevices.map((device) => {
										const key = device.endpoint_id.toLowerCase()
										const summary = summariesByPeer[key]
										const isSelected = !selectedGroup && selectedKey === key
										const unread = summary?.unreadCount ?? 0
										const Icon = deviceTypeIcon(device.device_type)
										const trusted = isTrustedDevice(device)

										return (
											<button
												key={device.endpoint_id}
												type="button"
												onClick={() => handleSelectDevice(device)}
												className={cn(
													'w-full rounded-[12px] px-2.5 py-2.5 text-left transition-colors cursor-pointer flex items-start gap-2.5',
													isSelected
														? 'bg-primary/[0.12] dark:bg-primary/[0.2] text-foreground'
														: 'hover:bg-foreground/[0.04] dark:hover:bg-white/[0.05]'
												)}
											>
												<div className="relative mt-0.5 shrink-0">
													<div className="flex h-9 w-9 items-center justify-center rounded-[10px] bg-card border border-border/75 shadow-2xs">
														<Icon className="h-4 w-4 text-foreground/75" />
													</div>
													<span
														className={cn(
															'absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2 border-card',
															device.online
																? 'bg-[#34c759] dark:bg-[#30d158]'
																: 'bg-muted-foreground/40'
														)}
													/>
												</div>

												<div className="min-w-0 flex-1">
													<div className="flex items-center justify-between gap-1.5">
														<span className="truncate text-[13.5px] font-medium">
															{device.display_name}
														</span>
														{unread > 0 ? (
															<span className="shrink-0 rounded-full bg-[#ff3b30] dark:bg-[#ff453a] px-1.5 py-0.5 text-[10px] font-semibold leading-none text-white tabular-nums">
																{unread > 99 ? '99+' : unread}
															</span>
														) : null}
													</div>

													<div className="mt-0.5 flex items-center gap-1.5 text-xs text-muted-foreground">
														<span className="truncate">
															{summary?.lastMessage
																? formatChatMessagePreview(
																		summary.lastMessage,
																		{
																			imageLabel: t(
																				'common:chat.attachmentImageTag'
																			),
																			fileLabel: t(
																				'common:chat.attachmentFileTag'
																			),
																			multiName: (name, count) =>
																				t('common:chat.attachmentMultiName', {
																					name,
																					count,
																				}),
																		}
																	)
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
									})
								: null}
						</div>
					</aside>

					{/* Active Conversation Pane */}
					<section
						className={cn(
							'relative flex min-h-0 flex-col bg-background/35 dark:bg-background/55',
							showDetailPane ? 'flex' : 'hidden md:flex'
						)}
					>
						{isDragActive &&
						canSendFiles &&
						(selectedGroup || selectedDevice) ? (
							<div className="pointer-events-none absolute inset-2.5 z-20 flex flex-col items-center justify-center gap-2.5 rounded-[16px] border-[1.5px] border-dashed border-primary bg-background/85 backdrop-blur-md text-center p-6">
								<div className="flex h-14 w-14 items-center justify-center rounded-full bg-primary/[0.1] text-primary ring-1 ring-primary/15">
									<Upload className="h-6 w-6" />
								</div>
								<p className="text-sm font-semibold text-foreground">
									{t('common:chat.dropToSendTitle', {
										name: selectedGroup
											? selectedGroup.name
											: (selectedDevice?.display_name ?? ''),
									})}
								</p>
								<p className="text-xs text-muted-foreground">
									{t('common:chat.dropToSendDesc')}
								</p>
							</div>
						) : null}
						{selectedGroup || selectedDevice ? (
							<>
								{/* Conversation Header */}
								<div className="flex items-center justify-between gap-3 border-b border-border/70 bg-card/75 backdrop-blur-xl px-3.5 py-3 sm:px-4">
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

										{selectedGroup ? (
											<div className="min-w-0">
												<div className="flex items-center gap-2">
													<h2 className="truncate text-sm font-semibold">
														{selectedGroup.name}
													</h2>
													{selectedGroup.left ? (
														<Badge variant="secondary" className="text-[11px]">
															{t('common:chat.groupLeftBadge')}
														</Badge>
													) : (
														<Badge
															variant={
																groupOnlinePeerMembers.length > 0
																	? 'default'
																	: 'secondary'
															}
															className="text-[11px]"
														>
															{t('common:chat.groupOnlineMembers', {
																online: groupOnlinePeerMembers.length,
																total: selectedGroup.members.length,
															})}
														</Badge>
													)}
												</div>
												<p className="text-xs text-muted-foreground truncate">
													{t('common:chat.groupHint')}
												</p>
											</div>
										) : selectedDevice ? (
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
										) : null}
									</div>

									<div className="flex items-center gap-1 shrink-0">
										{selectedGroup ? (
											<Button
												type="button"
												variant="ghost"
												size="sm"
												onClick={() => setManageGroupOpen(true)}
												className="text-xs text-muted-foreground hover:text-foreground"
												title={t('common:chat.groupManageButton')}
												aria-label={t('common:chat.groupManageButton')}
											>
												<Settings2 className="h-3.5 w-3.5 mr-1" />
												{t('common:chat.groupManageButton')}
											</Button>
										) : null}
										{activeMessages.length > 0 ? (
											<Button
												type="button"
												variant="ghost"
												size="sm"
												onClick={() => setConfirmClearOpen(true)}
												className="text-xs text-muted-foreground hover:text-destructive"
											>
												<Trash2 className="h-3.5 w-3.5 mr-1" />
												{t('common:chat.clearButton')}
											</Button>
										) : null}
									</div>
								</div>

								{/* Message Timeline */}
								<div className="flex-1 overflow-y-auto px-3 py-4 sm:px-4 space-y-3">
									{!isConversationLoaded && activeMessages.length === 0 ? (
										<div className="flex h-full items-center justify-center text-xs text-muted-foreground">
											<Loader2 className="h-4 w-4 animate-spin mr-2" />
											{t('common:loading')}
										</div>
									) : activeMessages.length === 0 ? (
										<div className="flex h-full flex-col items-center justify-center text-center px-4 space-y-2">
											{selectedGroup ? (
												<Users className="h-8 w-8 text-muted-foreground/40" />
											) : (
												<MessageSquare className="h-8 w-8 text-muted-foreground/40" />
											)}
											<p className="text-sm font-medium text-foreground">
												{selectedGroup
													? t('common:chat.groupEmptyTitle', {
															name: selectedGroup.name,
														})
													: t('common:chat.emptyTitle', {
															name: selectedDevice?.display_name ?? '',
														})}
											</p>
											<p className="max-w-sm text-xs text-muted-foreground">
												{selectedGroup
													? t('common:chat.groupEmptyDesc')
													: t('common:chat.emptyDesc')}
											</p>
										</div>
									) : (
										activeMessages.map((msg) => {
											const isOutgoing = msg.direction === 'send'
											const isCopied = copiedId === msg.id
											const isGroupMsg = 'deliveries' in msg
											const isAttachment =
												msg.kind === 'image' || msg.kind === 'file'
											const senderLabel =
												isGroupMsg && !isOutgoing
													? (deviceById.get(msg.senderEndpointId.toLowerCase())
															?.display_name ??
														(msg.senderName ||
															msg.senderEndpointId.slice(0, 8)))
													: null
											const groupCounts =
												isGroupMsg && isOutgoing
													? getGroupDeliveryCounts(msg.deliveries)
													: null
											const retryDisabled = isGroupMsg
												? Boolean(selectedGroup?.left) ||
													(isAttachment &&
														groupOnlinePeerMembers.length === 0) ||
													retryingId === msg.id
												: (isAttachment && !selectedDevice?.online) ||
													retryingId === msg.id

											return (
												<div
													key={`${msg.direction}-${msg.id}`}
													className={cn(
														'flex flex-col gap-1',
														isOutgoing ? 'items-end' : 'items-start'
													)}
												>
													{senderLabel ? (
														<span className="px-1 text-[11px] font-medium text-muted-foreground">
															{senderLabel}
														</span>
													) : null}

													<div
														className={cn(
															'group relative max-w-[85%] sm:max-w-[75%] rounded-[20px] px-3.5 py-2.5 border',
															isOutgoing
																? 'bg-primary text-primary-foreground border-transparent rounded-br-[6px] shadow-[0_1px_3px_rgba(0,122,255,0.22)]'
																: 'bg-foreground/[0.06] dark:bg-white/[0.1] text-foreground border-transparent rounded-bl-[6px]'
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

															{isGroupMsg && isOutgoing && groupCounts ? (
																<Popover>
																	<PopoverTrigger
																		type="button"
																		className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-primary-foreground/15 transition cursor-pointer"
																	>
																		{msg.status === 'sending' ? (
																			<Loader2 className="h-3 w-3 animate-spin" />
																		) : msg.status === 'queued' ? (
																			<Clock className="h-3 w-3" />
																		) : msg.status === 'failed' ? (
																			<AlertCircle className="h-3 w-3" />
																		) : (
																			<Check className="h-3 w-3" />
																		)}
																		<span>
																			{t('common:chat.groupDeliverySummary', {
																				delivered: groupCounts.delivered,
																				total: groupCounts.total,
																			})}
																		</span>
																	</PopoverTrigger>
																	<PopoverContent
																		align="end"
																		side="top"
																		className="w-64 p-3"
																	>
																		<div className="space-y-2">
																			<p className="text-xs font-semibold text-foreground">
																				{t(
																					'common:chat.groupDeliveryDetailsTitle'
																				)}
																			</p>
																			<div className="space-y-1.5 max-h-48 overflow-y-auto">
																				{msg.deliveries.map(
																					(d: GroupMemberDelivery) => {
																						const memberKey =
																							d.endpointId.toLowerCase()
																						const memberName =
																							deviceById.get(memberKey)
																								?.display_name ??
																							groupMemberById.get(memberKey) ??
																							d.endpointId.slice(0, 8)
																						return (
																							<div
																								key={d.endpointId}
																								className="space-y-0.5 text-xs"
																							>
																								<div className="flex items-center justify-between gap-2">
																									<span className="truncate font-medium text-foreground">
																										{memberName}
																									</span>
																									<Badge
																										variant={getGroupDeliveryBadgeVariant(
																											d.status
																										)}
																										size="sm"
																										className="shrink-0"
																									>
																										{t(
																											getGroupDeliveryLabelKey(
																												d.status,
																												isAttachment
																											)
																										)}
																									</Badge>
																								</div>
																								{d.error ? (
																									<p className="text-[10px] text-muted-foreground break-words">
																										{d.error}
																									</p>
																								) : null}
																							</div>
																						)
																					}
																				)}
																			</div>
																		</div>
																	</PopoverContent>
																</Popover>
															) : null}

															{!isGroupMsg &&
															isOutgoing &&
															msg.status === 'queued' ? (
																<span className="inline-flex items-center gap-1">
																	<Clock className="h-3 w-3" />
																	{t('common:chat.statusQueued')}
																</span>
															) : null}

															{!isGroupMsg &&
															isOutgoing &&
															msg.status === 'sending' ? (
																<span className="inline-flex items-center gap-1">
																	<Loader2 className="h-3 w-3 animate-spin" />
																	{t('common:chat.statusSending')}
																</span>
															) : null}

															{!isGroupMsg &&
															isOutgoing &&
															msg.status === 'delivered' ? (
																<span className="inline-flex items-center gap-0.5">
																	<Check className="h-3 w-3" />
																	{isAttachment
																		? t('common:chat.statusSentAttachment')
																		: t('common:chat.statusDelivered')}
																</span>
															) : null}

															{isOutgoing && msg.status === 'failed' ? (
																<button
																	type="button"
																	disabled={retryDisabled}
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
															isAttachment &&
															msg.status === 'sending' ? (
																<span className="inline-flex items-center gap-1">
																	<Loader2 className="h-3 w-3 animate-spin" />
																	{t('common:chat.statusReceiving')}
																</span>
															) : null}

															{!isOutgoing &&
															isAttachment &&
															msg.status === 'failed' ? (
																<span className="inline-flex items-center gap-1 text-destructive font-medium">
																	<AlertCircle className="h-3 w-3" />
																	{t('common:chat.statusReceiveFailed')}
																</span>
															) : null}

															{isAttachment &&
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

															{!isAttachment ? (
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
								<div className="border-t border-border/70 bg-card/80 backdrop-blur-xl p-3 space-y-2">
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

									{selectedGroup ? (
										selectedGroup.left ? (
											<div className="flex items-center gap-2 rounded-lg border border-border bg-muted/60 px-3 py-2 text-xs text-muted-foreground">
												<AlertCircle className="h-4 w-4 shrink-0" />
												<span>{t('common:chat.groupLeftNotice')}</span>
											</div>
										) : (
											<>
												{groupOnlinePeerMembers.length === 0 &&
												groupPeerMembers.length > 0 ? (
													<div className="flex items-center gap-2 rounded-lg border border-border bg-muted/60 px-3 py-2 text-xs text-muted-foreground">
														<WifiOff className="h-4 w-4 shrink-0" />
														<span>
															{t('common:chat.groupNoOnlineMembersNotice')}
														</span>
													</div>
												) : null}
												{groupUnpairedMembers.length > 0 ? (
													<div className="flex items-center gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-700 dark:text-amber-300">
														<AlertCircle className="h-4 w-4 shrink-0" />
														<span>
															{t('common:chat.groupPartialMeshNotice', {
																count: groupUnpairedMembers.length,
															})}
														</span>
													</div>
												) : null}
											</>
										)
									) : selectedDevice && !selectedDevice.online ? (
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
												!canSendFiles ||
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
											disabled={isSending || Boolean(selectedGroup?.left)}
											value={currentDraft}
											onChange={(e) => {
												if (!draftKey) return
												const val = e.target.value
												setDraftByConversation((prev) => ({
													...prev,
													[draftKey]: val,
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
												selectedGroup
													? selectedGroup.left
														? t('common:chat.placeholderGroupLeft')
														: groupOnlinePeerMembers.length > 0
															? IS_MOBILE
																? t('common:chat.placeholderMobile')
																: t('common:chat.placeholderDesktop')
															: t('common:chat.placeholderGroupOffline')
													: selectedDevice?.online
														? IS_MOBILE
															? t('common:chat.placeholderMobile')
															: t('common:chat.placeholderDesktop')
														: t('common:chat.placeholderOffline')
											}
											className="flex-1 resize-none rounded-[16px] border border-border/80 bg-background/90 px-3.5 py-2 text-[13.5px] text-foreground placeholder:text-muted-foreground/75 transition-[border-color,box-shadow] focus:border-primary/60 focus:outline-none focus:ring-[3px] focus:ring-primary/20 disabled:cursor-not-allowed disabled:opacity-50 max-h-36"
										/>
										<Button
											type="button"
											disabled={
												isSending ||
												Boolean(selectedGroup?.left) ||
												!draftValidation.ok
											}
											onClick={() => void handleSend()}
											className="shrink-0 h-10 rounded-full px-4"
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

			<CreateGroupDialog
				open={createGroupOpen}
				onOpenChange={setCreateGroupOpen}
				activeDevices={activeDevices}
				onCreateGroup={createGroup}
				onCreated={(group: ChatGroupRecord) => {
					setMobileShowDetail(true)
					void selectGroup(group.id)
				}}
			/>

			<ManageGroupDialog
				open={manageGroupOpen && Boolean(selectedGroup)}
				onOpenChange={setManageGroupOpen}
				group={selectedGroup}
				selfEndpointId={selfEndpointId}
				activeDevices={activeDevices}
				onRenameGroup={renameGroup}
				onAddMembers={addGroupMembers}
				onLeaveGroup={leaveGroup}
				onDeleteGroup={deleteGroup}
				onOpenClearConfirm={() => {
					setManageGroupOpen(false)
					setConfirmClearOpen(true)
				}}
			/>

			<Dialog open={confirmClearOpen} onOpenChange={setConfirmClearOpen}>
				<DialogContent>
					<DialogHeader>
						<DialogTitle>{t('common:chat.clearConfirmTitle')}</DialogTitle>
						<DialogDescription>
							{t('common:chat.clearConfirmDesc', {
								name: selectedGroup
									? selectedGroup.name
									: (selectedDevice?.display_name ?? ''),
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
