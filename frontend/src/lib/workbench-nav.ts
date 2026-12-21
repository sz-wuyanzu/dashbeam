export const PINNED_WORKBENCH_NAV_ID = '/' as const

export const DEFAULT_WORKBENCH_NAV_ORDER = [
	'/chat',
	'/otp',
	'/kvm',
	'/hosts',
] as const

export type ReorderableWorkbenchNavId =
	(typeof DEFAULT_WORKBENCH_NAV_ORDER)[number]

/**
 * Normalizes a persisted navigation order against the allowed module IDs.
 * Drops unknown, duplicate, or pinned ('/') entries and appends any missing
 * available IDs in their default order.
 */
export function normalizeWorkbenchNavOrder(
	savedOrder: readonly unknown[] | null | undefined,
	availableIds: readonly string[] = DEFAULT_WORKBENCH_NAV_ORDER
): string[] {
	const allowed = new Set(
		availableIds.filter((id) => id !== PINNED_WORKBENCH_NAV_ID)
	)
	const seen = new Set<string>()
	const result: string[] = []

	if (Array.isArray(savedOrder)) {
		for (const entry of savedOrder) {
			if (typeof entry !== 'string') continue
			if (!allowed.has(entry) || seen.has(entry)) continue
			seen.add(entry)
			result.push(entry)
		}
	}

	for (const id of availableIds) {
		if (id === PINNED_WORKBENCH_NAV_ID || seen.has(id)) continue
		seen.add(id)
		result.push(id)
	}

	return result
}

/**
 * Merges a newly reordered subset of visible module IDs back into the full
 * canonical order so platform-hidden entries retain their relative slots.
 */
export function mergeVisibleWorkbenchNavOrder(
	savedOrder: readonly unknown[] | null | undefined,
	nextVisibleOrder: readonly string[]
): string[] {
	const baseFull = normalizeWorkbenchNavOrder(
		savedOrder,
		DEFAULT_WORKBENCH_NAV_ORDER
	)
	const canonicalSet = new Set<string>(DEFAULT_WORKBENCH_NAV_ORDER)
	const cleanVisible: string[] = []
	const visibleSet = new Set<string>()

	for (const id of nextVisibleOrder) {
		if (!canonicalSet.has(id) || visibleSet.has(id)) continue
		visibleSet.add(id)
		cleanVisible.push(id)
	}

	let visibleCursor = 0
	const merged = baseFull.map((id) => {
		if (!visibleSet.has(id)) return id
		const nextId = cleanVisible[visibleCursor]
		visibleCursor += 1
		return nextId ?? id
	})

	while (visibleCursor < cleanVisible.length) {
		merged.push(cleanVisible[visibleCursor])
		visibleCursor += 1
	}

	return normalizeWorkbenchNavOrder(merged, DEFAULT_WORKBENCH_NAV_ORDER)
}

/**
 * Sorts desktop rail items while keeping the overview ('/') permanently pinned
 * at the top.
 */
export function sortWorkbenchNavItems<T extends { to: string }>(
	items: readonly T[],
	savedOrder: readonly unknown[] | null | undefined
): T[] {
	const pinned: T[] = []
	const nonPinned: T[] = []

	for (const item of items) {
		if (item.to === PINNED_WORKBENCH_NAV_ID) {
			pinned.push(item)
		} else {
			nonPinned.push(item)
		}
	}

	const normalizedOrder = normalizeWorkbenchNavOrder(
		savedOrder,
		nonPinned.map((item) => item.to)
	)

	const itemById = new Map<string, T>()
	const duplicateExtras: T[] = []
	for (const item of nonPinned) {
		if (!itemById.has(item.to)) {
			itemById.set(item.to, item)
		} else {
			duplicateExtras.push(item)
		}
	}

	const orderedNonPinned = normalizedOrder
		.map((id) => itemById.get(id))
		.filter((item): item is T => item !== undefined)

	return [...pinned, ...orderedNonPinned, ...duplicateExtras]
}

/** Immutably moves an item from `fromIndex` to `toIndex`. */
export function reorderList<T>(
	items: readonly T[],
	fromIndex: number,
	toIndex: number
): T[] {
	if (
		!Number.isInteger(fromIndex) ||
		!Number.isInteger(toIndex) ||
		fromIndex < 0 ||
		toIndex < 0 ||
		fromIndex >= items.length ||
		toIndex >= items.length ||
		fromIndex === toIndex
	) {
		return [...items]
	}

	const next = [...items]
	const [moved] = next.splice(fromIndex, 1)
	next.splice(toIndex, 0, moved)
	return next
}

/**
 * Resolves the active insertion index from the dragged item's center Y and
 * resting slot centers using midpoint comparison with hysteresis deadband.
 */
export function computeDragTargetIndex(
	draggedCenterY: number,
	slotCenters: readonly number[],
	currentIndex: number,
	hysteresisPx = 4
): number {
	if (slotCenters.length <= 1) return 0

	const maxIndex = slotCenters.length - 1
	let idx = Number.isInteger(currentIndex)
		? Math.min(maxIndex, Math.max(0, currentIndex))
		: 0

	if (!Number.isFinite(draggedCenterY)) {
		return idx
	}

	while (
		idx < maxIndex &&
		draggedCenterY >=
			(slotCenters[idx] + slotCenters[idx + 1]) / 2 + hysteresisPx
	) {
		idx += 1
	}

	while (
		idx > 0 &&
		draggedCenterY <
			(slotCenters[idx - 1] + slotCenters[idx]) / 2 - hysteresisPx
	) {
		idx -= 1
	}

	return idx
}

/**
 * Computes the Y translation in px for a non-dragged sibling slot so it slides
 * smoothly into the vacated gap during drag reordering.
 */
export function computeDragSiblingShift(
	index: number,
	fromIndex: number,
	targetIndex: number,
	slotTops: readonly number[]
): number {
	if (
		index < 0 ||
		index >= slotTops.length ||
		fromIndex < 0 ||
		fromIndex >= slotTops.length ||
		targetIndex < 0 ||
		targetIndex >= slotTops.length ||
		index === fromIndex ||
		fromIndex === targetIndex
	) {
		return 0
	}

	if (fromIndex < targetIndex && index > fromIndex && index <= targetIndex) {
		return slotTops[index - 1] - slotTops[index]
	}

	if (fromIndex > targetIndex && index >= targetIndex && index < fromIndex) {
		return slotTops[index + 1] - slotTops[index]
	}

	return 0
}

/** Clamps vertical drag translation within the reorderable module region. */
export function clampDragDeltaY(
	rawDeltaY: number,
	fromIndex: number,
	slotTops: readonly number[],
	overscrollPx = 4
): number {
	if (
		slotTops.length === 0 ||
		fromIndex < 0 ||
		fromIndex >= slotTops.length ||
		!Number.isFinite(rawDeltaY)
	) {
		return 0
	}

	const minDelta = slotTops[0] - slotTops[fromIndex] - overscrollPx
	const maxDelta =
		slotTops[slotTops.length - 1] - slotTops[fromIndex] + overscrollPx

	return Math.min(maxDelta, Math.max(minDelta, rawDeltaY))
}
