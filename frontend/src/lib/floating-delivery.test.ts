import { upsertChatMessageList, CHAT_MAX_MESSAGES_PER_PEER } from './chat.js'
import assert from 'node:assert/strict'
import test from 'node:test'
import type { ChatMessageRecord } from './chat-api.js'
import {
	canStartFloatingShare,
	nextFloatingAttachment,
} from './floating-delivery.js'

test('floating sends preserve user drafts and live or starting transfers', () => {
	const idle = {
		viewState: 'IDLE' as const,
		isLoading: false,
		isBroadcastMode: false,
		ticket: null,
		selectedPaths: [],
	}
	assert.ok(canStartFloatingShare(idle))
	assert.ok(
		canStartFloatingShare({
			...idle,
			viewState: 'SUCCESS',
			ticket: 'retired',
			selectedPaths: ['prior'],
		})
	)
	for (const pending of [
		{ selectedPaths: ['draft'] },
		{ ticket: 'live' },
		{ isLoading: true },
		{ isBroadcastMode: true },
		{ viewState: 'TRANSPORTING' as const },
	])
		assert.equal(canStartFloatingShare({ ...idle, ...pending }), false)
})

test('attachment drain picks oldest online outgoing file without touching the text outbox', () => {
	const msg: ChatMessageRecord = {
		id: 'ready',
		kind: 'image',
		direction: 'send',
		text: 'image',
		createdAt: 3,
		status: 'queued',
		unread: false,
		peerEndpointId: 'b',
	}
	const rows = {
		a: [{ ...msg, peerEndpointId: 'a', id: 'offline', createdAt: 1 }],
		b: [
			{ ...msg, kind: 'text' as const, createdAt: 0 },
			{ ...msg, direction: 'receive' as const, createdAt: 0 },
			{ ...msg, id: 'skip', createdAt: 0 },
			{ ...msg, id: 'later', createdAt: 8 },
			msg,
		],
	}
	assert.equal(
		nextFloatingAttachment(rows, new Set(['b']), new Set(['skip']))?.id,
		'ready'
	)
	assert.equal(nextFloatingAttachment(rows, new Set(), new Set()), undefined)
})

test('a full chat history cannot hide a queued attachment from the live drain', () => {
	const queued: ChatMessageRecord = {
		id: 'keep',
		peerEndpointId: 'peer',
		kind: 'file',
		text: 'file',
		createdAt: 0,
		status: 'queued',
		direction: 'send',
		unread: false,
	}
	let rows = [queued]
	for (let i = 0; i < CHAT_MAX_MESSAGES_PER_PEER; i++)
		rows = upsertChatMessageList(rows, {
			...queued,
			id: `new-${i}`,
			direction: 'receive',
			status: 'delivered',
		})
	assert.equal(rows.length, CHAT_MAX_MESSAGES_PER_PEER)
	assert.equal(
		nextFloatingAttachment({ peer: rows }, new Set(['peer']), new Set())?.id,
		'keep'
	)
	assert.equal(rows[1].id, 'new-1')
})
