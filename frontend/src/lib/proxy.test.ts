import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
	buildProxyConfigArg,
	isSocksProxyUrl,
	isValidProxyUrl,
} from './proxy-config.js'

describe('proxy helpers', () => {
	it('validates http and https proxy URLs and rejects socks or invalid URLs', () => {
		assert.equal(isValidProxyUrl('http://127.0.0.1:7890'), true)
		assert.equal(isValidProxyUrl('https://proxy.example.com:8443'), true)
		assert.equal(isValidProxyUrl('socks5://127.0.0.1:1080'), false)
		assert.equal(isValidProxyUrl('http://'), false)
		assert.equal(isValidProxyUrl('127.0.0.1:7890'), false)
		assert.equal(isSocksProxyUrl('socks5://127.0.0.1:1080'), true)
		assert.equal(isSocksProxyUrl('http://127.0.0.1:7890'), false)
	})

	it('builds IPC args for system, direct, and custom proxy modes', () => {
		assert.deepEqual(
			buildProxyConfigArg({
				proxyMode: 'system',
				proxyUrl: 'http://127.0.0.1:7890',
			}),
			{ mode: 'system', url: null }
		)
		assert.deepEqual(
			buildProxyConfigArg({ proxyMode: 'direct', proxyUrl: '' }),
			{ mode: 'direct', url: null }
		)
		assert.deepEqual(
			buildProxyConfigArg({
				proxyMode: 'custom',
				proxyUrl: '  http://127.0.0.1:1082  ',
			}),
			{ mode: 'custom', url: 'http://127.0.0.1:1082' }
		)
	})
})
