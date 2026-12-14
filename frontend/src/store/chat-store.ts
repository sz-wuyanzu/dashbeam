import { create } from 'zustand'
import {
	applyIncomingChatUpdate,
	buildChatSummaryFromMessages as buildSummaryFromMessages,
	computeChatTotalUnread as computeTotalUnread,
	filterChatMessageList,
	upsertChatMessageList as upsertMessageList,
} from '@/lib/chat'
import {
	type ChatConversationSummary,
	type ChatDeliveryStatus,
	type ChatDirection,
	type ChatMessageRecord,
	clearChatConversation,
	deleteChatMessage,
	listChatMessages,
	listChatSummaries,
	markChatRead,
	recordChatAttachmentMessage,
	sendChatMessage,
	updateChatMessageStatus,
} from '@/lib/chat-api'

function normalizePeer(peerEndpointId: string): string {
	return peerEndpointId.trim().toLowerCase()
}

interface ChatState {
	summariesByPeer: Record<string, ChatConversationSummary>
	messagesByPeer: Record<string, ChatMessageRecord[]>
	loadedPeers: Record<string, boolean>
	selectedPeerId: string | null
	activeViewPeerId: string | null
	totalUnread: number
	hydrateSummaries: () => Promise<void>
	selectPeer: (peerEndpointId: string | null) => Promise<void>
	setActiveViewPeer: (peerEndpointId: string | null) => void
	loadMessages: (peerEndpointId: string) => Promise<void>
	markRead: (peerEndpointId: string) => Promise<void>
	sendMessage: (
		peerEndpointId: string,
		text: string,
		retryMessageId?: string
	) => Promise<ChatMessageRecord>
	recordAttachmentMessage: (
		peerEndpointId: string,
		paths: string[],
		status?: ChatDeliveryStatus,
		error?: string | null
	) => Promise<ChatMessageRecord>
	updateMessageStatus: (
		peerEndpointId: string,
		messageId: string,
		status: ChatDeliveryStatus,
		error?: string | null,
		direction?: ChatDirection,
		expectedStatus?: ChatDeliveryStatus
	) => Promise<ChatMessageRecord | null>
	receiveIncoming: (
		message: ChatMessageRecord,
		markReadImmediately: boolean,
		isUpdate?: boolean
	) => void
	deleteMessage: (
		peerEndpointId: string,
		messageId: string,
		direction?: ChatDirection
	) => Promise<boolean>
	clearConversation: (peerEndpointId: string) => Promise<number>
}

export const useChatStore = create<ChatState>((set, get) => ({
	summariesByPeer: {},
	messagesByPeer: {},
	loadedPeers: {},
	selectedPeerId: null,
	activeViewPeerId: null,
	totalUnread: 0,

	hydrateSummaries: async () => {
		try {
			const list = await listChatSummaries()
			const summariesByPeer: Record<string, ChatConversationSummary> = {}
			for (const item of list) {
				summariesByPeer[normalizePeer(item.peerEndpointId)] = item
			}
			set({
				summariesByPeer,
				totalUnread: computeTotalUnread(summariesByPeer),
			})
		} catch (error) {
			console.error('Failed to hydrate chat summaries:', error)
		}
	},

	setActiveViewPeer: (peerEndpointId) => {
		set({
			activeViewPeerId: peerEndpointId ? normalizePeer(peerEndpointId) : null,
		})
	},

	selectPeer: async (peerEndpointId) => {
		if (!peerEndpointId) {
			set({ selectedPeerId: null, activeViewPeerId: null })
			return
		}
		const peer = normalizePeer(peerEndpointId)
		set({ selectedPeerId: peer })
		await get().loadMessages(peer)
		await get().markRead(peer)
	},

	loadMessages: async (peerEndpointId) => {
		const peer = normalizePeer(peerEndpointId)
		const messages = await listChatMessages(peer)
		set((state) => {
			const summariesByPeer = { ...state.summariesByPeer }
			const rebuilt = buildSummaryFromMessages(peer, messages)
			if (rebuilt) {
				summariesByPeer[peer] = rebuilt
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
				summariesByPeer,
				totalUnread: computeTotalUnread(summariesByPeer),
			}
		})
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
				totalUnread: computeTotalUnread(summariesByPeer),
			}
		})

		try {
			await markChatRead(peer)
		} catch (error) {
			console.error('Failed to mark chat conversation read:', error)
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
				totalUnread: computeTotalUnread(summariesByPeer),
			}
		})

		return record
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
				totalUnread: computeTotalUnread(summariesByPeer),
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
				totalUnread: computeTotalUnread(summariesByPeer),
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
				totalUnread: computeTotalUnread(summariesByPeer),
			}
		})

		if (markReadImmediately) {
			void markChatRead(peer).catch((error) => {
				console.error('Failed to acknowledge read state:', error)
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
				totalUnread: computeTotalUnread(summariesByPeer),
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
				summariesByPeer,
				totalUnread: computeTotalUnread(summariesByPeer),
			}
		})
		return removed
	},
}))
