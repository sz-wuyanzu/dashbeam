import {
	AlertCircle,
	ArrowDown,
	ArrowLeft,
	Bell,
	BellOff,
	Check,
	Clock,
	Copy,
	FileText,
	FolderOpen,
	Forward,
	Image as ImageIcon,
	Layers,
	ListChecks,
	Loader2,
	MessageSquare,
	Paperclip,
	Pencil,
	Plus,
	Reply,
	RotateCcw,
	Search,
	Send,
	Settings2,
	ShieldCheck,
	Trash2,
	Upload,
	Users,
	WifiOff,
	X,
} from 'lucide-react'
import {
	useCallback,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from 'react'
import { Link } from 'react-router-dom'
import { ChatMessageBody } from '@/components/chat/ChatMessageBody'
import {
	type ChatImageBatchProgress,
	ChatPendingImagesStrip,
	type PendingChatImageItem,
} from '@/components/chat/ChatPendingImagesStrip'
import {
	ChatPhotoPermissionDialog,
	type ChatPhotoPermissionDialogMode,
} from '@/components/chat/ChatPhotoPermissionDialog'
import { ChatSearchBar } from '@/components/chat/ChatSearchBar'
import {
	ForwardMessagesDialog,
	type ForwardMode,
	type ForwardTarget,
} from '@/components/chat/ForwardMessagesDialog'
import {
	CreateGroupDialog,
	ManageGroupDialog,
} from '@/components/chat/GroupChatDialogs'
import { AvatarCropDialog } from '@/components/common/AvatarCropDialog'
import { DeviceAvatar } from '@/components/common/DeviceAvatar'
import { FileCopyProgressDialog } from '@/components/common/FileCopyProgressDialog'
import {
	GroupAvatar,
	type GroupAvatarMember,
} from '@/components/common/GroupAvatar'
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
	normalizeEndpointId,
	shouldGroupConsecutiveChatMessage,
} from '@/lib/avatar-utils'
import {
	buildMergedForwardChunks,
	buildSelectedMessagesCopyText,
	CHAT_MAX_TEXT_BYTES,
	chatMessageSelectionKey,
	extractQuoteExcerpt,
	type ForwardTranscriptEntry,
	findChatSearchMatches,
	formatChatBytes,
	formatChatMessagePreview,
	formatChatTimestamp,
	formatQuotedReplyText,
	getGroupDeliveryCounts,
	groupMessagesByDate,
	isChatConversationMuted,
	isChatSearchShortcut,
	shouldSendOnKeyDown,
	validateChatDraft,
} from '@/lib/chat'
import {
	type ChatGroupMessageRecord,
	type ChatGroupRecord,
	type ChatGroupSummary,
	type ChatMessageRecord,
	type GroupMemberDelivery,
	type GroupMemberDeliveryStatus,
	inspectPendingChatImages,
	resolveChatAttachmentTarget,
	stageClipboardImage,
} from '@/lib/chat-api'
import {
	CHAT_IMAGE_EXTENSIONS,
	clampImageBatch,
	dedupeImagePaths,
	isSupportedChatImagePath,
	MAX_CHAT_IMAGES_PER_BATCH,
	shouldShowPhotoRationale,
} from '@/lib/chat-images'
import {
	type ChatInviteAttachment,
	clearDeviceAvatar,
	deviceSubtitle,
	effectiveDisplayName,
	getDeviceInfo,
	hasLocalAlias,
	isPairedDeviceActive,
	isTrustedDevice,
	type PairedDevice,
	setDeviceAvatar,
} from '@/lib/pairing-api'
import { IS_ANDROID, IS_IOS, IS_MOBILE } from '@/lib/platform'
import { openDialog } from '@/lib/platform-api'
import {
	checkPhotoPermission,
	manageLimitedPhotos,
	openAppSettings,
	type PhotoPermissionStatus,
	requestPhotoPermission,
	selectSendImages,
} from '@/plugins/nativeUtils'
import { revealItemInDir } from '@/lib/platform-api'
import { cn, copyTextToClipboard, formatFileSize } from '@/lib/utils'
import { openDownloadFolder, openDownloadTarget } from '@/plugins/nativeUtils'
import { useAppSettingStore } from '@/store/app-setting'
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

export function ChatPage() {
	const { t, i18n } = useTranslation()
	const pairedDevices = usePairingDataStore((s) => s.devices)
	const thisDevice = usePairingDataStore((s) => s.thisDevice)
	const setThisDevice = usePairingDataStore((s) => s.setThisDevice)
	const setAvatarDataUrl = usePairingDataStore((s) => s.setAvatarDataUrl)
	const summariesByPeer = useChatStore((s) => s.summariesByPeer)
	const messagesByPeer = useChatStore((s) => s.messagesByPeer)
	const loadedPeers = useChatStore((s) => s.loadedPeers)
	const hasMoreByPeer = useChatStore((s) => s.hasMoreByPeer)
	const loadingMoreByPeer = useChatStore((s) => s.loadingMoreByPeer)
	const loadMoreMessages = useChatStore((s) => s.loadMoreMessages)
	const groupsById = useChatStore((s) => s.groupsById)
	const groupMessagesById = useChatStore((s) => s.groupMessagesById)
	const loadedGroups = useChatStore((s) => s.loadedGroups)
	const hasMoreByGroup = useChatStore((s) => s.hasMoreByGroup)
	const loadingMoreByGroup = useChatStore((s) => s.loadingMoreByGroup)
	const loadMoreGroupMessages = useChatStore((s) => s.loadMoreGroupMessages)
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
	const mutedChatConversations = useAppSettingStore(
		(s) => s.mutedChatConversations
	)
	const setChatConversationMuted = useAppSettingStore(
		(s) => s.setChatConversationMuted
	)

	const [fallbackSelfEndpointId, setFallbackSelfEndpointId] = useState('')
	const [avatarDialogOpen, setAvatarDialogOpen] = useState(false)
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
	const [isSelectMode, setIsSelectMode] = useState(false)
	const [selectedMessageKeys, setSelectedMessageKeys] = useState<string[]>([])
	const [forwardDialogOpen, setForwardDialogOpen] = useState(false)
	const [forwardDialogMode, setForwardDialogMode] =
		useState<ForwardMode>('individual')
	const [forwardTargetMessages, setForwardTargetMessages] = useState<
		Array<ChatMessageRecord | ChatGroupMessageRecord>
	>([])
	const [confirmBatchDeleteOpen, setConfirmBatchDeleteOpen] = useState(false)
	const [isBatchDeleting, setIsBatchDeleting] = useState(false)
	const [previewImage, setPreviewImage] = useState<{
		src: string
		title: string
		paths?: string[]
	} | null>(null)
	const [showScrollToBottom, setShowScrollToBottom] = useState(false)
	const [pendingBelowCount, setPendingBelowCount] = useState(0)
	const [searchOpen, setSearchOpen] = useState(false)
	const [searchQuery, setSearchQuery] = useState('')
	const [activeMatchIndex, setActiveMatchIndex] = useState(0)
	const [replyTargetByConversation, setReplyTargetByConversation] = useState<
		Record<
			string,
			{ messageKey: string; senderName: string; excerpt: string } | null
		>
	>({})
	const [pendingImagesByConversation, setPendingImagesByConversation] =
		useState<Record<string, PendingChatImageItem[]>>({})
	const pendingImagesByConversationRef = useRef(pendingImagesByConversation)
	pendingImagesByConversationRef.current = pendingImagesByConversation
	const [isPreparingImages, setIsPreparingImages] = useState(false)
	const [isPickingImages, setIsPickingImages] = useState(false)
	const [photoPermissionStatus, setPhotoPermissionStatus] =
		useState<PhotoPermissionStatus | null>(null)
	const [photoPermissionDialogMode, setPhotoPermissionDialogMode] =
		useState<ChatPhotoPermissionDialogMode>(null)
	useEffect(() => {
		if (!IS_MOBILE) return
		let cancelled = false
		const refreshPhotoPermission = () => {
			void checkPhotoPermission()
				.then((perm) => {
					if (cancelled) return
					setPhotoPermissionStatus(perm.status)
					if (perm.status === 'granted' || perm.status === 'limited') {
						setPhotoPermissionDialogMode(null)
					}
				})
				.catch(() => {})
		}
		refreshPhotoPermission()
		const handleVisibility = () => {
			if (document.visibilityState === 'visible') {
				refreshPhotoPermission()
			}
		}
		document.addEventListener('visibilitychange', handleVisibility)
		window.addEventListener('focus', refreshPhotoPermission)
		return () => {
			cancelled = true
			document.removeEventListener('visibilitychange', handleVisibility)
			window.removeEventListener('focus', refreshPhotoPermission)
		}
	}, [])
	const [imageBatchProgress, setImageBatchProgress] =
		useState<ChatImageBatchProgress | null>(null)
	const [imageCopyProgress, setImageCopyProgress] = useState<{
		fileName: string
		progress: number
		totalBytes: string
	} | null>(null)
	const imageCopyCancelRef = useRef<(() => Promise<void>) | null>(null)
	const cancelImageBatchRef = useRef(false)
	const cancelBatchWaiterRef = useRef<(() => void) | null>(null)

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

	const scrollContainerRef = useRef<HTMLDivElement | null>(null)
	const composerRef = useRef<HTMLTextAreaElement | null>(null)
	const isNearBottomRef = useRef(true)
	const sendingRef = useRef(false)
	const prevConversationKeyRef = useRef<string | null>(null)
	const needsInitialScrollRef = useRef(true)
	const prevLastMessageIdRef = useRef<string | null>(null)
	const prevMessageCountRef = useRef(0)
	const pendingScrollRestoreRef = useRef<{
		prevScrollHeight: number
		prevScrollTop: number
	} | null>(null)
	const loadingMoreRef = useRef(false)

	useEffect(() => {
		if (thisDevice?.endpoint_id) return
		let cancelled = false
		void getDeviceInfo()
			.then((info) => {
				if (!cancelled && info?.endpoint_id) {
					setFallbackSelfEndpointId(normalizeEndpointId(info.endpoint_id))
					setThisDevice(info)
				}
			})
			.catch(() => {})
		return () => {
			cancelled = true
		}
	}, [setThisDevice, thisDevice?.endpoint_id])

	const selfEndpointId = thisDevice?.endpoint_id
		? normalizeEndpointId(thisDevice.endpoint_id)
		: fallbackSelfEndpointId

	const selfDisplayName =
		thisDevice?.display_name?.trim() || t('common:chat.groupMemberSelf')

	const handleSaveOwnAvatar = useCallback(
		async (imageBase64: string, previewDataUrl: string) => {
			const updated = await setDeviceAvatar(imageBase64)
			if (!updated) return
			setThisDevice(updated)
			setAvatarDataUrl(
				updated.endpoint_id,
				previewDataUrl,
				updated.avatar_hash ?? null
			)
		},
		[setAvatarDataUrl, setThisDevice]
	)

	const handleResetOwnAvatar = useCallback(async () => {
		const updated = await clearDeviceAvatar()
		if (!updated) return
		setThisDevice(updated)
		setAvatarDataUrl(updated.endpoint_id, null, null)
	}, [setAvatarDataUrl, setThisDevice])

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
			return effectiveDisplayName(a).localeCompare(effectiveDisplayName(b))
		})
	}, [pairedDevices, summariesByPeer])

	const deviceById = useMemo(
		() => new Map(activeDevices.map((d) => [d.endpoint_id.toLowerCase(), d])),
		[activeDevices]
	)

	const buildGroupAvatarMembers = useCallback(
		(group: ChatGroupRecord): GroupAvatarMember[] =>
			group.members.map((member) => {
				const key = normalizeEndpointId(member.endpointId)
				if (selfEndpointId && key === selfEndpointId) {
					return {
						endpointId: member.endpointId,
						displayName: selfDisplayName,
					}
				}
				const paired = deviceById.get(key)
				return {
					endpointId: member.endpointId,
					displayName: paired
						? effectiveDisplayName(paired)
						: member.displayName,
				}
			}),
		[deviceById, selfDisplayName, selfEndpointId]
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

	const hasMoreActive = selectedGroup
		? Boolean(hasMoreByGroup[selectedGroup.id])
		: selectedKey
			? Boolean(hasMoreByPeer[selectedKey])
			: false

	const isLoadingMoreActive = selectedGroup
		? Boolean(loadingMoreByGroup[selectedGroup.id])
		: selectedKey
			? Boolean(loadingMoreByPeer[selectedKey])
			: false

	const activeReplyTarget = draftKey
		? (replyTargetByConversation[draftKey] ?? null)
		: null
	const activePendingImages = draftKey
		? (pendingImagesByConversation[draftKey] ?? [])
		: []

	const searchMatches = useMemo(
		() =>
			searchOpen
				? findChatSearchMatches<ChatMessageRecord | ChatGroupMessageRecord>(
						activeMessages,
						searchQuery
					)
				: [],
		[activeMessages, searchOpen, searchQuery]
	)
	const activeSearchMatchKey =
		searchOpen && searchMatches.length > 0
			? (searchMatches[activeMatchIndex] ?? searchMatches[0] ?? null)
			: null

	const dateGroups = useMemo(
		() =>
			groupMessagesByDate<ChatMessageRecord | ChatGroupMessageRecord>(
				activeMessages
			),
		[activeMessages]
	)

	const dateFormatter = useMemo(
		() =>
			new Intl.DateTimeFormat(i18n.language || undefined, {
				year: 'numeric',
				month: 'short',
				day: 'numeric',
			}),
		[i18n.language]
	)

	const handleLoadMore = useCallback(async () => {
		if (!hasMoreActive || isLoadingMoreActive || loadingMoreRef.current) return
		const container = scrollContainerRef.current
		if (container) {
			pendingScrollRestoreRef.current = {
				prevScrollHeight: container.scrollHeight,
				prevScrollTop: container.scrollTop,
			}
		}
		loadingMoreRef.current = true
		try {
			const added = selectedGroup
				? await loadMoreGroupMessages(selectedGroup.id)
				: selectedKey
					? await loadMoreMessages(selectedKey)
					: 0
			if (added === 0) {
				pendingScrollRestoreRef.current = null
			}
		} finally {
			loadingMoreRef.current = false
		}
	}, [
		hasMoreActive,
		isLoadingMoreActive,
		loadMoreGroupMessages,
		loadMoreMessages,
		selectedGroup,
		selectedKey,
	])

	// biome-ignore lint/correctness/useExhaustiveDependencies: restore scrollTop after prepending older messages
	useLayoutEffect(() => {
		const restore = pendingScrollRestoreRef.current
		const container = scrollContainerRef.current
		if (!restore || !container) return
		const delta = container.scrollHeight - restore.prevScrollHeight
		if (delta > 0) {
			container.scrollTop = restore.prevScrollTop + delta
		}
		pendingScrollRestoreRef.current = null
	}, [activeMessages.length])

	const scrollToBottom = useCallback((behavior: ScrollBehavior = 'auto') => {
		const container = scrollContainerRef.current
		if (!container) return
		if (behavior === 'smooth') {
			container.scrollTo({ top: container.scrollHeight, behavior: 'smooth' })
		} else {
			container.scrollTop = container.scrollHeight
		}
		isNearBottomRef.current = true
		setShowScrollToBottom(false)
		setPendingBelowCount(0)
	}, [])

	const scheduleInstantScrollToBottom = useCallback(() => {
		scrollToBottom('auto')
		window.requestAnimationFrame(() => {
			scrollToBottom('auto')
			window.requestAnimationFrame(() => {
				scrollToBottom('auto')
			})
		})
	}, [scrollToBottom])

	const handleTimelineScroll = useCallback(() => {
		const container = scrollContainerRef.current
		if (!container) return
		const distanceFromBottom =
			container.scrollHeight - container.scrollTop - container.clientHeight
		const nearBottom = distanceFromBottom <= 80
		isNearBottomRef.current = nearBottom
		setShowScrollToBottom(!nearBottom)
		if (nearBottom) {
			setPendingBelowCount(0)
		}
		if (
			container.scrollTop <= 80 &&
			hasMoreActive &&
			!isLoadingMoreActive &&
			!loadingMoreRef.current &&
			!needsInitialScrollRef.current
		) {
			void handleLoadMore()
		}
	}, [handleLoadMore, hasMoreActive, isLoadingMoreActive])

	const activeDetailKey =
		(!IS_MOBILE || mobileShowDetail) && draftKey ? draftKey : null

	// biome-ignore lint/correctness/useExhaustiveDependencies: reset search state when switching conversations
	useEffect(() => {
		setSearchOpen(false)
		setSearchQuery('')
		setActiveMatchIndex(0)
	}, [activeDetailKey])

	useEffect(() => {
		if (!activeDetailKey) return
		const onKeyDown = (e: KeyboardEvent) => {
			if (!isChatSearchShortcut(e)) return
			e.preventDefault()
			setSearchOpen(true)
		}
		window.addEventListener('keydown', onKeyDown)
		return () => window.removeEventListener('keydown', onKeyDown)
	}, [activeDetailKey])

	useEffect(() => {
		if (searchMatches.length === 0) {
			setActiveMatchIndex(0)
		} else {
			setActiveMatchIndex((cur) => Math.min(cur, searchMatches.length - 1))
		}
	}, [searchMatches.length])

	useEffect(() => {
		if (!searchOpen || !activeSearchMatchKey) return
		const container = scrollContainerRef.current
		if (!container) return
		const target = container.querySelector<HTMLElement>(
			`[data-msg-key="${CSS.escape(activeSearchMatchKey)}"]`
		)
		target?.scrollIntoView({ behavior: 'smooth', block: 'center' })
	}, [activeSearchMatchKey, searchOpen])

	const handleSearchPrev = useCallback(() => {
		if (searchMatches.length === 0) return
		setActiveMatchIndex(
			(cur) => (cur - 1 + searchMatches.length) % searchMatches.length
		)
	}, [searchMatches.length])

	const handleSearchNext = useCallback(() => {
		if (searchMatches.length === 0) return
		setActiveMatchIndex((cur) => (cur + 1) % searchMatches.length)
	}, [searchMatches.length])

	const handleSearchClose = useCallback(() => {
		setSearchOpen(false)
		setSearchQuery('')
		setActiveMatchIndex(0)
	}, [])
	const lastActiveMessage =
		activeMessages.length > 0 ? activeMessages[activeMessages.length - 1] : null
	const lastActiveMessageId = lastActiveMessage?.id ?? null
	const lastActiveMessageDirection = lastActiveMessage?.direction ?? null

	useEffect(() => {
		if (!activeDetailKey) {
			prevConversationKeyRef.current = null
			needsInitialScrollRef.current = true
			prevLastMessageIdRef.current = null
			prevMessageCountRef.current = 0
			isNearBottomRef.current = true
			setShowScrollToBottom(false)
			setPendingBelowCount(0)
			return
		}

		const conversationChanged =
			prevConversationKeyRef.current !== activeDetailKey
		if (conversationChanged) {
			prevConversationKeyRef.current = activeDetailKey
			isNearBottomRef.current = true
			setShowScrollToBottom(false)
			setPendingBelowCount(0)
			prevLastMessageIdRef.current = lastActiveMessageId
			prevMessageCountRef.current = activeMessages.length
			if (activeMessages.length > 0) {
				scheduleInstantScrollToBottom()
				needsInitialScrollRef.current = !isConversationLoaded
			} else {
				needsInitialScrollRef.current = true
			}
			return
		}

		if (needsInitialScrollRef.current) {
			prevLastMessageIdRef.current = lastActiveMessageId
			prevMessageCountRef.current = activeMessages.length
			if (activeMessages.length > 0) {
				scheduleInstantScrollToBottom()
				if (isConversationLoaded) {
					needsInitialScrollRef.current = false
				}
			}
			return
		}

		const appendedNewTail =
			Boolean(lastActiveMessageId) &&
			lastActiveMessageId !== prevLastMessageIdRef.current &&
			activeMessages.length >= prevMessageCountRef.current
		const addedCount = Math.max(
			1,
			activeMessages.length - prevMessageCountRef.current
		)
		prevLastMessageIdRef.current = lastActiveMessageId
		prevMessageCountRef.current = activeMessages.length

		if (!appendedNewTail) return

		if (lastActiveMessageDirection === 'send' || isNearBottomRef.current) {
			window.requestAnimationFrame(() => {
				scrollToBottom('smooth')
			})
		} else {
			setShowScrollToBottom(true)
			setPendingBelowCount((count) => count + addedCount)
		}
	}, [
		activeDetailKey,
		activeMessages.length,
		isConversationLoaded,
		lastActiveMessageDirection,
		lastActiveMessageId,
		scheduleInstantScrollToBottom,
		scrollToBottom,
	])

	useEffect(() => {
		if (!activeDetailKey) return
		const keepPinned = () => {
			if (isNearBottomRef.current) {
				scrollToBottom('auto')
			}
		}
		window.addEventListener('resize', keepPinned)
		const vv = window.visualViewport
		vv?.addEventListener('resize', keepPinned)
		return () => {
			window.removeEventListener('resize', keepPinned)
			vv?.removeEventListener('resize', keepPinned)
		}
	}, [activeDetailKey, scrollToBottom])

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

	const focusComposer = useCallback(() => {
		const applyFocus = () => {
			const el = composerRef.current
			if (!el || el.disabled) return
			el.focus({ preventScroll: true })
		}
		applyFocus()
		window.requestAnimationFrame(applyFocus)
	}, [])

	const handleReplyMessage = useCallback(
		(msg: ChatMessageRecord | ChatGroupMessageRecord, senderName: string) => {
			if (!draftKey) return
			setReplyTargetByConversation((prev) => ({
				...prev,
				[draftKey]: {
					messageKey: chatMessageSelectionKey(msg),
					senderName,
					excerpt: extractQuoteExcerpt(msg.text),
				},
			}))
			focusComposer()
		},
		[draftKey, focusComposer]
	)

	const handleEditAndResend = useCallback(
		(msg: ChatMessageRecord | ChatGroupMessageRecord) => {
			if (!draftKey) return
			setDraftByConversation((prev) => ({ ...prev, [draftKey]: msg.text }))
			window.requestAnimationFrame(() => {
				const el = composerRef.current
				if (!el || el.disabled) return
				el.focus({ preventScroll: true })
				const end = el.value.length
				el.setSelectionRange(end, end)
			})
		},
		[draftKey]
	)

	const handleSend = useCallback(async () => {
		if (!draftKey || isSending || sendingRef.current) {
			return
		}
		if (selectedGroup?.left) {
			return
		}
		if (!selectedDevice && !selectedGroup) {
			return
		}
		const rawDraft = draftByConversation[draftKey] ?? ''
		const draftCheck = validateChatDraft(rawDraft)
		if (!draftCheck.ok) {
			if (draftCheck.reason === 'too_long') {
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

		const replyTarget = replyTargetByConversation[draftKey] ?? null
		const payloadText = replyTarget
			? formatQuotedReplyText({
					senderName: replyTarget.senderName,
					excerpt: replyTarget.excerpt,
					replyText: rawDraft,
				})
			: rawDraft
		const check = validateChatDraft(payloadText)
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

		sendingRef.current = true
		setIsSending(true)
		setDraftByConversation((prev) => ({ ...prev, [draftKey]: '' }))
		if (replyTarget) {
			setReplyTargetByConversation((prev) => ({ ...prev, [draftKey]: null }))
		}
		focusComposer()
		try {
			const record = selectedGroup
				? await sendGroupMessage(selectedGroup.id, payloadText)
				: await sendMessage(selectedDevice!.endpoint_id, payloadText)
			if (record.status === 'failed') {
				toastManager.add({
					title: t('common:chat.sendFailedTitle'),
					description: record.error || t('common:chat.sendFailedDesc'),
					type: 'error',
				})
			}
		} catch (error) {
			// Restore draft on pre-send rejection (e.g., device went offline right before send).
			setDraftByConversation((prev) => ({ ...prev, [draftKey]: rawDraft }))
			if (replyTarget) {
				setReplyTargetByConversation((prev) => ({
					...prev,
					[draftKey]: replyTarget,
				}))
			}
			toastManager.add({
				title: t('common:chat.sendFailedTitle'),
				description:
					error instanceof Error
						? error.message
						: t('common:chat.sendFailedDesc'),
				type: 'error',
			})
		} finally {
			sendingRef.current = false
			setIsSending(false)
			focusComposer()
		}
	}, [
		draftByConversation,
		draftKey,
		focusComposer,
		isSending,
		replyTargetByConversation,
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
								name: effectiveDisplayName(targetDevice),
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
				setIsSelectMode(false)
				setSelectedMessageKeys([])
			} else if (selectedKey) {
				await clearConversation(selectedKey)
				setConfirmClearOpen(false)
				setIsSelectMode(false)
				setSelectedMessageKeys([])
			}
		} catch (error) {
			toastManager.add({
				title: t('common:chat.clearFailed'),
				description: error instanceof Error ? error.message : undefined,
				type: 'error',
			})
		}
	}, [clearConversation, clearGroupConversation, selectedGroup, selectedKey, t])

	const isCurrentConversationMuted = useMemo(() => {
		if (selectedGroup) {
			return isChatConversationMuted(
				mutedChatConversations,
				'group',
				selectedGroup.id
			)
		}
		if (selectedKey) {
			return isChatConversationMuted(
				mutedChatConversations,
				'direct',
				selectedKey
			)
		}
		return false
	}, [mutedChatConversations, selectedGroup, selectedKey])

	const handleSetCurrentMuted = useCallback(
		(muted: boolean) => {
			if (selectedGroup) {
				setChatConversationMuted('group', selectedGroup.id, muted)
			} else if (selectedKey) {
				setChatConversationMuted('direct', selectedKey, muted)
			} else {
				return
			}
			toastManager.add({
				title: muted
					? t('common:chat.dndEnabledToast')
					: t('common:chat.dndDisabledToast'),
				type: 'info',
			})
		},
		[selectedGroup, selectedKey, setChatConversationMuted, t]
	)

	const activeForwardGroups = useMemo(
		() => sortedGroups.filter((g) => !g.group.left),
		[sortedGroups]
	)

	const currentConversationTitle = selectedGroup
		? selectedGroup.name
		: selectedDevice
			? effectiveDisplayName(selectedDevice)
			: ''

	const selectedMessageKeySet = useMemo(
		() => new Set(selectedMessageKeys),
		[selectedMessageKeys]
	)

	const selectedMessages = useMemo(
		() =>
			activeMessages.filter((msg) =>
				selectedMessageKeySet.has(chatMessageSelectionKey(msg))
			),
		[activeMessages, selectedMessageKeySet]
	)

	const allMessagesSelected =
		activeMessages.length > 0 &&
		selectedMessages.length === activeMessages.length

	// Reset selection mode when switching conversations
	const prevSelectDraftKeyRef = useRef(draftKey)
	useEffect(() => {
		if (prevSelectDraftKeyRef.current === draftKey) return
		prevSelectDraftKeyRef.current = draftKey
		setIsSelectMode(false)
		setSelectedMessageKeys([])
		setConfirmBatchDeleteOpen(false)
	}, [draftKey])

	// Keep selected keys synchronized when messages are deleted/cleared
	useEffect(() => {
		if (!isSelectMode) return
		if (activeMessages.length === 0) {
			setIsSelectMode(false)
			setSelectedMessageKeys([])
			return
		}
		const validKeys = new Set(activeMessages.map(chatMessageSelectionKey))
		setSelectedMessageKeys((prev) => {
			const filtered = prev.filter((k) => validKeys.has(k))
			return filtered.length === prev.length ? prev : filtered
		})
	}, [activeMessages, isSelectMode])

	// Allow Escape to exit multi-select mode
	useEffect(() => {
		if (!isSelectMode || forwardDialogOpen || confirmBatchDeleteOpen) return
		const onKeyDown = (e: KeyboardEvent) => {
			if (e.key === 'Escape') {
				setIsSelectMode(false)
				setSelectedMessageKeys([])
			}
		}
		window.addEventListener('keydown', onKeyDown)
		return () => window.removeEventListener('keydown', onKeyDown)
	}, [confirmBatchDeleteOpen, forwardDialogOpen, isSelectMode])

	const enterSelectMode = useCallback(
		(initialMsg?: ChatMessageRecord | ChatGroupMessageRecord) => {
			setIsSelectMode(true)
			if (initialMsg) {
				setSelectedMessageKeys([chatMessageSelectionKey(initialMsg)])
			} else {
				setSelectedMessageKeys([])
			}
		},
		[]
	)

	const exitSelectMode = useCallback(() => {
		setIsSelectMode(false)
		setSelectedMessageKeys([])
	}, [])

	const toggleMessageSelection = useCallback(
		(msg: ChatMessageRecord | ChatGroupMessageRecord) => {
			const key = chatMessageSelectionKey(msg)
			setSelectedMessageKeys((prev) =>
				prev.includes(key) ? prev.filter((k) => k !== key) : [...prev, key]
			)
		},
		[]
	)

	const toggleSelectAllMessages = useCallback(() => {
		if (allMessagesSelected) {
			setSelectedMessageKeys([])
		} else {
			setSelectedMessageKeys(activeMessages.map(chatMessageSelectionKey))
		}
	}, [activeMessages, allMessagesSelected])

	const buildTranscriptEntries = useCallback(
		(
			msgs: readonly (ChatMessageRecord | ChatGroupMessageRecord)[]
		): ForwardTranscriptEntry[] => {
			const previewLabels = {
				imageLabel: t('common:chat.attachmentImageTag'),
				fileLabel: t('common:chat.attachmentFileTag'),
				multiName: (name: string, count: number) =>
					t('common:chat.attachmentMultiName', { name, count }),
			}
			return msgs.map((msg) => {
				const isOutgoing = msg.direction === 'send'
				let sender = selfDisplayName
				if (!isOutgoing) {
					if ('deliveries' in msg) {
						const senderKey = msg.senderEndpointId.toLowerCase()
						const paired = deviceById.get(senderKey)
						sender = paired
							? effectiveDisplayName(paired)
							: (groupMemberById.get(senderKey) ??
								(msg.senderName || msg.senderEndpointId.slice(0, 8)))
					} else {
						sender = selectedDevice
							? effectiveDisplayName(selectedDevice)
							: msg.peerEndpointId.slice(0, 8)
					}
				}
				const isAttachment = msg.kind === 'image' || msg.kind === 'file'
				const body = isAttachment
					? formatChatMessagePreview(msg, previewLabels)
					: msg.text
				return {
					sender,
					timeLabel: formatChatTimestamp(msg.createdAt),
					body,
				}
			})
		},
		[deviceById, groupMemberById, selectedDevice, selfDisplayName, t]
	)

	const openForwardDialog = useCallback(
		(
			msgs: Array<ChatMessageRecord | ChatGroupMessageRecord>,
			mode: ForwardMode
		) => {
			if (msgs.length === 0) return
			setForwardTargetMessages(msgs)
			setForwardDialogMode(msgs.length > 1 ? mode : 'individual')
			setForwardDialogOpen(true)
		},
		[]
	)

	const handleBatchCopy = useCallback(async () => {
		if (selectedMessages.length === 0) return
		const text = buildSelectedMessagesCopyText(
			buildTranscriptEntries(selectedMessages)
		)
		if (!text) return
		try {
			await copyTextToClipboard(text)
			toastManager.add({
				title: t('common:chat.batchCopySuccess', {
					count: selectedMessages.length,
				}),
				type: 'success',
			})
			exitSelectMode()
		} catch (error) {
			console.error('Failed to copy selected chat messages:', error)
		}
	}, [buildTranscriptEntries, exitSelectMode, selectedMessages, t])

	const handleBatchDelete = useCallback(async () => {
		if (selectedMessages.length === 0 || isBatchDeleting) return
		setIsBatchDeleting(true)
		let failed = 0
		try {
			for (const msg of selectedMessages) {
				try {
					if (selectedGroup) {
						await deleteGroupMessage(selectedGroup.id, msg.id, msg.direction)
					} else if (selectedKey) {
						await deleteMessage(selectedKey, msg.id, msg.direction)
					}
				} catch {
					failed += 1
				}
			}
			setConfirmBatchDeleteOpen(false)
			exitSelectMode()
			if (failed > 0) {
				toastManager.add({
					title: t('common:chat.deleteFailed'),
					type: 'error',
				})
			} else {
				toastManager.add({
					title: t('common:chat.batchDeleteSuccess', {
						count: selectedMessages.length,
					}),
					type: 'success',
				})
			}
		} finally {
			setIsBatchDeleting(false)
		}
	}, [
		deleteGroupMessage,
		deleteMessage,
		exitSelectMode,
		isBatchDeleting,
		selectedGroup,
		selectedKey,
		selectedMessages,
		t,
	])

	const handleExecuteForward = useCallback(
		async ({
			mode,
			targets,
			note,
		}: {
			mode: ForwardMode
			targets: ForwardTarget[]
			note: string
		}) => {
			if (targets.length === 0 || forwardTargetMessages.length === 0) return

			let sentOperations = 0
			let failedOperations = 0
			let skippedAttachments = 0

			const sendTextToTarget = async (target: ForwardTarget, text: string) => {
				const trimmed = text.trim()
				if (!trimmed) return
				try {
					if (target.kind === 'group') {
						const record = await sendGroupMessage(target.groupId, trimmed)
						if (record.status === 'failed') {
							failedOperations += 1
						} else {
							sentOperations += 1
						}
					} else {
						const record = await sendMessage(target.endpointId, trimmed)
						if (record.status === 'failed') {
							failedOperations += 1
						} else {
							sentOperations += 1
						}
					}
				} catch {
					failedOperations += 1
				}
			}

			if (mode === 'merged' && forwardTargetMessages.length > 1) {
				const header = t('common:chat.forwardMergedHeader', {
					source: currentConversationTitle,
					count: forwardTargetMessages.length,
				})
				const chunks = buildMergedForwardChunks({
					header,
					entries: buildTranscriptEntries(forwardTargetMessages),
				})
				for (const target of targets) {
					for (const chunk of chunks) {
						await sendTextToTarget(target, chunk)
					}
					if (note) {
						await sendTextToTarget(target, note)
					}
				}
			} else {
				const textMessages = forwardTargetMessages.filter(
					(m) => m.kind !== 'image' && m.kind !== 'file'
				)
				const attachmentMessages = forwardTargetMessages.filter(
					(m) => m.kind === 'image' || m.kind === 'file'
				)

				for (const target of targets) {
					for (const msg of textMessages) {
						await sendTextToTarget(target, msg.text)
					}
				}

				if (attachmentMessages.length > 0) {
					const rawPaths = Array.from(
						new Set(
							attachmentMessages.flatMap((m) => m.attachment?.paths ?? [])
						)
					)
					const existingPaths: string[] = []
					for (const path of rawPaths) {
						try {
							const resolved = await resolveChatAttachmentTarget([path])
							if (resolved) existingPaths.push(path)
						} catch {
							// Skip missing/unreadable local path
						}
					}

					const onlineTargets = targets.filter((target) =>
						target.kind === 'direct'
							? target.online
							: target.onlineMemberIds.length > 0
					)
					const offlineTargetsCount = targets.length - onlineTargets.length
					const transferBusy = isSharing || isTransporting || isSendingFiles

					if (
						existingPaths.length === 0 ||
						transferBusy ||
						onlineTargets.length === 0
					) {
						skippedAttachments += attachmentMessages.length * targets.length
					} else {
						if (offlineTargetsCount > 0) {
							skippedAttachments +=
								attachmentMessages.length * offlineTargetsCount
						}
						setIsSendingFiles(true)
						let anyInviteDelivered = false
						try {
							if (isCompleted || useSenderStore.getState().ticket) {
								await resetForNewTransfer()
							}
							clearSelectedPath()
							await handleFilesSelect(existingPaths)

							const totalOnlineEndpoints = onlineTargets.reduce(
								(acc, target) =>
									acc +
									(target.kind === 'direct'
										? 1
										: target.onlineMemberIds.length),
								0
							)
							const allowMultiple =
								totalOnlineEndpoints > 1 || onlineTargets.length > 1

							for (const target of onlineTargets) {
								if (target.kind === 'group') {
									let recordedId: string | null = null
									try {
										const created = await recordGroupAttachmentMessage(
											target.groupId,
											existingPaths,
											null
										)
										recordedId = created.id
										const chatAttachment: ChatInviteAttachment | undefined =
											created.attachment
												? {
														messageId: created.id,
														kind: created.kind === 'image' ? 'image' : 'file',
														name: created.attachment.name,
														itemCount: created.attachment.itemCount,
														totalBytes: created.attachment.totalBytes,
														thumbnailDataUrl:
															created.attachment.thumbnailDataUrl ?? null,
														groupId: target.groupId,
														groupName: target.name,
													}
												: undefined
										const outcomes = await sendToPairedGroup(
											target.onlineMemberIds,
											{
												chatAttachment,
												suppressToast: true,
											}
										)
										await Promise.all(
											target.onlineMemberIds.map((memberId) =>
												updateGroupMemberStatus(
													target.groupId,
													created.id,
													memberId,
													outcomes[memberId] ? 'delivered' : 'failed',
													outcomes[memberId]
														? null
														: t('common:chat.fileSendFailedDesc')
												)
											)
										)
										if (Object.values(outcomes).some(Boolean)) {
											anyInviteDelivered = true
											sentOperations += 1
										} else {
											failedOperations += 1
										}
									} catch (error) {
										failedOperations += 1
										if (recordedId) {
											const errMsg =
												error instanceof Error
													? error.message
													: t('common:chat.fileSendFailedDesc')
											await Promise.all(
												target.onlineMemberIds.map((memberId) =>
													updateGroupMemberStatus(
														target.groupId,
														recordedId!,
														memberId,
														'failed',
														errMsg
													).catch(() => {})
												)
											)
										}
									}
								} else {
									let recordedId: string | null = null
									try {
										const created = await recordAttachmentMessage(
											target.endpointId,
											existingPaths,
											'sending',
											null
										)
										recordedId = created.id
										const chatAttachment: ChatInviteAttachment | undefined =
											created.attachment
												? {
														messageId: created.id,
														kind: created.kind === 'image' ? 'image' : 'file',
														name: created.attachment.name,
														itemCount: created.attachment.itemCount,
														totalBytes: created.attachment.totalBytes,
														thumbnailDataUrl:
															created.attachment.thumbnailDataUrl ?? null,
													}
												: undefined
										const ok = await sendToPairedDevice(target.endpointId, {
											chatAttachment,
											allowMultipleRecipients: allowMultiple,
											suppressToast: true,
											suppressErrorToast: true,
										})
										await updateMessageStatus(
											target.endpointId,
											created.id,
											ok ? 'delivered' : 'failed',
											ok ? null : t('common:chat.fileSendFailedDesc'),
											'send'
										)
										if (ok) {
											anyInviteDelivered = true
											sentOperations += 1
										} else {
											failedOperations += 1
										}
									} catch (error) {
										failedOperations += 1
										if (recordedId) {
											await updateMessageStatus(
												target.endpointId,
												recordedId,
												'failed',
												error instanceof Error
													? error.message
													: t('common:chat.fileSendFailedDesc'),
												'send'
											).catch(() => {})
										}
									}
								}
							}
						} finally {
							if (!anyInviteDelivered) {
								await stopSharing().catch(() => {})
								await resetForNewTransfer().catch(() => {})
								clearSelectedPath()
							}
							setIsSendingFiles(false)
						}
					}
				}

				if (note) {
					for (const target of targets) {
						await sendTextToTarget(target, note)
					}
				}
			}

			exitSelectMode()

			if (
				sentOperations > 0 &&
				failedOperations === 0 &&
				skippedAttachments === 0
			) {
				toastManager.add({
					title: t('common:chat.forwardSuccessTitle'),
					description: t('common:chat.forwardSuccessDesc', {
						targets: targets.length,
					}),
					type: 'success',
				})
			} else if (sentOperations > 0) {
				toastManager.add({
					title: t('common:chat.forwardPartialTitle'),
					description:
						skippedAttachments > 0
							? t('common:chat.forwardPartialSkippedDesc', {
									targets: targets.length,
								})
							: t('common:chat.forwardPartialFailedDesc'),
					type: 'warning',
				})
			} else {
				toastManager.add({
					title: t('common:chat.forwardFailedTitle'),
					description:
						skippedAttachments > 0
							? t('common:chat.forwardAttachmentsUnavailableDesc')
							: t('common:chat.sendFailedDesc'),
					type: 'error',
				})
			}
		},
		[
			buildTranscriptEntries,
			clearSelectedPath,
			currentConversationTitle,
			exitSelectMode,
			forwardTargetMessages,
			handleFilesSelect,
			isCompleted,
			isSendingFiles,
			isSharing,
			isTransporting,
			recordAttachmentMessage,
			recordGroupAttachmentMessage,
			resetForNewTransfer,
			sendGroupMessage,
			sendMessage,
			sendToPairedDevice,
			sendToPairedGroup,
			stopSharing,
			t,
			updateGroupMemberStatus,
			updateMessageStatus,
		]
	)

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

	const appendPendingImagePaths = useCallback(
		async (targetKey: string, rawPaths: string[]) => {
			if (!targetKey || rawPaths.length === 0) return

			const supported = rawPaths.filter(isSupportedChatImagePath)
			if (supported.length < rawPaths.length) {
				toastManager.add({
					title: t('common:chat.photos.unsupportedSkippedTitle'),
					description: t('common:chat.photos.unsupportedSkippedDesc'),
					type: 'warning',
				})
			}
			if (supported.length === 0) return

			const existing = pendingImagesByConversationRef.current[targetKey] ?? []
			const existingPaths = existing.flatMap((item) => [
				item.originalPath,
				item.path,
			])
			const uniqueIncoming = dedupeImagePaths(existingPaths, supported)
			if (uniqueIncoming.length === 0) return

			const { accepted, droppedCount } = clampImageBatch(
				existing,
				uniqueIncoming,
				MAX_CHAT_IMAGES_PER_BATCH
			)
			if (droppedCount > 0) {
				toastManager.add({
					title: t('common:chat.photos.limitReachedTitle'),
					description: t('common:chat.photos.limitReachedDesc', {
						dropped: droppedCount,
					}),
					type: 'warning',
				})
			}
			if (accepted.length === 0) return

			setIsPreparingImages(true)
			try {
				const inspected = await inspectPendingChatImages(accepted)
				const now = Date.now()
				const nextItems: PendingChatImageItem[] =
					inspected.length > 0
						? inspected.map((info, idx) => ({
								id: `${now}-${idx}-${info.path}`,
								path: info.path,
								originalPath: info.originalPath,
								name: info.name,
								sizeBytes: info.sizeBytes,
								convertedFromHeic: info.convertedFromHeic,
								thumbnailDataUrl: info.thumbnailDataUrl,
							}))
						: accepted.map((rawPath, idx) => {
								const segments = rawPath.split(/[/\\]/)
								const name = segments[segments.length - 1] || rawPath
								return {
									id: `${now}-${idx}-${rawPath}`,
									path: rawPath,
									originalPath: rawPath,
									name,
									sizeBytes: 0,
									convertedFromHeic: false,
									thumbnailDataUrl: null,
								}
							})

				setPendingImagesByConversation((prev) => {
					const current = prev[targetKey] ?? []
					const currentKeys = current.flatMap((item) => [
						item.originalPath,
						item.path,
					])
					const deduped = nextItems.filter(
						(item) =>
							!currentKeys.includes(item.originalPath) &&
							!currentKeys.includes(item.path)
					)
					if (deduped.length === 0) return prev
					const merged = [
						...current,
						...deduped.slice(
							0,
							Math.max(0, MAX_CHAT_IMAGES_PER_BATCH - current.length)
						),
					]
					return { ...prev, [targetKey]: merged }
				})
			} catch (error) {
				toastManager.add({
					title: t('common:chat.photos.prepareFailedTitle'),
					description:
						error instanceof Error
							? error.message
							: t('common:chat.photos.prepareFailedDesc'),
					type: 'error',
				})
			} finally {
				setIsPreparingImages(false)
			}
		},
		[t]
	)

	const openImagePickerForConversation = useCallback(
		async (targetKey: string, remainingSlots: number) => {
			if (!targetKey || remainingSlots <= 0 || isPickingImages) return
			setIsPickingImages(true)
			try {
				if (!IS_MOBILE) {
					const selected = await openDialog({
						multiple: remainingSlots > 1,
						directory: false,
						filters: [
							{
								name: 'Images',
								extensions: [...CHAT_IMAGE_EXTENSIONS],
							},
						],
					})
					if (!selected) return
					const paths = Array.isArray(selected) ? selected : [selected]
					await appendPendingImagePaths(targetKey, paths)
					return
				}

				const handler = await selectSendImages(
					remainingSlots,
					(path, totalBytes) => {
						const fileName =
							path.split(/[/\\]/).filter(Boolean).pop() ?? 'photo'
						setImageCopyProgress({
							fileName,
							progress: 0,
							totalBytes: totalBytes.toString(),
						})
					},
					(event) => {
						setImageCopyProgress((prev) => ({
							fileName: prev?.fileName ?? 'photo',
							progress: event.progress >= 0 ? event.progress : 0,
							totalBytes: event.totalBytes || prev?.totalBytes || '0',
						}))
					},
					(paths) => {
						imageCopyCancelRef.current = null
						setImageCopyProgress(null)
						void appendPendingImagePaths(targetKey, paths)
					},
					(message) => {
						imageCopyCancelRef.current = null
						setImageCopyProgress(null)
						toastManager.add({
							title: t('common:chat.photos.pickerErrorTitle'),
							description: message || t('common:chat.photos.pickerErrorDesc'),
							type: 'error',
						})
					}
				)
				if (handler) {
					imageCopyCancelRef.current = async () => {
						try {
							await handler.cancelJob()
						} finally {
							imageCopyCancelRef.current = null
							setImageCopyProgress(null)
						}
					}
				}
			} catch (error) {
				imageCopyCancelRef.current = null
				setImageCopyProgress(null)
				toastManager.add({
					title: t('common:chat.photos.pickerErrorTitle'),
					description:
						error instanceof Error
							? error.message
							: t('common:chat.photos.pickerErrorDesc'),
					type: 'error',
				})
			} finally {
				setIsPickingImages(false)
			}
		},
		[appendPendingImagePaths, isPickingImages, t]
	)

	const handleCancelImageCopy = useCallback(async () => {
		const cancel = imageCopyCancelRef.current
		if (cancel) {
			await cancel()
		} else {
			setImageCopyProgress(null)
		}
	}, [])

	const handlePhotoButtonClick = useCallback(async () => {
		if (!draftKey) return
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
		const currentCount = (
			pendingImagesByConversationRef.current[draftKey] ?? []
		).length
		const remainingSlots = MAX_CHAT_IMAGES_PER_BATCH - currentCount
		if (remainingSlots <= 0) {
			toastManager.add({
				title: t('common:chat.photos.limitReachedTitle'),
				description: t('common:chat.photos.limitFullDesc'),
				type: 'warning',
			})
			return
		}

		if (!IS_MOBILE) {
			await openImagePickerForConversation(draftKey, remainingSlots)
			return
		}

		try {
			const perm = await checkPhotoPermission()
			setPhotoPermissionStatus(perm.status)
			if (perm.status === 'granted' || perm.status === 'limited') {
				await openImagePickerForConversation(draftKey, remainingSlots)
			} else if (shouldShowPhotoRationale(perm.status)) {
				setPhotoPermissionDialogMode('rationale')
			} else if (perm.status === 'denied') {
				setPhotoPermissionDialogMode('denied')
			} else if (perm.status === 'permanently_denied') {
				setPhotoPermissionDialogMode('permanently_denied')
			} else {
				await browseFile()
			}
		} catch {
			await browseFile()
		}
	}, [
		browseFile,
		canSendFiles,
		draftKey,
		openImagePickerForConversation,
		selectedGroup,
		t,
	])

	const handleRequestPhotoPermission = useCallback(async () => {
		if (!draftKey) return
		const currentCount = (
			pendingImagesByConversationRef.current[draftKey] ?? []
		).length
		const remainingSlots = Math.max(1, MAX_CHAT_IMAGES_PER_BATCH - currentCount)
		try {
			const perm = await requestPhotoPermission()
			setPhotoPermissionStatus(perm.status)
			if (perm.status === 'granted' || perm.status === 'limited') {
				await openImagePickerForConversation(draftKey, remainingSlots)
			} else if (perm.status === 'permanently_denied') {
				setPhotoPermissionDialogMode('permanently_denied')
			} else if (perm.status === 'denied') {
				setPhotoPermissionDialogMode('denied')
			} else {
				await browseFile()
			}
		} catch {
			await browseFile()
		}
	}, [browseFile, draftKey, openImagePickerForConversation])

	const handleManageLimitedPhotos = useCallback(async () => {
		try {
			const perm = await manageLimitedPhotos()
			setPhotoPermissionStatus(perm.status)
			if (
				draftKey &&
				(perm.status === 'granted' || perm.status === 'limited')
			) {
				const remainingSlots = Math.max(
					0,
					MAX_CHAT_IMAGES_PER_BATCH -
						(pendingImagesByConversationRef.current[draftKey] ?? []).length
				)
				if (remainingSlots > 0) {
					await openImagePickerForConversation(draftKey, remainingSlots)
				}
			}
		} catch (error) {
			toastManager.add({
				title: t('common:chat.photos.pickerErrorTitle'),
				description:
					error instanceof Error
						? error.message
						: t('common:chat.photos.pickerErrorDesc'),
				type: 'error',
			})
		}
	}, [draftKey, openImagePickerForConversation, t])

	const handleOpenAppSettings = useCallback(async () => {
		try {
			await openAppSettings()
		} catch {
			// Best-effort system navigation.
		}
	}, [])

	const waitForCurrentShareToSettle = useCallback((timeoutMs: number) => {
		return new Promise<void>((resolve) => {
			if (cancelImageBatchRef.current) {
				resolve()
				return
			}
			let settled = false
			let unsub: (() => void) | null = null
			const finish = () => {
				if (settled) return
				settled = true
				window.clearTimeout(timer)
				unsub?.()
				cancelBatchWaiterRef.current = null
				resolve()
			}
			cancelBatchWaiterRef.current = finish
			const timer = window.setTimeout(finish, timeoutMs)
			unsub = useSenderStore.subscribe((state) => {
				if (
					cancelImageBatchRef.current ||
					state.viewState === 'SUCCESS' ||
					state.viewState === 'IDLE' ||
					!state.ticket
				) {
					finish()
				}
			})
			const initial = useSenderStore.getState()
			if (
				cancelImageBatchRef.current ||
				initial.viewState === 'SUCCESS' ||
				initial.viewState === 'IDLE' ||
				!initial.ticket
			) {
				finish()
			}
		})
	}, [])

	const handleCancelImageBatch = useCallback(() => {
		cancelImageBatchRef.current = true
		cancelBatchWaiterRef.current?.()
	}, [])

	const handleRemovePendingImage = useCallback(
		(id: string) => {
			if (!draftKey) return
			setPendingImagesByConversation((prev) => {
				const current = prev[draftKey] ?? []
				return { ...prev, [draftKey]: current.filter((item) => item.id !== id) }
			})
		},
		[draftKey]
	)

	const handleClearPendingImages = useCallback(() => {
		if (!draftKey) return
		setPendingImagesByConversation((prev) => ({ ...prev, [draftKey]: [] }))
	}, [draftKey])

	const handleSendPendingImages = useCallback(async () => {
		if (!draftKey || activePendingImages.length === 0) return
		const targetKey = draftKey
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

		if (
			isSharing ||
			isTransporting ||
			isSendingFiles ||
			imageBatchProgress !== null
		) {
			toastManager.add({
				title: t('common:chat.fileTransferBusyTitle'),
				description: t('common:chat.fileTransferBusyDesc'),
				type: 'warning',
			})
			return
		}

		const itemsToSend = [...activePendingImages]
		const onlineMemberIds = targetGroup
			? groupOnlinePeerMembers.map((m) => m.endpointId.toLowerCase())
			: []

		cancelImageBatchRef.current = false
		setIsSendingFiles(true)
		setImageBatchProgress({ current: 1, total: itemsToSend.length })

		let sentCount = 0
		const failedItems: PendingChatImageItem[] = []
		const unsentItems: PendingChatImageItem[] = []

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
			for (let idx = 0; idx < itemsToSend.length; idx += 1) {
				if (cancelImageBatchRef.current) {
					unsentItems.push(...itemsToSend.slice(idx))
					break
				}
				const item = itemsToSend[idx]
				setImageBatchProgress({ current: idx + 1, total: itemsToSend.length })

				let recordedId: string | null = null
				let inviteDelivered = false
				try {
					let attachmentMeta: ChatMessageRecord['attachment'] | null = null
					let attachmentKind: ChatMessageRecord['kind'] = 'image'

					if (targetGroup) {
						const created = await recordGroupAttachmentMessage(
							targetGroup.id,
							[item.path],
							null
						)
						recordedId = created.id
						attachmentMeta = created.attachment ?? null
						attachmentKind = created.kind ?? 'image'
					} else if (targetDevice) {
						const created = await recordAttachmentMessage(
							targetDevice.endpoint_id,
							[item.path],
							'sending',
							null
						)
						recordedId = created.id
						attachmentMeta = created.attachment ?? null
						attachmentKind = created.kind ?? 'image'
					}

					if (
						useSenderStore.getState().viewState === 'SUCCESS' ||
						useSenderStore.getState().ticket
					) {
						await resetForNewTransfer()
					}
					clearSelectedPath()
					await handleFilesSelect([item.path], 'file')

					const chatAttachment: ChatInviteAttachment | undefined =
						attachmentMeta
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
						const outcomes = await sendToPairedGroup(onlineMemberIds, {
							chatAttachment,
							suppressToast: true,
						})
						if (recordedId) {
							await Promise.all(
								onlineMemberIds.map((memberId) =>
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
						if (Object.values(outcomes).some(Boolean)) {
							inviteDelivered = true
							sentCount += 1
						} else {
							failedItems.push(item)
							await cleanupAbandonedShare()
						}
					} else if (targetDevice) {
						const ok = await sendToPairedDevice(targetDevice.endpoint_id, {
							chatAttachment,
							suppressToast: true,
							suppressErrorToast: true,
						})
						if (ok) {
							inviteDelivered = true
							sentCount += 1
							if (recordedId) {
								await updateMessageStatus(
									targetDevice.endpoint_id,
									recordedId,
									'delivered',
									null,
									'send'
								)
							}
						} else {
							failedItems.push(item)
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

					// Wait for the current single-slot Iroh share to finish before replacing
					// it with the next image in the serial queue.
					if (
						inviteDelivered &&
						idx < itemsToSend.length - 1 &&
						!cancelImageBatchRef.current
					) {
						const waitMs =
							targetGroup && onlineMemberIds.length > 1 ? 10_000 : 60_000
						await waitForCurrentShareToSettle(waitMs)
					}
				} catch (error) {
					failedItems.push(item)
					const errMsg =
						error instanceof Error
							? error.message
							: t('common:chat.fileSendFailedDesc')
					if (recordedId) {
						if (targetGroup && onlineMemberIds.length > 0) {
							await Promise.all(
								onlineMemberIds.map((memberId) =>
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
				}
			}

			const remaining = [...failedItems, ...unsentItems]
			setPendingImagesByConversation((prev) => ({
				...prev,
				[targetKey]: remaining,
			}))

			if (cancelImageBatchRef.current) {
				toastManager.add({
					title: t('common:chat.photos.batchCancelledTitle'),
					description: t('common:chat.photos.batchCancelledDesc', {
						sent: sentCount,
						total: itemsToSend.length,
					}),
					type: 'warning',
				})
			} else if (failedItems.length > 0) {
				toastManager.add({
					title: t('common:chat.photos.batchPartialTitle'),
					description: t('common:chat.photos.batchPartialDesc', {
						sent: sentCount,
						total: itemsToSend.length,
						failed: failedItems.length,
					}),
					type: 'warning',
				})
			} else {
				toastManager.add({
					title: t('common:chat.photos.batchSentTitle'),
					description: t('common:chat.photos.batchSentDesc', {
						sent: sentCount,
						total: itemsToSend.length,
					}),
					type: 'success',
				})
			}
		} finally {
			cancelImageBatchRef.current = false
			cancelBatchWaiterRef.current = null
			setImageBatchProgress(null)
			setIsSendingFiles(false)
		}
	}, [
		activePendingImages,
		clearSelectedPath,
		draftKey,
		groupOnlinePeerMembers,
		handleFilesSelect,
		imageBatchProgress,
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
		waitForCurrentShareToSettle,
	])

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
	const isMobileDetailFullScreen = IS_MOBILE && showDetailPane

	return (
		<div
			className={cn(
				'mx-auto flex h-full w-full max-w-6xl flex-1 min-h-0 flex-col',
				isMobileDetailFullScreen
					? 'pt-[var(--safe-area-top)] pb-0 pl-[var(--safe-area-left)] pr-[var(--safe-area-right)]'
					: 'pb-3 pt-[calc(0.75rem+var(--safe-area-top))] pl-[calc(0.75rem+var(--safe-area-left))] pr-[calc(0.75rem+var(--safe-area-right))] sm:pb-4 sm:pt-[calc(1rem+var(--safe-area-top))] sm:pl-[calc(1.25rem+var(--safe-area-left))] sm:pr-[calc(1.25rem+var(--safe-area-right))]'
			)}
		>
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
				<div
					className={cn(
						'grid flex-1 min-h-0 min-w-0 overflow-hidden bg-card md:grid-cols-[276px_minmax(0,1fr)]',
						isMobileDetailFullScreen
							? 'rounded-none border-0'
							: 'rounded-[20px] border border-border/75 apple-card'
					)}
				>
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
										const isMuted = isChatConversationMuted(
											mutedChatConversations,
											'group',
											group.id
										)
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
										const lastSenderDevice = lastMsg
											? deviceById.get(lastMsg.senderEndpointId.toLowerCase())
											: undefined
										const lastSenderName = lastMsg
											? lastSenderDevice
												? effectiveDisplayName(lastSenderDevice)
												: lastMsg.senderName
											: null
										const groupAvatarMembers = buildGroupAvatarMembers(group)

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
													<GroupAvatar members={groupAvatarMembers} size="md" />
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
															{isMuted ? (
																<BellOff
																	className="h-3 w-3 shrink-0 text-muted-foreground/75"
																	aria-label={t('common:chat.dndActiveBadge')}
																/>
															) : null}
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
															<span
																className={cn(
																	'shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-semibold leading-none tabular-nums',
																	isMuted
																		? 'bg-muted-foreground/25 text-muted-foreground'
																		: 'bg-[#ff3b30] dark:bg-[#ff453a] text-white'
																)}
															>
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
										const isMuted = isChatConversationMuted(
											mutedChatConversations,
											'direct',
											key
										)
										const displayName = effectiveDisplayName(device)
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
												<DeviceAvatar
													endpointId={device.endpoint_id}
													displayName={displayName}
													size="md"
													online={device.online}
													className="mt-0.5 shrink-0"
												/>

												<div className="min-w-0 flex-1">
													<div className="flex items-center justify-between gap-1.5">
														<div className="flex min-w-0 items-center gap-1.5">
															<span className="truncate text-[13.5px] font-medium">
																{displayName}
															</span>
															{isMuted ? (
																<BellOff
																	className="h-3 w-3 shrink-0 text-muted-foreground/75"
																	aria-label={t('common:chat.dndActiveBadge')}
																/>
															) : null}
														</div>
														{unread > 0 ? (
															<span
																className={cn(
																	'shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-semibold leading-none tabular-nums',
																	isMuted
																		? 'bg-muted-foreground/25 text-muted-foreground'
																		: 'bg-[#ff3b30] dark:bg-[#ff453a] text-white'
																)}
															>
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
							'relative flex min-h-0 min-w-0 overflow-x-hidden flex-col bg-background/35 dark:bg-background/55',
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
											: selectedDevice
												? effectiveDisplayName(selectedDevice)
												: '',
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
								<div className="flex items-center justify-between gap-2 sm:gap-3 border-b border-border/70 bg-card/75 backdrop-blur-xl px-2.5 py-2.5 sm:px-4 sm:py-3">
									<div className="flex min-w-0 flex-1 items-center gap-2 sm:gap-2.5">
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
											<>
												<GroupAvatar
													members={buildGroupAvatarMembers(selectedGroup)}
													groupName={selectedGroup.name}
													size="md"
													className="shrink-0"
												/>
												<div className="min-w-0 flex-1">
													<div className="flex min-w-0 items-center gap-1.5 sm:gap-2">
														<h2 className="min-w-0 truncate text-sm font-semibold">
															{selectedGroup.name}
														</h2>
														{selectedGroup.left ? (
															<Badge
																variant="secondary"
																className="shrink-0 px-1.5 text-[10.5px] sm:text-[11px]"
															>
																{t('common:chat.groupLeftBadge')}
															</Badge>
														) : (
															<Badge
																variant={
																	groupOnlinePeerMembers.length > 0
																		? 'default'
																		: 'secondary'
																}
																className="shrink-0 px-1.5 text-[10.5px] sm:text-[11px]"
															>
																{t('common:chat.groupOnlineMembers', {
																	online: groupOnlinePeerMembers.length,
																	total: selectedGroup.members.length,
																})}
															</Badge>
														)}
														{isCurrentConversationMuted ? (
															<Badge
																variant="secondary"
																className="hidden sm:inline-flex shrink-0 items-center gap-1 text-[10.5px] text-muted-foreground"
															>
																<BellOff className="h-2.5 w-2.5" />
																{t('common:chat.dndActiveBadge')}
															</Badge>
														) : null}
													</div>
													<p className="text-xs text-muted-foreground truncate">
														{t('common:chat.groupHint')}
													</p>
												</div>
											</>
										) : selectedDevice ? (
											<>
												<DeviceAvatar
													endpointId={selectedDevice.endpoint_id}
													displayName={effectiveDisplayName(selectedDevice)}
													size="md"
													online={selectedDevice.online}
													className="shrink-0"
												/>
												<div className="min-w-0 flex-1">
													<div className="flex min-w-0 items-center gap-1.5 sm:gap-2">
														<h2 className="min-w-0 truncate text-sm font-semibold">
															{effectiveDisplayName(selectedDevice)}
														</h2>
														<Badge
															variant={
																selectedDevice.online ? 'default' : 'secondary'
															}
															className="shrink-0 px-1.5 text-[10.5px] sm:text-[11px]"
														>
															{selectedDevice.online
																? t('common:chat.online')
																: t('common:chat.offline')}
														</Badge>
														{isCurrentConversationMuted ? (
															<Badge
																variant="secondary"
																className="hidden sm:inline-flex shrink-0 items-center gap-1 text-[10.5px] text-muted-foreground"
															>
																<BellOff className="h-2.5 w-2.5" />
																{t('common:chat.dndActiveBadge')}
															</Badge>
														) : null}
													</div>
													<p className="text-xs text-muted-foreground truncate">
														{hasLocalAlias(selectedDevice)
															? t('common:settings.devices.syncedNameBadge', {
																	name: selectedDevice.display_name,
																})
															: t('common:chat.directHint')}
													</p>
												</div>
											</>
										) : null}
									</div>

									<div className="flex items-center gap-0.5 sm:gap-1 shrink-0">
										{activeMessages.length > 0 ? (
											<Button
												type="button"
												variant={searchOpen ? 'secondary' : 'ghost'}
												size="sm"
												onClick={() =>
													searchOpen ? handleSearchClose() : setSearchOpen(true)
												}
												aria-pressed={searchOpen}
												className={cn(
													'h-8 w-8 px-0 sm:w-auto sm:px-2.5 text-xs',
													searchOpen
														? 'text-primary'
														: 'text-muted-foreground hover:text-foreground'
												)}
												title={t('common:chat.searchButton')}
												aria-label={t('common:chat.searchButton')}
											>
												<Search className="h-3.5 w-3.5 sm:mr-1" />
												<span className="hidden sm:inline">
													{t('common:chat.searchButton')}
												</span>
											</Button>
										) : null}
										<Button
											type="button"
											variant={
												isCurrentConversationMuted ? 'secondary' : 'ghost'
											}
											size="sm"
											onClick={() =>
												handleSetCurrentMuted(!isCurrentConversationMuted)
											}
											aria-pressed={isCurrentConversationMuted}
											className={cn(
												'h-8 w-8 px-0 sm:w-auto sm:px-2.5 text-xs',
												isCurrentConversationMuted
													? 'text-foreground'
													: 'text-muted-foreground hover:text-foreground'
											)}
											title={
												isCurrentConversationMuted
													? t('common:chat.dndDisableTooltip')
													: t('common:chat.dndEnableTooltip')
											}
											aria-label={
												isCurrentConversationMuted
													? t('common:chat.dndDisableTooltip')
													: t('common:chat.dndEnableTooltip')
											}
										>
											{isCurrentConversationMuted ? (
												<BellOff className="h-3.5 w-3.5 sm:mr-1" />
											) : (
												<Bell className="h-3.5 w-3.5 sm:mr-1" />
											)}
											<span className="hidden sm:inline">
												{isCurrentConversationMuted
													? t('common:chat.dndActiveBadge')
													: t('common:chat.dndButton')}
											</span>
										</Button>
										{activeMessages.length > 0 ? (
											<Button
												type="button"
												variant={isSelectMode ? 'secondary' : 'ghost'}
												size="sm"
												onClick={() =>
													isSelectMode ? exitSelectMode() : enterSelectMode()
												}
												aria-pressed={isSelectMode}
												className={cn(
													'h-8 w-8 px-0 sm:w-auto sm:px-2.5 text-xs',
													isSelectMode
														? 'text-primary'
														: 'text-muted-foreground hover:text-foreground'
												)}
												title={
													isSelectMode
														? t('common:chat.exitSelectMode')
														: t('common:chat.enterSelectMode')
												}
												aria-label={
													isSelectMode
														? t('common:chat.exitSelectMode')
														: t('common:chat.enterSelectMode')
												}
											>
												{isSelectMode ? (
													<X className="h-3.5 w-3.5 sm:mr-1" />
												) : (
													<ListChecks className="h-3.5 w-3.5 sm:mr-1" />
												)}
												<span className="hidden sm:inline">
													{isSelectMode
														? t('common:chat.exitSelectMode')
														: t('common:chat.multiSelectButton')}
												</span>
											</Button>
										) : null}
										{selectedGroup ? (
											<Button
												type="button"
												variant="ghost"
												size="sm"
												onClick={() => setManageGroupOpen(true)}
												className="h-8 w-8 px-0 sm:w-auto sm:px-2.5 text-xs text-muted-foreground hover:text-foreground"
												title={t('common:chat.groupManageButton')}
												aria-label={t('common:chat.groupManageButton')}
											>
												<Settings2 className="h-3.5 w-3.5 sm:mr-1" />
												<span className="hidden sm:inline">
													{t('common:chat.groupManageButton')}
												</span>
											</Button>
										) : null}
										{activeMessages.length > 0 ? (
											<Button
												type="button"
												variant="ghost"
												size="sm"
												onClick={() => setConfirmClearOpen(true)}
												className="h-8 w-8 px-0 sm:w-auto sm:px-2.5 text-xs text-muted-foreground hover:text-destructive"
												title={t('common:chat.clearButton')}
												aria-label={t('common:chat.clearButton')}
											>
												<Trash2 className="h-3.5 w-3.5 sm:mr-1" />
												<span className="hidden sm:inline">
													{t('common:chat.clearButton')}
												</span>
											</Button>
										) : null}
									</div>
								</div>

								{/* Message Timeline */}
								<div className="relative flex flex-1 min-h-0 flex-col">
									<ChatSearchBar
										open={searchOpen}
										query={searchQuery}
										matchCount={searchMatches.length}
										activeMatchIndex={activeMatchIndex}
										onQueryChange={(val) => {
											setSearchQuery(val)
											setActiveMatchIndex(0)
										}}
										onPrev={handleSearchPrev}
										onNext={handleSearchNext}
										onClose={handleSearchClose}
									/>
									<div
										ref={scrollContainerRef}
										onScroll={handleTimelineScroll}
										className="flex-1 overflow-y-auto px-3 py-4 sm:px-4"
									>
										{!isConversationLoaded && activeMessages.length === 0 ? (
											<div className="flex h-full items-center justify-center text-xs text-muted-foreground">
												<Loader2 className="h-4 w-4 animate-spin mr-2" />
												{t('common:loading')}
											</div>
										) : activeMessages.length === 0 ? (
											<div className="flex h-full flex-col items-center justify-center text-center px-4 space-y-2.5">
												{selectedGroup ? (
													<GroupAvatar
														members={buildGroupAvatarMembers(selectedGroup)}
														groupName={selectedGroup.name}
														size="lg"
													/>
												) : selectedDevice ? (
													<DeviceAvatar
														endpointId={selectedDevice.endpoint_id}
														displayName={effectiveDisplayName(selectedDevice)}
														size="lg"
														online={selectedDevice.online}
													/>
												) : (
													<MessageSquare className="h-8 w-8 text-muted-foreground/40" />
												)}
												<p className="text-sm font-medium text-foreground">
													{selectedGroup
														? t('common:chat.groupEmptyTitle', {
																name: selectedGroup.name,
															})
														: t('common:chat.emptyTitle', {
																name: selectedDevice
																	? effectiveDisplayName(selectedDevice)
																	: '',
															})}
												</p>
												<p className="max-w-sm text-xs text-muted-foreground">
													{selectedGroup
														? t('common:chat.groupEmptyDesc')
														: t('common:chat.emptyDesc')}
												</p>
											</div>
										) : (
											<>
												{hasMoreActive ? (
													<div className="mb-3 flex justify-center">
														<Button
															type="button"
															variant="outline"
															size="sm"
															disabled={isLoadingMoreActive}
															onClick={() => void handleLoadMore()}
															className="h-7 rounded-full px-3 text-xs text-muted-foreground hover:text-foreground"
														>
															{isLoadingMoreActive ? (
																<>
																	<Loader2 className="h-3 w-3 mr-1.5 animate-spin" />
																	{t('common:chat.loadingEarlier')}
																</>
															) : (
																t('common:chat.loadEarlier')
															)}
														</Button>
													</div>
												) : null}
												{dateGroups.map((dateGroup) => {
													const dateLabel =
														dateGroup.kind === 'today'
															? t('common:chat.dateToday')
															: dateGroup.kind === 'yesterday'
																? t('common:chat.dateYesterday')
																: dateFormatter.format(
																		new Date(dateGroup.timestampMs)
																	)
													return (
														<div
															key={dateGroup.dateKey}
															className="mb-3 last:mb-0"
														>
															<div className="sticky top-1 z-10 mb-2 flex justify-center pointer-events-none">
																<span className="rounded-full border border-border/60 bg-card/85 px-2.5 py-0.5 text-[11px] font-medium text-muted-foreground shadow-2xs backdrop-blur-md">
																	{dateLabel}
																</span>
															</div>
															{dateGroup.messages.map((msg, msgIndex) => {
																const isOutgoing = msg.direction === 'send'
																const isCopied = copiedId === msg.id
																const isGroupMsg = 'deliveries' in msg
																const isAttachment =
																	msg.kind === 'image' || msg.kind === 'file'
																const senderEndpointId = isOutgoing
																	? selfEndpointId
																	: isGroupMsg
																		? normalizeEndpointId(msg.senderEndpointId)
																		: normalizeEndpointId(
																				selectedDevice?.endpoint_id
																			)
																const senderDevice = !isOutgoing
																	? isGroupMsg
																		? deviceById.get(senderEndpointId)
																		: selectedDevice
																	: null
																const senderDisplayName = isOutgoing
																	? selfDisplayName
																	: isGroupMsg
																		? senderDevice
																			? effectiveDisplayName(senderDevice)
																			: (groupMemberById.get(
																					senderEndpointId
																				) ??
																				(msg.senderName ||
																					msg.senderEndpointId.slice(0, 8)))
																		: senderDevice
																			? effectiveDisplayName(senderDevice)
																			: ''
																const prevMsg =
																	msgIndex > 0
																		? dateGroup.messages[msgIndex - 1]
																		: null
																const prevSenderKey = prevMsg
																	? prevMsg.direction === 'send'
																		? selfEndpointId || '__self__'
																		: 'deliveries' in prevMsg
																			? normalizeEndpointId(
																					prevMsg.senderEndpointId
																				)
																			: normalizeEndpointId(
																					selectedDevice?.endpoint_id
																				) || '__peer__'
																	: ''
																const currSenderKey = isOutgoing
																	? selfEndpointId || '__self__'
																	: senderEndpointId || '__peer__'
																const isGrouped = prevMsg
																	? shouldGroupConsecutiveChatMessage(
																			{
																				senderKey: prevSenderKey,
																				direction: prevMsg.direction,
																				createdAtMs: prevMsg.createdAt,
																			},
																			{
																				senderKey: currSenderKey,
																				direction: msg.direction,
																				createdAtMs: msg.createdAt,
																			}
																		)
																	: false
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
																const selectionKey =
																	chatMessageSelectionKey(msg)
																const isMsgSelected =
																	selectedMessageKeySet.has(selectionKey)
																const isActiveSearchMatch =
																	searchOpen &&
																	activeSearchMatchKey === selectionKey

																return (
																	<div
																		key={selectionKey}
																		data-msg-key={selectionKey}
																		onClick={
																			isSelectMode
																				? () => toggleMessageSelection(msg)
																				: undefined
																		}
																		className={cn(
																			'flex items-start gap-2.5 rounded-2xl transition-colors',
																			isGrouped ? 'mt-1' : 'mt-3.5 first:mt-0',
																			isActiveSearchMatch
																				? 'ring-2 ring-amber-400/80 ring-offset-2 ring-offset-background'
																				: '',
																			isSelectMode
																				? cn(
																						'cursor-pointer px-2 py-1.5 -mx-2',
																						isMsgSelected
																							? 'bg-primary/[0.08] dark:bg-primary/[0.15]'
																							: 'hover:bg-foreground/[0.03] dark:hover:bg-white/[0.04]'
																					)
																				: ''
																		)}
																	>
																		{isSelectMode ? (
																			<button
																				type="button"
																				aria-pressed={isMsgSelected}
																				aria-label={t(
																					'common:chat.multiSelectButton'
																				)}
																				onClick={(e) => {
																					e.stopPropagation()
																					toggleMessageSelection(msg)
																				}}
																				className={cn(
																					'mt-2 flex h-5 w-5 shrink-0 items-center justify-center rounded-full border transition-all cursor-pointer',
																					isMsgSelected
																						? 'border-primary bg-primary text-primary-foreground shadow-2xs'
																						: 'border-muted-foreground/45 bg-background/80'
																				)}
																			>
																				{isMsgSelected ? (
																					<Check className="h-3 w-3 stroke-[2.5]" />
																				) : null}
																			</button>
																		) : null}
																		<div
																			className={cn(
																				'flex min-w-0 flex-1 items-start gap-2.5',
																				isOutgoing
																					? 'flex-row-reverse'
																					: 'flex-row',
																				isSelectMode
																					? 'pointer-events-none select-none'
																					: ''
																			)}
																		>
																			{isGrouped ? (
																				<div
																					className="w-8 shrink-0"
																					aria-hidden="true"
																				/>
																			) : isOutgoing ? (
																				<DeviceAvatar
																					endpointId={selfEndpointId}
																					displayName={selfDisplayName}
																					size="sm"
																					editable={!isSelectMode}
																					onClick={
																						isSelectMode
																							? undefined
																							: () => setAvatarDialogOpen(true)
																					}
																					ariaLabel={t(
																						'common:settings.devices.avatarChange'
																					)}
																					title={t(
																						'common:settings.devices.avatarChange'
																					)}
																					className="mt-0.5 shrink-0"
																				/>
																			) : (
																				<Popover>
																					<PopoverTrigger
																						type="button"
																						disabled={isSelectMode}
																						aria-label={senderDisplayName}
																						className="mt-0.5 shrink-0 rounded-full cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
																					>
																						<DeviceAvatar
																							endpointId={senderEndpointId}
																							displayName={senderDisplayName}
																							size="sm"
																							online={senderDevice?.online}
																							onlineDotOnlyWhenOnline
																						/>
																					</PopoverTrigger>
																					<PopoverContent
																						align="start"
																						side="right"
																						className="w-64 p-3.5"
																					>
																						<div className="flex items-center gap-3">
																							<DeviceAvatar
																								endpointId={senderEndpointId}
																								displayName={senderDisplayName}
																								size="lg"
																								online={senderDevice?.online}
																							/>
																							<div className="min-w-0 flex-1 space-y-0.5">
																								<p className="truncate text-sm font-semibold text-foreground">
																									{senderDisplayName}
																								</p>
																								{senderDevice &&
																								hasLocalAlias(senderDevice) ? (
																									<p className="truncate text-[11px] text-muted-foreground">
																										{t(
																											'common:settings.devices.syncedNameBadge',
																											{
																												name: senderDevice.display_name,
																											}
																										)}
																									</p>
																								) : null}
																								{senderDevice ? (
																									<p className="truncate text-[11px] text-muted-foreground">
																										{deviceSubtitle(
																											senderDevice
																										)}
																									</p>
																								) : null}
																								{senderDevice ? (
																									<div className="pt-1">
																										<Badge
																											variant={
																												senderDevice.online
																													? 'default'
																													: 'secondary'
																											}
																											size="sm"
																										>
																											{senderDevice.online
																												? t(
																														'common:chat.online'
																													)
																												: t(
																														'common:chat.offline'
																													)}
																										</Badge>
																									</div>
																								) : null}
																							</div>
																						</div>
																					</PopoverContent>
																				</Popover>
																			)}

																			<div
																				className={cn(
																					'flex min-w-0 flex-1 flex-col gap-1',
																					isOutgoing
																						? 'items-end'
																						: 'items-start'
																				)}
																			>
																				{!isGrouped && senderDisplayName ? (
																					<span
																						className={cn(
																							'max-w-[75%] truncate px-1 text-[11px] font-medium text-muted-foreground',
																							isOutgoing
																								? 'text-right'
																								: 'text-left'
																						)}
																					>
																						{senderDisplayName}
																					</span>
																				) : null}

																				<div
																					className={cn(
																						'group relative max-w-[85%] sm:max-w-[75%] rounded-[20px] px-3.5 py-2.5 border',
																						isOutgoing
																							? cn(
																									'bg-primary text-primary-foreground border-transparent shadow-[0_1px_3px_var(--glass-primary-shadow)]',
																									isGrouped
																										? 'rounded-tr-[10px] rounded-br-[6px]'
																										: 'rounded-br-[6px]'
																								)
																							: cn(
																									'bg-foreground/[0.06] dark:bg-white/[0.1] text-foreground border-transparent',
																									isGrouped
																										? 'rounded-tl-[10px] rounded-bl-[6px]'
																										: 'rounded-bl-[6px]'
																								)
																					)}
																				>
																					{msg.kind === 'image' &&
																					msg.attachment ? (
																						<div className="space-y-1.5">
																							{msg.attachment
																								.thumbnailDataUrl ? (
																								<button
																									type="button"
																									onClick={() =>
																										setPreviewImage({
																											src:
																												msg.attachment
																													?.thumbnailDataUrl ??
																												'',
																											title:
																												msg.attachment?.name ??
																												'',
																											paths:
																												msg.attachment?.paths,
																										})
																									}
																									className="block overflow-hidden rounded-xl border border-black/10 dark:border-white/10 bg-black/5 cursor-zoom-in"
																								>
																									<img
																										src={
																											msg.attachment
																												.thumbnailDataUrl
																										}
																										alt={msg.attachment.name}
																										onLoad={() => {
																											if (
																												isNearBottomRef.current
																											) {
																												scrollToBottom('auto')
																											}
																										}}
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
																								{msg.attachment.totalBytes >
																								0 ? (
																									<span className="font-mono shrink-0">
																										{formatFileSize(
																											msg.attachment.totalBytes
																										)}
																									</span>
																								) : null}
																							</div>
																						</div>
																					) : msg.kind === 'file' &&
																						msg.attachment ? (
																						<div className="flex items-center gap-2.5 rounded-xl bg-black/10 dark:bg-white/10 px-3 py-2">
																							<FileText className="h-5 w-5 shrink-0 opacity-85" />
																							<div className="min-w-0 flex-1">
																								<div className="truncate text-sm font-medium">
																									{msg.attachment.itemCount > 1
																										? t(
																												'common:chat.attachmentMultiName',
																												{
																													name: msg.attachment
																														.name,
																													count:
																														msg.attachment
																															.itemCount,
																												}
																											)
																										: msg.attachment.name}
																								</div>
																								{msg.attachment.totalBytes >
																								0 ? (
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
																						<ChatMessageBody
																							text={msg.text}
																							isOutgoing={isOutgoing}
																							highlightQuery={
																								searchOpen
																									? searchQuery
																									: undefined
																							}
																						/>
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
																							{formatChatTimestamp(
																								msg.createdAt
																							)}
																						</span>

																						{isGroupMsg &&
																						isOutgoing &&
																						groupCounts ? (
																							<Popover>
																								<PopoverTrigger
																									type="button"
																									className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-primary-foreground/15 transition cursor-pointer"
																								>
																									{msg.status === 'sending' ? (
																										<Loader2 className="h-3 w-3 animate-spin" />
																									) : msg.status ===
																										'queued' ? (
																										<Clock className="h-3 w-3" />
																									) : msg.status ===
																										'failed' ? (
																										<AlertCircle className="h-3 w-3" />
																									) : (
																										<Check className="h-3 w-3" />
																									)}
																									<span>
																										{t(
																											'common:chat.groupDeliverySummary',
																											{
																												delivered:
																													groupCounts.delivered,
																												total:
																													groupCounts.total,
																											}
																										)}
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
																												(
																													d: GroupMemberDelivery
																												) => {
																													const memberKey =
																														d.endpointId.toLowerCase()
																													const pairedMember =
																														deviceById.get(
																															memberKey
																														)
																													const memberName =
																														pairedMember
																															? effectiveDisplayName(
																																	pairedMember
																																)
																															: (groupMemberById.get(
																																	memberKey
																																) ??
																																d.endpointId.slice(
																																	0,
																																	8
																																))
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
																									? t(
																											'common:chat.statusSentAttachment'
																										)
																									: t(
																											'common:chat.statusDelivered'
																										)}
																							</span>
																						) : null}

																						{isOutgoing &&
																						msg.status === 'failed' ? (
																							<button
																								type="button"
																								disabled={retryDisabled}
																								onClick={() =>
																									void handleRetry(msg)
																								}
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
																								{t(
																									'common:chat.statusReceiving'
																								)}
																							</span>
																						) : null}

																						{!isOutgoing &&
																						isAttachment &&
																						msg.status === 'failed' ? (
																							<span className="inline-flex items-center gap-1 text-destructive font-medium">
																								<AlertCircle className="h-3 w-3" />
																								{t(
																									'common:chat.statusReceiveFailed'
																								)}
																							</span>
																						) : null}

																						{isAttachment &&
																						msg.status === 'delivered' &&
																						(msg.attachment?.paths?.length ??
																							0) > 0 ? (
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
																								<span>
																									{t(
																										'common:chat.openAttachment'
																									)}
																								</span>
																							</button>
																						) : null}

																						{!isAttachment ? (
																							<button
																								type="button"
																								onClick={() =>
																									void handleCopyMessage(msg)
																								}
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
																										<span>
																											{t('common:otp.copied')}
																										</span>
																									</>
																								) : (
																									<>
																										<Copy className="h-3 w-3" />
																										<span>
																											{t('common:otp.copy')}
																										</span>
																									</>
																								)}
																							</button>
																						) : null}

																						{!isSelectMode ? (
																							<>
																								{!isAttachment ? (
																									<button
																										type="button"
																										onClick={() =>
																											handleReplyMessage(
																												msg,
																												senderDisplayName
																											)
																										}
																										className={cn(
																											'inline-flex items-center gap-1 rounded px-1.5 py-0.5 transition cursor-pointer',
																											isOutgoing
																												? 'hover:bg-primary-foreground/15'
																												: 'hover:bg-muted'
																										)}
																										aria-label={t(
																											'common:chat.replyAction'
																										)}
																										title={t(
																											'common:chat.replyAction'
																										)}
																									>
																										<Reply className="h-3 w-3" />
																										<span>
																											{t(
																												'common:chat.replyAction'
																											)}
																										</span>
																									</button>
																								) : null}
																								{!isAttachment && isOutgoing ? (
																									<button
																										type="button"
																										onClick={() =>
																											handleEditAndResend(msg)
																										}
																										className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 transition cursor-pointer hover:bg-primary-foreground/15"
																										aria-label={t(
																											'common:chat.editAndResend'
																										)}
																										title={t(
																											'common:chat.editAndResend'
																										)}
																									>
																										<Pencil className="h-3 w-3" />
																										<span>
																											{t(
																												'common:chat.editAndResend'
																											)}
																										</span>
																									</button>
																								) : null}
																								<button
																									type="button"
																									onClick={() =>
																										openForwardDialog(
																											[msg],
																											'individual'
																										)
																									}
																									className={cn(
																										'inline-flex items-center gap-1 rounded px-1.5 py-0.5 transition cursor-pointer',
																										isOutgoing
																											? 'hover:bg-primary-foreground/15'
																											: 'hover:bg-muted'
																									)}
																									aria-label={t(
																										'common:chat.forwardAction'
																									)}
																									title={t(
																										'common:chat.forwardAction'
																									)}
																								>
																									<Forward className="h-3 w-3" />
																									<span>
																										{t(
																											'common:chat.forwardAction'
																										)}
																									</span>
																								</button>
																								<button
																									type="button"
																									onClick={() =>
																										enterSelectMode(msg)
																									}
																									className={cn(
																										'inline-flex items-center gap-1 rounded px-1.5 py-0.5 transition cursor-pointer',
																										isOutgoing
																											? 'hover:bg-primary-foreground/15'
																											: 'hover:bg-muted'
																									)}
																									aria-label={t(
																										'common:chat.multiSelectButton'
																									)}
																									title={t(
																										'common:chat.enterSelectMode'
																									)}
																								>
																									<ListChecks className="h-3 w-3" />
																									<span>
																										{t(
																											'common:chat.multiSelectButton'
																										)}
																									</span>
																								</button>
																							</>
																						) : null}

																						<button
																							type="button"
																							onClick={() =>
																								void handleDeleteMessage(msg)
																							}
																							className={cn(
																								'inline-flex items-center rounded p-0.5 transition cursor-pointer opacity-75 hover:opacity-100',
																								isOutgoing
																									? 'hover:bg-primary-foreground/15'
																									: 'hover:bg-muted'
																							)}
																							aria-label={t(
																								'common:chat.deleteMessage'
																							)}
																							title={t(
																								'common:chat.deleteMessage'
																							)}
																						>
																							<Trash2 className="h-3 w-3" />
																						</button>
																					</div>
																				</div>

																				{msg.status === 'failed' &&
																				msg.error ? (
																					<span className="inline-flex items-center gap-1 text-[11px] text-destructive px-1">
																						<AlertCircle className="h-3 w-3" />
																						{msg.error}
																					</span>
																				) : null}
																			</div>
																		</div>
																	</div>
																)
															})}
														</div>
													)
												})}
											</>
										)}
									</div>
									{showScrollToBottom && activeMessages.length > 0 ? (
										<button
											type="button"
											onClick={() => scrollToBottom('smooth')}
											className="absolute bottom-3 right-3 z-10 inline-flex items-center gap-1.5 rounded-full border border-border/80 bg-card/92 px-3 py-1.5 text-xs font-medium text-foreground shadow-[0_4px_14px_rgba(0,0,0,0.12)] backdrop-blur-xl transition-all hover:border-primary/50 hover:bg-card active:scale-95 cursor-pointer"
										>
											<ArrowDown className="h-3.5 w-3.5 text-primary" />
											<span>
												{pendingBelowCount > 0
													? t('common:chat.newMessagesBelow', {
															count: pendingBelowCount,
														})
													: t('common:chat.scrollToLatest')}
											</span>
										</button>
									) : null}
								</div>

								{/* Bottom Area: Multi-Select Action Bar or Composer */}
								{isSelectMode ? (
									<div
										className={cn(
											'border-t border-border/70 bg-card/85 backdrop-blur-xl px-3.5 py-3 space-y-2.5',
											IS_MOBILE && 'pb-[calc(0.75rem+var(--safe-area-bottom))]'
										)}
									>
										<div className="flex items-center justify-between gap-2">
											<div className="flex items-center gap-2 min-w-0">
												<span className="text-xs font-semibold text-foreground tabular-nums">
													{t('common:chat.selectedCount', {
														count: selectedMessages.length,
													})}
												</span>
												<Button
													type="button"
													variant="ghost"
													size="sm"
													onClick={toggleSelectAllMessages}
													className="h-6 px-2 text-xs text-primary hover:text-primary"
												>
													{allMessagesSelected
														? t('common:chat.deselectAll')
														: t('common:chat.selectAll')}
												</Button>
											</div>
											<Button
												type="button"
												variant="ghost"
												size="sm"
												onClick={exitSelectMode}
												className="h-7 px-2 text-xs text-muted-foreground hover:text-foreground"
											>
												<X className="h-3.5 w-3.5 mr-1" />
												{t('common:cancel')}
											</Button>
										</div>

										<div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
											<Button
												type="button"
												variant="default"
												size="sm"
												disabled={selectedMessages.length === 0}
												onClick={() =>
													openForwardDialog(selectedMessages, 'individual')
												}
												className="h-9 text-xs"
											>
												<Forward className="h-3.5 w-3.5 mr-1.5" />
												{t('common:chat.forwardOneByOne')}
											</Button>
											<Button
												type="button"
												variant="secondary"
												size="sm"
												disabled={selectedMessages.length === 0}
												onClick={() =>
													openForwardDialog(selectedMessages, 'merged')
												}
												className="h-9 text-xs"
											>
												<Layers className="h-3.5 w-3.5 mr-1.5" />
												{t('common:chat.forwardMerged')}
											</Button>
											<Button
												type="button"
												variant="outline"
												size="sm"
												disabled={selectedMessages.length === 0}
												onClick={() => void handleBatchCopy()}
												className="h-9 text-xs"
											>
												<Copy className="h-3.5 w-3.5 mr-1.5" />
												{t('common:chat.batchCopyAction')}
											</Button>
											<Button
												type="button"
												variant="outline"
												size="sm"
												disabled={selectedMessages.length === 0}
												onClick={() => setConfirmBatchDeleteOpen(true)}
												className="h-9 text-xs text-destructive hover:text-destructive hover:bg-destructive/10 border-destructive/30"
											>
												<Trash2 className="h-3.5 w-3.5 mr-1.5" />
												{t('common:chat.batchDeleteAction')}
											</Button>
										</div>
									</div>
								) : (
									<div
										className={cn(
											'border-t border-border/70 bg-card/80 backdrop-blur-xl space-y-2',
											IS_MOBILE
												? 'px-2.5 pt-2.5 pb-[calc(0.625rem+var(--safe-area-bottom))]'
												: 'p-3'
										)}
									>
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

										{activeReplyTarget && draftKey ? (
											<div className="flex items-start gap-2 rounded-xl border-l-2 border-primary/70 bg-muted/65 px-2.5 py-1.5 text-xs">
												<Reply className="mt-0.5 h-3.5 w-3.5 shrink-0 text-primary" />
												<div className="min-w-0 flex-1">
													<p className="font-medium text-foreground truncate">
														{t('common:chat.replyingTo', {
															name: activeReplyTarget.senderName,
														})}
													</p>
													<p className="truncate text-muted-foreground">
														{activeReplyTarget.excerpt}
													</p>
												</div>
												<button
													type="button"
													onClick={() =>
														setReplyTargetByConversation((prev) => ({
															...prev,
															[draftKey]: null,
														}))
													}
													className="shrink-0 rounded p-0.5 text-muted-foreground hover:bg-background/80 hover:text-foreground cursor-pointer"
													aria-label={t('common:chat.replyCancel')}
													title={t('common:chat.replyCancel')}
												>
													<X className="h-3.5 w-3.5" />
												</button>
											</div>
										) : null}

										<ChatPendingImagesStrip
											items={activePendingImages}
											maxCount={MAX_CHAT_IMAGES_PER_BATCH}
											isPreparing={isPreparingImages}
											isLimitedAccess={
												photoPermissionStatus === 'limited' &&
												(activePendingImages.length > 0 || isPreparingImages)
											}
											isBusy={isSendingFiles || isSharing || isTransporting}
											canSend={canSendFiles}
											sendProgress={imageBatchProgress}
											onRemove={handleRemovePendingImage}
											onAddMore={() => void handlePhotoButtonClick()}
											onClear={handleClearPendingImages}
											onSendAll={() => void handleSendPendingImages()}
											onCancelSend={handleCancelImageBatch}
											onManageLimitedPhotos={() =>
												void handleManageLimitedPhotos()
											}
										/>

										<div className="flex items-end gap-2">
											<Button
												type="button"
												variant="outline"
												size="icon"
												disabled={
													!canSendFiles ||
													isSendingFiles ||
													isSharing ||
													isTransporting ||
													isPickingImages ||
													isPreparingImages
												}
												onClick={() => void handlePhotoButtonClick()}
												className="shrink-0 h-10 w-10"
												title={t('common:chat.photos.buttonLabel')}
												aria-label={t('common:chat.photos.buttonLabel')}
											>
												{isPickingImages || isPreparingImages ? (
													<Loader2 className="h-4 w-4 animate-spin" />
												) : (
													<ImageIcon className="h-4 w-4" />
												)}
											</Button>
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
												ref={composerRef}
												rows={IS_MOBILE ? 1 : 2}
												disabled={Boolean(selectedGroup?.left)}
												aria-busy={isSending}
												value={currentDraft}
												onChange={(e) => {
													if (!draftKey) return
													const val = e.target.value
													setDraftByConversation((prev) => ({
														...prev,
														[draftKey]: val,
													}))
												}}
												onFocus={() => {
													if (!IS_MOBILE || !isNearBottomRef.current) return
													window.requestAnimationFrame(() =>
														scrollToBottom('auto')
													)
													window.setTimeout(() => {
														if (isNearBottomRef.current) {
															scrollToBottom('auto')
														}
													}, 150)
													window.setTimeout(() => {
														if (isNearBottomRef.current) {
															scrollToBottom('auto')
														}
													}, 320)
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
												className="flex-1 min-w-0 min-h-[40px] resize-none rounded-[16px] border border-border/80 bg-background/90 px-3.5 py-2 text-[13.5px] text-foreground placeholder:text-muted-foreground/75 transition-[border-color,box-shadow] focus:border-primary/60 focus:outline-none focus:ring-[3px] focus:ring-primary/20 disabled:cursor-not-allowed disabled:opacity-50 max-h-36"
											/>
											<Button
												type="button"
												disabled={
													isSending ||
													Boolean(selectedGroup?.left) ||
													!draftValidation.ok
												}
												onPointerDown={(e) => e.preventDefault()}
												onMouseDown={(e) => e.preventDefault()}
												onClick={() => void handleSend()}
												className="shrink-0 h-10 rounded-full px-3 sm:px-4"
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

										{!IS_MOBILE ||
										(!draftValidation.ok &&
											draftValidation.reason === 'too_long') ? (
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
										) : null}
									</div>
								)}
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
				isMuted={isCurrentConversationMuted}
				onSetMuted={handleSetCurrentMuted}
				onRenameGroup={renameGroup}
				onAddMembers={addGroupMembers}
				onLeaveGroup={leaveGroup}
				onDeleteGroup={async (groupId) => {
					const ok = await deleteGroup(groupId)
					if (ok) {
						setChatConversationMuted('group', groupId, false)
					}
					return ok
				}}
				onOpenClearConfirm={() => {
					setManageGroupOpen(false)
					setConfirmClearOpen(true)
				}}
			/>

			<ForwardMessagesDialog
				open={forwardDialogOpen}
				onOpenChange={setForwardDialogOpen}
				initialMode={forwardDialogMode}
				messages={forwardTargetMessages}
				sourceTitle={currentConversationTitle}
				activeDevices={activeDevices}
				activeGroups={activeForwardGroups}
				selfEndpointId={selfEndpointId}
				isTransferBusy={isSharing || isTransporting}
				onForward={handleExecuteForward}
			/>

			<Dialog
				open={confirmBatchDeleteOpen}
				onOpenChange={setConfirmBatchDeleteOpen}
			>
				<DialogContent>
					<DialogHeader>
						<DialogTitle>
							{t('common:chat.batchDeleteConfirmTitle', {
								count: selectedMessages.length,
							})}
						</DialogTitle>
						<DialogDescription>
							{t('common:chat.batchDeleteConfirmDesc', {
								count: selectedMessages.length,
							})}
						</DialogDescription>
					</DialogHeader>
					<DialogFooter>
						<Button
							type="button"
							variant="outline"
							size="sm"
							disabled={isBatchDeleting}
							onClick={() => setConfirmBatchDeleteOpen(false)}
						>
							{t('common:cancel')}
						</Button>
						<Button
							type="button"
							variant="destructive"
							size="sm"
							disabled={isBatchDeleting}
							onClick={() => void handleBatchDelete()}
						>
							{isBatchDeleting ? (
								<Loader2 className="h-3.5 w-3.5 animate-spin mr-1.5" />
							) : null}
							{t('common:chat.batchDeleteAction')}
						</Button>
					</DialogFooter>
				</DialogContent>
			</Dialog>

			<Dialog open={confirmClearOpen} onOpenChange={setConfirmClearOpen}>
				<DialogContent>
					<DialogHeader>
						<DialogTitle>{t('common:chat.clearConfirmTitle')}</DialogTitle>
						<DialogDescription>
							{t('common:chat.clearConfirmDesc', {
								name: selectedGroup
									? selectedGroup.name
									: selectedDevice
										? effectiveDisplayName(selectedDevice)
										: '',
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
				open={isCopying || imageCopyProgress !== null}
				fileName={imageCopyProgress?.fileName ?? copyFileName}
				progress={imageCopyProgress?.progress ?? copyProgress}
				totalBytes={imageCopyProgress?.totalBytes ?? copyTotalBytes}
				onCancel={
					imageCopyProgress !== null ? handleCancelImageCopy : cancelCopy
				}
			/>

			<ChatPhotoPermissionDialog
				mode={photoPermissionDialogMode}
				onOpenChange={(open) => {
					if (!open) setPhotoPermissionDialogMode(null)
				}}
				onContinueRequest={() => void handleRequestPhotoPermission()}
				onOpenSettings={() => void handleOpenAppSettings()}
				onFallbackFilePicker={() => void browseFile()}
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

			<AvatarCropDialog
				open={avatarDialogOpen}
				endpointId={selfEndpointId}
				displayName={selfDisplayName}
				hasCustomAvatar={Boolean(thisDevice?.avatar_hash)}
				onClose={() => setAvatarDialogOpen(false)}
				onSave={handleSaveOwnAvatar}
				onReset={handleResetOwnAvatar}
			/>
		</div>
	)
}
