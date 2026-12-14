import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
	applyIncomingChatUpdate,
	CHAT_MAX_TEXT_BYTES,
	computeChatTotalUnread,
	filterChatMessageList,
	formatChatAttachmentLabel,
	formatChatMessagePreview,
	formatChatTimestamp,
	getUtf8ByteLength,
	shouldSendOnKeyDown,
	splitTextSegments,
	validateChatDraft,
} from './chat.js'
import type { ChatMessageRecord } from './chat-api.js'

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
