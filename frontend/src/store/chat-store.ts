import { create } from 'zustand'
import {
	applyIncomingChatUpdate,
	applyIncomingGroupChatUpdate,
	buildGroupSummaryFromMessages,
	buildChatSummaryFromMessages as buildSummaryFromMessages,
	CHAT_PAGE_SIZE,
	computeAllChatTotalUnread,
	filterChatMessageList,
	filterGroupMessageList,
	mergeOlderMessagesPage,
	upsertGroupMessageList,
	upsertChatMessageList as upsertMessageList,
} from '@/lib/chat'
import {
	addChatGroupMembers,
	type ChatConversationSummary,
	type ChatDeliveryStatus,
	type ChatDirection,
	type ChatGroupMessageRecord,
	type ChatGroupRecord,
	type ChatGroupSummary,
	type ChatMessageRecord,
	clearChatConversation,
	clearGroupConversation as clearGroupConversationApi,
	createChatGroup,
	deleteChatGroup,
	deleteChatMessage,
	deleteGroupMessage as deleteGroupMessageApi,
	type GroupMemberDelivery,
	type GroupMemberDeliveryStatus,
	leaveChatGroup,
	listChatGroups,
	listChatMessagesPage,
	listChatSummaries,
	listGroupMessagesPage,
	markChatRead,
	markGroupRead as markGroupReadApi,
	recordChatAttachmentMessage,
	recordGroupAttachmentMessage as recordGroupAttachmentMessageApi,
	renameChatGroup,
	sendChatMessage,
	sendGroupMessage as sendGroupMessageApi,
	updateChatMessageStatus,
	updateGroupMemberStatus as updateGroupMemberStatusApi,
	updateGroupMessageStatus as updateGroupMessageStatusApi,
} from '@/lib/chat-api'

function normalizePeer(peerEndpointId: string): string {
	return peerEndpointId.trim().toLowerCase()
}

export type SelectedConversation =
	| { kind: 'direct'; id: string }
	| { kind: 'group'; id: string }
	| null

function mergeGroupSummary(
	group: ChatGroupRecord,
	prevSummary: ChatGroupSummary | undefined,
	loadedMessages: ChatGroupMessageRecord[] | undefined,
	isLoaded: boolean
): ChatGroupSummary {
	if (isLoaded && loadedMessages) {
		return buildGroupSummaryFromMessages(group, loadedMessages)
	}
	return {
		group,
		lastMessage: prevSummary?.lastMessage ?? null,
		unreadCount: prevSummary?.unreadCount ?? 0,
		totalCount: prevSummary?.totalCount ?? 0,
	}
}

interface ChatState {
	summariesByPeer: Record<string, ChatConversationSummary>
	messagesByPeer: Record<string, ChatMessageRecord[]>
	loadedPeers: Record<string, boolean>
	hasMoreByPeer: Record<string, boolean>
	loadingMoreByPeer: Record<string, boolean>
	groupsById: Record<string, ChatGroupSummary>
	groupMessagesById: Record<string, ChatGroupMessageRecord[]>
	loadedGroups: Record<string, boolean>
	hasMoreByGroup: Record<string, boolean>
	loadingMoreByGroup: Record<string, boolean>
	selectedConversation: SelectedConversation
	selectedPeerId: string | null
	activeViewPeerId: string | null
	activeViewGroupId: string | null
	totalUnread: number
	hydrateSummaries: () => Promise<void>
	hydrateGroups: () => Promise<void>
	selectPeer: (peerEndpointId: string | null) => Promise<void>
	selectGroup: (groupId: string | null) => Promise<void>
	setActiveViewPeer: (peerEndpointId: string | null) => void
	setActiveViewGroup: (groupId: string | null) => void
	loadMessages: (peerEndpointId: string) => Promise<void>
	loadMoreMessages: (peerEndpointId: string) => Promise<number>
	loadGroupMessages: (groupId: string) => Promise<void>
	loadMoreGroupMessages: (groupId: string) => Promise<number>
	markRead: (peerEndpointId: string) => Promise<void>
	markGroupRead: (groupId: string) => Promise<void>
	sendMessage: (
		peerEndpointId: string,
		text: string,
		retryMessageId?: string
	) => Promise<ChatMessageRecord>
	sendGroupMessage: (
		groupId: string,
		text: string,
		retryMessageId?: string
	) => Promise<ChatGroupMessageRecord>
	createGroup: (
		name: string,
		memberEndpointIds: string[]
	) => Promise<ChatGroupRecord>
	renameGroup: (groupId: string, name: string) => Promise<ChatGroupRecord>
	addGroupMembers: (
		groupId: string,
		memberEndpointIds: string[]
	) => Promise<ChatGroupRecord>
	leaveGroup: (groupId: string) => Promise<ChatGroupRecord>
	deleteGroup: (groupId: string) => Promise<boolean>
	recordAttachmentMessage: (
		peerEndpointId: string,
		paths: string[],
		status?: ChatDeliveryStatus,
		error?: string | null
	) => Promise<ChatMessageRecord>
	recordGroupAttachmentMessage: (
		groupId: string,
		paths: string[],
		deliveries?: GroupMemberDelivery[] | null
	) => Promise<ChatGroupMessageRecord>
	updateMessageStatus: (
		peerEndpointId: string,
		messageId: string,
		status: ChatDeliveryStatus,
		error?: string | null,
		direction?: ChatDirection,
		expectedStatus?: ChatDeliveryStatus
	) => Promise<ChatMessageRecord | null>
	updateGroupMessageStatus: (
		groupId: string,
		messageId: string,
		status: ChatDeliveryStatus,
		error?: string | null,
		direction?: ChatDirection,
		expectedStatus?: ChatDeliveryStatus
	) => Promise<ChatGroupMessageRecord | null>
	updateGroupMemberStatus: (
		groupId: string,
		messageId: string,
		memberEndpointId: string,
		status: GroupMemberDeliveryStatus,
		error?: string | null,
		expectedStatus?: GroupMemberDeliveryStatus
	) => Promise<ChatGroupMessageRecord | null>
	receiveIncoming: (
		message: ChatMessageRecord,
		markReadImmediately: boolean,
		isUpdate?: boolean
	) => void
	receiveGroupUpdate: (group: ChatGroupRecord) => void
	receiveIncomingGroup: (
		message: ChatGroupMessageRecord,
		markReadImmediately: boolean,
		isUpdate?: boolean,
		fallbackGroupName?: string
	) => void
	deleteMessage: (
		peerEndpointId: string,
		messageId: string,
		direction?: ChatDirection
	) => Promise<boolean>
	deleteGroupMessage: (
		groupId: string,
		messageId: string,
		direction?: ChatDirection
	) => Promise<boolean>
	clearConversation: (peerEndpointId: string) => Promise<number>
	clearGroupConversation: (groupId: string) => Promise<number>
}

export const useChatStore = create<ChatState>((set, get) => ({
	summariesByPeer: {},
	messagesByPeer: {},
	loadedPeers: {},
	hasMoreByPeer: {},
	loadingMoreByPeer: {},
	groupsById: {},
	groupMessagesById: {},
	loadedGroups: {},
	hasMoreByGroup: {},
	loadingMoreByGroup: {},
	selectedConversation: null,
	selectedPeerId: null,
	activeViewPeerId: null,
	activeViewGroupId: null,
	totalUnread: 0,

	hydrateSummaries: async () => {
		const [directResult, groupResult] = await Promise.allSettled([
			listChatSummaries(),
			listChatGroups(),
		])
		set((state) => {
			let summariesByPeer = state.summariesByPeer
			if (directResult.status === 'fulfilled') {
				summariesByPeer = {}
				for (const item of directResult.value) {
					summariesByPeer[normalizePeer(item.peerEndpointId)] = item
				}
			} else {
				console.error(
					'Failed to hydrate direct chat summaries:',
					directResult.reason
				)
			}

			let groupsById = state.groupsById
			if (groupResult.status === 'fulfilled') {
				groupsById = {}
				for (const item of groupResult.value) {
					groupsById[item.group.id] = item
				}
			} else {
				console.error(
					'Failed to hydrate group chat summaries:',
					groupResult.reason
				)
			}

			return {
				summariesByPeer,
				groupsById,
				totalUnread: computeAllChatTotalUnread(summariesByPeer, groupsById),
			}
		})
	},

	hydrateGroups: async () => {
		try {
			const groupList = await listChatGroups()
			const groupsById: Record<string, ChatGroupSummary> = {}
			for (const item of groupList) {
				groupsById[item.group.id] = item
			}
			set((state) => ({
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}))
		} catch (error) {
			console.error('Failed to hydrate chat groups:', error)
		}
	},

	setActiveViewPeer: (peerEndpointId) => {
		set((state) => ({
			activeViewPeerId: peerEndpointId ? normalizePeer(peerEndpointId) : null,
			activeViewGroupId: peerEndpointId ? null : state.activeViewGroupId,
		}))
	},

	setActiveViewGroup: (groupId) => {
		set((state) => ({
			activeViewGroupId: groupId ?? null,
			activeViewPeerId: groupId ? null : state.activeViewPeerId,
		}))
	},

	selectPeer: async (peerEndpointId) => {
		if (!peerEndpointId) {
			set({
				selectedConversation: null,
				selectedPeerId: null,
				activeViewPeerId: null,
				activeViewGroupId: null,
			})
			return
		}
		const peer = normalizePeer(peerEndpointId)
		set({
			selectedConversation: { kind: 'direct', id: peer },
			selectedPeerId: peer,
			activeViewGroupId: null,
		})
		await get().loadMessages(peer)
		await get().markRead(peer)
	},

	selectGroup: async (groupId) => {
		if (!groupId) {
			set({
				selectedConversation: null,
				selectedPeerId: null,
				activeViewPeerId: null,
				activeViewGroupId: null,
			})
			return
		}
		set({
			selectedConversation: { kind: 'group', id: groupId },
			selectedPeerId: null,
			activeViewPeerId: null,
		})
		await get().loadGroupMessages(groupId)
		await get().markGroupRead(groupId)
	},

	loadMessages: async (peerEndpointId) => {
		const peer = normalizePeer(peerEndpointId)
		const page = await listChatMessagesPage(peer, { limit: CHAT_PAGE_SIZE })
		const messages = page.items
		set((state) => {
			const summariesByPeer = { ...state.summariesByPeer }
			const prevSummary = summariesByPeer[peer]
			const rebuilt = buildSummaryFromMessages(peer, messages)
			if (rebuilt) {
				summariesByPeer[peer] = page.hasMore
					? {
							...rebuilt,
							totalCount: Math.max(
								rebuilt.totalCount,
								prevSummary?.totalCount ?? 0
							),
							unreadCount: Math.max(
								rebuilt.unreadCount,
								prevSummary?.unreadCount ?? 0
							),
						}
					: rebuilt
			} else {
				delete summariesByPeer[peer]
			}
			return {
				messagesByPeer: {
					...state.messagesByPeer,
					[peer]: messages,
				},
				loadedPeers: {
					...state.loadedPeers,
					[peer]: true,
				},
				hasMoreByPeer: {
					...state.hasMoreByPeer,
					[peer]: page.hasMore,
				},
				loadingMoreByPeer: {
					...state.loadingMoreByPeer,
					[peer]: false,
				},
				summariesByPeer,
				totalUnread: computeAllChatTotalUnread(
					summariesByPeer,
					state.groupsById
				),
			}
		})
	},

	loadMoreMessages: async (peerEndpointId) => {
		const peer = normalizePeer(peerEndpointId)
		const stateBefore = get()
		if (
			!stateBefore.hasMoreByPeer[peer] ||
			stateBefore.loadingMoreByPeer[peer]
		) {
			return 0
		}
		const current = stateBefore.messagesByPeer[peer] ?? []
		const oldest = current[0]
		if (!oldest) return 0

		set((state) => ({
			loadingMoreByPeer: {
				...state.loadingMoreByPeer,
				[peer]: true,
			},
		}))

		try {
			const page = await listChatMessagesPage(peer, {
				limit: CHAT_PAGE_SIZE,
				beforeCreatedAt: oldest.createdAt,
				beforeId: oldest.id,
			})
			let addedCount = 0
			set((state) => {
				const existing = state.messagesByPeer[peer] ?? []
				const merged = mergeOlderMessagesPage(existing, page.items)
				addedCount = merged.length - existing.length
				const summariesByPeer = { ...state.summariesByPeer }
				const prevSummary = summariesByPeer[peer]
				const rebuilt = buildSummaryFromMessages(peer, merged)
				if (rebuilt) {
					summariesByPeer[peer] = page.hasMore
						? {
								...rebuilt,
								totalCount: Math.max(
									rebuilt.totalCount,
									prevSummary?.totalCount ?? 0
								),
								unreadCount: Math.max(
									rebuilt.unreadCount,
									prevSummary?.unreadCount ?? 0
								),
							}
						: rebuilt
				}
				return {
					messagesByPeer: {
						...state.messagesByPeer,
						[peer]: merged,
					},
					hasMoreByPeer: {
						...state.hasMoreByPeer,
						[peer]: page.hasMore,
					},
					loadingMoreByPeer: {
						...state.loadingMoreByPeer,
						[peer]: false,
					},
					summariesByPeer,
					totalUnread: computeAllChatTotalUnread(
						summariesByPeer,
						state.groupsById
					),
				}
			})
			return addedCount
		} catch (error) {
			console.error('Failed to load earlier chat messages:', error)
			set((state) => ({
				loadingMoreByPeer: {
					...state.loadingMoreByPeer,
					[peer]: false,
				},
			}))
			return 0
		}
	},

	loadGroupMessages: async (groupId) => {
		const page = await listGroupMessagesPage(groupId, { limit: CHAT_PAGE_SIZE })
		const messages = page.items
		set((state) => {
			const groupsById = { ...state.groupsById }
			const prevSummary = groupsById[groupId]
			const existingGroup = prevSummary?.group
			if (existingGroup) {
				const rebuilt = buildGroupSummaryFromMessages(existingGroup, messages)
				groupsById[groupId] = page.hasMore
					? {
							...rebuilt,
							totalCount: Math.max(
								rebuilt.totalCount,
								prevSummary?.totalCount ?? 0
							),
							unreadCount: Math.max(
								rebuilt.unreadCount,
								prevSummary?.unreadCount ?? 0
							),
						}
					: rebuilt
			}
			return {
				groupMessagesById: {
					...state.groupMessagesById,
					[groupId]: messages,
				},
				loadedGroups: {
					...state.loadedGroups,
					[groupId]: true,
				},
				hasMoreByGroup: {
					...state.hasMoreByGroup,
					[groupId]: page.hasMore,
				},
				loadingMoreByGroup: {
					...state.loadingMoreByGroup,
					[groupId]: false,
				},
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
	},

	loadMoreGroupMessages: async (groupId) => {
		const stateBefore = get()
		if (
			!stateBefore.hasMoreByGroup[groupId] ||
			stateBefore.loadingMoreByGroup[groupId]
		) {
			return 0
		}
		const current = stateBefore.groupMessagesById[groupId] ?? []
		const oldest = current[0]
		if (!oldest) return 0

		set((state) => ({
			loadingMoreByGroup: {
				...state.loadingMoreByGroup,
				[groupId]: true,
			},
		}))

		try {
			const page = await listGroupMessagesPage(groupId, {
				limit: CHAT_PAGE_SIZE,
				beforeCreatedAt: oldest.createdAt,
				beforeId: oldest.id,
			})
			let addedCount = 0
			set((state) => {
				const existing = state.groupMessagesById[groupId] ?? []
				const merged = mergeOlderMessagesPage(existing, page.items)
				addedCount = merged.length - existing.length
				const groupsById = { ...state.groupsById }
				const prevSummary = groupsById[groupId]
				const existingGroup = prevSummary?.group
				if (existingGroup) {
					const rebuilt = buildGroupSummaryFromMessages(existingGroup, merged)
					groupsById[groupId] = page.hasMore
						? {
								...rebuilt,
								totalCount: Math.max(
									rebuilt.totalCount,
									prevSummary?.totalCount ?? 0
								),
								unreadCount: Math.max(
									rebuilt.unreadCount,
									prevSummary?.unreadCount ?? 0
								),
							}
						: rebuilt
				}
				return {
					groupMessagesById: {
						...state.groupMessagesById,
						[groupId]: merged,
					},
					hasMoreByGroup: {
						...state.hasMoreByGroup,
						[groupId]: page.hasMore,
					},
					loadingMoreByGroup: {
						...state.loadingMoreByGroup,
						[groupId]: false,
					},
					groupsById,
					totalUnread: computeAllChatTotalUnread(
						state.summariesByPeer,
						groupsById
					),
				}
			})
			return addedCount
		} catch (error) {
			console.error('Failed to load earlier group messages:', error)
			set((state) => ({
				loadingMoreByGroup: {
					...state.loadingMoreByGroup,
					[groupId]: false,
				},
			}))
			return 0
		}
	},

	markRead: async (peerEndpointId) => {
		const peer = normalizePeer(peerEndpointId)
		const currentUnread = get().summariesByPeer[peer]?.unreadCount ?? 0
		if (currentUnread === 0) return

		set((state) => {
			const existingList = state.messagesByPeer[peer]
			const updatedList = existingList
				? existingList.map((m) =>
						m.direction === 'receive' && m.unread ? { ...m, unread: false } : m
					)
				: existingList

			const summariesByPeer = { ...state.summariesByPeer }
			if (summariesByPeer[peer]) {
				summariesByPeer[peer] = {
					...summariesByPeer[peer],
					unreadCount: 0,
				}
			}

			return {
				messagesByPeer: updatedList
					? { ...state.messagesByPeer, [peer]: updatedList }
					: state.messagesByPeer,
				summariesByPeer,
				totalUnread: computeAllChatTotalUnread(
					summariesByPeer,
					state.groupsById
				),
			}
		})

		try {
			await markChatRead(peer)
		} catch (error) {
			console.error('Failed to mark chat conversation read:', error)
		}
	},

	markGroupRead: async (groupId) => {
		const currentUnread = get().groupsById[groupId]?.unreadCount ?? 0
		if (currentUnread === 0) return

		set((state) => {
			const existingList = state.groupMessagesById[groupId]
			const updatedList = existingList
				? existingList.map((m) =>
						m.direction === 'receive' && m.unread ? { ...m, unread: false } : m
					)
				: existingList

			const groupsById = { ...state.groupsById }
			if (groupsById[groupId]) {
				groupsById[groupId] = {
					...groupsById[groupId],
					unreadCount: 0,
				}
			}

			return {
				groupMessagesById: updatedList
					? { ...state.groupMessagesById, [groupId]: updatedList }
					: state.groupMessagesById,
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})

		try {
			await markGroupReadApi(groupId)
		} catch (error) {
			console.error('Failed to mark group conversation read:', error)
		}
	},

	sendMessage: async (peerEndpointId, text, retryMessageId) => {
		const peer = normalizePeer(peerEndpointId)
		const record = await sendChatMessage(peer, text, retryMessageId)

		set((state) => {
			const existing = state.messagesByPeer[peer] ?? []
			const updated = upsertMessageList(existing, record)
			const prevSummary = state.summariesByPeer[peer]
			const summary: ChatConversationSummary = state.loadedPeers[peer]
				? (buildSummaryFromMessages(peer, updated) ?? {
						peerEndpointId: peer,
						lastMessage: record,
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: 1,
					})
				: {
						peerEndpointId: peer,
						lastMessage: record,
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: retryMessageId
							? Math.max(prevSummary?.totalCount ?? 1, 1)
							: (prevSummary?.totalCount ?? 0) + 1,
					}
			const summariesByPeer = {
				...state.summariesByPeer,
				[peer]: summary,
			}
			return {
				messagesByPeer: {
					...state.messagesByPeer,
					[peer]: updated,
				},
				summariesByPeer,
				totalUnread: computeAllChatTotalUnread(
					summariesByPeer,
					state.groupsById
				),
			}
		})

		return record
	},

	sendGroupMessage: async (groupId, text, retryMessageId) => {
		const record = await sendGroupMessageApi(groupId, text, retryMessageId)
		set((state) => {
			const existing = state.groupMessagesById[groupId] ?? []
			const updated = upsertGroupMessageList(existing, record)
			const prevSummary = state.groupsById[groupId]
			const group: ChatGroupRecord = prevSummary?.group ?? {
				id: groupId,
				name: groupId.slice(0, 8),
				createdBy: record.senderEndpointId,
				createdAt: record.createdAt,
				updatedAt: record.createdAt,
				version: 1,
				members: [],
				left: false,
			}
			const summary: ChatGroupSummary = state.loadedGroups[groupId]
				? buildGroupSummaryFromMessages(group, updated)
				: {
						group,
						lastMessage: record,
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: retryMessageId
							? Math.max(prevSummary?.totalCount ?? 1, 1)
							: (prevSummary?.totalCount ?? 0) + 1,
					}
			const groupsById = {
				...state.groupsById,
				[groupId]: summary,
			}
			return {
				groupMessagesById: {
					...state.groupMessagesById,
					[groupId]: updated,
				},
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
		return record
	},

	createGroup: async (name, memberEndpointIds) => {
		const group = await createChatGroup(name, memberEndpointIds)
		set((state) => {
			const groupsById = {
				...state.groupsById,
				[group.id]: mergeGroupSummary(
					group,
					state.groupsById[group.id],
					state.groupMessagesById[group.id],
					Boolean(state.loadedGroups[group.id])
				),
			}
			return {
				groupsById,
				loadedGroups: {
					...state.loadedGroups,
					[group.id]: true,
				},
				groupMessagesById: {
					...state.groupMessagesById,
					[group.id]: state.groupMessagesById[group.id] ?? [],
				},
				selectedConversation: { kind: 'group', id: group.id },
				selectedPeerId: null,
				activeViewPeerId: null,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
		return group
	},

	renameGroup: async (groupId, name) => {
		const group = await renameChatGroup(groupId, name)
		get().receiveGroupUpdate(group)
		return group
	},

	addGroupMembers: async (groupId, memberEndpointIds) => {
		const group = await addChatGroupMembers(groupId, memberEndpointIds)
		get().receiveGroupUpdate(group)
		return group
	},

	leaveGroup: async (groupId) => {
		const group = await leaveChatGroup(groupId)
		get().receiveGroupUpdate(group)
		return group
	},

	deleteGroup: async (groupId) => {
		const removed = await deleteChatGroup(groupId)
		if (!removed) return false
		set((state) => {
			const groupsById = { ...state.groupsById }
			delete groupsById[groupId]
			const groupMessagesById = { ...state.groupMessagesById }
			delete groupMessagesById[groupId]
			const loadedGroups = { ...state.loadedGroups }
			delete loadedGroups[groupId]
			const hasMoreByGroup = { ...state.hasMoreByGroup }
			delete hasMoreByGroup[groupId]
			const loadingMoreByGroup = { ...state.loadingMoreByGroup }
			delete loadingMoreByGroup[groupId]
			const isSelected =
				state.selectedConversation?.kind === 'group' &&
				state.selectedConversation.id === groupId
			return {
				groupsById,
				groupMessagesById,
				loadedGroups,
				hasMoreByGroup,
				loadingMoreByGroup,
				selectedConversation: isSelected ? null : state.selectedConversation,
				activeViewGroupId:
					state.activeViewGroupId === groupId ? null : state.activeViewGroupId,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
		return true
	},

	recordAttachmentMessage: async (peerEndpointId, paths, status, error) => {
		const peer = normalizePeer(peerEndpointId)
		const record = await recordChatAttachmentMessage(peer, paths, status, error)
		set((state) => {
			const existing = state.messagesByPeer[peer] ?? []
			const updated = upsertMessageList(existing, record)
			const prevSummary = state.summariesByPeer[peer]
			const summary: ChatConversationSummary = state.loadedPeers[peer]
				? (buildSummaryFromMessages(peer, updated) ?? {
						peerEndpointId: peer,
						lastMessage: record,
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: 1,
					})
				: {
						peerEndpointId: peer,
						lastMessage: record,
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: (prevSummary?.totalCount ?? 0) + 1,
					}
			const summariesByPeer = {
				...state.summariesByPeer,
				[peer]: summary,
			}
			return {
				messagesByPeer: {
					...state.messagesByPeer,
					[peer]: updated,
				},
				summariesByPeer,
				totalUnread: computeAllChatTotalUnread(
					summariesByPeer,
					state.groupsById
				),
			}
		})
		return record
	},

	recordGroupAttachmentMessage: async (groupId, paths, deliveries) => {
		const record = await recordGroupAttachmentMessageApi(
			groupId,
			paths,
			deliveries
		)
		set((state) => {
			const existing = state.groupMessagesById[groupId] ?? []
			const updated = upsertGroupMessageList(existing, record)
			const prevSummary = state.groupsById[groupId]
			const group: ChatGroupRecord = prevSummary?.group ?? {
				id: groupId,
				name: groupId.slice(0, 8),
				createdBy: record.senderEndpointId,
				createdAt: record.createdAt,
				updatedAt: record.createdAt,
				version: 1,
				members: [],
				left: false,
			}
			const summary: ChatGroupSummary = state.loadedGroups[groupId]
				? buildGroupSummaryFromMessages(group, updated)
				: {
						group,
						lastMessage: record,
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: (prevSummary?.totalCount ?? 0) + 1,
					}
			const groupsById = {
				...state.groupsById,
				[groupId]: summary,
			}
			return {
				groupMessagesById: {
					...state.groupMessagesById,
					[groupId]: updated,
				},
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
		return record
	},

	updateMessageStatus: async (
		peerEndpointId,
		messageId,
		status,
		error,
		direction,
		expectedStatus
	) => {
		const peer = normalizePeer(peerEndpointId)
		const updatedRecord = await updateChatMessageStatus(
			peer,
			messageId,
			status,
			error,
			direction,
			expectedStatus
		)
		if (!updatedRecord) return null
		set((state) => {
			const existing = state.messagesByPeer[peer] ?? []
			const updated = upsertMessageList(existing, updatedRecord)
			const prevSummary = state.summariesByPeer[peer]
			const summary: ChatConversationSummary = state.loadedPeers[peer]
				? (buildSummaryFromMessages(peer, updated) ?? {
						peerEndpointId: peer,
						lastMessage: updatedRecord,
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: 1,
					})
				: {
						peerEndpointId: peer,
						lastMessage:
							prevSummary?.lastMessage?.id === updatedRecord.id &&
							prevSummary?.lastMessage?.direction === updatedRecord.direction
								? updatedRecord
								: (prevSummary?.lastMessage ?? updatedRecord),
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: prevSummary?.totalCount ?? 1,
					}
			const summariesByPeer = {
				...state.summariesByPeer,
				[peer]: summary,
			}
			return {
				messagesByPeer: {
					...state.messagesByPeer,
					[peer]: updated,
				},
				summariesByPeer,
				totalUnread: computeAllChatTotalUnread(
					summariesByPeer,
					state.groupsById
				),
			}
		})
		return updatedRecord
	},

	updateGroupMessageStatus: async (
		groupId,
		messageId,
		status,
		error,
		direction,
		expectedStatus
	) => {
		const updatedRecord = await updateGroupMessageStatusApi(
			groupId,
			messageId,
			status,
			error,
			direction,
			expectedStatus
		)
		if (!updatedRecord) return null
		set((state) => {
			const existing = state.groupMessagesById[groupId] ?? []
			const updated = upsertGroupMessageList(existing, updatedRecord)
			const prevSummary = state.groupsById[groupId]
			const group: ChatGroupRecord = prevSummary?.group ?? {
				id: groupId,
				name: groupId.slice(0, 8),
				createdBy: updatedRecord.senderEndpointId,
				createdAt: updatedRecord.createdAt,
				updatedAt: updatedRecord.createdAt,
				version: 1,
				members: [],
				left: false,
			}
			const summary: ChatGroupSummary = state.loadedGroups[groupId]
				? buildGroupSummaryFromMessages(group, updated)
				: {
						group,
						lastMessage:
							prevSummary?.lastMessage?.id === updatedRecord.id &&
							prevSummary?.lastMessage?.direction === updatedRecord.direction
								? updatedRecord
								: (prevSummary?.lastMessage ?? updatedRecord),
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: prevSummary?.totalCount ?? 1,
					}
			const groupsById = {
				...state.groupsById,
				[groupId]: summary,
			}
			return {
				groupMessagesById: {
					...state.groupMessagesById,
					[groupId]: updated,
				},
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
		return updatedRecord
	},

	updateGroupMemberStatus: async (
		groupId,
		messageId,
		memberEndpointId,
		status,
		error,
		expectedStatus
	) => {
		const updatedRecord = await updateGroupMemberStatusApi(
			groupId,
			messageId,
			memberEndpointId,
			status,
			error,
			expectedStatus
		)
		if (!updatedRecord) return null
		set((state) => {
			const existing = state.groupMessagesById[groupId] ?? []
			const updated = upsertGroupMessageList(existing, updatedRecord)
			const prevSummary = state.groupsById[groupId]
			const group: ChatGroupRecord = prevSummary?.group ?? {
				id: groupId,
				name: groupId.slice(0, 8),
				createdBy: updatedRecord.senderEndpointId,
				createdAt: updatedRecord.createdAt,
				updatedAt: updatedRecord.createdAt,
				version: 1,
				members: [],
				left: false,
			}
			const summary: ChatGroupSummary = state.loadedGroups[groupId]
				? buildGroupSummaryFromMessages(group, updated)
				: {
						group,
						lastMessage:
							prevSummary?.lastMessage?.id === updatedRecord.id &&
							prevSummary?.lastMessage?.direction === updatedRecord.direction
								? updatedRecord
								: (prevSummary?.lastMessage ?? updatedRecord),
						unreadCount: prevSummary?.unreadCount ?? 0,
						totalCount: prevSummary?.totalCount ?? 1,
					}
			const groupsById = {
				...state.groupsById,
				[groupId]: summary,
			}
			return {
				groupMessagesById: {
					...state.groupMessagesById,
					[groupId]: updated,
				},
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
		return updatedRecord
	},

	receiveIncoming: (rawMessage, markReadImmediately, isUpdate = false) => {
		const peer = normalizePeer(rawMessage.peerEndpointId)
		set((state) => {
			const { messages: updated, summary } = applyIncomingChatUpdate({
				peer,
				rawMessage,
				existingMessages: state.messagesByPeer[peer] ?? [],
				prevSummary: state.summariesByPeer[peer],
				isPeerLoaded: Boolean(state.loadedPeers[peer]),
				markReadImmediately,
				isUpdate,
			})
			const summariesByPeer = {
				...state.summariesByPeer,
				[peer]: summary,
			}
			return {
				messagesByPeer: {
					...state.messagesByPeer,
					[peer]: updated,
				},
				summariesByPeer,
				totalUnread: computeAllChatTotalUnread(
					summariesByPeer,
					state.groupsById
				),
			}
		})

		if (markReadImmediately) {
			void markChatRead(peer).catch((error) => {
				console.error('Failed to acknowledge read state:', error)
			})
		}
	},

	receiveGroupUpdate: (group) => {
		set((state) => {
			const groupsById = {
				...state.groupsById,
				[group.id]: mergeGroupSummary(
					group,
					state.groupsById[group.id],
					state.groupMessagesById[group.id],
					Boolean(state.loadedGroups[group.id])
				),
			}
			return {
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
	},

	receiveIncomingGroup: (
		rawMessage,
		markReadImmediately,
		isUpdate = false,
		fallbackGroupName
	) => {
		const groupId = rawMessage.groupId
		set((state) => {
			const { messages: updated, summary } = applyIncomingGroupChatUpdate({
				groupId,
				fallbackGroupName,
				rawMessage,
				existingMessages: state.groupMessagesById[groupId] ?? [],
				prevSummary: state.groupsById[groupId],
				isGroupLoaded: Boolean(state.loadedGroups[groupId]),
				markReadImmediately,
				isUpdate,
			})
			const groupsById = {
				...state.groupsById,
				[groupId]: summary,
			}
			return {
				groupMessagesById: {
					...state.groupMessagesById,
					[groupId]: updated,
				},
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})

		if (markReadImmediately) {
			void markGroupReadApi(groupId).catch((error) => {
				console.error('Failed to acknowledge group read state:', error)
			})
		}
	},

	deleteMessage: async (peerEndpointId, messageId, direction) => {
		const peer = normalizePeer(peerEndpointId)
		const removed = await deleteChatMessage(peer, messageId, direction)
		if (!removed) return false

		set((state) => {
			const updated = filterChatMessageList(
				state.messagesByPeer[peer] ?? [],
				messageId,
				direction
			)
			const summariesByPeer = { ...state.summariesByPeer }
			const rebuilt = buildSummaryFromMessages(peer, updated)
			if (rebuilt) {
				summariesByPeer[peer] = rebuilt
			} else {
				delete summariesByPeer[peer]
			}
			return {
				messagesByPeer: {
					...state.messagesByPeer,
					[peer]: updated,
				},
				summariesByPeer,
				totalUnread: computeAllChatTotalUnread(
					summariesByPeer,
					state.groupsById
				),
			}
		})
		return true
	},

	deleteGroupMessage: async (groupId, messageId, direction) => {
		const removed = await deleteGroupMessageApi(groupId, messageId, direction)
		if (!removed) return false

		set((state) => {
			const updated = filterGroupMessageList(
				state.groupMessagesById[groupId] ?? [],
				messageId,
				direction
			)
			const groupsById = { ...state.groupsById }
			const existingGroup = groupsById[groupId]?.group
			if (existingGroup) {
				groupsById[groupId] = buildGroupSummaryFromMessages(
					existingGroup,
					updated
				)
			}
			return {
				groupMessagesById: {
					...state.groupMessagesById,
					[groupId]: updated,
				},
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
		return true
	},

	clearConversation: async (peerEndpointId) => {
		const peer = normalizePeer(peerEndpointId)
		const removed = await clearChatConversation(peer)
		set((state) => {
			const summariesByPeer = { ...state.summariesByPeer }
			delete summariesByPeer[peer]
			return {
				messagesByPeer: {
					...state.messagesByPeer,
					[peer]: [],
				},
				loadedPeers: {
					...state.loadedPeers,
					[peer]: true,
				},
				hasMoreByPeer: {
					...state.hasMoreByPeer,
					[peer]: false,
				},
				loadingMoreByPeer: {
					...state.loadingMoreByPeer,
					[peer]: false,
				},
				summariesByPeer,
				totalUnread: computeAllChatTotalUnread(
					summariesByPeer,
					state.groupsById
				),
			}
		})
		return removed
	},

	clearGroupConversation: async (groupId) => {
		const removed = await clearGroupConversationApi(groupId)
		set((state) => {
			const groupsById = { ...state.groupsById }
			const existingGroup = groupsById[groupId]?.group
			if (existingGroup) {
				groupsById[groupId] = buildGroupSummaryFromMessages(existingGroup, [])
			}
			return {
				groupMessagesById: {
					...state.groupMessagesById,
					[groupId]: [],
				},
				loadedGroups: {
					...state.loadedGroups,
					[groupId]: true,
				},
				hasMoreByGroup: {
					...state.hasMoreByGroup,
					[groupId]: false,
				},
				loadingMoreByGroup: {
					...state.loadingMoreByGroup,
					[groupId]: false,
				},
				groupsById,
				totalUnread: computeAllChatTotalUnread(
					state.summariesByPeer,
					groupsById
				),
			}
		})
		return removed
	},
}))
