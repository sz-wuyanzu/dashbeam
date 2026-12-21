import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
	applyIncomingChatUpdate,
	applyIncomingGroupChatUpdate,
	buildGroupSummaryFromMessages,
	buildMergedForwardChunks,
	buildSelectedMessagesCopyText,
	CHAT_MAX_MESSAGES_PER_PEER,
	CHAT_MAX_TEXT_BYTES,
	chatConversationKey,
	chatMessageSelectionKey,
	computeAlertableChatTotalUnread,
	computeAllChatTotalUnread,
	computeChatTotalUnread,
	filterChatMessageList,
	filterGroupMessageList,
	formatChatAttachmentLabel,
	formatChatMessagePreview,
	formatChatTimestamp,
	getGroupDeliveryCounts,
	getUtf8ByteLength,
	isChatConversationMuted,
	normalizeMutedChatConversations,
	shouldSendOnKeyDown,
	splitTextSegments,
	toggleMutedChatConversation,
	upsertGroupMessageList,
	validateChatDraft,
} from './chat.js'
import type {
	ChatGroupMessageRecord,
	ChatGroupRecord,
	ChatMessageRecord,
} from './chat-api.js'

describe('chat helpers', () => {
	it('validates empty and oversized UTF-8 drafts accurately', () => {
		assert.deepEqual(validateChatDraft('   \n '), {
			ok: false,
			reason: 'empty',
			bytes: 5,
		})

		const asciiOk = validateChatDraft('hello')
		assert.equal(asciiOk.ok, true)
		assert.equal(asciiOk.bytes, 5)

		// 3-byte UTF-8 CJK characters exceed byte limit earlier than char length.
		assert.equal(getUtf8ByteLength('你好'), 6)
		const tooLongCjk = '你'.repeat(Math.floor(CHAT_MAX_TEXT_BYTES / 3) + 1)
		const res = validateChatDraft(tooLongCjk)
		assert.equal(res.ok, false)
		if (!res.ok) {
			assert.equal(res.reason, 'too_long')
		}
	})

	it('splits http/https links cleanly from surrounding text', () => {
		const segments = splitTextSegments(
			'Visit https://example.com/path?a=1, or http://localhost:3000.'
		)
		assert.deepEqual(segments, [
			{ type: 'text', value: 'Visit ' },
			{ type: 'url', value: 'https://example.com/path?a=1' },
			{ type: 'text', value: ', or ' },
			{ type: 'url', value: 'http://localhost:3000' },
			{ type: 'text', value: '.' },
		])
	})

	it('keeps balanced parens in URLs', () => {
		const segments = splitTextSegments(
			'See https://en.wikipedia.org/wiki/Rust_(programming_language)'
		)
		assert.deepEqual(segments, [
			{ type: 'text', value: 'See ' },
			{
				type: 'url',
				value: 'https://en.wikipedia.org/wiki/Rust_(programming_language)',
			},
		])
	})

	it('sends on Enter only when not composing or modified', () => {
		assert.equal(
			shouldSendOnKeyDown({
				key: 'Enter',
				shiftKey: false,
				ctrlKey: false,
				metaKey: false,
				altKey: false,
			}),
			true
		)
		assert.equal(
			shouldSendOnKeyDown({
				key: 'Enter',
				shiftKey: true,
				ctrlKey: false,
				metaKey: false,
				altKey: false,
			}),
			false
		)
		assert.equal(
			shouldSendOnKeyDown({
				key: 'Enter',
				shiftKey: false,
				ctrlKey: false,
				metaKey: false,
				altKey: false,
				nativeEvent: { isComposing: true },
			}),
			false
		)
	})

	it('formats timestamps as HH:mm:ss', () => {
		const sample = new Date(2026, 0, 1, 9, 5, 3).getTime()
		assert.equal(formatChatTimestamp(sample), '09:05:03')
	})

	it('formats localized attachment and text message previews', () => {
		const labels = {
			imageLabel: '[图片]',
			fileLabel: '[文件]',
			multiName: (name: string, count: number) => `${name} 等 ${count} 项`,
		}
		assert.equal(
			formatChatAttachmentLabel(
				'image',
				{ name: 'shot.png', itemCount: 1 },
				labels
			),
			'[图片] shot.png'
		)
		assert.equal(
			formatChatMessagePreview(
				{
					text: '[File] doc.pdf (+2)',
					kind: 'file',
					attachment: { name: 'doc.pdf', itemCount: 3 },
				},
				labels
			),
			'[文件] doc.pdf 等 3 项'
		)
		assert.equal(
			formatChatMessagePreview(
				{ text: 'hello\n  world', kind: 'text', attachment: null },
				labels
			),
			'hello world'
		)
	})

	it('updates incoming attachments without double-counting unread/total or clobbering newer lastMessage', () => {
		const peer = 'peer-a'
		const initialAttachment: ChatMessageRecord = {
			id: 'att-1',
			peerEndpointId: peer,
			direction: 'receive',
			text: '[Image] clip.png',
			createdAt: 100,
			status: 'sending',
			unread: true,
			kind: 'image',
			attachment: {
				name: 'clip.png',
				itemCount: 1,
				totalBytes: 2048,
				paths: [],
				thumbnailDataUrl: 'data:image/jpeg;base64,abc',
			},
		}
		const first = applyIncomingChatUpdate({
			peer,
			rawMessage: initialAttachment,
			existingMessages: [],
			isPeerLoaded: false,
			markReadImmediately: false,
			isUpdate: false,
		})
		assert.equal(first.summary.unreadCount, 1)
		assert.equal(first.summary.totalCount, 1)
		assert.equal(first.summary.lastMessage?.status, 'sending')

		// Newer text message arrives while attachment is still downloading (unloaded peer).
		const newerText: ChatMessageRecord = {
			id: 'txt-2',
			peerEndpointId: peer,
			direction: 'receive',
			text: 'sent you an image',
			createdAt: 200,
			status: 'delivered',
			unread: true,
			kind: 'text',
		}
		const second = applyIncomingChatUpdate({
			peer,
			rawMessage: newerText,
			existingMessages: first.messages,
			prevSummary: first.summary,
			isPeerLoaded: false,
			markReadImmediately: false,
			isUpdate: false,
		})
		assert.equal(second.summary.unreadCount, 2)
		assert.equal(second.summary.totalCount, 2)
		assert.equal(second.summary.lastMessage?.id, 'txt-2')

		// Attachment finishes downloading (`isUpdate: true`); counts and newer lastMessage stay intact.
		const deliveredAttachment: ChatMessageRecord = {
			...initialAttachment,
			status: 'delivered',
			attachment: {
				name: 'clip.png',
				itemCount: 1,
				totalBytes: 2048,
				paths: ['/tmp/clip.png'],
				thumbnailDataUrl: 'data:image/jpeg;base64,abc',
			},
		}
		const third = applyIncomingChatUpdate({
			peer,
			rawMessage: deliveredAttachment,
			existingMessages: second.messages,
			prevSummary: second.summary,
			isPeerLoaded: false,
			markReadImmediately: false,
			isUpdate: true,
		})
		assert.equal(third.summary.unreadCount, 2)
		assert.equal(third.summary.totalCount, 2)
		assert.equal(third.summary.lastMessage?.id, 'txt-2')
		assert.equal(
			third.messages.find((m) => m.id === 'att-1')?.attachment?.paths[0],
			'/tmp/clip.png'
		)
		assert.equal(computeChatTotalUnread({ [peer]: third.summary }), 2)
	})

	it('scopes incoming updates and deletions by direction when message IDs collide', () => {
		const peer = 'peer-b'
		const outgoing: ChatMessageRecord = {
			id: 'shared-1',
			peerEndpointId: peer,
			direction: 'send',
			text: '[File] a.zip',
			createdAt: 100,
			status: 'delivered',
			unread: false,
			kind: 'file',
		}
		const incoming: ChatMessageRecord = {
			id: 'shared-1',
			peerEndpointId: peer,
			direction: 'receive',
			text: '[File] a.zip',
			createdAt: 110,
			status: 'delivered',
			unread: true,
			kind: 'file',
		}
		const res = applyIncomingChatUpdate({
			peer,
			rawMessage: incoming,
			existingMessages: [outgoing],
			isPeerLoaded: true,
			markReadImmediately: false,
		})
		assert.equal(res.messages.length, 2)
		const afterDelete = filterChatMessageList(res.messages, 'shared-1', 'send')
		assert.equal(afterDelete.length, 1)
		assert.equal(afterDelete[0].direction, 'receive')
	})

	it('updates outgoing queued message status to delivered without incrementing unread count', () => {
		const peer = 'peer-c'
		const queued: ChatMessageRecord = {
			id: 'q-1',
			peerEndpointId: peer,
			direction: 'send',
			text: 'hello offline',
			createdAt: 100,
			status: 'queued',
			unread: false,
			kind: 'text',
		}
		const delivered: ChatMessageRecord = {
			...queued,
			status: 'delivered',
		}
		const res = applyIncomingChatUpdate({
			peer,
			rawMessage: delivered,
			existingMessages: [queued],
			prevSummary: {
				peerEndpointId: peer,
				lastMessage: queued,
				unreadCount: 0,
				totalCount: 1,
			},
			isPeerLoaded: true,
			markReadImmediately: false,
			isUpdate: true,
		})
		assert.equal(res.messages.length, 1)
		assert.equal(res.messages[0].status, 'delivered')
		assert.equal(res.summary.unreadCount, 0)
		assert.equal(res.summary.totalCount, 1)
	})
})

describe('group chat helpers', () => {
	const sampleGroup: ChatGroupRecord = {
		id: 'grp-1',
		name: 'Release Team',
		createdBy: 'self-ep',
		createdAt: 1000,
		updatedAt: 1000,
		version: 1,
		members: [
			{ endpointId: 'self-ep', displayName: 'MacBook', deviceType: 'desktop' },
			{ endpointId: 'peer-a', displayName: 'Phone', deviceType: 'mobile' },
			{ endpointId: 'peer-b', displayName: 'Windows', deviceType: 'desktop' },
		],
		left: false,
	}

	it('tallies per-member group delivery counts accurately', () => {
		assert.deepEqual(
			getGroupDeliveryCounts([
				{ endpointId: 'a', status: 'delivered' },
				{ endpointId: 'b', status: 'delivered' },
				{ endpointId: 'c', status: 'queued' },
				{ endpointId: 'd', status: 'sending' },
				{ endpointId: 'e', status: 'failed', error: 'timeout' },
				{ endpointId: 'f', status: 'unpaired', error: 'not paired' },
			]),
			{
				total: 6,
				delivered: 2,
				queued: 1,
				sending: 1,
				failed: 1,
				unpaired: 1,
			}
		)
	})

	it('updates incoming group attachments without double-counting or clobbering newer lastMessage', () => {
		const initialAtt: ChatGroupMessageRecord = {
			id: 'gatt-1',
			groupId: 'grp-1',
			senderEndpointId: 'peer-a',
			senderName: 'Phone',
			direction: 'receive',
			text: '[Image] screen.png',
			createdAt: 100,
			status: 'sending',
			unread: true,
			kind: 'image',
			attachment: {
				name: 'screen.png',
				itemCount: 1,
				totalBytes: 4096,
				paths: [],
				thumbnailDataUrl: 'data:image/jpeg;base64,xyz',
			},
			deliveries: [],
		}
		const first = applyIncomingGroupChatUpdate({
			groupId: 'grp-1',
			fallbackGroupName: 'Release Team',
			rawMessage: initialAtt,
			existingMessages: [],
			isGroupLoaded: false,
			markReadImmediately: false,
			isUpdate: false,
		})
		assert.equal(first.summary.unreadCount, 1)
		assert.equal(first.summary.totalCount, 1)
		assert.equal(first.summary.group.name, 'Release Team')

		const newerText: ChatGroupMessageRecord = {
			id: 'gtxt-2',
			groupId: 'grp-1',
			senderEndpointId: 'peer-b',
			senderName: 'Windows',
			direction: 'receive',
			text: 'build green',
			createdAt: 200,
			status: 'delivered',
			unread: true,
			kind: 'text',
			deliveries: [],
		}
		const second = applyIncomingGroupChatUpdate({
			groupId: 'grp-1',
			rawMessage: newerText,
			existingMessages: first.messages,
			prevSummary: first.summary,
			isGroupLoaded: false,
			markReadImmediately: false,
			isUpdate: false,
		})
		assert.equal(second.summary.unreadCount, 2)
		assert.equal(second.summary.totalCount, 2)
		assert.equal(second.summary.lastMessage?.id, 'gtxt-2')

		// Attachment finishes downloading (`isUpdate: true`)
		const third = applyIncomingGroupChatUpdate({
			groupId: 'grp-1',
			rawMessage: {
				...initialAtt,
				status: 'delivered',
				attachment: {
					...initialAtt.attachment!,
					paths: ['/tmp/screen.png'],
				},
			},
			existingMessages: second.messages,
			prevSummary: second.summary,
			isGroupLoaded: false,
			markReadImmediately: false,
			isUpdate: true,
		})
		assert.equal(third.summary.unreadCount, 2)
		assert.equal(third.summary.totalCount, 2)
		assert.equal(third.summary.lastMessage?.id, 'gtxt-2')
		assert.equal(
			third.messages.find((m) => m.id === 'gatt-1')?.attachment?.paths[0],
			'/tmp/screen.png'
		)

		assert.equal(
			computeAllChatTotalUnread(
				{
					'peer-a': {
						peerEndpointId: 'peer-a',
						lastMessage: null,
						unreadCount: 3,
						totalCount: 3,
					},
				},
				{ 'grp-1': third.summary }
			),
			5
		)
	})

	it('preserves pending outgoing group messages on cap overflow and scopes deletions by direction', () => {
		const pendingMsg: ChatGroupMessageRecord = {
			id: 'pending-1',
			groupId: 'grp-1',
			senderEndpointId: 'self-ep',
			senderName: 'MacBook',
			direction: 'send',
			text: 'queued offline',
			createdAt: 1,
			status: 'queued',
			unread: false,
			kind: 'text',
			deliveries: [{ endpointId: 'peer-a', status: 'queued' }],
		}
		let list: ChatGroupMessageRecord[] = [pendingMsg]
		for (let i = 0; i < CHAT_MAX_MESSAGES_PER_PEER + 5; i++) {
			list = upsertGroupMessageList(list, {
				id: `msg-${i}`,
				groupId: 'grp-1',
				senderEndpointId: 'peer-a',
				senderName: 'Phone',
				direction: 'receive',
				text: `hello ${i}`,
				createdAt: 10 + i,
				status: 'delivered',
				unread: true,
				kind: 'text',
				deliveries: [],
			})
		}
		assert.equal(list.length, CHAT_MAX_MESSAGES_PER_PEER)
		assert.ok(list.some((m) => m.id === 'pending-1'))

		// Direction-scoped filter
		const collidingOut: ChatGroupMessageRecord = {
			...pendingMsg,
			id: 'dup-id',
			direction: 'send',
		}
		const collidingIn: ChatGroupMessageRecord = {
			...pendingMsg,
			id: 'dup-id',
			direction: 'receive',
			senderEndpointId: 'peer-a',
		}
		const filtered = filterGroupMessageList(
			[collidingOut, collidingIn],
			'dup-id',
			'send'
		)
		assert.equal(filtered.length, 1)
		assert.equal(filtered[0].direction, 'receive')

		const summary = buildGroupSummaryFromMessages(sampleGroup, filtered)
		assert.equal(summary.totalCount, 1)
		assert.equal(summary.unreadCount, 0)
		assert.equal(summary.lastMessage?.id, 'dup-id')
	})

	it('normalizes, checks, and toggles per-conversation DND keys cleanly', () => {
		assert.equal(chatConversationKey('direct', 'Peer-ABC'), 'direct:peer-abc')
		assert.equal(chatConversationKey('group', 'Grp-01'), 'group:Grp-01')

		const normalized = normalizeMutedChatConversations([
			'DIRECT:Peer-A',
			'direct:peer-a',
			'group:grp-1',
			'group:grp-1',
			'invalid:foo',
			'direct:   ',
			42,
			null,
		])
		assert.deepEqual(normalized, ['direct:peer-a', 'group:grp-1'])

		assert.equal(isChatConversationMuted(normalized, 'direct', 'PEER-A'), true)
		assert.equal(isChatConversationMuted(normalized, 'direct', 'peer-b'), false)
		assert.equal(isChatConversationMuted(normalized, 'group', 'grp-1'), true)
		assert.equal(isChatConversationMuted(normalized, 'group', 'grp-2'), false)

		const afterMute = toggleMutedChatConversation(
			normalized,
			'direct',
			'Peer-B',
			true
		)
		assert.deepEqual(afterMute, [
			'direct:peer-a',
			'group:grp-1',
			'direct:peer-b',
		])

		const afterUnmute = toggleMutedChatConversation(
			afterMute,
			'group',
			'grp-1',
			false
		)
		assert.deepEqual(afterUnmute, ['direct:peer-a', 'direct:peer-b'])

		const toggledOff = toggleMutedChatConversation(
			afterUnmute,
			'direct',
			'PEER-A'
		)
		assert.deepEqual(toggledOff, ['direct:peer-b'])
	})

	it('excludes muted direct and group conversations from alertable unread totals', () => {
		const summariesByPeer = {
			'peer-a': {
				peerEndpointId: 'peer-a',
				lastMessage: null,
				unreadCount: 4,
				totalCount: 4,
			},
			'peer-b': {
				peerEndpointId: 'peer-b',
				lastMessage: null,
				unreadCount: 2,
				totalCount: 2,
			},
		}
		const groupsById = {
			'grp-1': {
				group: sampleGroup,
				lastMessage: null,
				unreadCount: 5,
				totalCount: 5,
			},
			'grp-2': {
				group: { ...sampleGroup, id: 'grp-2', name: 'Ops' },
				lastMessage: null,
				unreadCount: 3,
				totalCount: 3,
			},
		}

		assert.equal(
			computeAlertableChatTotalUnread(summariesByPeer, groupsById, []),
			14
		)
		assert.equal(
			computeAlertableChatTotalUnread(summariesByPeer, groupsById, [
				'direct:peer-a',
				'group:grp-1',
			]),
			5
		)
	})

	it('generates direction-scoped selection keys and formats batch copy text', () => {
		assert.equal(
			chatMessageSelectionKey({ id: 'm1', direction: 'send' }),
			'send:m1'
		)
		assert.equal(
			chatMessageSelectionKey({ id: 'm1', direction: 'receive' }),
			'receive:m1'
		)

		const copyText = buildSelectedMessagesCopyText([
			{ sender: 'MacBook', timeLabel: '10:00:01', body: 'Hello team' },
			{ sender: 'Phone', timeLabel: '10:00:05', body: '[Image] shot.png' },
		])
		assert.equal(
			copyText,
			'MacBook (10:00:01):\nHello team\n\nPhone (10:00:05):\n[Image] shot.png'
		)
	})

	it('builds merged forward transcripts and splits oversized transcripts within UTF-8 byte limits', () => {
		const small = buildMergedForwardChunks({
			header: '[Forwarded from Team · 2 messages]',
			entries: [
				{ sender: 'Alice', timeLabel: '09:00:00', body: 'First line' },
				{ sender: 'Bob', timeLabel: '09:01:00', body: 'Line 1\nLine 2' },
			],
		})
		assert.equal(small.length, 1)
		assert.ok(small[0].startsWith('[Forwarded from Team · 2 messages]\n'))
		assert.ok(small[0].includes('Alice (09:00:00): First line'))
		assert.ok(small[0].includes('Bob (09:01:00):\nLine 1\nLine 2'))

		// Force multi-chunk splitting with a tight maxBytes cap
		const chunked = buildMergedForwardChunks({
			header: '[Merged]',
			entries: [
				{ sender: 'A', timeLabel: '10:00:00', body: '你好世界'.repeat(12) },
				{ sender: 'B', timeLabel: '10:01:00', body: '测试消息'.repeat(12) },
				{ sender: 'C', timeLabel: '10:02:00', body: '最后一条'.repeat(12) },
			],
			maxBytes: 220,
		})
		assert.ok(chunked.length >= 3)
		for (const [idx, chunk] of chunked.entries()) {
			assert.ok(
				getUtf8ByteLength(chunk) <= 220,
				`chunk ${idx} exceeded 220 bytes: ${getUtf8ByteLength(chunk)}`
			)
			assert.ok(chunk.startsWith(`[Merged] (${idx + 1}/${chunked.length})\n`))
		}
	})
})
