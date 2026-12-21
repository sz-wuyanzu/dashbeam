import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import {
	clampDragDeltaY,
	computeDragSiblingShift,
	computeDragTargetIndex,
	DEFAULT_WORKBENCH_NAV_ORDER,
	mergeVisibleWorkbenchNavOrder,
	normalizeWorkbenchNavOrder,
	PINNED_WORKBENCH_NAV_ID,
	reorderList,
	sortWorkbenchNavItems,
} from './workbench-nav.js'

const LOCALES = ['en', 'zh-CN', 'zh-TW'] as const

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

test('normalizeWorkbenchNavOrder falls back to default and sanitizes corrupted input', () => {
	assert.deepEqual(normalizeWorkbenchNavOrder(undefined), [
		...DEFAULT_WORKBENCH_NAV_ORDER,
	])
	assert.deepEqual(normalizeWorkbenchNavOrder(null), [
		...DEFAULT_WORKBENCH_NAV_ORDER,
	])
	assert.deepEqual(
		normalizeWorkbenchNavOrder([
			'/',
			'/hosts',
			123,
			'/unknown',
			'/hosts',
			'/chat',
		]),
		['/hosts', '/chat', '/otp', '/kvm']
	)
	assert.deepEqual(
		normalizeWorkbenchNavOrder(['/hosts', '/kvm'], ['/chat', '/hosts']),
		['/hosts', '/chat']
	)
})

test('mergeVisibleWorkbenchNavOrder preserves hidden platform entries in place', () => {
	// e.g. Linux desktop where /kvm is hidden, visible modules are ['/chat', '/otp', '/hosts']
	const savedWithHiddenKvm = ['/chat', '/otp', '/kvm', '/hosts']
	const nextVisible = ['/hosts', '/chat', '/otp']
	assert.deepEqual(
		mergeVisibleWorkbenchNavOrder(savedWithHiddenKvm, nextVisible),
		['/hosts', '/chat', '/kvm', '/otp']
	)

	// Reordering when all modules are visible commits the exact visible order
	assert.deepEqual(
		mergeVisibleWorkbenchNavOrder(DEFAULT_WORKBENCH_NAV_ORDER, [
			'/kvm',
			'/hosts',
			'/chat',
			'/otp',
		]),
		['/kvm', '/hosts', '/chat', '/otp']
	)

	// Ignores pinned '/' and unknown IDs
	assert.deepEqual(
		mergeVisibleWorkbenchNavOrder(
			['/hosts', '/kvm', '/otp', '/chat'],
			['/', '/chat', '/bogus', '/hosts']
		),
		['/chat', '/kvm', '/otp', '/hosts']
	)
})

test('sortWorkbenchNavItems keeps overview (/) permanently pinned first', () => {
	const items = [
		{ to: '/hosts', label: 'Hosts' },
		{ to: '/kvm', label: 'KVM' },
		{ to: PINNED_WORKBENCH_NAV_ID, label: 'Overview' },
		{ to: '/chat', label: 'Chat' },
		{ to: '/otp', label: 'Mailbox' },
	]

	const sorted = sortWorkbenchNavItems(items, [
		'/hosts',
		'/',
		'/chat',
		'/kvm',
		'/otp',
	])
	assert.deepEqual(
		sorted.map((item) => item.to),
		['/', '/hosts', '/chat', '/kvm', '/otp']
	)

	// Unexpected new module items still appear deterministically after saved items
	const withExtra = sortWorkbenchNavItems(
		[...items, { to: '/notes', label: 'Notes' }],
		['/kvm', '/chat']
	)
	assert.deepEqual(
		withExtra.map((item) => item.to),
		['/', '/kvm', '/chat', '/hosts', '/otp', '/notes']
	)
})

test('reorderList moves items immutably and ignores invalid indices', () => {
	const source = ['/chat', '/otp', '/kvm', '/hosts']
	assert.deepEqual(reorderList(source, 0, 2), [
		'/otp',
		'/kvm',
		'/chat',
		'/hosts',
	])
	assert.deepEqual(reorderList(source, 3, 1), [
		'/chat',
		'/hosts',
		'/otp',
		'/kvm',
	])
	assert.deepEqual(reorderList(source, 1, 1), source)
	assert.deepEqual(reorderList(source, -1, 2), source)
	assert.deepEqual(reorderList(source, 0, 99), source)
	assert.deepEqual(source, ['/chat', '/otp', '/kvm', '/hosts'])
})

test('computeDragTargetIndex resolves slots with hysteresis and bounds', () => {
	const centers = [100, 160, 220, 280]

	// Deadband around midpoint (130 +/- 4) prevents flicker
	assert.equal(computeDragTargetIndex(132, centers, 0, 4), 0)
	assert.equal(computeDragTargetIndex(134, centers, 0, 4), 1)
	assert.equal(computeDragTargetIndex(128, centers, 1, 4), 1)
	assert.equal(computeDragTargetIndex(125, centers, 1, 4), 0)

	// Fast jump across multiple slots
	assert.equal(computeDragTargetIndex(270, centers, 0, 4), 3)
	assert.equal(computeDragTargetIndex(90, centers, 3, 4), 0)

	// Cannot move past bounds (index 0 keeps overview strictly above)
	assert.equal(computeDragTargetIndex(-50, centers, 0, 4), 0)
	assert.equal(computeDragTargetIndex(999, centers, 3, 4), 3)

	// Single item or empty list edge cases
	assert.equal(computeDragTargetIndex(200, [100], 0, 4), 0)
	assert.equal(computeDragTargetIndex(200, [], 0, 4), 0)
})

test('computeDragSiblingShift and clampDragDeltaY compute exact slot offsets', () => {
	const slotTops = [80, 136, 194, 250]

	// Dragging index 0 down to targetIndex 2 shifts indices 1 and 2 upward
	assert.equal(computeDragSiblingShift(0, 0, 2, slotTops), 0)
	assert.equal(computeDragSiblingShift(1, 0, 2, slotTops), 80 - 136)
	assert.equal(computeDragSiblingShift(2, 0, 2, slotTops), 136 - 194)
	assert.equal(computeDragSiblingShift(3, 0, 2, slotTops), 0)

	// Dragging index 3 up to targetIndex 1 shifts indices 1 and 2 downward
	assert.equal(computeDragSiblingShift(0, 3, 1, slotTops), 0)
	assert.equal(computeDragSiblingShift(1, 3, 1, slotTops), 194 - 136)
	assert.equal(computeDragSiblingShift(2, 3, 1, slotTops), 250 - 194)
	assert.equal(computeDragSiblingShift(3, 3, 1, slotTops), 0)

	// No-op when target equals source
	assert.equal(computeDragSiblingShift(1, 1, 1, slotTops), 0)

	// Clamp vertical drag delta within reorderable slot band +/- overscroll
	assert.equal(clampDragDeltaY(-500, 1, slotTops, 4), 80 - 136 - 4)
	assert.equal(clampDragDeltaY(500, 1, slotTops, 4), 250 - 136 + 4)
	assert.equal(clampDragDeltaY(32, 1, slotTops, 4), 32)
})

test('nav.dragToReorderHint exists across en, zh-CN, and zh-TW locales', () => {
	const root = findRepoRoot()
	for (const locale of LOCALES) {
		const path = join(root, 'frontend/src/locales', locale, 'common.json')
		const json = JSON.parse(readFileSync(path, 'utf8')) as Record<string, any>
		const hint = json?.nav?.dragToReorderHint
		assert.equal(
			typeof hint,
			'string',
			`${locale}: missing nav.dragToReorderHint`
		)
		assert.ok(hint.trim().length > 0, `${locale}: empty nav.dragToReorderHint`)
	}
})
