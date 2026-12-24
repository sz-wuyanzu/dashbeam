import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
	CHAT_IMAGE_EXTENSIONS,
	clampImageBatch,
	dedupeImagePaths,
	formatBatchTotalBytes,
	isHeicImagePath,
	isSupportedChatImagePath,
	MAX_CHAT_IMAGES_PER_BATCH,
	shouldShowPhotoRationale,
} from './chat-images.js'

describe('chat-images helpers', () => {
	it('recognizes supported image extensions case-insensitively', () => {
		assert.equal(MAX_CHAT_IMAGES_PER_BATCH, 9)
		assert.ok(CHAT_IMAGE_EXTENSIONS.includes('heic'))
		assert.ok(CHAT_IMAGE_EXTENSIONS.includes('heif'))

		assert.equal(isSupportedChatImagePath('/tmp/photo.JPG'), true)
		assert.equal(isSupportedChatImagePath('/tmp/photo.heic'), true)
		assert.equal(isSupportedChatImagePath('C:\\Users\\a\\pic.HeIf'), true)
		assert.equal(isSupportedChatImagePath('/tmp/dir.png/noext'), false)
		assert.equal(isSupportedChatImagePath('/tmp/doc.pdf'), false)
		assert.equal(isSupportedChatImagePath('/tmp/video.mp4'), false)
	})

	it('detects HEIC/HEIF paths cleanly', () => {
		assert.equal(isHeicImagePath('/tmp/IMG_001.HEIC'), true)
		assert.equal(isHeicImagePath('/tmp/IMG_002.heif'), true)
		assert.equal(isHeicImagePath('/tmp/IMG_003.jpg'), false)
	})

	it('clamps incoming images to at most 9 per batch', () => {
		const res1 = clampImageBatch(
			['a', 'b'],
			['c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k']
		)
		assert.deepEqual(res1.accepted, ['c', 'd', 'e', 'f', 'g', 'h', 'i'])
		assert.equal(res1.droppedCount, 2)
		assert.equal(res1.remainingSlots, 0)

		const res2 = clampImageBatch(
			['1', '2', '3', '4', '5', '6', '7', '8', '9'],
			['10']
		)
		assert.deepEqual(res2.accepted, [])
		assert.equal(res2.droppedCount, 1)
		assert.equal(res2.remainingSlots, 0)

		const res3 = clampImageBatch([], ['1', '2', '3'])
		assert.deepEqual(res3.accepted, ['1', '2', '3'])
		assert.equal(res3.droppedCount, 0)
		assert.equal(res3.remainingSlots, 6)
	})

	it('deduplicates image paths preserving order', () => {
		assert.deepEqual(
			dedupeImagePaths(
				['/a.jpg', '/b.jpg'],
				['/b.jpg', '/c.jpg', '/c.jpg', '']
			),
			['/c.jpg']
		)
	})

	it('formats batch byte totals human-readably', () => {
		assert.equal(formatBatchTotalBytes(0), '0 B')
		assert.equal(formatBatchTotalBytes(-5), '0 B')
		assert.equal(formatBatchTotalBytes(512), '512 B')
		assert.equal(formatBatchTotalBytes(2048), '2.0 KB')
		assert.equal(formatBatchTotalBytes(3 * 1024 * 1024), '3.0 MB')
	})

	it('shows rationale dialog only when permission status is prompt', () => {
		assert.equal(shouldShowPhotoRationale('prompt'), true)
		assert.equal(shouldShowPhotoRationale('granted'), false)
		assert.equal(shouldShowPhotoRationale('limited'), false)
		assert.equal(shouldShowPhotoRationale('denied'), false)
		assert.equal(shouldShowPhotoRationale('permanently_denied'), false)
		assert.equal(shouldShowPhotoRationale('unavailable'), false)
	})
})
