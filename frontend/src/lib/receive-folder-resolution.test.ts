import assert from 'node:assert/strict'
import { test } from 'node:test'
import {
	resolveSavePath,
	savePathAfterDefaultChange,
} from './receive-folder-resolution.js'

const DOWNLOADS = '/Users/me/Downloads'

test('with nothing set the system Downloads folder is used', () => {
	const result = resolveSavePath('', '', DOWNLOADS)
	assert.equal(result.path, DOWNLOADS)
	assert.equal(result.source, 'downloads')
	assert.equal(result.isDownloads, true)
})

test('a default folder from settings is used instead of Downloads', () => {
	const result = resolveSavePath('', '/Volumes/Work/Inbox', DOWNLOADS)
	assert.equal(result.path, '/Volumes/Work/Inbox')
	assert.equal(result.source, 'default')
	assert.equal(result.isDownloads, false)
})

test('a folder picked on the page wins over the default folder', () => {
	const result = resolveSavePath('/tmp/once', '/Volumes/Work/Inbox', DOWNLOADS)
	assert.equal(result.path, '/tmp/once')
	assert.equal(result.source, 'picked')
})

test('a default folder made only of spaces is treated as unset', () => {
	const result = resolveSavePath(null, '   ', DOWNLOADS)
	assert.equal(result.source, 'downloads')
})

test('without Downloads and without a default there is no folder', () => {
	const result = resolveSavePath(null, null, null)
	assert.equal(result.path, '')
	assert.equal(result.source, 'none')
})

test('the page follows a change of the default folder', () => {
	const before = resolveSavePath('', '/old/default', DOWNLOADS)
	const after = savePathAfterDefaultChange(before, '/new/default', DOWNLOADS)
	assert.equal(after.path, '/new/default')
	assert.equal(after.source, 'default')
})

test('clearing the default folder returns the page to Downloads', () => {
	const before = resolveSavePath('', '/old/default', DOWNLOADS)
	const after = savePathAfterDefaultChange(before, '', DOWNLOADS)
	assert.equal(after.path, DOWNLOADS)
	assert.equal(after.source, 'downloads')
})

test('a folder picked on the page is not overridden by a change of the default', () => {
	const before = resolveSavePath('/tmp/once', '/old/default', DOWNLOADS)
	const after = savePathAfterDefaultChange(before, '/new/default', DOWNLOADS)
	assert.equal(after.path, '/tmp/once')
	assert.equal(after.source, 'picked')
})

test('a page already on Downloads follows a new default folder', () => {
	const before = resolveSavePath('', '', DOWNLOADS)
	const after = savePathAfterDefaultChange(before, '/new/default', DOWNLOADS)
	assert.equal(after.path, '/new/default')
	assert.equal(after.source, 'default')
})
