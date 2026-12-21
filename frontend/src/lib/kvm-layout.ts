import type {
	KvmAlignDetent,
	KvmCrossingResult,
	KvmEdge,
	KvmLogicalSize,
	KvmScreen,
	KvmScreenRect,
	KvmSharedSeam,
	KvmSnapGuide,
	KvmSnapResult,
} from './kvm-types.js'

export const DEFAULT_CORNER_DEAD_ZONE_PX = 48
export const MIN_SHARED_OVERLAP_RATIO = 0.25
export const MIN_SHARED_OVERLAP_PX = 160
export const ALIGN_DETENT_THRESHOLD_PX = 64

export function getLogicalSize(
	screen: Pick<KvmScreen, 'widthPx' | 'heightPx' | 'scaleFactor'>
): KvmLogicalSize {
	const scale =
		Number.isFinite(screen.scaleFactor) && screen.scaleFactor > 0
			? screen.scaleFactor
			: 1
	return {
		width: Math.max(320, Math.round(screen.widthPx / scale)),
		height: Math.max(240, Math.round(screen.heightPx / scale)),
	}
}

export function oppositeEdge(edge: KvmEdge): KvmEdge {
	switch (edge) {
		case 'left':
			return 'right'
		case 'right':
			return 'left'
		case 'top':
			return 'bottom'
		case 'bottom':
			return 'top'
	}
}

export function isVerticalEdge(edge: KvmEdge): boolean {
	return edge === 'left' || edge === 'right'
}

/**
 * Clamp a remote screen's offset along its shared edge so there is always
 * a comfortable shared crossing span with the local display.
 */
export function clampOffsetForEdge(
	localSize: KvmLogicalSize,
	remoteSize: KvmLogicalSize,
	edge: KvmEdge,
	offset: number
): number {
	const localSpan = isVerticalEdge(edge) ? localSize.height : localSize.width
	const remoteSpan = isVerticalEdge(edge) ? remoteSize.height : remoteSize.width
	const minOverlap = Math.min(
		Math.min(localSpan, remoteSpan),
		Math.max(
			MIN_SHARED_OVERLAP_PX,
			Math.round(Math.min(localSpan, remoteSpan) * MIN_SHARED_OVERLAP_RATIO)
		)
	)
	const minOffset = minOverlap - remoteSpan
	const maxOffset = localSpan - minOverlap
	return Math.round(Math.min(maxOffset, Math.max(minOffset, offset)))
}

/**
 * Compute logical canvas rectangles with the local display anchored at (0, 0).
 */
export function computeScreenRects(
	local: KvmScreen,
	remotes: KvmScreen[]
): { localRect: KvmScreenRect; remoteRects: Map<string, KvmScreenRect> } {
	const localSize = getLogicalSize(local)
	const localRect: KvmScreenRect = {
		id: local.id,
		x: 0,
		y: 0,
		width: localSize.width,
		height: localSize.height,
	}

	const remoteRects = new Map<string, KvmScreenRect>()
	for (const remote of remotes) {
		const size = getLogicalSize(remote)
		const edge: KvmEdge = remote.edge ?? 'right'
		const offset = clampOffsetForEdge(localSize, size, edge, remote.offset)

		let x = 0
		let y = 0
		switch (edge) {
			case 'right':
				x = localRect.width
				y = offset
				break
			case 'left':
				x = -size.width
				y = offset
				break
			case 'bottom':
				x = offset
				y = localRect.height
				break
			case 'top':
				x = offset
				y = -size.height
				break
		}

		remoteRects.set(remote.id, {
			id: remote.id,
			x,
			y,
			width: size.width,
			height: size.height,
		})
	}

	return { localRect, remoteRects }
}

/**
 * Given a dragged remote display's candidate top-left position in logical space,
 * magnetically snap it to the closest edge of the local display and apply
 * start / center / end alignment detents (macOS Display-Arrangement feel).
 */
export function snapDragPosition(
	localRect: KvmScreenRect,
	remoteSize: KvmLogicalSize,
	candidateTopLeft: { x: number; y: number },
	detentThreshold = ALIGN_DETENT_THRESHOLD_PX
): KvmSnapResult {
	const localCenterX = localRect.x + localRect.width / 2
	const localCenterY = localRect.y + localRect.height / 2
	const remoteCenterX = candidateTopLeft.x + remoteSize.width / 2
	const remoteCenterY = candidateTopLeft.y + remoteSize.height / 2

	// Compare normalized vector from local center to dragged center so tall/wide
	// aspect ratios feel equally easy to snap onto all 4 sides.
	const normDx =
		(remoteCenterX - localCenterX) / ((localRect.width + remoteSize.width) / 2)
	const normDy =
		(remoteCenterY - localCenterY) /
		((localRect.height + remoteSize.height) / 2)

	let edge: KvmEdge
	if (Math.abs(normDx) >= Math.abs(normDy)) {
		edge = normDx >= 0 ? 'right' : 'left'
	} else {
		edge = normDy >= 0 ? 'bottom' : 'top'
	}

	const rawOffset = isVerticalEdge(edge)
		? candidateTopLeft.y - localRect.y
		: candidateTopLeft.x - localRect.x

	const localSize: KvmLogicalSize = {
		width: localRect.width,
		height: localRect.height,
	}
	const clamped = clampOffsetForEdge(localSize, remoteSize, edge, rawOffset)

	const localSpan = isVerticalEdge(edge) ? localRect.height : localRect.width
	const remoteSpan = isVerticalEdge(edge) ? remoteSize.height : remoteSize.width

	const startOffset = 0
	const centerOffset = Math.round((localSpan - remoteSpan) / 2)
	const endOffset = localSpan - remoteSpan

	const candidates: Array<{
		detent: Exclude<KvmAlignDetent, null>
		target: number
		guidePos: number
	}> = [
		{
			detent: 'center',
			target: centerOffset,
			guidePos: isVerticalEdge(edge)
				? localRect.y + localRect.height / 2
				: localRect.x + localRect.width / 2,
		},
		{
			detent: 'start',
			target: startOffset,
			guidePos: isVerticalEdge(edge) ? localRect.y : localRect.x,
		},
		{
			detent: 'end',
			target: endOffset,
			guidePos: isVerticalEdge(edge)
				? localRect.y + localRect.height
				: localRect.x + localRect.width,
		},
	]

	let best: (typeof candidates)[number] | null = null
	let bestDist = Number.POSITIVE_INFINITY
	for (const c of candidates) {
		const dist = Math.abs(clamped - c.target)
		if (dist <= detentThreshold && dist < bestDist) {
			best = c
			bestDist = dist
		}
	}

	if (best) {
		const snappedOffset = clampOffsetForEdge(
			localSize,
			remoteSize,
			edge,
			best.target
		)
		const guide: KvmSnapGuide = {
			orientation: isVerticalEdge(edge) ? 'horizontal' : 'vertical',
			position: best.guidePos,
			detent: best.detent,
		}
		return {
			edge,
			offset: snappedOffset,
			detent: best.detent,
			guide,
		}
	}

	return {
		edge,
		offset: clamped,
		detent: null,
		guide: null,
	}
}

/**
 * Compute an exact alignment offset for quick-align buttons (start / center / end).
 */
export function alignedOffsetForEdge(
	localSize: KvmLogicalSize,
	remoteSize: KvmLogicalSize,
	edge: KvmEdge,
	align: 'start' | 'center' | 'end'
): number {
	const localSpan = isVerticalEdge(edge) ? localSize.height : localSize.width
	const remoteSpan = isVerticalEdge(edge) ? remoteSize.height : remoteSize.width
	const raw =
		align === 'start'
			? 0
			: align === 'end'
				? localSpan - remoteSpan
				: Math.round((localSpan - remoteSpan) / 2)
	return clampOffsetForEdge(localSize, remoteSize, edge, raw)
}

/**
 * Compute the shared crossing seam and 48px corner dead-zone segments between
 * the local display and a snapped remote display.
 */
export function computeSharedSeam(
	localRect: KvmScreenRect,
	remoteRect: KvmScreenRect,
	edge: KvmEdge,
	cornerDeadZonePx = DEFAULT_CORNER_DEAD_ZONE_PX
): KvmSharedSeam {
	const vertical = isVerticalEdge(edge)
	const localStart = vertical ? localRect.y : localRect.x
	const localEnd = vertical
		? localRect.y + localRect.height
		: localRect.x + localRect.width
	const remoteStart = vertical ? remoteRect.y : remoteRect.x
	const remoteEnd = vertical
		? remoteRect.y + remoteRect.height
		: remoteRect.x + remoteRect.width

	const overlapStart = Math.max(localStart, remoteStart)
	const overlapEnd = Math.min(localEnd, remoteEnd)

	const safeDeadZone = Math.max(
		0,
		Math.min(cornerDeadZonePx, Math.floor((localEnd - localStart) / 4))
	)
	const localSafeStart = localStart + safeDeadZone
	const localSafeEnd = localEnd - safeDeadZone

	const activeStart = Math.max(overlapStart, localSafeStart)
	const activeEnd = Math.min(overlapEnd, localSafeEnd)

	const deadZones: Array<{ start: number; end: number }> = []
	if (safeDeadZone > 0) {
		const topZoneEnd = Math.min(overlapEnd, localSafeStart)
		if (overlapStart < topZoneEnd) {
			deadZones.push({ start: overlapStart, end: topZoneEnd })
		}
		const bottomZoneStart = Math.max(overlapStart, localSafeEnd)
		if (bottomZoneStart < overlapEnd) {
			deadZones.push({ start: bottomZoneStart, end: overlapEnd })
		}
	}

	let axisPos = 0
	switch (edge) {
		case 'right':
			axisPos = localRect.x + localRect.width
			break
		case 'left':
			axisPos = localRect.x
			break
		case 'bottom':
			axisPos = localRect.y + localRect.height
			break
		case 'top':
			axisPos = localRect.y
			break
	}

	return {
		remoteId: remoteRect.id,
		edge,
		axisPos,
		overlapStart,
		overlapEnd,
		activeStart: Math.min(activeStart, activeEnd),
		activeEnd: Math.max(activeStart, activeEnd),
		deadZones,
	}
}

/**
 * Evaluate whether a cursor attempting to cross from `sourceRect` across `edge`
 * into `targetRect` is allowed (not blocked by a 48px corner dead-zone or out
 * of the shared seam), and compute the exact proportional landing coordinate.
 */
export function evaluateEdgeCrossing(
	localRect: KvmScreenRect,
	remoteRect: KvmScreenRect,
	edgeOnLocal: KvmEdge,
	direction: 'local-to-remote' | 'remote-to-local',
	cursorAxisPos: number,
	cornerDeadZonePx = DEFAULT_CORNER_DEAD_ZONE_PX
): KvmCrossingResult {
	const seam = computeSharedSeam(
		localRect,
		remoteRect,
		edgeOnLocal,
		cornerDeadZonePx
	)
	const vertical = isVerticalEdge(edgeOnLocal)
	const targetRect = direction === 'local-to-remote' ? remoteRect : localRect
	const targetStart = vertical ? targetRect.y : targetRect.x
	const targetSpan = vertical ? targetRect.height : targetRect.width

	const landingOnAxis = Math.min(
		targetStart + targetSpan - 12,
		Math.max(targetStart + 12, cursorAxisPos)
	)
	const targetNormalized =
		targetSpan > 0
			? Math.min(1, Math.max(0, (landingOnAxis - targetStart) / targetSpan))
			: 0.5

	const computePoint = (axisCoord: number): { x: number; y: number } => {
		const inset = 22
		if (direction === 'local-to-remote') {
			switch (edgeOnLocal) {
				case 'right':
					return { x: remoteRect.x + inset, y: axisCoord }
				case 'left':
					return { x: remoteRect.x + remoteRect.width - inset, y: axisCoord }
				case 'bottom':
					return { x: axisCoord, y: remoteRect.y + inset }
				case 'top':
					return { x: axisCoord, y: remoteRect.y + remoteRect.height - inset }
			}
		} else {
			switch (edgeOnLocal) {
				case 'right':
					return { x: localRect.x + localRect.width - inset, y: axisCoord }
				case 'left':
					return { x: localRect.x + inset, y: axisCoord }
				case 'bottom':
					return { x: axisCoord, y: localRect.y + localRect.height - inset }
				case 'top':
					return { x: axisCoord, y: localRect.y + inset }
			}
		}
	}

	if (cursorAxisPos < seam.overlapStart || cursorAxisPos > seam.overlapEnd) {
		return {
			allowed: false,
			reason: 'outside_seam',
			targetNormalized,
			targetPoint: computePoint(landingOnAxis),
		}
	}

	// Enforce 48px corner dead-zone on the source screen's corners.
	const sourceRect = direction === 'local-to-remote' ? localRect : remoteRect
	const sourceStart = vertical ? sourceRect.y : sourceRect.x
	const sourceEnd = vertical
		? sourceRect.y + sourceRect.height
		: sourceRect.x + sourceRect.width
	const effectiveDeadZone = Math.max(
		0,
		Math.min(cornerDeadZonePx, Math.floor((sourceEnd - sourceStart) / 4))
	)
	if (
		effectiveDeadZone > 0 &&
		(cursorAxisPos < sourceStart + effectiveDeadZone ||
			cursorAxisPos > sourceEnd - effectiveDeadZone)
	) {
		return {
			allowed: false,
			reason: 'corner_dead_zone',
			targetNormalized,
			targetPoint: computePoint(landingOnAxis),
		}
	}

	return {
		allowed: true,
		reason: 'ok',
		targetNormalized,
		targetPoint: computePoint(landingOnAxis),
	}
}

/**
 * Compute the bottom-right corner parking coordinate for a residual cursor
 * on a controlled display when control returns to the controller.
 */
export function computeParkedCursorPoint(
	rect: KvmScreenRect,
	inset = 18
): { x: number; y: number } {
	return {
		x: rect.x + Math.max(8, rect.width - inset),
		y: rect.y + Math.max(8, rect.height - inset),
	}
}

/**
 * Assign a dragged remote screen to a new edge, swapping edges cleanly if
 * another remote already occupies that edge so two screens never collide.
 */
export function assignRemoteEdge(
	remotes: KvmScreen[],
	local: KvmScreen,
	draggedId: string,
	newEdge: KvmEdge,
	newOffset: number
): KvmScreen[] {
	const dragged = remotes.find((r) => r.id === draggedId)
	if (!dragged) return remotes

	const localSize = getLogicalSize(local)
	const previousEdge = dragged.edge ?? 'right'
	const occupant = remotes.find(
		(r) => r.id !== draggedId && (r.edge ?? 'right') === newEdge
	)

	return remotes.map((r) => {
		if (r.id === draggedId) {
			const size = getLogicalSize(r)
			return {
				...r,
				edge: newEdge,
				offset: clampOffsetForEdge(localSize, size, newEdge, newOffset),
			}
		}
		if (occupant && r.id === occupant.id) {
			const size = getLogicalSize(r)
			return {
				...r,
				edge: previousEdge,
				offset: alignedOffsetForEdge(localSize, size, previousEdge, 'center'),
			}
		}
		return r
	})
}

/**
 * Compute a bounding box covering all screens plus generous padding so the
 * arrangement canvas can auto-fit any screen layout gracefully.
 */
export function computeLayoutBounds(
	localRect: KvmScreenRect,
	remoteRects: Map<string, KvmScreenRect>,
	padding = 240
): { minX: number; minY: number; width: number; height: number } {
	const all = [localRect, ...remoteRects.values()]
	let minX = Number.POSITIVE_INFINITY
	let minY = Number.POSITIVE_INFINITY
	let maxX = Number.NEGATIVE_INFINITY
	let maxY = Number.NEGATIVE_INFINITY

	for (const r of all) {
		minX = Math.min(minX, r.x)
		minY = Math.min(minY, r.y)
		maxX = Math.max(maxX, r.x + r.width)
		maxY = Math.max(maxY, r.y + r.height)
	}

	return {
		minX: minX - padding,
		minY: minY - padding,
		width: maxX - minX + padding * 2,
		height: maxY - minY + padding * 2,
	}
}
