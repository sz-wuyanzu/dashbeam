import {
	Globe,
	History,
	LayoutGrid,
	Mail,
	MessageSquare,
	Monitor,
	Settings,
	Touchpad,
} from 'lucide-react'
import {
	type DragEvent as ReactDragEvent,
	type KeyboardEvent as ReactKeyboardEvent,
	type PointerEvent as ReactPointerEvent,
	useCallback,
	useEffect,
	useMemo,
	useRef,
	useState,
} from 'react'
import { NavLink, useLocation, useNavigate } from 'react-router-dom'
import { useTranslation } from '@/i18n'
import { computeAlertableChatTotalUnread } from '@/lib/chat'
import {
	IS_DESKTOP,
	IS_HOSTS_SUPPORTED,
	IS_KVM_TOUCHPAD_SUPPORTED,
	IS_MAIL_WATCHER_SUPPORTED,
	IS_MOBILE,
	IS_TAURI,
	SHOW_KVM_SETTINGS,
} from '@/lib/platform'
import { cn } from '@/lib/utils'
import {
	clampDragDeltaY,
	computeDragSiblingShift,
	computeDragTargetIndex,
	mergeVisibleWorkbenchNavOrder,
	reorderList,
	sortWorkbenchNavItems,
} from '@/lib/workbench-nav'
import { useAppSettingStore } from '@/store/app-setting'
import { useChatStore } from '@/store/chat-store'
import { useOtpStore } from '@/store/otp-store'
import { useReceiverContext } from '../receiver/ReceiverProvider'
import { useSenderContext } from '../sender/SenderProvider'

interface NavEntry {
	to: string
	labelKey: string
	icon: React.ComponentType<{ className?: string }>
	end?: boolean
	matchPrefix?: string
}

interface DragState {
	activeId: string
	fromIndex: number
	targetIndex: number
	deltaY: number
	slotTops: number[]
}

interface DragSession {
	id: string
	fromIndex: number
	targetIndex: number
	pointerId: number
	startX: number
	startY: number
	startScrollTop: number
	slotTops: number[]
	slotCenters: number[]
	orderedIds: string[]
	active: boolean
	captureEl: HTMLDivElement | null
}

const DRAG_ACTIVATION_THRESHOLD_PX = 6
const DRAG_HYSTERESIS_PX = 4
const DRAG_OVERSCROLL_PX = 4

const OVERVIEW_NAV_ITEM: NavEntry = {
	to: '/',
	labelKey: 'common:nav.overview',
	icon: LayoutGrid,
	end: true,
}

const DESKTOP_MODULE_NAV_ITEMS: NavEntry[] = [
	{
		to: '/chat',
		labelKey: 'common:nav.chat',
		icon: MessageSquare,
	},
	...(IS_DESKTOP
		? [
				{
					to: '/otp',
					labelKey: 'common:nav.mailbox',
					icon: Mail,
				},
			]
		: []),
	...(SHOW_KVM_SETTINGS
		? [
				{
					to: '/kvm',
					labelKey: 'common:nav.kvm',
					icon: Monitor,
				},
			]
		: []),
	...(IS_HOSTS_SUPPORTED
		? [
				{
					to: '/hosts',
					labelKey: 'common:nav.hosts',
					icon: Globe,
				},
			]
		: []),
]

const DESKTOP_SYSTEM_NAV_ITEMS: NavEntry[] = [
	{
		to: '/history',
		labelKey: 'common:nav.history',
		icon: History,
	},
	{
		to: '/settings',
		labelKey: 'common:nav.settings',
		icon: Settings,
		matchPrefix: '/settings',
	},
]

const preventNativeDrag = (event: ReactDragEvent<HTMLElement>) => {
	event.preventDefault()
}

export function WorkbenchTopTransferPill() {
	const { t } = useTranslation()
	const navigate = useNavigate()
	const location = useLocation()
	const { isSharing, isTransporting, transferProgress, selectedPath } =
		useSenderContext()
	const { isReceiving, isTransporting: isRecvTransporting } =
		useReceiverContext()

	if (!IS_TAURI) return null

	const activeSend = isSharing || isTransporting
	const activeRecv = isReceiving || isRecvTransporting
	if (!activeSend && !activeRecv) return null
	if (location.pathname === '/transfer') return null

	const pct = transferProgress?.percentage
		? `${Math.round(transferProgress.percentage)}%`
		: null
	const label = activeSend
		? selectedPath?.split(/[/\\]/).pop() || t('common:send')
		: t('common:receive')

	return (
		<button
			type="button"
			onClick={() => navigate('/transfer')}
			className="inline-flex items-center gap-2 rounded-full border border-border/80 bg-card/90 px-3 py-1 text-xs shadow-[0_1px_4px_rgba(0,0,0,0.08)] backdrop-blur-xl hover:border-primary/50 hover:bg-card transition-all cursor-pointer active:scale-[0.98]"
		>
			<span className="h-2 w-2 rounded-full bg-primary animate-pulse" />
			<span className="max-w-[140px] truncate font-medium">{label}</span>
			{pct ? (
				<span className="font-mono tabular-nums text-primary font-medium">
					{pct}
				</span>
			) : null}
		</button>
	)
}

export function DesktopWorkbenchRail() {
	const { t } = useTranslation()
	const location = useLocation()
	const otpCount = useOtpStore((s) => s.items.length)
	const summariesByPeer = useChatStore((s) => s.summariesByPeer)
	const groupsById = useChatStore((s) => s.groupsById)
	const mutedChatConversations = useAppSettingStore(
		(s) => s.mutedChatConversations
	)
	const chatUnread = useMemo(
		() =>
			computeAlertableChatTotalUnread(
				summariesByPeer,
				groupsById,
				mutedChatConversations
			),
		[groupsById, mutedChatConversations, summariesByPeer]
	)
	const workbenchNavOrder = useAppSettingStore((s) => s.workbenchNavOrder)
	const setWorkbenchNavOrder = useAppSettingStore((s) => s.setWorkbenchNavOrder)

	const asideRef = useRef<HTMLElement | null>(null)
	const itemRefs = useRef<Map<string, HTMLDivElement>>(new Map())
	const linkRefs = useRef<Map<string, HTMLAnchorElement>>(new Map())
	const dragSessionRef = useRef<DragSession | null>(null)
	const cleanupWindowListenersRef = useRef<(() => void) | null>(null)
	const prevBodyCursorRef = useRef<string | null>(null)
	const suppressNextClickRef = useRef(false)
	const suppressClickTimerRef = useRef<number | null>(null)
	const [dragState, setDragState] = useState<DragState | null>(null)

	const orderedModuleItems = useMemo(
		() => sortWorkbenchNavItems(DESKTOP_MODULE_NAV_ITEMS, workbenchNavOrder),
		[workbenchNavOrder]
	)
	const canReorder = orderedModuleItems.length > 1

	const restoreBodyCursor = useCallback(() => {
		if (prevBodyCursorRef.current !== null && typeof document !== 'undefined') {
			document.body.style.cursor = prevBodyCursorRef.current
			prevBodyCursorRef.current = null
		}
	}, [])

	const clearWindowListeners = useCallback(() => {
		cleanupWindowListenersRef.current?.()
		cleanupWindowListenersRef.current = null
	}, [])

	const endDragSession = useCallback(
		(commitReorder: boolean) => {
			const session = dragSessionRef.current
			dragSessionRef.current = null
			clearWindowListeners()

			if (session?.active) {
				if (session.captureEl) {
					try {
						if (session.captureEl.hasPointerCapture(session.pointerId)) {
							session.captureEl.releasePointerCapture(session.pointerId)
						}
					} catch {
						// Ignore if pointer capture already ended.
					}
				}
				restoreBodyCursor()

				if (commitReorder) {
					suppressNextClickRef.current = true
					if (suppressClickTimerRef.current !== null) {
						window.clearTimeout(suppressClickTimerRef.current)
					}
					suppressClickTimerRef.current = window.setTimeout(() => {
						suppressNextClickRef.current = false
						suppressClickTimerRef.current = null
					}, 80)

					if (session.targetIndex !== session.fromIndex) {
						const nextVisibleIds = reorderList(
							session.orderedIds,
							session.fromIndex,
							session.targetIndex
						)
						const nextFullOrder = mergeVisibleWorkbenchNavOrder(
							useAppSettingStore.getState().workbenchNavOrder,
							nextVisibleIds
						)
						setWorkbenchNavOrder(nextFullOrder)
					}
				}
			}

			setDragState(null)
		},
		[clearWindowListeners, restoreBodyCursor, setWorkbenchNavOrder]
	)

	useEffect(() => {
		return () => {
			dragSessionRef.current = null
			clearWindowListeners()
			restoreBodyCursor()
			if (suppressClickTimerRef.current !== null) {
				window.clearTimeout(suppressClickTimerRef.current)
				suppressClickTimerRef.current = null
			}
		}
	}, [clearWindowListeners, restoreBodyCursor])

	const handleModulePointerDown = useCallback(
		(
			event: ReactPointerEvent<HTMLDivElement>,
			item: NavEntry,
			fromIndex: number
		) => {
			if (!canReorder || event.button !== 0 || !event.isPrimary) return

			const slotRects: DOMRect[] = []
			for (const entry of orderedModuleItems) {
				const el = itemRefs.current.get(entry.to)
				if (!el) return
				slotRects.push(el.getBoundingClientRect())
			}

			endDragSession(false)

			const slotTops = slotRects.map((rect) => rect.top)
			const slotCenters = slotRects.map((rect) => rect.top + rect.height / 2)
			const session: DragSession = {
				id: item.to,
				fromIndex,
				targetIndex: fromIndex,
				pointerId: event.pointerId,
				startX: event.clientX,
				startY: event.clientY,
				startScrollTop: asideRef.current?.scrollTop ?? 0,
				slotTops,
				slotCenters,
				orderedIds: orderedModuleItems.map((entry) => entry.to),
				active: false,
				captureEl: event.currentTarget,
			}
			dragSessionRef.current = session

			const handlePointerMove = (moveEvent: PointerEvent) => {
				const current = dragSessionRef.current
				if (!current || moveEvent.pointerId !== current.pointerId) return

				const scrollDelta =
					(asideRef.current?.scrollTop ?? 0) - current.startScrollTop
				const rawDeltaY = moveEvent.clientY - current.startY + scrollDelta
				const distance = Math.hypot(
					moveEvent.clientX - current.startX,
					rawDeltaY
				)

				if (!current.active) {
					if (distance < DRAG_ACTIVATION_THRESHOLD_PX) return
					current.active = true
					if (current.captureEl) {
						try {
							current.captureEl.setPointerCapture(current.pointerId)
						} catch {
							// Fallback cleanly to window listeners if capture is unavailable.
						}
					}
					if (
						typeof document !== 'undefined' &&
						prevBodyCursorRef.current === null
					) {
						prevBodyCursorRef.current = document.body.style.cursor
						document.body.style.cursor = 'grabbing'
					}
				}

				const deltaY = clampDragDeltaY(
					rawDeltaY,
					current.fromIndex,
					current.slotTops,
					DRAG_OVERSCROLL_PX
				)
				const draggedCenterY = current.slotCenters[current.fromIndex] + deltaY
				const targetIndex = computeDragTargetIndex(
					draggedCenterY,
					current.slotCenters,
					current.targetIndex,
					DRAG_HYSTERESIS_PX
				)
				current.targetIndex = targetIndex

				setDragState({
					activeId: current.id,
					fromIndex: current.fromIndex,
					targetIndex,
					deltaY,
					slotTops: current.slotTops,
				})
			}

			const handlePointerUp = (upEvent: PointerEvent) => {
				const current = dragSessionRef.current
				if (!current || upEvent.pointerId !== current.pointerId) return
				endDragSession(true)
			}

			const handlePointerCancel = (cancelEvent: PointerEvent) => {
				const current = dragSessionRef.current
				if (!current || cancelEvent.pointerId !== current.pointerId) return
				endDragSession(false)
			}

			const handleWindowBlur = () => {
				endDragSession(false)
			}

			const handleKeyDown = (keyEvent: KeyboardEvent) => {
				if (keyEvent.key === 'Escape') {
					endDragSession(false)
				}
			}

			window.addEventListener('pointermove', handlePointerMove)
			window.addEventListener('pointerup', handlePointerUp)
			window.addEventListener('pointercancel', handlePointerCancel)
			window.addEventListener('blur', handleWindowBlur)
			window.addEventListener('keydown', handleKeyDown)

			cleanupWindowListenersRef.current = () => {
				window.removeEventListener('pointermove', handlePointerMove)
				window.removeEventListener('pointerup', handlePointerUp)
				window.removeEventListener('pointercancel', handlePointerCancel)
				window.removeEventListener('blur', handleWindowBlur)
				window.removeEventListener('keydown', handleKeyDown)
			}
		},
		[canReorder, endDragSession, orderedModuleItems]
	)

	const handleModuleKeyDown = useCallback(
		(event: ReactKeyboardEvent<HTMLElement>, itemId: string, index: number) => {
			if (!canReorder || !event.altKey) return
			if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return

			const nextIndex = event.key === 'ArrowUp' ? index - 1 : index + 1
			if (nextIndex < 0 || nextIndex >= orderedModuleItems.length) return

			event.preventDefault()
			const nextVisibleIds = reorderList(
				orderedModuleItems.map((entry) => entry.to),
				index,
				nextIndex
			)
			const nextFullOrder = mergeVisibleWorkbenchNavOrder(
				useAppSettingStore.getState().workbenchNavOrder,
				nextVisibleIds
			)
			setWorkbenchNavOrder(nextFullOrder)
			window.requestAnimationFrame(() => {
				linkRefs.current.get(itemId)?.focus()
			})
		},
		[canReorder, orderedModuleItems, setWorkbenchNavOrder]
	)

	const handleNavClickCapture = useCallback(
		(event: React.MouseEvent<HTMLElement>) => {
			if (!suppressNextClickRef.current) return
			event.preventDefault()
			event.stopPropagation()
			suppressNextClickRef.current = false
			if (suppressClickTimerRef.current !== null) {
				window.clearTimeout(suppressClickTimerRef.current)
				suppressClickTimerRef.current = null
			}
		},
		[]
	)

	if (!IS_TAURI || IS_MOBILE) return null

	const renderLink = (
		item: NavEntry,
		options?: { reorderable?: boolean; isDraggingThis?: boolean }
	) => {
		const Icon = item.icon
		const reorderable = Boolean(options?.reorderable)
		const isDraggingThis = Boolean(options?.isDraggingThis)
		const isPrefixMatch = item.matchPrefix
			? location.pathname.startsWith(item.matchPrefix)
			: false

		return (
			<NavLink
				key={item.to}
				ref={(node) => {
					if (node) {
						linkRefs.current.set(item.to, node)
					} else {
						linkRefs.current.delete(item.to)
					}
				}}
				to={item.to}
				end={item.end}
				draggable={false}
				title={reorderable ? t('common:nav.dragToReorderHint') : undefined}
				onDragStart={preventNativeDrag}
				className={({ isActive }) => {
					const active = isActive || isPrefixMatch
					return cn(
						'group relative flex w-full flex-col items-center gap-1 rounded-[12px] px-1.5 py-2 text-[11px] font-medium tracking-[-0.005em] transition-all duration-150',
						isDraggingThis
							? 'cursor-grabbing bg-card text-foreground shadow-[0_8px_22px_rgba(0,0,0,0.16)] ring-1 ring-primary/40'
							: active
								? 'bg-primary/[0.13] text-primary dark:bg-primary/[0.22] dark:text-[#409cff]'
								: 'text-muted-foreground hover:text-foreground hover:bg-foreground/[0.05] dark:hover:bg-white/[0.07]'
					)
				}}
			>
				{reorderable ? (
					<span
						aria-hidden="true"
						className={cn(
							'pointer-events-none absolute top-1 left-1/2 flex -translate-x-1/2 items-center gap-[2px] transition-opacity',
							isDraggingThis
								? 'opacity-65'
								: 'opacity-0 group-hover:opacity-45 group-focus-visible:opacity-45'
						)}
					>
						<span className="h-[2.5px] w-[2.5px] rounded-full bg-current" />
						<span className="h-[2.5px] w-[2.5px] rounded-full bg-current" />
						<span className="h-[2.5px] w-[2.5px] rounded-full bg-current" />
					</span>
				) : null}
				<Icon className="h-[18px] w-[18px] shrink-0" />
				<span className="truncate max-w-full leading-tight">
					{t(item.labelKey)}
				</span>
				{item.to === '/' && otpCount > 0 ? (
					<span className="absolute top-1 right-1.5 flex min-w-[16px] h-[16px] items-center justify-center rounded-full bg-primary px-1 text-[10px] font-semibold tabular-nums leading-none text-primary-foreground shadow-xs">
						{otpCount}
					</span>
				) : null}
				{item.to === '/chat' && chatUnread > 0 ? (
					<span className="absolute top-1 right-1.5 flex min-w-[16px] h-[16px] items-center justify-center rounded-full bg-[#ff3b30] dark:bg-[#ff453a] px-1 text-[10px] font-semibold tabular-nums leading-none text-white shadow-xs">
						{chatUnread > 99 ? '99+' : chatUnread}
					</span>
				) : null}
			</NavLink>
		)
	}

	return (
		<aside
			ref={asideRef}
			className="flex min-h-0 w-[76px] shrink-0 flex-col items-center justify-between gap-3 overflow-y-auto border-r border-border/75 apple-vibrancy px-2 py-3 select-none"
		>
			<nav
				onClickCapture={handleNavClickCapture}
				className="flex w-full shrink-0 flex-col items-center gap-1.5"
			>
				{renderLink(OVERVIEW_NAV_ITEM)}
				{orderedModuleItems.map((item, index) => {
					const isDraggingThis = dragState?.activeId === item.to
					const shiftY =
						dragState && !isDraggingThis
							? computeDragSiblingShift(
									index,
									dragState.fromIndex,
									dragState.targetIndex,
									dragState.slotTops
								)
							: 0
					const wrapperStyle = isDraggingThis
						? {
								transform: `translate3d(0, ${dragState.deltaY}px, 0) scale(1.03)`,
								zIndex: 20,
							}
						: shiftY !== 0
							? {
									transform: `translate3d(0, ${shiftY}px, 0)`,
								}
							: undefined

					return (
						<div
							key={item.to}
							ref={(node) => {
								if (node) {
									itemRefs.current.set(item.to, node)
								} else {
									itemRefs.current.delete(item.to)
								}
							}}
							draggable={false}
							onDragStart={preventNativeDrag}
							onPointerDown={(event) =>
								handleModulePointerDown(event, item, index)
							}
							onKeyDown={(event) => handleModuleKeyDown(event, item.to, index)}
							style={wrapperStyle}
							className={cn(
								'w-full',
								canReorder && 'touch-none',
								isDraggingThis && 'relative z-20',
								dragState &&
									!isDraggingThis &&
									'transition-transform duration-150 ease-out'
							)}
						>
							{renderLink(item, {
								reorderable: canReorder,
								isDraggingThis,
							})}
						</div>
					)
				})}
			</nav>
			<div className="flex w-full shrink-0 flex-col items-center gap-1.5 border-t border-border/70 pt-2.5">
				{DESKTOP_SYSTEM_NAV_ITEMS.map((item) => renderLink(item))}
			</div>
		</aside>
	)
}

export function MobileWorkbenchBottomNav() {
	const { t } = useTranslation()
	const location = useLocation()
	const summariesByPeer = useChatStore((s) => s.summariesByPeer)
	const groupsById = useChatStore((s) => s.groupsById)
	const activeViewPeerId = useChatStore((s) => s.activeViewPeerId)
	const activeViewGroupId = useChatStore((s) => s.activeViewGroupId)
	const mutedChatConversations = useAppSettingStore(
		(s) => s.mutedChatConversations
	)
	const chatUnread = useMemo(
		() =>
			computeAlertableChatTotalUnread(
				summariesByPeer,
				groupsById,
				mutedChatConversations
			),
		[groupsById, mutedChatConversations, summariesByPeer]
	)
	const otpCount = useOtpStore((s) => s.items.length)
	const isInMobileChatDetail =
		location.pathname.startsWith('/chat') &&
		Boolean(activeViewPeerId || activeViewGroupId)

	if (!IS_TAURI || !IS_MOBILE || isInMobileChatDetail) return null

	const items: NavEntry[] = [
		{
			to: '/',
			labelKey: 'common:nav.overview',
			icon: LayoutGrid,
			end: true,
		},
		{
			to: '/chat',
			labelKey: 'common:nav.chat',
			icon: MessageSquare,
		},
		...(IS_MAIL_WATCHER_SUPPORTED
			? [
					{
						to: '/otp',
						labelKey: 'common:nav.mailbox',
						icon: Mail,
					},
				]
			: []),
		...(IS_KVM_TOUCHPAD_SUPPORTED
			? [
					{
						to: '/touchpad',
						labelKey: 'common:nav.touchpad',
						icon: Touchpad,
					},
				]
			: []),
		{
			to: '/settings',
			labelKey: 'common:nav.settings',
			icon: Settings,
			matchPrefix: '/settings',
		},
	]

	const gridColsClass =
		items.length === 5
			? 'grid-cols-5'
			: items.length === 4
				? 'grid-cols-4'
				: 'grid-cols-3'

	return (
		<nav
			className={cn(
				'grid border-t border-border/75 apple-vibrancy shrink-0',
				gridColsClass
			)}
			style={{
				paddingBottom: 'var(--safe-area-bottom)',
				paddingLeft: 'var(--safe-area-left)',
				paddingRight: 'var(--safe-area-right)',
			}}
		>
			{items.map((item) => {
				const Icon = item.icon
				const isPrefixMatch = item.matchPrefix
					? location.pathname.startsWith(item.matchPrefix)
					: false

				return (
					<NavLink
						key={item.to}
						to={item.to}
						end={item.end}
						className={({ isActive }) => {
							const active = isActive || isPrefixMatch
							return cn(
								'relative flex flex-col items-center justify-center gap-0.5 py-2 text-[10.5px] transition-colors',
								active
									? 'text-primary font-semibold'
									: 'text-muted-foreground hover:text-foreground'
							)
						}}
					>
						{({ isActive }) => {
							const active = isActive || isPrefixMatch
							return (
								<>
									<span
										className={cn(
											'flex h-7 w-11 items-center justify-center rounded-full transition-colors duration-150',
											active && 'bg-primary/[0.12] dark:bg-primary/[0.22]'
										)}
									>
										<Icon className="h-[19px] w-[19px]" />
									</span>
									<span className="truncate max-w-full px-1 leading-tight">
										{t(item.labelKey)}
									</span>
									{item.to === '/chat' && chatUnread > 0 ? (
										<span className="absolute top-1 right-2.5 flex min-w-[16px] h-[16px] items-center justify-center rounded-full bg-[#ff3b30] dark:bg-[#ff453a] px-1 text-[10px] font-semibold tabular-nums leading-none text-white shadow-xs">
											{chatUnread > 99 ? '99+' : chatUnread}
										</span>
									) : null}
									{item.to === '/otp' && otpCount > 0 ? (
										<span className="absolute top-1 right-2.5 flex min-w-[16px] h-[16px] items-center justify-center rounded-full bg-[#34c759] dark:bg-[#30d158] px-1 text-[10px] font-semibold tabular-nums leading-none text-white shadow-xs">
											{otpCount > 99 ? '99+' : otpCount}
										</span>
									) : null}
								</>
							)
						}}
					</NavLink>
				)
			})}
		</nav>
	)
}
