import assert from 'node:assert/strict'
import test from 'node:test'
import { floatingDropPoint } from '../routes/float-coordinates.js'

test('Retina and GTK use the exact row under the drag, even on scaled displays', () => {
	const release = { x: 120, y: 148 }
	for (const scale of [1, 1.5, 2])
		assert.deepEqual(floatingDropPoint(release, false, scale), release)
})

test('WebView2 hit-testing converts physical client pixels once', () => {
	for (const scale of [1, 1.25, 1.5, 2])
		assert.deepEqual(
			floatingDropPoint({ x: 120 * scale, y: 148 * scale }, true, scale),
			{ x: 120, y: 148 }
		)
})
