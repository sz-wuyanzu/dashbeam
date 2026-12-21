import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import {
	alignedOffsetForEdge,
	assignRemoteEdge,
	clampOffsetForEdge,
	computeLayoutBounds,
	computeParkedCursorPoint,
	computeScreenRects,
	computeSharedSeam,
	evaluateEdgeCrossing,
	getLogicalSize,
	snapDragPosition,
} from './kvm-layout.js'
import type { KvmEdge, KvmScreen } from './kvm-types.js'

const MAC_LOCAL: KvmScreen = {
	id: 'local-mac',
	name: 'MacBook Pro 14"',
	os: 'macos',
	isLocal: true,
	widthPx: 3024,
	heightPx: 1964,
	scaleFactor: 2,
	offset: 0,
	online: true,
	transport: 'direct',
	latencyMs: 0,
	authorized: true,
	enabled: true,
}

const WIN_4K: KvmScreen = {
	id: 'remote-win-4k',
	name: 'Studio Win Desktop',
	os: 'windows',
	isLocal: false,
	widthPx: 3840,
	heightPx: 2160,
	scaleFactor: 1.5,
	edge: 'right',
	offset: -229,
	online: true,
	transport: 'direct',
	latencyMs: 1.8,
	authorized: true,
	enabled: true,
}

const WIN_LAPTOP: KvmScreen = {
	id: 'remote-win-laptop',
	name: 'ThinkPad X1',
	os: 'windows',
	isLocal: false,
	widthPx: 1920,
	heightPx: 1080,
	scaleFactor: 1.25,
	edge: 'left',
	offset: 59,
	online: true,
	transport: 'direct',
	latencyMs: 2.4,
	authorized: true,
	enabled: true,
}

test('getLogicalSize preserves true display proportions using scaleFactor', () => {
	assert.deepEqual(getLogicalSize(MAC_LOCAL), { width: 1512, height: 982 })
	assert.deepEqual(getLogicalSize(WIN_4K), { width: 2560, height: 1440 })
	assert.deepEqual(getLogicalSize(WIN_LAPTOP), { width: 1536, height: 864 })
})

test('computeScreenRects anchors local at origin and places remotes flush against edges', () => {
	const { localRect, remoteRects } = computeScreenRects(MAC_LOCAL, [
		WIN_4K,
		WIN_LAPTOP,
	])
	assert.deepEqual(localRect, {
		id: 'local-mac',
		x: 0,
		y: 0,
		width: 1512,
		height: 982,
	})

	const rightRect = remoteRects.get(WIN_4K.id)
	assert.ok(rightRect)
	assert.equal(rightRect.x, 1512)
	assert.equal(rightRect.y, -229)

	const leftRect = remoteRects.get(WIN_LAPTOP.id)
	assert.ok(leftRect)
	assert.equal(leftRect.x, -1536)
	assert.equal(leftRect.y, 59)
})

test('clampOffsetForEdge keeps minimum crossing overlap along shared edge', () => {
	const localSize = getLogicalSize(MAC_LOCAL)
	const remoteSize = getLogicalSize(WIN_LAPTOP)
	const minClamped = clampOffsetForEdge(localSize, remoteSize, 'right', -9999)
	const maxClamped = clampOffsetForEdge(localSize, remoteSize, 'right', 9999)

	// Overlap at minClamped = (minClamped + remoteSize.height) - 0 >= 216 (25% of 864)
	assert.ok(minClamped + remoteSize.height >= 216)
	// Overlap at maxClamped = localSize.height - maxClamped >= 216
	assert.ok(localSize.height - maxClamped >= 216)
})

test('snapDragPosition snaps magnetically to edges and start/center/end detents', () => {
	const { localRect } = computeScreenRects(MAC_LOCAL, [])
	const remoteSize = getLogicalSize(WIN_4K)

	// Near right center -> snaps to right + center detent
	const centerSnap = snapDragPosition(localRect, remoteSize, {
		x: 1650,
		y: -210,
	})
	assert.equal(centerSnap.edge, 'right')
	assert.equal(centerSnap.detent, 'center')
	assert.equal(centerSnap.offset, Math.round((982 - 1440) / 2))
	assert.equal(centerSnap.guide?.orientation, 'horizontal')

	// Near top flush left -> snaps to top + start detent
	const topSnap = snapDragPosition(localRect, remoteSize, {
		x: 18,
		y: -1500,
	})
	assert.equal(topSnap.edge, 'top')
	assert.equal(topSnap.detent, 'start')
	assert.equal(topSnap.offset, 0)
	assert.equal(topSnap.guide?.orientation, 'vertical')

	// Far from any detent -> free offset alignment without detent guide
	const freeSnap = snapDragPosition(localRect, remoteSize, {
		x: -2600,
		y: -120,
	})
	assert.equal(freeSnap.edge, 'left')
	assert.equal(freeSnap.detent, null)
	assert.equal(freeSnap.guide, null)
	assert.equal(freeSnap.offset, -120)
})

test('assignRemoteEdge swaps edges cleanly when dragging onto an occupied edge', () => {
	const updated = assignRemoteEdge(
		[WIN_4K, WIN_LAPTOP],
		MAC_LOCAL,
		WIN_4K.id,
		'left',
		0
	)
	const win4k = updated.find((s) => s.id === WIN_4K.id)
	const winLaptop = updated.find((s) => s.id === WIN_LAPTOP.id)
	assert.equal(win4k?.edge, 'left')
	assert.equal(win4k?.offset, 0)
	// Previous occupant smoothly moves to the freed edge ('right') and centers
	assert.equal(winLaptop?.edge, 'right')
	assert.equal(
		winLaptop?.offset,
		alignedOffsetForEdge(
			getLogicalSize(MAC_LOCAL),
			getLogicalSize(WIN_LAPTOP),
			'right',
			'center'
		)
	)
})

test('computeSharedSeam and evaluateEdgeCrossing enforce 48px corner dead-zone and proportional height', () => {
	// Align 14" Mac (height 982) against bottom half of 4K Win (height 1440, offset = 982 - 1440 = -458)
	const bottomAligned4k: KvmScreen = {
		...WIN_4K,
		edge: 'right',
		offset: 982 - 1440,
	}
	const { localRect, remoteRects } = computeScreenRects(MAC_LOCAL, [
		bottomAligned4k,
	])
	const remoteRect = remoteRects.get(bottomAligned4k.id)!

	const seam = computeSharedSeam(localRect, remoteRect, 'right', 48)
	assert.equal(seam.overlapStart, 0)
	assert.equal(seam.overlapEnd, 982)
	assert.equal(seam.activeStart, 48)
	assert.equal(seam.activeEnd, 934)
	assert.equal(seam.deadZones.length, 2)

	// Top corner (y = 20) blocked by 48px dead-zone
	const topCorner = evaluateEdgeCrossing(
		localRect,
		remoteRect,
		'right',
		'local-to-remote',
		20,
		48
	)
	assert.equal(topCorner.allowed, false)
	assert.equal(topCorner.reason, 'corner_dead_zone')

	// Bottom corner (y = 960) blocked by 48px dead-zone
	const bottomCorner = evaluateEdgeCrossing(
		localRect,
		remoteRect,
		'right',
		'local-to-remote',
		960,
		48
	)
	assert.equal(bottomCorner.allowed, false)
	assert.equal(bottomCorner.reason, 'corner_dead_zone')

	// Midpoint of local Mac (y = 491) crosses into lower half of 4K monitor at exact logical y = 491
	const midCross = evaluateEdgeCrossing(
		localRect,
		remoteRect,
		'right',
		'local-to-remote',
		491,
		48
	)
	assert.equal(midCross.allowed, true)
	assert.equal(midCross.reason, 'ok')
	assert.equal(midCross.targetPoint.y, 491)
	// Relative to 4K monitor (-458..982), y = 491 is (491 - (-458)) / 1440 ≈ 0.659 (lower half)
	assert.ok(
		midCross.targetNormalized > 0.65 && midCross.targetNormalized < 0.67
	)

	// Returning from top portion of 4K monitor (y = -300, above Mac's top edge y = 0) is outside shared seam
	const aboveSeam = evaluateEdgeCrossing(
		localRect,
		remoteRect,
		'right',
		'remote-to-local',
		-300,
		48
	)
	assert.equal(aboveSeam.allowed, false)
	assert.equal(aboveSeam.reason, 'outside_seam')
})

test('computeParkedCursorPoint parks cursor cleanly near bottom-right corner', () => {
	const { localRect } = computeScreenRects(MAC_LOCAL, [])
	const parked = computeParkedCursorPoint(localRect, 18)
	assert.deepEqual(parked, { x: 1494, y: 964 })
})

test('computeLayoutBounds encloses local and remote displays with padding', () => {
	const { localRect, remoteRects } = computeScreenRects(MAC_LOCAL, [
		WIN_4K,
		WIN_LAPTOP,
	])
	const bounds = computeLayoutBounds(localRect, remoteRects, 200)
	assert.equal(bounds.minX, -1536 - 200)
	assert.equal(bounds.minY, -229 - 200)
	assert.equal(bounds.width, 1512 + 2560 - -1536 + 400)
})

function findRepoRoot(): string {
	let current = dirname(fileURLToPath(import.meta.url))
	while (true) {
		if (
			existsSync(join(current, 'package.json')) &&
			existsSync(join(current, 'src-tauri'))
		) {
			return current
		}
		const parent = dirname(current)
		if (parent === current) {
			throw new Error('Could not locate repository root')
		}
		current = parent
	}
}

interface ParityVectors {
	logicalSizes: Array<{
		widthPx: number
		heightPx: number
		scaleFactor: number
		expectedWidth: number
		expectedHeight: number
	}>
	snapCases: Array<{
		localW: number
		localH: number
		remoteW: number
		remoteH: number
		candidateX: number
		candidateY: number
		expectedEdge: KvmEdge
		expectedOffset: number
		expectedDetent: string | null
	}>
	crossingCases: Array<{
		localW: number
		localH: number
		remoteW: number
		remoteH: number
		edge: KvmEdge
		offset: number
		direction: 'local-to-remote' | 'remote-to-local'
		cursorAxisPos: number
		deadZonePx: number
		expectedAllowed: boolean
		expectedReason: string
	}>
}

const vectors = JSON.parse(
	readFileSync(
		join(findRepoRoot(), 'frontend/src/lib/kvm-parity-vectors.json'),
		'utf8'
	)
) as ParityVectors

test('TypeScript layout math matches the shared Rust parity vectors: logical sizes', () => {
	for (const v of vectors.logicalSizes) {
		assert.deepEqual(getLogicalSize(v), {
			width: v.expectedWidth,
			height: v.expectedHeight,
		})
	}
})

test('TypeScript layout math matches the shared Rust parity vectors: magnetic snapping', () => {
	for (const v of vectors.snapCases) {
		const localRect = {
			id: 'local',
			x: 0,
			y: 0,
			width: v.localW,
			height: v.localH,
		}
		const result = snapDragPosition(
			localRect,
			{ width: v.remoteW, height: v.remoteH },
			{ x: v.candidateX, y: v.candidateY }
		)
		const label = JSON.stringify(v)
		assert.equal(result.edge, v.expectedEdge, label)
		assert.equal(result.offset, v.expectedOffset, label)
		assert.equal(result.detent, v.expectedDetent, label)
	}
})

test('TypeScript layout math matches the shared Rust parity vectors: edge crossing', () => {
	for (const v of vectors.crossingCases) {
		const localRect = {
			id: 'local',
			x: 0,
			y: 0,
			width: v.localW,
			height: v.localH,
		}
		const remoteRect = {
			id: 'remote',
			width: v.remoteW,
			height: v.remoteH,
			x:
				v.edge === 'right'
					? v.localW
					: v.edge === 'left'
						? -v.remoteW
						: v.offset,
			y:
				v.edge === 'bottom'
					? v.localH
					: v.edge === 'top'
						? -v.remoteH
						: v.offset,
		}
		const result = evaluateEdgeCrossing(
			localRect,
			remoteRect,
			v.edge,
			v.direction,
			v.cursorAxisPos,
			v.deadZonePx
		)
		const label = JSON.stringify(v)
		assert.equal(result.allowed, v.expectedAllowed, label)
		assert.equal(result.reason, v.expectedReason, label)
	}
})
