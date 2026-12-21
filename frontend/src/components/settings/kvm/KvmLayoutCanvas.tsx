import {
	AlignCenterHorizontal,
	AlignCenterVertical,
	AlignEndHorizontal,
	AlignEndVertical,
	AlignStartHorizontal,
	AlignStartVertical,
	ClipboardCheck,
	Globe,
	Hand,
	Lock,
	MousePointer2,
	Move,
	RotateCcw,
	ShieldAlert,
	Undo2,
	Wifi,
	WifiOff,
} from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '@/components/ui/frame'
import { Switch } from '@/components/ui/switch'
import { useTranslation } from '@/i18n'
import {
	alignedOffsetForEdge,
	assignRemoteEdge,
	computeLayoutBounds,
	computeParkedCursorPoint,
	computeScreenRects,
	computeSharedSeam,
	evaluateEdgeCrossing,
	getLogicalSize,
	isVerticalEdge,
	snapDragPosition,
} from '@/lib/kvm-layout'
import type {
	KvmAlignDetent,
	KvmEdge,
	KvmResidualCursorMode,
	KvmScreen,
	KvmScreenRect,
	KvmSnapGuide,
	KvmTransportPath,
} from '@/lib/kvm-types'
import { cn } from '@/lib/utils'
import { KvmOsIcon } from './KvmOsIcon'

type CanvasMode = 'arrange' | 'playground'

interface DragState {
	screenId: string
	startClientX: number
	startClientY: number
	startRect: KvmScreenRect
	frozenTransform: {
		scale: number
		originX: number
		originY: number
	}
	previewEdge: KvmEdge
	previewOffset: number
	detent: KvmAlignDetent
	guide: KvmSnapGuide | null
}

interface DwellPending {
	targetId: string
	edgeOnLocal: KvmEdge
	direction: 'local-to-remote' | 'remote-to-local'
	startedAt: number
	seamPoint: { x: number; y: number }
	targetPoint: { x: number; y: number }
	anchorPercent: number
}

interface KvmLayoutCanvasProps {
	localScreen: KvmScreen
	remoteScreens: KvmScreen[]
	selectedRemoteId: string | null
	activeScreenId: string
	allowRelay: boolean
	cornerDeadZonePx: number
	edgeDwellMs: number
	residualCursorMode: KvmResidualCursorMode
	clipboardSync: boolean
	onSelectRemote: (id: string) => void
	onUpdateRemotes: (next: KvmScreen[]) => void
	onResetLayout: () => void
	onScreenCrossed: (event: {
		toScreenId: string
		edge: KvmEdge
		anchorPercent: number
		targetName: string
		direction: 'enter-remote' | 'return-local'
		clipboardSkippedConcealed: boolean
	}) => void
	onQuickSwitchNext: () => void
	onPanicReturn: () => void
	/** Live backend mode: hides the simulated crossing playground and demo-only controls. */
	isLiveMode?: boolean
	onSwitchToRemote?: (remoteId: string) => void
}

function isRemoteReachable(screen: KvmScreen, allowRelay: boolean): boolean {
	if (!screen.online || !screen.enabled) return false
	if (screen.transport === 'offline') return false
	if (screen.transport === 'relay' && !allowRelay) return false
	return true
}

export function KvmLayoutCanvas({
	localScreen,
	remoteScreens,
	selectedRemoteId,
	activeScreenId,
	allowRelay,
	cornerDeadZonePx,
	edgeDwellMs,
	residualCursorMode,
	clipboardSync,
	onSelectRemote,
	onUpdateRemotes,
	onResetLayout,
	onScreenCrossed,
	onQuickSwitchNext,
	onPanicReturn,
	isLiveMode = false,
	onSwitchToRemote,
}: KvmLayoutCanvasProps) {
	const { t } = useTranslation()
	const stageRef = useRef<HTMLDivElement | null>(null)
	const [stageSize, setStageSize] = useState({ width: 680, height: 340 })
	const [mode, setMode] = useState<CanvasMode>('arrange')
	const [showDeadZones, setShowDeadZones] = useState(true)
	const [simulateConcealedClipboard, setSimulateConcealedClipboard] =
		useState(false)
	const [dragState, setDragState] = useState<DragState | null>(null)

	// Playground cursor state (in logical coordinates)
	const [cursorPos, setCursorPos] = useState<{ x: number; y: number }>({
		x: 756,
		y: 491,
	})
	const [remoteResidualPos, setRemoteResidualPos] = useState<
		Record<string, { x: number; y: number }>
	>({})
	const [blockedNotice, setBlockedNotice] = useState<{
		id: number
		kind: 'dead_zone' | 'relay_blocked' | 'offline'
		point: { x: number; y: number }
	} | null>(null)
	const [seamPulseId, setSeamPulseId] = useState<string | null>(null)
	const [clipboardBanner, setClipboardBanner] = useState<{
		id: number
		skippedConcealed: boolean
	} | null>(null)
	const [dwellProgress, setDwellProgress] = useState<{
		point: { x: number; y: number }
		progress: number
	} | null>(null)

	const dwellRef = useRef<DwellPending | null>(null)
	const dwellRafRef = useRef<number | null>(null)
	const noticeTimerRef = useRef<number | null>(null)
	const activeScreenRef = useRef(activeScreenId)
	activeScreenRef.current = activeScreenId
	const prevExternalScreenIdRef = useRef(activeScreenId)

	useEffect(() => {
		const el = stageRef.current
		if (!el) return
		const update = () => {
			const rect = el.getBoundingClientRect()
			if (rect.width > 0 && rect.height > 0) {
				setStageSize({ width: rect.width, height: rect.height })
			}
		}
		update()
		const observer = new ResizeObserver(update)
		observer.observe(el)
		return () => observer.disconnect()
	}, [])

	// Clean up timers/raf on unmount
	useEffect(() => {
		return () => {
			if (dwellRafRef.current != null) {
				window.cancelAnimationFrame(dwellRafRef.current)
			}
			if (noticeTimerRef.current != null) {
				window.clearTimeout(noticeTimerRef.current)
			}
		}
	}, [])

	// Preview remotes reflect the live dragged screen's snapped edge/offset.
	const effectiveRemotes = useMemo(() => {
		if (!dragState) return remoteScreens
		return remoteScreens.map((r) =>
			r.id === dragState.screenId
				? {
						...r,
						edge: dragState.previewEdge,
						offset: dragState.previewOffset,
					}
				: r
		)
	}, [remoteScreens, dragState])

	const { localRect, remoteRects } = useMemo(
		() => computeScreenRects(localScreen, effectiveRemotes),
		[localScreen, effectiveRemotes]
	)

	const computedTransform = useMemo(() => {
		const bounds = computeLayoutBounds(localRect, remoteRects, 280)
		const scale = Math.min(
			stageSize.width / bounds.width,
			stageSize.height / bounds.height
		)
		const contentW = bounds.width * scale
		const contentH = bounds.height * scale
		const originX = (stageSize.width - contentW) / 2 - bounds.minX * scale
		const originY = (stageSize.height - contentH) / 2 - bounds.minY * scale
		return { scale, originX, originY }
	}, [localRect, remoteRects, stageSize])

	// Keep the viewport transform frozen during drag to avoid jitter.
	const transform = dragState ? dragState.frozenTransform : computedTransform

	const toStageX = useCallback(
		(lx: number) => transform.originX + lx * transform.scale,
		[transform]
	)
	const toStageY = useCallback(
		(ly: number) => transform.originY + ly * transform.scale,
		[transform]
	)
	const toLogical = useCallback(
		(sx: number, sy: number) => ({
			x: (sx - transform.originX) / transform.scale,
			y: (sy - transform.originY) / transform.scale,
		}),
		[transform]
	)

	// Center cursor inside active screen and park residual remote cursor whenever active screen switches externally (e.g. panic return or quick switch)
	useEffect(() => {
		const prevId = prevExternalScreenIdRef.current
		prevExternalScreenIdRef.current = activeScreenId

		if (prevId !== activeScreenId && prevId !== localScreen.id) {
			const prevRect = remoteRects.get(prevId)
			if (prevRect && residualCursorMode === 'park') {
				setRemoteResidualPos((prev) => ({
					...prev,
					[prevId]: computeParkedCursorPoint(prevRect, 28),
				}))
			}
		}

		if (activeScreenId === localScreen.id) {
			setCursorPos((prev) => {
				const insideLocal =
					prev.x >= localRect.x &&
					prev.x <= localRect.x + localRect.width &&
					prev.y >= localRect.y &&
					prev.y <= localRect.y + localRect.height
				if (insideLocal) return prev
				return {
					x: localRect.x + localRect.width * 0.5,
					y: localRect.y + localRect.height * 0.5,
				}
			})
		} else {
			const rect = remoteRects.get(activeScreenId)
			if (rect) {
				setCursorPos((prev) => {
					const inside =
						prev.x >= rect.x &&
						prev.x <= rect.x + rect.width &&
						prev.y >= rect.y &&
						prev.y <= rect.y + rect.height
					if (inside) return prev
					return {
						x: rect.x + rect.width * 0.5,
						y: rect.y + rect.height * 0.5,
					}
				})
			}
		}
	}, [
		activeScreenId,
		localScreen.id,
		localRect,
		remoteRects,
		residualCursorMode,
	])

	const seams = useMemo(() => {
		return effectiveRemotes
			.map((remote) => {
				const rect = remoteRects.get(remote.id)
				if (!rect) return null
				const seam = computeSharedSeam(
					localRect,
					rect,
					remote.edge ?? 'right',
					cornerDeadZonePx
				)
				return {
					remote,
					seam,
					reachable: isRemoteReachable(remote, allowRelay),
				}
			})
			.filter((x): x is NonNullable<typeof x> => x !== null)
	}, [effectiveRemotes, remoteRects, localRect, cornerDeadZonePx, allowRelay])

	// Drag handlers for Arrange mode
	const handleRemotePointerDown = (
		e: React.PointerEvent<HTMLDivElement>,
		remote: KvmScreen
	) => {
		onSelectRemote(remote.id)
		if (mode !== 'arrange') return
		e.stopPropagation()
		const startRect = remoteRects.get(remote.id)
		if (!startRect) return
		e.currentTarget.setPointerCapture(e.pointerId)
		setDragState({
			screenId: remote.id,
			startClientX: e.clientX,
			startClientY: e.clientY,
			startRect,
			frozenTransform: computedTransform,
			previewEdge: remote.edge ?? 'right',
			previewOffset: remote.offset,
			detent: null,
			guide: null,
		})
	}

	const handleRemotePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
		if (!dragState) return
		const remote = remoteScreens.find((r) => r.id === dragState.screenId)
		if (!remote) return
		const dxLogical =
			(e.clientX - dragState.startClientX) / dragState.frozenTransform.scale
		const dyLogical =
			(e.clientY - dragState.startClientY) / dragState.frozenTransform.scale

		const candidateTopLeft = {
			x: dragState.startRect.x + dxLogical,
			y: dragState.startRect.y + dyLogical,
		}
		const remoteSize = getLogicalSize(remote)
		const snap = snapDragPosition(localRect, remoteSize, candidateTopLeft)
		setDragState((prev) =>
			prev
				? {
						...prev,
						previewEdge: snap.edge,
						previewOffset: snap.offset,
						detent: snap.detent,
						guide: snap.guide,
					}
				: null
		)
	}

	const handleRemotePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
		if (!dragState) return
		if (e.currentTarget.hasPointerCapture(e.pointerId)) {
			e.currentTarget.releasePointerCapture(e.pointerId)
		}
		const nextRemotes = assignRemoteEdge(
			remoteScreens,
			localScreen,
			dragState.screenId,
			dragState.previewEdge,
			dragState.previewOffset
		)
		onUpdateRemotes(nextRemotes)
		setDragState(null)
	}

	// Cancel any pending dwell animation
	const clearDwell = useCallback(() => {
		dwellRef.current = null
		setDwellProgress(null)
		if (dwellRafRef.current != null) {
			window.cancelAnimationFrame(dwellRafRef.current)
			dwellRafRef.current = null
		}
	}, [])

	const triggerBlockedNotice = useCallback(
		(
			kind: 'dead_zone' | 'relay_blocked' | 'offline',
			point: { x: number; y: number }
		) => {
			const id = Date.now()
			setBlockedNotice({ id, kind, point })
			if (noticeTimerRef.current != null) {
				window.clearTimeout(noticeTimerRef.current)
			}
			noticeTimerRef.current = window.setTimeout(() => {
				setBlockedNotice((curr) => (curr?.id === id ? null : curr))
			}, 1100)
		},
		[]
	)

	const commitCrossing = useCallback(
		(pending: DwellPending) => {
			clearDwell()
			const prevScreenId = activeScreenRef.current
			const targetRemote = remoteScreens.find((r) => r.id === pending.targetId)
			const leavingRemote = remoteScreens.find((r) => r.id === prevScreenId)

			// Handle residual cursor parking when leaving a controlled screen
			if (pending.direction === 'remote-to-local' && leavingRemote) {
				const leavingRect = remoteRects.get(leavingRemote.id)
				if (leavingRect) {
					setRemoteResidualPos((prev) => ({
						...prev,
						[leavingRemote.id]:
							residualCursorMode === 'park'
								? computeParkedCursorPoint(leavingRect, 28)
								: pending.seamPoint,
					}))
				}
			}

			setCursorPos(pending.targetPoint)
			const pulseKey =
				pending.direction === 'local-to-remote'
					? pending.targetId
					: prevScreenId
			setSeamPulseId(pulseKey)
			window.setTimeout(() => {
				setSeamPulseId((curr) => (curr === pulseKey ? null : curr))
			}, 360)

			if (clipboardSync) {
				const bannerId = Date.now()
				setClipboardBanner({
					id: bannerId,
					skippedConcealed: simulateConcealedClipboard,
				})
				window.setTimeout(() => {
					setClipboardBanner((curr) => (curr?.id === bannerId ? null : curr))
				}, 2200)
			}

			onScreenCrossed({
				toScreenId: pending.targetId,
				edge: pending.edgeOnLocal,
				anchorPercent: pending.anchorPercent,
				targetName:
					pending.direction === 'local-to-remote'
						? (targetRemote?.name ?? 'Remote')
						: localScreen.name,
				direction:
					pending.direction === 'local-to-remote'
						? 'enter-remote'
						: 'return-local',
				clipboardSkippedConcealed: simulateConcealedClipboard,
			})
		},
		[
			clearDwell,
			clipboardSync,
			localScreen.name,
			onScreenCrossed,
			remoteRects,
			remoteScreens,
			residualCursorMode,
			simulateConcealedClipboard,
		]
	)

	const startOrAdvanceDwell = useCallback(
		(pending: DwellPending) => {
			if (edgeDwellMs <= 0) {
				commitCrossing(pending)
				return
			}
			const current = dwellRef.current
			if (
				current &&
				current.targetId === pending.targetId &&
				current.direction === pending.direction
			) {
				// Update latest seam landing coordinate while dwelling
				current.seamPoint = pending.seamPoint
				current.targetPoint = pending.targetPoint
				current.anchorPercent = pending.anchorPercent
				return
			}

			clearDwell()
			dwellRef.current = pending
			const tick = () => {
				const active = dwellRef.current
				if (!active) return
				const elapsed = performance.now() - active.startedAt
				const progress = Math.min(1, elapsed / edgeDwellMs)
				setDwellProgress({ point: active.seamPoint, progress })
				if (progress >= 1) {
					commitCrossing(active)
					return
				}
				dwellRafRef.current = window.requestAnimationFrame(tick)
			}
			dwellRafRef.current = window.requestAnimationFrame(tick)
		},
		[clearDwell, commitCrossing, edgeDwellMs]
	)

	// Playground live pointer movement handler
	const handleStagePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
		if (mode !== 'playground' || dragState) return
		const stageEl = stageRef.current
		if (!stageEl) return
		const bounds = stageEl.getBoundingClientRect()
		const sx = e.clientX - bounds.left
		const sy = e.clientY - bounds.top
		const logical = toLogical(sx, sy)

		const currentId = activeScreenId
		const currentRect =
			currentId === localScreen.id
				? localRect
				: (remoteRects.get(currentId) ?? localRect)

		const insideCurrent =
			logical.x >= currentRect.x &&
			logical.x <= currentRect.x + currentRect.width &&
			logical.y >= currentRect.y &&
			logical.y <= currentRect.y + currentRect.height

		if (insideCurrent) {
			clearDwell()
			setCursorPos(logical)
			return
		}

		// Clamp cursor visibly against the current screen boundary while evaluating crossing
		const clampedX = Math.min(
			currentRect.x + currentRect.width - 6,
			Math.max(currentRect.x + 6, logical.x)
		)
		const clampedY = Math.min(
			currentRect.y + currentRect.height - 6,
			Math.max(currentRect.y + 6, logical.y)
		)
		setCursorPos({ x: clampedX, y: clampedY })

		if (currentId === localScreen.id) {
			// Determine which edge of the local screen the pointer pushed past
			let pushedEdge: KvmEdge | null = null
			if (logical.x > localRect.x + localRect.width) pushedEdge = 'right'
			else if (logical.x < localRect.x) pushedEdge = 'left'
			else if (logical.y < localRect.y) pushedEdge = 'top'
			else if (logical.y > localRect.y + localRect.height) pushedEdge = 'bottom'

			if (!pushedEdge) {
				clearDwell()
				return
			}

			const targetRemote = remoteScreens.find(
				(r) => (r.edge ?? 'right') === pushedEdge
			)
			if (!targetRemote) {
				clearDwell()
				return
			}

			const targetRect = remoteRects.get(targetRemote.id)
			if (!targetRect) {
				clearDwell()
				return
			}

			if (!targetRemote.online || !targetRemote.enabled) {
				clearDwell()
				triggerBlockedNotice('offline', { x: clampedX, y: clampedY })
				return
			}
			if (targetRemote.transport === 'relay' && !allowRelay) {
				clearDwell()
				triggerBlockedNotice('relay_blocked', { x: clampedX, y: clampedY })
				return
			}

			const axisCoord = isVerticalEdge(pushedEdge) ? logical.y : logical.x
			const result = evaluateEdgeCrossing(
				localRect,
				targetRect,
				pushedEdge,
				'local-to-remote',
				axisCoord,
				cornerDeadZonePx
			)

			if (!result.allowed) {
				clearDwell()
				if (result.reason === 'corner_dead_zone') {
					triggerBlockedNotice('dead_zone', { x: clampedX, y: clampedY })
				}
				return
			}

			const localSpan = isVerticalEdge(pushedEdge)
				? localRect.height
				: localRect.width
			const localStart = isVerticalEdge(pushedEdge) ? localRect.y : localRect.x
			const anchorPercent = Math.round(
				((axisCoord - localStart) / localSpan) * 100
			)

			startOrAdvanceDwell({
				targetId: targetRemote.id,
				edgeOnLocal: pushedEdge,
				direction: 'local-to-remote',
				startedAt: performance.now(),
				seamPoint: { x: clampedX, y: clampedY },
				targetPoint: result.targetPoint,
				anchorPercent,
			})
		} else {
			// Returning from remote screen back to local screen across the opposite edge
			const activeRemote = remoteScreens.find((r) => r.id === currentId)
			if (!activeRemote) {
				clearDwell()
				return
			}
			const edgeOnLocal = activeRemote.edge ?? 'right'
			const pushedTowardLocal =
				(edgeOnLocal === 'right' && logical.x < currentRect.x) ||
				(edgeOnLocal === 'left' &&
					logical.x > currentRect.x + currentRect.width) ||
				(edgeOnLocal === 'bottom' && logical.y < currentRect.y) ||
				(edgeOnLocal === 'top' &&
					logical.y > currentRect.y + currentRect.height)

			if (!pushedTowardLocal) {
				clearDwell()
				return
			}

			const axisCoord = isVerticalEdge(edgeOnLocal) ? logical.y : logical.x
			const result = evaluateEdgeCrossing(
				localRect,
				currentRect,
				edgeOnLocal,
				'remote-to-local',
				axisCoord,
				cornerDeadZonePx
			)

			if (!result.allowed) {
				clearDwell()
				if (result.reason === 'corner_dead_zone') {
					triggerBlockedNotice('dead_zone', { x: clampedX, y: clampedY })
				}
				return
			}

			const localSpan = isVerticalEdge(edgeOnLocal)
				? localRect.height
				: localRect.width
			const localStart = isVerticalEdge(edgeOnLocal) ? localRect.y : localRect.x
			const anchorPercent = Math.round(
				((result.targetPoint[isVerticalEdge(edgeOnLocal) ? 'y' : 'x'] -
					localStart) /
					localSpan) *
					100
			)

			startOrAdvanceDwell({
				targetId: localScreen.id,
				edgeOnLocal,
				direction: 'remote-to-local',
				startedAt: performance.now(),
				seamPoint: { x: clampedX, y: clampedY },
				targetPoint: result.targetPoint,
				anchorPercent,
			})
		}
	}

	const selectedRemote =
		remoteScreens.find((r) => r.id === selectedRemoteId) ??
		remoteScreens[0] ??
		null

	const handleQuickAlign = (align: 'start' | 'center' | 'end') => {
		if (!selectedRemote) return
		const edge = selectedRemote.edge ?? 'right'
		const nextOffset = alignedOffsetForEdge(
			getLogicalSize(localScreen),
			getLogicalSize(selectedRemote),
			edge,
			align
		)
		onUpdateRemotes(
			remoteScreens.map((r) =>
				r.id === selectedRemote.id ? { ...r, offset: nextOffset } : r
			)
		)
	}

	const handleQuickEdge = (edge: KvmEdge) => {
		if (!selectedRemote) return
		const centered = alignedOffsetForEdge(
			getLogicalSize(localScreen),
			getLogicalSize(selectedRemote),
			edge,
			'center'
		)
		onUpdateRemotes(
			assignRemoteEdge(
				remoteScreens,
				localScreen,
				selectedRemote.id,
				edge,
				centered
			)
		)
	}

	const handleCycleTransport = () => {
		if (!selectedRemote) return
		const order: KvmTransportPath[] = ['direct', 'relay', 'offline']
		const nextTransport =
			order[(order.indexOf(selectedRemote.transport) + 1) % order.length]
		onUpdateRemotes(
			remoteScreens.map((r) =>
				r.id === selectedRemote.id
					? {
							...r,
							transport: nextTransport,
							online: nextTransport !== 'offline',
							latencyMs:
								nextTransport === 'direct'
									? 1.8
									: nextTransport === 'relay'
										? 29.4
										: null,
						}
					: r
			)
		)
	}

	const handleToggleRemoteEnabled = (enabled: boolean) => {
		if (!selectedRemote) return
		onUpdateRemotes(
			remoteScreens.map((r) =>
				r.id === selectedRemote.id ? { ...r, enabled } : r
			)
		)
	}

	const detentLabel = (detent: KvmAlignDetent, edge: KvmEdge) => {
		if (!detent) return null
		const vertical = isVerticalEdge(edge)
		if (detent === 'center') return t('settings.kvm.canvas.alignCenter')
		if (detent === 'start') {
			return vertical
				? t('settings.kvm.canvas.alignTop')
				: t('settings.kvm.canvas.alignLeft')
		}
		return vertical
			? t('settings.kvm.canvas.alignBottom')
			: t('settings.kvm.canvas.alignRight')
	}

	return (
		<Frame>
			<FrameHeader>
				<div className="flex flex-wrap items-center justify-between gap-3">
					<div>
						<FrameTitle>{t('settings.kvm.canvas.title')}</FrameTitle>
						<FrameDescription>
							{t('settings.kvm.canvas.description')}
						</FrameDescription>
					</div>

					{/* Mode switcher: Arrange vs Interactive Crossing Playground */}
					<div className="flex flex-wrap items-center gap-2">
						{!isLiveMode && (
							<div className="inline-flex items-center rounded-lg border bg-background p-0.5 shadow-xs/5">
								<button
									className={cn(
										'inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium text-xs transition-colors',
										mode === 'arrange'
											? 'bg-primary text-primary-foreground shadow-xs'
											: 'text-muted-foreground hover:text-foreground'
									)}
									onClick={() => {
										clearDwell()
										setMode('arrange')
									}}
									type="button"
								>
									<Move className="size-3.5" />
									{t('settings.kvm.canvas.modeArrange')}
								</button>
								<button
									className={cn(
										'inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium text-xs transition-colors',
										mode === 'playground'
											? 'bg-sky-600 text-white shadow-xs dark:bg-sky-500'
											: 'text-muted-foreground hover:text-foreground'
									)}
									onClick={() => setMode('playground')}
									type="button"
								>
									<MousePointer2 className="size-3.5" />
									{t('settings.kvm.canvas.modePlayground')}
								</button>
							</div>
						)}

						<Button
							onClick={onResetLayout}
							size="xs"
							title={t('settings.kvm.canvas.resetLayout')}
							variant="outline"
						>
							<RotateCcw className="size-3.5" />
							{t('settings.kvm.canvas.resetLayout')}
						</Button>
					</div>
				</div>
			</FrameHeader>

			<FramePanel className="space-y-4">
				{/* Architectural Proportional Snap Stage */}
				<div
					className={cn(
						'relative h-[340px] w-full select-none overflow-hidden rounded-xl border bg-muted/30 dark:bg-[#0b1220]',
						mode === 'playground' ? 'cursor-none' : 'cursor-default'
					)}
					onPointerLeave={() => {
						clearDwell()
					}}
					onPointerMove={handleStagePointerMove}
					ref={stageRef}
				>
					{/* Subtle precision dot grid */}
					<div
						aria-hidden="true"
						className="pointer-events-none absolute inset-0 opacity-60 dark:opacity-35"
						style={{
							backgroundImage:
								'radial-gradient(circle at 1px 1px, color-mix(in oklab, var(--color-muted-foreground) 32%, transparent) 1px, transparent 0)',
							backgroundSize: '20px 20px',
						}}
					/>

					{/* Top floating canvas HUD */}
					<div
						className="pointer-events-auto absolute top-2.5 right-3 left-3 z-20 flex cursor-default flex-wrap items-center justify-between gap-2"
						onPointerMove={(e) => {
							e.stopPropagation()
							clearDwell()
						}}
					>
						<div className="inline-flex items-center gap-2 rounded-full border bg-background/85 px-2.5 py-1 text-[11px] text-muted-foreground shadow-xs backdrop-blur-md">
							{mode === 'arrange' ? (
								<>
									<Hand className="size-3 text-sky-500" />
									<span>{t('settings.kvm.canvas.arrangeHint')}</span>
								</>
							) : (
								<>
									<MousePointer2 className="size-3 text-sky-500" />
									<span>{t('settings.kvm.canvas.playgroundHint')}</span>
								</>
							)}
						</div>

						<div className="flex items-center gap-1.5">
							{mode === 'playground' && (
								<>
									<button
										className={cn(
											'inline-flex cursor-pointer items-center gap-1 rounded-full border px-2.5 py-1 font-medium text-[11px] backdrop-blur-md transition-colors',
											simulateConcealedClipboard
												? 'border-amber-500/40 bg-amber-500/15 text-amber-700 dark:text-amber-300'
												: 'bg-background/85 text-muted-foreground hover:text-foreground'
										)}
										onClick={() =>
											setSimulateConcealedClipboard((prev) => !prev)
										}
										type="button"
									>
										<Lock className="size-3" />
										{simulateConcealedClipboard
											? t('settings.kvm.canvas.concealedOn')
											: t('settings.kvm.canvas.concealedOff')}
									</button>
									<button
										className="inline-flex cursor-pointer items-center gap-1 rounded-full border bg-background/85 px-2.5 py-1 font-medium text-[11px] text-foreground backdrop-blur-md transition-colors hover:bg-accent"
										onClick={onQuickSwitchNext}
										type="button"
									>
										{t('settings.kvm.canvas.quickSwitchAction')}
									</button>
									{activeScreenId !== localScreen.id && (
										<button
											className="inline-flex cursor-pointer items-center gap-1 rounded-full border border-sky-500/40 bg-sky-500/15 px-2.5 py-1 font-medium text-[11px] text-sky-700 backdrop-blur-md transition-colors hover:bg-sky-500/25 dark:text-sky-200"
											onClick={onPanicReturn}
											type="button"
										>
											<Undo2 className="size-3" />
											{t('settings.kvm.canvas.returnLocalAction')}
										</button>
									)}
								</>
							)}

							<button
								className={cn(
									'inline-flex cursor-pointer items-center gap-1 rounded-full border px-2.5 py-1 font-medium text-[11px] backdrop-blur-md transition-colors',
									showDeadZones
										? 'border-amber-500/35 bg-amber-500/12 text-amber-700 dark:text-amber-300'
										: 'bg-background/85 text-muted-foreground hover:text-foreground'
								)}
								onClick={() => setShowDeadZones((prev) => !prev)}
								type="button"
							>
								<ShieldAlert className="size-3" />
								{t('settings.kvm.canvas.deadZoneToggle', {
									px: cornerDeadZonePx,
								})}
							</button>
						</div>
					</div>

					{/* SVG Overlay Layer: Magnetic Alignment Guides, Shared Seams, 48px Corner Dead-Zones, Dwell Ring */}
					<svg
						aria-hidden="true"
						className="pointer-events-none absolute inset-0 z-10 size-full"
					>
						<title>Screen arrangement seams and alignment guides</title>

						{/* Magnetic alignment detent hairline guide while dragging */}
						{dragState?.guide && (
							<line
								stroke="#38bdf8"
								strokeDasharray="4 4"
								strokeOpacity="0.9"
								strokeWidth="1.5"
								x1={
									dragState.guide.orientation === 'horizontal'
										? 16
										: toStageX(dragState.guide.position)
								}
								x2={
									dragState.guide.orientation === 'horizontal'
										? stageSize.width - 16
										: toStageX(dragState.guide.position)
								}
								y1={
									dragState.guide.orientation === 'horizontal'
										? toStageY(dragState.guide.position)
										: 16
								}
								y2={
									dragState.guide.orientation === 'horizontal'
										? toStageY(dragState.guide.position)
										: stageSize.height - 16
								}
							/>
						)}

						{/* Shared crossing seams & corner dead-zone segments */}
						{seams.map(({ remote, seam, reachable }) => {
							const vertical = isVerticalEdge(seam.edge)
							const isPulsing = seamPulseId === remote.id
							const x1 = vertical
								? toStageX(seam.axisPos)
								: toStageX(seam.activeStart)
							const y1 = vertical
								? toStageY(seam.activeStart)
								: toStageY(seam.axisPos)
							const x2 = vertical
								? toStageX(seam.axisPos)
								: toStageX(seam.activeEnd)
							const y2 = vertical
								? toStageY(seam.activeEnd)
								: toStageY(seam.axisPos)

							return (
								<g key={remote.id}>
									{/* Passable crossing seam */}
									{seam.activeEnd > seam.activeStart && (
										<>
											<line
												stroke={
													reachable
														? isPulsing
															? '#7dd3fc'
															: '#38bdf8'
														: '#94a3b8'
												}
												strokeLinecap="round"
												strokeOpacity={
													reachable ? (isPulsing ? 0.95 : 0.65) : 0.35
												}
												strokeWidth={isPulsing ? 6 : 3}
												x1={x1}
												x2={x2}
												y1={y1}
												y2={y2}
											/>
											{reachable && isPulsing && (
												<line
													stroke="#e0f2fe"
													strokeLinecap="round"
													strokeOpacity="0.95"
													strokeWidth="1.5"
													x1={x1}
													x2={x2}
													y1={y1}
													y2={y2}
												/>
											)}
										</>
									)}

									{/* 48px corner dead-zone caps */}
									{showDeadZones &&
										seam.deadZones.map((zone) => {
											const dx1 = vertical
												? toStageX(seam.axisPos)
												: toStageX(zone.start)
											const dy1 = vertical
												? toStageY(zone.start)
												: toStageY(seam.axisPos)
											const dx2 = vertical
												? toStageX(seam.axisPos)
												: toStageX(zone.end)
											const dy2 = vertical
												? toStageY(zone.end)
												: toStageY(seam.axisPos)
											return (
												<line
													key={`${remote.id}-dz-${zone.start}-${zone.end}`}
													stroke="#f59e0b"
													strokeLinecap="round"
													strokeOpacity="0.85"
													strokeWidth="4"
													x1={dx1}
													x2={dx2}
													y1={dy1}
													y2={dy2}
												/>
											)
										})}
								</g>
							)
						})}

						{/* Dwell delay circular progress ring */}
						{mode === 'playground' && dwellProgress && (
							<g
								transform={`translate(${toStageX(dwellProgress.point.x)}, ${toStageY(dwellProgress.point.y)})`}
							>
								<circle
									cx="0"
									cy="0"
									fill="rgba(14, 165, 233, 0.14)"
									r="14"
									stroke="rgba(148, 163, 184, 0.4)"
									strokeWidth="2.5"
								/>
								<circle
									cx="0"
									cy="0"
									fill="none"
									r="14"
									stroke="#38bdf8"
									strokeDasharray={`${2 * Math.PI * 14 * dwellProgress.progress} ${2 * Math.PI * 14}`}
									strokeLinecap="round"
									strokeWidth="2.5"
									transform="rotate(-90)"
								/>
							</g>
						)}
					</svg>

					{/* Local Screen Card (Anchored Controller) */}
					{isLiveMode && effectiveRemotes.length === 0 && (
						<div className="pointer-events-none absolute inset-x-0 bottom-3 z-20 px-4 text-center text-muted-foreground text-xs">
							{t('settings.kvm.canvas.noPairedRemotes')}
						</div>
					)}
					<DisplayCard
						isActiveControl={activeScreenId === localScreen.id}
						isDragging={false}
						isLiveMode={isLiveMode}
						isReachable
						isSelected={false}
						mode={mode}
						rect={localRect}
						screen={localScreen}
						showDeadZones={showDeadZones}
						style={{
							left: toStageX(localRect.x),
							top: toStageY(localRect.y),
							width: localRect.width * transform.scale,
							height: localRect.height * transform.scale,
						}}
					/>

					{/* Remote Draggable Screen Cards */}
					{effectiveRemotes.map((remote) => {
						const rect = remoteRects.get(remote.id)
						if (!rect) return null
						const isDraggingThis = dragState?.screenId === remote.id
						const reachable = isRemoteReachable(remote, allowRelay)
						const isSelected = selectedRemote?.id === remote.id
						const parkedPos = remoteResidualPos[remote.id]
						const showResidualGhost =
							mode === 'playground' &&
							activeScreenId !== remote.id &&
							Boolean(parkedPos)

						return (
							<DisplayCard
								alignBadge={
									isDraggingThis
										? (detentLabel(dragState.detent, dragState.previewEdge) ??
											t('settings.kvm.canvas.offsetPx', {
												px: dragState.previewOffset,
											}))
										: null
								}
								isActiveControl={activeScreenId === remote.id}
								isDragging={isDraggingThis}
								isLiveMode={isLiveMode}
								isReachable={reachable}
								isSelected={isSelected}
								key={remote.id}
								mode={mode}
								onPointerDown={(e) => handleRemotePointerDown(e, remote)}
								onPointerMove={handleRemotePointerMove}
								onPointerUp={handleRemotePointerUp}
								rect={rect}
								residualBadge={
									showResidualGhost
										? residualCursorMode === 'park'
											? t('settings.kvm.canvas.cursorParked')
											: t('settings.kvm.canvas.cursorStayed')
										: null
								}
								screen={remote}
								showDeadZones={false}
								style={{
									left: toStageX(rect.x),
									top: toStageY(rect.y),
									width: rect.width * transform.scale,
									height: rect.height * transform.scale,
								}}
							/>
						)
					})}

					{/* Parked / Residual Remote Cursors in Playground Mode */}
					{mode === 'playground' &&
						effectiveRemotes.map((remote) => {
							if (activeScreenId === remote.id) return null
							const pos = remoteResidualPos[remote.id]
							if (!pos) return null
							return (
								<div
									aria-hidden="true"
									className="pointer-events-none absolute z-20 -translate-x-1 -translate-y-1 opacity-55 transition-all duration-300"
									key={`ghost-${remote.id}`}
									style={{
										left: toStageX(pos.x),
										top: toStageY(pos.y),
									}}
								>
									<SimulatedCursor muted />
								</div>
							)
						})}

					{/* Active Simulated Cursor in Playground Mode */}
					{mode === 'playground' && (
						<div
							aria-hidden="true"
							className="pointer-events-none absolute z-30 -translate-x-1 -translate-y-1"
							style={{
								left: toStageX(cursorPos.x),
								top: toStageY(cursorPos.y),
							}}
						>
							<SimulatedCursor
								activeOnRemote={activeScreenId !== localScreen.id}
							/>
						</div>
					)}

					{/* Blocked Crossing / Clipboard Pulse Floating Toast inside Canvas */}
					<div className="pointer-events-none absolute right-3 bottom-2.5 left-3 z-30 flex items-end justify-between gap-2">
						<AnimatePresence>
							{blockedNotice && (
								<motion.div
									animate={{ opacity: 1, y: 0 }}
									className="inline-flex items-center gap-1.5 rounded-lg border border-amber-500/35 bg-amber-500/15 px-2.5 py-1 font-medium text-amber-800 text-xs shadow-xs backdrop-blur-md dark:text-amber-200"
									exit={{ opacity: 0, y: 4 }}
									initial={{ opacity: 0, y: 6 }}
									key={blockedNotice.id}
									transition={{ duration: 0.16 }}
								>
									<ShieldAlert className="size-3.5 shrink-0" />
									{blockedNotice.kind === 'dead_zone'
										? t('settings.kvm.canvas.blockedDeadZone', {
												px: cornerDeadZonePx,
											})
										: blockedNotice.kind === 'relay_blocked'
											? t('settings.kvm.canvas.blockedRelay')
											: t('settings.kvm.canvas.blockedOffline')}
								</motion.div>
							)}
						</AnimatePresence>

						<AnimatePresence>
							{clipboardBanner && (
								<motion.div
									animate={{ opacity: 1, y: 0 }}
									className={cn(
										'ml-auto inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 font-medium text-xs shadow-xs backdrop-blur-md',
										clipboardBanner.skippedConcealed
											? 'border-amber-500/35 bg-amber-500/15 text-amber-800 dark:text-amber-200'
											: 'border-emerald-500/35 bg-emerald-500/15 text-emerald-800 dark:text-emerald-200'
									)}
									exit={{ opacity: 0, y: 4 }}
									initial={{ opacity: 0, y: 6 }}
									key={clipboardBanner.id}
									transition={{ duration: 0.16 }}
								>
									{clipboardBanner.skippedConcealed ? (
										<>
											<Lock className="size-3.5 shrink-0" />
											{t('settings.kvm.canvas.clipboardConcealedSkipped')}
										</>
									) : (
										<>
											<ClipboardCheck className="size-3.5 shrink-0" />
											{t('settings.kvm.canvas.clipboardSynced')}
										</>
									)}
								</motion.div>
							)}
						</AnimatePresence>
					</div>
				</div>

				{/* Selected Remote Display Precision Bar */}
				{selectedRemote && (
					<div className="flex flex-col gap-3 rounded-xl border bg-muted/25 p-3.5 sm:flex-row sm:items-center sm:justify-between">
						<div className="flex min-w-0 items-center gap-3">
							<div className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-background shadow-xs/5">
								<KvmOsIcon className="size-4" os={selectedRemote.os} />
							</div>
							<div className="min-w-0">
								<div className="flex flex-wrap items-center gap-1.5">
									<span className="truncate font-semibold text-sm">
										{selectedRemote.name}
									</span>
									<Badge
										size="sm"
										variant={
											selectedRemote.transport === 'direct'
												? 'success'
												: selectedRemote.transport === 'relay'
													? allowRelay
														? 'warning'
														: 'error'
													: 'secondary'
										}
									>
										{selectedRemote.transport === 'direct' ? (
											<Wifi className="size-3" />
										) : selectedRemote.transport === 'relay' ? (
											<Globe className="size-3" />
										) : (
											<WifiOff className="size-3" />
										)}
										{selectedRemote.transport === 'direct' &&
										selectedRemote.latencyMs != null
											? t('settings.kvm.transport.directWithLatency', {
													ms: Math.round(selectedRemote.latencyMs * 10) / 10,
												})
											: selectedRemote.transport === 'relay' &&
													selectedRemote.latencyMs != null
												? allowRelay
													? t('settings.kvm.transport.relayWithLatency', {
															ms:
																Math.round(selectedRemote.latencyMs * 10) / 10,
														})
													: t('settings.kvm.transport.relayBlocked')
												: t('settings.kvm.transport.offline')}
									</Badge>
								</div>
								<div className="mt-0.5 text-muted-foreground text-xs">
									{selectedRemote.widthPx}×{selectedRemote.heightPx} ·{' '}
									{Math.round(selectedRemote.scaleFactor * 100)}% ·{' '}
									{t('settings.kvm.canvas.edgeLabel', {
										edge: t(
											`settings.kvm.edges.${selectedRemote.edge ?? 'right'}`
										),
									})}
								</div>
							</div>
						</div>

						{/* Precision controls: edge snap, alignment detents, demo network simulator, enable switch */}
						<div className="flex flex-wrap items-center gap-2">
							<div className="inline-flex items-center rounded-lg border bg-background p-0.5">
								{(['left', 'top', 'bottom', 'right'] as const).map((edge) => (
									<button
										className={cn(
											'rounded-md px-2 py-1 font-medium text-[11px] transition-colors',
											(selectedRemote.edge ?? 'right') === edge
												? 'bg-secondary text-secondary-foreground'
												: 'text-muted-foreground hover:text-foreground'
										)}
										key={edge}
										onClick={() => handleQuickEdge(edge)}
										type="button"
									>
										{t(`settings.kvm.edges.${edge}`)}
									</button>
								))}
							</div>

							<div className="inline-flex items-center rounded-lg border bg-background p-0.5">
								{isVerticalEdge(selectedRemote.edge ?? 'right') ? (
									<>
										<button
											className="rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
											onClick={() => handleQuickAlign('start')}
											title={t('settings.kvm.canvas.alignTop')}
											type="button"
										>
											<AlignStartHorizontal className="size-3.5" />
										</button>
										<button
											className="rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
											onClick={() => handleQuickAlign('center')}
											title={t('settings.kvm.canvas.alignCenter')}
											type="button"
										>
											<AlignCenterHorizontal className="size-3.5" />
										</button>
										<button
											className="rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
											onClick={() => handleQuickAlign('end')}
											title={t('settings.kvm.canvas.alignBottom')}
											type="button"
										>
											<AlignEndHorizontal className="size-3.5" />
										</button>
									</>
								) : (
									<>
										<button
											className="rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
											onClick={() => handleQuickAlign('start')}
											title={t('settings.kvm.canvas.alignLeft')}
											type="button"
										>
											<AlignStartVertical className="size-3.5" />
										</button>
										<button
											className="rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
											onClick={() => handleQuickAlign('center')}
											title={t('settings.kvm.canvas.alignCenter')}
											type="button"
										>
											<AlignCenterVertical className="size-3.5" />
										</button>
										<button
											className="rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
											onClick={() => handleQuickAlign('end')}
											title={t('settings.kvm.canvas.alignRight')}
											type="button"
										>
											<AlignEndVertical className="size-3.5" />
										</button>
									</>
								)}
							</div>

							{isLiveMode ? (
								onSwitchToRemote && (
									<Button
										disabled={!isRemoteReachable(selectedRemote, allowRelay)}
										onClick={() => onSwitchToRemote(selectedRemote.id)}
										size="xs"
										variant="outline"
									>
										{t('settings.kvm.canvas.switchToScreen')}
									</Button>
								)
							) : (
								<Button
									onClick={handleCycleTransport}
									size="xs"
									variant="outline"
								>
									{t('settings.kvm.canvas.cycleNetwork')}
								</Button>
							)}

							<div className="flex items-center gap-1.5 pl-1">
								<Switch
									checked={selectedRemote.enabled}
									onCheckedChange={handleToggleRemoteEnabled}
								/>
							</div>
						</div>
					</div>
				)}
			</FramePanel>
		</Frame>
	)
}

interface DisplayCardProps {
	screen: KvmScreen
	rect: KvmScreenRect
	mode: CanvasMode
	isSelected: boolean
	isDragging: boolean
	isActiveControl: boolean
	isLiveMode?: boolean
	isReachable: boolean
	showDeadZones: boolean
	alignBadge?: string | null
	residualBadge?: string | null
	style: React.CSSProperties
	onPointerDown?: (e: React.PointerEvent<HTMLDivElement>) => void
	onPointerMove?: (e: React.PointerEvent<HTMLDivElement>) => void
	onPointerUp?: (e: React.PointerEvent<HTMLDivElement>) => void
}

function DisplayCard({
	screen,
	mode,
	isSelected,
	isDragging,
	isActiveControl,
	isLiveMode = false,
	isReachable,
	showDeadZones,
	alignBadge,
	residualBadge,
	style,
	onPointerDown,
	onPointerMove,
	onPointerUp,
}: DisplayCardProps) {
	const { t } = useTranslation()
	const isLocal = screen.isLocal
	const isDraggable = !isLocal && mode === 'arrange'

	return (
		<div
			className={cn(
				'absolute flex flex-col justify-between overflow-hidden rounded-xl border p-2.5 transition-[box-shadow,border-color,background-color] duration-150',
				isLocal
					? 'z-10 border-sky-500/55 bg-gradient-to-br from-sky-500/14 via-background/95 to-indigo-500/10 shadow-[0_6px_22px_rgba(14,165,233,0.12)] dark:from-sky-500/18 dark:via-slate-900/95 dark:to-indigo-500/14'
					: cn(
							'z-10 bg-background/95 shadow-sm dark:bg-slate-900/92',
							isSelected
								? 'border-sky-500/65 ring-2 ring-sky-500/20'
								: 'border-border hover:border-foreground/30',
							!isReachable && 'border-dashed opacity-65'
						),
				isActiveControl &&
					(mode === 'playground' || isLiveMode) &&
					'ring-2 ring-sky-400/75 shadow-[0_0_24px_rgba(56,189,248,0.22)]',
				isDragging &&
					'z-30 scale-[1.015] border-sky-400 shadow-[0_14px_34px_rgba(14,165,233,0.25)] ring-2 ring-sky-400/35',
				isDraggable && (isDragging ? 'cursor-grabbing' : 'cursor-grab')
			)}
			onPointerDown={onPointerDown}
			onPointerMove={onPointerMove}
			onPointerUp={onPointerUp}
			style={style}
		>
			{/* Miniature OS desktop chrome bar */}
			<div className="flex items-center justify-between gap-1.5">
				<div className="flex min-w-0 items-center gap-1.5">
					{screen.os === 'macos' ? (
						<span
							className="flex shrink-0 items-center gap-1"
							aria-hidden="true"
						>
							<span className="size-1.5 rounded-full bg-rose-400/80" />
							<span className="size-1.5 rounded-full bg-amber-400/80" />
							<span className="size-1.5 rounded-full bg-emerald-400/80" />
						</span>
					) : (
						<span
							aria-hidden="true"
							className="h-1.5 w-3.5 shrink-0 rounded-full bg-sky-500/60"
						/>
					)}
					<KvmOsIcon className="size-3 text-muted-foreground" os={screen.os} />
				</div>

				{/* Online & latency dot */}
				<div className="flex shrink-0 items-center gap-1">
					<span
						className={cn(
							'size-1.5 rounded-full',
							isLocal
								? 'bg-sky-500'
								: !screen.online || !screen.enabled
									? 'bg-muted-foreground/45'
									: screen.transport === 'direct'
										? 'bg-emerald-500'
										: 'bg-amber-500'
						)}
					/>
					{!isLocal && screen.latencyMs != null && screen.online && (
						<span className="font-mono text-[10px] text-muted-foreground">
							{Math.round(screen.latencyMs * 10) / 10}ms
						</span>
					)}
				</div>
			</div>

			{/* Center display identity */}
			<div className="my-auto py-1 text-center">
				<div className="truncate font-semibold text-foreground text-xs leading-tight">
					{screen.name}
				</div>
				<div className="mt-0.5 truncate font-mono text-[10px] text-muted-foreground">
					{screen.widthPx}×{screen.heightPx}
				</div>
			</div>

			{/* Bottom role / status micro-bar */}
			<div className="flex items-center justify-between gap-1 text-[10px]">
				{isLocal ? (
					<span className="mx-auto rounded-full bg-sky-500/12 px-2 py-0.5 font-medium text-sky-700 dark:text-sky-300">
						{t('settings.kvm.canvas.localBadge')}
					</span>
				) : (
					<span className="mx-auto truncate text-muted-foreground">
						{residualBadge ??
							(isActiveControl && (mode === 'playground' || isLiveMode)
								? t('settings.kvm.canvas.activeCursorBadge')
								: screen.online && screen.enabled
									? screen.transport === 'direct'
										? t('settings.kvm.transport.directShort')
										: t('settings.kvm.transport.relayShort')
									: t('settings.kvm.transport.offline'))}
					</span>
				)}
			</div>

			{/* Subtle 4-corner dead-zone ticks on local screen */}
			{isLocal && showDeadZones && (
				<>
					<span className="pointer-events-none absolute top-0 left-0 size-2.5 rounded-tl-xl border-amber-500/75 border-t-2 border-l-2" />
					<span className="pointer-events-none absolute top-0 right-0 size-2.5 rounded-tr-xl border-amber-500/75 border-t-2 border-r-2" />
					<span className="pointer-events-none absolute bottom-0 left-0 size-2.5 rounded-bl-xl border-amber-500/75 border-b-2 border-l-2" />
					<span className="pointer-events-none absolute right-0 bottom-0 size-2.5 rounded-br-xl border-amber-500/75 border-r-2 border-b-2" />
				</>
			)}

			{/* Magnetic snap badge while dragging */}
			{alignBadge && (
				<div className="pointer-events-none absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2 rounded-md border border-sky-400/50 bg-slate-950/85 px-2 py-0.5 font-medium text-[10px] text-sky-200 shadow-md backdrop-blur-sm">
					{alignBadge}
				</div>
			)}
		</div>
	)
}

function SimulatedCursor({
	activeOnRemote = false,
	muted = false,
}: {
	activeOnRemote?: boolean
	muted?: boolean
}) {
	return (
		<svg
			aria-hidden="true"
			className={cn(
				'size-5 drop-shadow-[0_2px_4px_rgba(0,0,0,0.45)]',
				muted
					? 'text-slate-400'
					: activeOnRemote
						? 'text-sky-400'
						: 'text-foreground'
			)}
			fill="currentColor"
			viewBox="0 0 24 24"
		>
			<title>Simulated cursor</title>
			<path
				d="M5.5 3.2 18.8 12.6l-5.7 1.1-2.7 5.2-4.9-15.7Z"
				stroke={muted ? '#1e293b' : '#ffffff'}
				strokeLinejoin="round"
				strokeWidth="1.5"
			/>
		</svg>
	)
}
