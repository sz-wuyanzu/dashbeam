import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
	CHAT_MAX_TEXT_BYTES,
	formatChatTimestamp,
	getUtf8ByteLength,
	shouldSendOnKeyDown,
	splitTextSegments,
	validateChatDraft,
} from './chat.js'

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
		const segments = splitTextSegments('See https://en.wikipedia.org/wiki/Rust_(programming_language)')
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
})
