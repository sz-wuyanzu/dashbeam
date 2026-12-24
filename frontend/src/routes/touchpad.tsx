import {
	ArrowDown,
	ArrowLeft,
	ArrowRight,
	ArrowUp,
	Camera,
	CheckCircle2,
	ClipboardCopy,
	ClipboardPaste,
	CornerDownLeft,
	Delete,
	Keyboard,
	LayoutGrid,
	Loader2,
	Lock,
	Maximize,
	Maximize2,
	Minimize2,
	RefreshCw,
	Search,
	Send,
	SlidersHorizontal,
	Touchpad,
	Unplug,
	Wifi,
	WifiOff,
} from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { KvmOsIcon } from '@/components/settings/kvm/KvmOsIcon'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
	Popover,
	PopoverContent,
	PopoverTrigger,
} from '@/components/ui/popover'
import { Slider } from '@/components/ui/slider'
import { Switch } from '@/components/ui/switch'
import { toastManager } from '@/components/ui/toast'
import { useTranslation } from '@/i18n'
import {
	chunkUtf8Text,
	computeClipboardDigest,
	INITIAL_MOBILE_KVM_STATE,
	type KvmInputEvent,
	kvmMobileConnect,
	kvmMobileDisconnect,
	kvmMobileGetState,
	kvmMobileListTargets,
	kvmMobilePushClipboard,
	kvmMobileRequestClipboard,
	kvmMobileSendInput,
	type MobileKvmState,
	type MobileKvmTarget,
	onMobileKvmClipboard,
	onMobileKvmStateChanged,
	utf8ByteLength,
} from '@/lib/kvm-mobile-api'
import { IS_KVM_TOUCHPAD_SUPPORTED, SHOW_KVM_TOUCHPAD } from '@/lib/platform'
import {
	buildKeyTapEvents,
	buildPinchZoomEvents,
	buildShortcutComboEvents,
	buildSystemKeyEvents,
	buildThreeFingerGestureEvents,
	clampScrollSpeed,
	clampSensitivity,
	cycleStickyModifier,
	HID_USAGE,
	INITIAL_STICKY_MODIFIERS,
	type StickyModifierKey,
	type StickyModifierMode,
	type StickyModifierState,
	TOUCHPAD_SYSTEM_KEYS,
	TouchpadGestureEngine,
	type TouchpadQuickShortcut,
	type TouchpadSystemKeyId,
	type TouchpadThreeFingerAction,
	triggerTouchpadHaptic,
} from '@/lib/touchpad-gestures'
import { cn } from '@/lib/utils'
import {
	readClipboardText,
	setKeepScreenOn,
	writeClipboardText,
} from '@/plugins/nativeUtils'

const PREFS_STORAGE_KEY = 'dashbeam:touchpad-prefs:v1'
const MAX_CLIPBOARD_BYTES = 256 * 1024

interface TouchpadPrefs {
	sensitivity: number
	scrollSpeed: number
	naturalScroll: boolean
	allowRelay: boolean
	autoPullOnDisconnect: boolean
	hapticsEnabled: boolean
	pinchZoomEnabled: boolean
	threeFingerGesturesEnabled: boolean
	selectedPeerId: string | null
}

const DEFAULT_PREFS: TouchpadPrefs = {
	sensitivity: 1.2,
	scrollSpeed: 1.0,
	naturalScroll: true,
	allowRelay: false,
	autoPullOnDisconnect: false,
	hapticsEnabled: true,
	pinchZoomEnabled: true,
	threeFingerGesturesEnabled: true,
	selectedPeerId: null,
}

function loadPrefs(): TouchpadPrefs {
	if (typeof window === 'undefined') return DEFAULT_PREFS
	try {
		const raw = window.localStorage.getItem(PREFS_STORAGE_KEY)
		if (!raw) return DEFAULT_PREFS
		const parsed = JSON.parse(raw) as Partial<TouchpadPrefs>
		return {
			sensitivity: clampSensitivity(
				parsed.sensitivity ?? DEFAULT_PREFS.sensitivity
			),
			scrollSpeed: clampScrollSpeed(
				parsed.scrollSpeed ?? DEFAULT_PREFS.scrollSpeed
			),
			naturalScroll:
				typeof parsed.naturalScroll === 'boolean'
					? parsed.naturalScroll
					: DEFAULT_PREFS.naturalScroll,
			allowRelay:
				typeof parsed.allowRelay === 'boolean'
					? parsed.allowRelay
					: DEFAULT_PREFS.allowRelay,
			autoPullOnDisconnect:
				typeof parsed.autoPullOnDisconnect === 'boolean'
					? parsed.autoPullOnDisconnect
					: DEFAULT_PREFS.autoPullOnDisconnect,
			hapticsEnabled:
				typeof parsed.hapticsEnabled === 'boolean'
					? parsed.hapticsEnabled
					: DEFAULT_PREFS.hapticsEnabled,
			pinchZoomEnabled:
				typeof parsed.pinchZoomEnabled === 'boolean'
					? parsed.pinchZoomEnabled
					: DEFAULT_PREFS.pinchZoomEnabled,
			threeFingerGesturesEnabled:
				typeof parsed.threeFingerGesturesEnabled === 'boolean'
					? parsed.threeFingerGesturesEnabled
					: DEFAULT_PREFS.threeFingerGesturesEnabled,
			selectedPeerId:
				typeof parsed.selectedPeerId === 'string'
					? parsed.selectedPeerId
					: null,
		}
	} catch {
		return DEFAULT_PREFS
	}
}

function savePrefs(prefs: TouchpadPrefs): void {
	if (typeof window === 'undefined') return
	try {
		window.localStorage.setItem(PREFS_STORAGE_KEY, JSON.stringify(prefs))
	} catch {
		// Ignore quota / private-mode storage errors
	}
}

async function readLocalClipboardSafe(): Promise<string | null> {
	const nativeText = await readClipboardText()
	if (nativeText !== null) return nativeText
	if (typeof navigator !== 'undefined' && navigator.clipboard?.readText) {
		try {
			return await navigator.clipboard.readText()
		} catch {
			return null
		}
	}
	return null
}

async function writeLocalClipboardSafe(text: string): Promise<boolean> {
	if (await writeClipboardText(text)) return true
	if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
		try {
			await navigator.clipboard.writeText(text)
			return true
		} catch {
			return false
		}
	}
	return false
}

export function TouchpadPage() {
	const { t } = useTranslation()
	const [prefs, setPrefs] = useState<TouchpadPrefs>(() => loadPrefs())
	const [targets, setTargets] = useState<MobileKvmTarget[]>([])
	const [kvmState, setKvmState] = useState<MobileKvmState>(
		INITIAL_MOBILE_KVM_STATE
	)
	const [loadingTargets, setLoadingTargets] = useState(false)
	const [fullscreen, setFullscreen] = useState(false)
	const [showImeBar, setShowImeBar] = useState(false)
	const [showSystemKeys, setShowSystemKeys] = useState(false)
	const [gestureHudLabel, setGestureHudLabel] = useState<string | null>(null)
	const [imeText, setImeText] = useState('')
	const [modifiers, setModifiers] = useState<StickyModifierState>(
		INITIAL_STICKY_MODIFIERS
	)
	const [leftButtonHeld, setLeftButtonHeld] = useState(false)
	const [rightButtonHeld, setRightButtonHeld] = useState(false)
	const [isTouchingPad, setIsTouchingPad] = useState(false)
	const [clipboardBusy, setClipboardBusy] = useState(false)

	const engineRef = useRef<TouchpadGestureEngine>(
		new TouchpadGestureEngine({
			sensitivity: prefs.sensitivity,
			scrollSpeed: prefs.scrollSpeed,
			naturalScroll: prefs.naturalScroll,
			targetOs: kvmState.peerOs ?? 'macos',
			pinchZoomEnabled: prefs.pinchZoomEnabled,
			threeFingerGesturesEnabled: prefs.threeFingerGesturesEnabled,
		})
	)
	const pendingDeltaRef = useRef<KvmInputEvent[]>([])
	const rafIdRef = useRef<number | null>(null)
	const hudTimerRef = useRef<number | null>(null)
	const lastClipboardDigestRef = useRef<string | null>(null)
	const imeInputRef = useRef<HTMLInputElement | null>(null)

	const showGestureHud = useCallback((label: string) => {
		setGestureHudLabel(label)
		if (hudTimerRef.current !== null) {
			window.clearTimeout(hudTimerRef.current)
		}
		hudTimerRef.current = window.setTimeout(() => {
			hudTimerRef.current = null
			setGestureHudLabel(null)
		}, 1100)
	}, [])

	useEffect(() => {
		return () => {
			if (hudTimerRef.current !== null) {
				window.clearTimeout(hudTimerRef.current)
			}
		}
	}, [])

	const updatePrefs = useCallback(
		(updater: (prev: TouchpadPrefs) => TouchpadPrefs) => {
			setPrefs((prev) => {
				const next = updater(prev)
				savePrefs(next)
				return next
			})
		},
		[]
	)

	// Keep gesture engine aligned with target OS & sensitivity prefs
	useEffect(() => {
		engineRef.current.updateConfig({
			sensitivity: prefs.sensitivity,
			scrollSpeed: prefs.scrollSpeed,
			naturalScroll: prefs.naturalScroll,
			targetOs: kvmState.peerOs ?? 'macos',
			pinchZoomEnabled: prefs.pinchZoomEnabled,
			threeFingerGesturesEnabled: prefs.threeFingerGesturesEnabled,
		})
	}, [
		prefs.sensitivity,
		prefs.scrollSpeed,
		prefs.naturalScroll,
		prefs.pinchZoomEnabled,
		prefs.threeFingerGesturesEnabled,
		kvmState.peerOs,
	])

	const refreshTargets = useCallback(async () => {
		if (!IS_KVM_TOUCHPAD_SUPPORTED) return
		setLoadingTargets(true)
		try {
			const [list, state] = await Promise.all([
				kvmMobileListTargets(),
				kvmMobileGetState(),
			])
			setTargets(list)
			setKvmState(state)
		} catch (err) {
			toastManager.add({
				type: 'error',
				title: t('common:touchpad.errors.loadFailed'),
				description: err instanceof Error ? err.message : String(err),
			})
		} finally {
			setLoadingTargets(false)
		}
	}, [t])

	// Bootstrap targets, live state events, and incoming PC clipboard events
	useEffect(() => {
		if (!IS_KVM_TOUCHPAD_SUPPORTED) return
		void refreshTargets()
		const pollId = window.setInterval(() => {
			void kvmMobileListTargets()
				.then(setTargets)
				.catch(() => {})
		}, 6000)

		let unlistenState = () => {}
		let unlistenClipboard = () => {}
		let cancelled = false

		void onMobileKvmStateChanged((next) => {
			if (cancelled) return
			setKvmState(next)
		}).then((fn) => {
			if (cancelled) fn()
			else unlistenState = fn
		})

		void onMobileKvmClipboard(async (ev) => {
			if (cancelled) return
			if (ev.sha256 && ev.sha256 === lastClipboardDigestRef.current) {
				return
			}
			const wrote = await writeLocalClipboardSafe(ev.text)
			if (wrote) {
				lastClipboardDigestRef.current =
					ev.sha256 || (await computeClipboardDigest(ev.text))
				toastManager.add({
					type: 'success',
					title: t('common:touchpad.toasts.clipboardPulled', {
						bytes: ev.byteLen,
					}),
				})
			}
		}).then((fn) => {
			if (cancelled) fn()
			else unlistenClipboard = fn
		})

		return () => {
			cancelled = true
			window.clearInterval(pollId)
			unlistenState()
			unlistenClipboard()
		}
	}, [refreshTargets, t])

	// Keep screen awake while connected or connecting; reset pad state on exit
	useEffect(() => {
		if (!IS_KVM_TOUCHPAD_SUPPORTED) return
		const active =
			kvmState.phase === 'connected' || kvmState.phase === 'connecting'
		if (kvmState.phase !== 'connected') {
			engineRef.current.cancelAll()
			setLeftButtonHeld(false)
			setRightButtonHeld(false)
			setIsTouchingPad(false)
			setGestureHudLabel(null)
		}
		void setKeepScreenOn(active)
		return () => {
			void setKeepScreenOn(false)
		}
	}, [kvmState.phase])

	// Notify user if mobile KVM session enters an error state
	useEffect(() => {
		if (kvmState.phase === 'error' && kvmState.error) {
			toastManager.add({
				type: 'error',
				title: t('common:touchpad.errors.sessionError'),
				description: kvmState.error,
			})
		}
	}, [kvmState.phase, kvmState.error, t])

	// Select best default paired target when list updates
	const selectedTarget = useMemo(() => {
		if (kvmState.peerId) {
			const active = targets.find((item) => item.id === kvmState.peerId)
			if (active) return active
		}
		if (prefs.selectedPeerId) {
			const saved = targets.find((item) => item.id === prefs.selectedPeerId)
			if (saved) return saved
		}
		return targets.find((item) => item.online) ?? targets[0] ?? null
	}, [targets, kvmState.peerId, prefs.selectedPeerId])

	const isConnected = kvmState.phase === 'connected'
	const isConnecting = kvmState.phase === 'connecting'
	const targetOs = kvmState.peerOs ?? selectedTarget?.os ?? 'macos'

	const flushEvents = useCallback((events: KvmInputEvent[]) => {
		if (!IS_KVM_TOUCHPAD_SUPPORTED || events.length === 0) return
		void kvmMobileSendInput(events).catch(() => {})
	}, [])

	const scheduleFlushMotion = useCallback(() => {
		if (rafIdRef.current !== null) return
		rafIdRef.current = window.requestAnimationFrame(() => {
			rafIdRef.current = null
			if (pendingDeltaRef.current.length === 0) return
			const batch = pendingDeltaRef.current.splice(0)
			flushEvents(batch)
		})
	}, [flushEvents])

	useEffect(() => {
		return () => {
			if (rafIdRef.current !== null) {
				window.cancelAnimationFrame(rafIdRef.current)
			}
		}
	}, [])

	const enqueueEvents = useCallback(
		(events: KvmInputEvent[], immediate = false) => {
			if (events.length === 0 || !isConnected) return
			if (immediate) {
				if (pendingDeltaRef.current.length > 0) {
					const prefix = pendingDeltaRef.current.splice(0)
					flushEvents([...prefix, ...events])
				} else {
					flushEvents(events)
				}
				return
			}
			pendingDeltaRef.current.push(...events)
			scheduleFlushMotion()
		},
		[isConnected, flushEvents, scheduleFlushMotion]
	)

	const handleConnect = useCallback(async () => {
		if (!selectedTarget) return
		if (!IS_KVM_TOUCHPAD_SUPPORTED) return
		try {
			await kvmMobileConnect(selectedTarget.id, prefs.allowRelay)
		} catch (err) {
			toastManager.add({
				type: 'error',
				title: t('common:touchpad.errors.connectFailed'),
				description: err instanceof Error ? err.message : String(err),
			})
		}
	}, [selectedTarget, prefs.allowRelay, t])

	const handleDisconnect = useCallback(async () => {
		if (!IS_KVM_TOUCHPAD_SUPPORTED) return
		if (prefs.autoPullOnDisconnect && isConnected) {
			try {
				const pulled = await kvmMobileRequestClipboard()
				if (pulled && pulled.length > 0) {
					const digest = await computeClipboardDigest(pulled)
					if (digest !== lastClipboardDigestRef.current) {
						const wrote = await writeLocalClipboardSafe(pulled)
						if (wrote) {
							lastClipboardDigestRef.current = digest
						}
					}
				}
			} catch {
				// Best-effort auto pull before disconnect
			}
		}
		try {
			await kvmMobileDisconnect()
			setModifiers(INITIAL_STICKY_MODIFIERS)
		} catch (err) {
			toastManager.add({
				type: 'error',
				title: t('common:touchpad.errors.actionFailed'),
				description: err instanceof Error ? err.message : String(err),
			})
		}
	}, [prefs.autoPullOnDisconnect, isConnected, t])

	const handlePushClipboard = useCallback(async () => {
		if (!isConnected || clipboardBusy) return
		setClipboardBusy(true)
		try {
			const text = await readLocalClipboardSafe()
			if (!text || text.length === 0) {
				toastManager.add({
					type: 'info',
					title: t('common:touchpad.toasts.clipboardEmpty'),
				})
				return
			}
			const bytes = utf8ByteLength(text)
			if (bytes > MAX_CLIPBOARD_BYTES) {
				toastManager.add({
					type: 'error',
					title: t('common:touchpad.toasts.clipboardTooLarge', {
						kb: Math.round(MAX_CLIPBOARD_BYTES / 1024),
					}),
				})
				return
			}
			lastClipboardDigestRef.current = await computeClipboardDigest(text)
			await kvmMobilePushClipboard(text)
			toastManager.add({
				type: 'success',
				title: t('common:touchpad.toasts.clipboardPushed', { bytes }),
			})
		} catch (err) {
			toastManager.add({
				type: 'error',
				title: t('common:touchpad.errors.actionFailed'),
				description: err instanceof Error ? err.message : String(err),
			})
		} finally {
			setClipboardBusy(false)
		}
	}, [isConnected, clipboardBusy, t])

	const handlePullClipboard = useCallback(async () => {
		if (!isConnected || clipboardBusy) return
		setClipboardBusy(true)
		try {
			await kvmMobileRequestClipboard()
		} catch (err) {
			toastManager.add({
				type: 'error',
				title: t('common:touchpad.errors.actionFailed'),
				description: err instanceof Error ? err.message : String(err),
			})
		} finally {
			setClipboardBusy(false)
		}
	}, [isConnected, clipboardBusy, t])

	const handleModifierPress = useCallback(
		(key: StickyModifierKey) => {
			triggerTouchpadHaptic('key', prefs.hapticsEnabled)
			setModifiers((prev) => ({
				...prev,
				[key]: cycleStickyModifier(prev[key]),
			}))
		},
		[prefs.hapticsEnabled]
	)

	const handleKeyTap = useCallback(
		(hidUsage: number) => {
			if (!isConnected) return
			triggerTouchpadHaptic('key', prefs.hapticsEnabled)
			const { events, nextModifiers } = buildKeyTapEvents(
				hidUsage,
				modifiers,
				targetOs
			)
			setModifiers(nextModifiers)
			enqueueEvents(events, true)
		},
		[isConnected, modifiers, targetOs, prefs.hapticsEnabled, enqueueEvents]
	)

	const handleQuickShortcut = useCallback(
		(shortcut: TouchpadQuickShortcut) => {
			if (!isConnected) return
			triggerTouchpadHaptic('key', prefs.hapticsEnabled)
			enqueueEvents(buildShortcutComboEvents(targetOs, shortcut), true)
		},
		[isConnected, targetOs, prefs.hapticsEnabled, enqueueEvents]
	)

	const handleSystemKey = useCallback(
		(keyId: TouchpadSystemKeyId) => {
			if (!isConnected) return
			triggerTouchpadHaptic('key', prefs.hapticsEnabled)
			enqueueEvents(buildSystemKeyEvents(keyId, targetOs), true)
		},
		[isConnected, targetOs, prefs.hapticsEnabled, enqueueEvents]
	)

	const getThreeFingerHudLabel = useCallback(
		(action: TouchpadThreeFingerAction) => {
			if (targetOs === 'macos') {
				switch (action) {
					case 'missionControl':
						return t('common:touchpad.hud.missionControl')
					case 'appWindows':
						return t('common:touchpad.hud.appWindows')
					case 'spaceLeft':
						return t('common:touchpad.hud.spaceLeft')
					case 'spaceRight':
						return t('common:touchpad.hud.spaceRight')
				}
			}
			switch (action) {
				case 'missionControl':
					return t('common:touchpad.hud.taskView')
				case 'appWindows':
					return t('common:touchpad.hud.showDesktop')
				case 'spaceLeft':
					return t('common:touchpad.hud.desktopLeft')
				case 'spaceRight':
					return t('common:touchpad.hud.desktopRight')
			}
		},
		[targetOs, t]
	)

	const getSystemKeyLabel = useCallback(
		(keyId: TouchpadSystemKeyId) => {
			switch (keyId) {
				case 'esc':
					return t('common:touchpad.systemKeys.esc')
				case 'tab':
					return t('common:touchpad.systemKeys.tab')
				case 'space':
					return t('common:touchpad.systemKeys.space')
				case 'home':
					return t('common:touchpad.systemKeys.home')
				case 'end':
					return t('common:touchpad.systemKeys.end')
				case 'pageUp':
					return t('common:touchpad.systemKeys.pageUp')
				case 'pageDown':
					return t('common:touchpad.systemKeys.pageDown')
				case 'delete':
					return t('common:touchpad.systemKeys.delete')
				case 'fullscreen':
					return t('common:touchpad.systemKeys.fullscreen')
				case 'search':
					return t('common:touchpad.systemKeys.search')
				case 'screenshot':
					return t('common:touchpad.systemKeys.screenshot')
				case 'lock':
					return t('common:touchpad.systemKeys.lock')
			}
		},
		[t]
	)

	const handleSendImeText = useCallback(() => {
		if (!isConnected || !imeText) return
		const chunks = chunkUtf8Text(imeText)
		if (chunks.length === 0) return
		const events: KvmInputEvent[] = chunks.map((text) => ({
			kind: 'text-input',
			text,
		}))
		triggerTouchpadHaptic('key', prefs.hapticsEnabled)
		enqueueEvents(events, true)
		setImeText('')
	}, [isConnected, imeText, prefs.hapticsEnabled, enqueueEvents])

	const handlePadPointerDown = useCallback(
		(e: React.PointerEvent<HTMLDivElement>) => {
			if (!isConnected) return
			e.currentTarget.setPointerCapture(e.pointerId)
			setIsTouchingPad(true)
			const events = engineRef.current.pointerDown(
				e.pointerId,
				e.clientX,
				e.clientY,
				e.timeStamp
			)
			if (
				events.some(
					(ev) =>
						ev.kind === 'mouse-button' && ev.button === 'left' && ev.pressed
				)
			) {
				triggerTouchpadHaptic('drag', prefs.hapticsEnabled)
			}
			enqueueEvents(events, events.length > 0)
		},
		[isConnected, prefs.hapticsEnabled, enqueueEvents]
	)

	const handlePadPointerMove = useCallback(
		(e: React.PointerEvent<HTMLDivElement>) => {
			if (!isConnected) return
			const step = engineRef.current.handlePointerMove(
				e.pointerId,
				e.clientX,
				e.clientY,
				e.timeStamp
			)
			if (step.gesture?.kind === 'pinch') {
				const pinchEvents = buildPinchZoomEvents(step.gesture.delta, targetOs)
				if (pinchEvents.length > 0) {
					showGestureHud(
						step.gesture.delta > 0
							? t('common:touchpad.hud.zoomIn')
							: t('common:touchpad.hud.zoomOut')
					)
					enqueueEvents(pinchEvents, false)
				}
				return
			}
			if (step.gesture?.kind === 'three-finger-swipe') {
				triggerTouchpadHaptic('gesture', prefs.hapticsEnabled)
				showGestureHud(getThreeFingerHudLabel(step.gesture.action))
				enqueueEvents(
					buildThreeFingerGestureEvents(step.gesture.direction, targetOs),
					true
				)
				return
			}
			enqueueEvents(step.events, false)
		},
		[
			isConnected,
			targetOs,
			prefs.hapticsEnabled,
			t,
			showGestureHud,
			getThreeFingerHudLabel,
			enqueueEvents,
		]
	)

	const handlePadPointerUp = useCallback(
		(e: React.PointerEvent<HTMLDivElement>) => {
			if (e.currentTarget.hasPointerCapture(e.pointerId)) {
				e.currentTarget.releasePointerCapture(e.pointerId)
			}
			setIsTouchingPad(false)
			if (!isConnected) return
			const events = engineRef.current.pointerUp(
				e.pointerId,
				e.clientX,
				e.clientY,
				e.timeStamp
			)
			if (
				events.some(
					(ev) =>
						ev.kind === 'mouse-button' && ev.button === 'right' && ev.pressed
				)
			) {
				triggerTouchpadHaptic('rightClick', prefs.hapticsEnabled)
			} else if (
				events.some(
					(ev) =>
						ev.kind === 'mouse-button' && ev.button === 'left' && ev.pressed
				)
			) {
				triggerTouchpadHaptic('tap', prefs.hapticsEnabled)
			}
			enqueueEvents(events, true)
		},
		[isConnected, prefs.hapticsEnabled, enqueueEvents]
	)

	const handlePadPointerCancel = useCallback(() => {
		setIsTouchingPad(false)
		const events = engineRef.current.cancelAll()
		enqueueEvents(events, true)
	}, [enqueueEvents])

	const handleMouseButtonDown = useCallback(
		(button: 'left' | 'right', e: React.PointerEvent<HTMLButtonElement>) => {
			if (!isConnected) return
			e.preventDefault()
			e.currentTarget.setPointerCapture(e.pointerId)
			triggerTouchpadHaptic(
				button === 'right' ? 'rightClick' : 'tap',
				prefs.hapticsEnabled
			)
			if (button === 'left') setLeftButtonHeld(true)
			else setRightButtonHeld(true)
			enqueueEvents([{ kind: 'mouse-button', button, pressed: true }], true)
		},
		[isConnected, prefs.hapticsEnabled, enqueueEvents]
	)

	const handleMouseButtonUp = useCallback(
		(button: 'left' | 'right', e: React.PointerEvent<HTMLButtonElement>) => {
			if (e.currentTarget.hasPointerCapture(e.pointerId)) {
				e.currentTarget.releasePointerCapture(e.pointerId)
			}
			if (button === 'left') setLeftButtonHeld(false)
			else setRightButtonHeld(false)
			if (!isConnected) return
			enqueueEvents([{ kind: 'mouse-button', button, pressed: false }], true)
		},
		[isConnected, enqueueEvents]
	)

	const primaryModifierLabel = targetOs === 'macos' ? '⌘ Cmd' : 'Ctrl'

	const modifierButtons: { key: StickyModifierKey; label: string }[] =
		targetOs === 'macos'
			? [
					{ key: 'primary', label: '⌘ Cmd' },
					{ key: 'ctrl', label: 'Ctrl' },
					{ key: 'alt', label: '⌥ Opt' },
					{ key: 'shift', label: '⇧ Shift' },
				]
			: [
					{ key: 'primary', label: 'Ctrl' },
					{ key: 'alt', label: 'Alt' },
					{ key: 'shift', label: 'Shift' },
				]

	const renderModifierChip = (key: StickyModifierKey, label: string) => {
		const mode: StickyModifierMode = modifiers[key]
		return (
			<button
				key={key}
				type="button"
				disabled={!isConnected}
				onClick={() => handleModifierPress(key)}
				className={cn(
					'shrink-0 inline-flex items-center gap-1.5 rounded-full border px-3 py-1.5 text-xs font-medium transition-all disabled:opacity-45',
					mode === 'locked'
						? 'border-primary bg-primary text-primary-foreground shadow-2xs'
						: mode === 'oneshot'
							? 'border-primary/50 bg-primary/15 text-primary'
							: 'border-border/80 bg-card/90 text-foreground hover:bg-muted/70 shadow-2xs'
				)}
			>
				<span>{label}</span>
				{mode === 'oneshot' ? (
					<span className="h-1.5 w-1.5 rounded-full bg-primary" />
				) : mode === 'locked' ? (
					<span className="text-[10px] opacity-90">●</span>
				) : null}
			</button>
		)
	}

	if (!SHOW_KVM_TOUCHPAD) {
		return (
			<div className="mx-auto max-w-2xl px-4 py-8">
				<Alert>
					<Touchpad className="h-4 w-4" />
					<AlertTitle>{t('common:touchpad.unsupported.title')}</AlertTitle>
					<AlertDescription>
						{t('common:touchpad.unsupported.description')}
					</AlertDescription>
				</Alert>
			</div>
		)
	}

	return (
		<div
			className={cn(
				'flex flex-col bg-background text-foreground',
				fullscreen
					? 'fixed inset-0 z-50 px-3 py-2'
					: 'h-full min-h-0 px-3 py-2.5 gap-2'
			)}
			style={
				fullscreen
					? {
							paddingTop: 'max(0.5rem, var(--safe-area-top))',
							paddingBottom: 'max(0.5rem, var(--safe-area-bottom))',
							paddingLeft: 'max(0.75rem, var(--safe-area-left))',
							paddingRight: 'max(0.75rem, var(--safe-area-right))',
						}
					: {
							paddingTop: 'calc(0.625rem + var(--safe-area-top))',
							paddingLeft: 'calc(0.75rem + var(--safe-area-left))',
							paddingRight: 'calc(0.75rem + var(--safe-area-right))',
						}
			}
		>
			{/* Top connection & toolbar */}
			<div
				className={cn(
					'flex flex-wrap items-center gap-2 shrink-0',
					isConnected || isConnecting ? 'justify-end' : 'justify-between'
				)}
			>
				{!(isConnected || isConnecting) ? (
					<div className="flex items-center gap-2 min-w-[160px] flex-1">
						{targets.length > 0 ? (
							<div className="flex items-center gap-1.5 overflow-x-auto no-scrollbar max-w-full">
								{targets.map((target) => {
									const active = selectedTarget?.id === target.id
									return (
										<button
											key={target.id}
											type="button"
											onClick={() =>
												updatePrefs((p) => ({
													...p,
													selectedPeerId: target.id,
												}))
											}
											className={cn(
												'shrink-0 inline-flex items-center gap-1.5 rounded-full border px-3 py-1.5 text-xs transition-colors',
												active
													? 'border-primary/40 bg-primary/[0.12] text-primary font-medium'
													: 'border-border/80 bg-card/90 text-muted-foreground hover:text-foreground shadow-2xs'
											)}
										>
											<KvmOsIcon
												os={target.os}
												className="h-3.5 w-3.5 shrink-0"
											/>
											<span className="truncate max-w-28">{target.name}</span>
											{target.online ? (
												<span
													className={cn(
														'h-1.5 w-1.5 rounded-full shrink-0',
														target.transport === 'relay'
															? 'bg-[#ff9500] dark:bg-[#ff9f0a]'
															: 'bg-[#34c759] dark:bg-[#30d158]'
													)}
												/>
											) : (
												<WifiOff className="h-3 w-3 text-muted-foreground shrink-0" />
											)}
										</button>
									)
								})}
							</div>
						) : (
							<div className="flex items-center gap-2 min-w-0 flex-1 text-xs text-muted-foreground">
								<Touchpad className="h-4 w-4 shrink-0" />
								<span className="truncate">
									{t('common:touchpad.noTargetsHint')}
								</span>
							</div>
						)}
					</div>
				) : null}

				<div className="flex flex-wrap items-center justify-end gap-1.5 shrink-0 max-w-full">
					{!isConnected && !isConnecting ? (
						<Button
							type="button"
							size="icon-sm"
							variant="ghost"
							onClick={() => void refreshTargets()}
							disabled={loadingTargets}
							aria-label={t('common:touchpad.actions.refresh')}
						>
							<RefreshCw
								className={cn('h-3.5 w-3.5', loadingTargets && 'animate-spin')}
							/>
						</Button>
					) : null}

					{isConnected ? (
						<>
							<Button
								type="button"
								size="xs"
								variant="outline"
								disabled={clipboardBusy}
								onClick={() => void handlePushClipboard()}
								title={t('common:touchpad.actions.pushClipboard')}
							>
								<ClipboardPaste className="h-3.5 w-3.5 mr-1" />
								{t('common:touchpad.actions.pushShort')}
							</Button>
							<Button
								type="button"
								size="xs"
								variant="outline"
								disabled={clipboardBusy}
								onClick={() => void handlePullClipboard()}
								title={t('common:touchpad.actions.pullClipboard')}
							>
								<ClipboardCopy className="h-3.5 w-3.5 mr-1" />
								{t('common:touchpad.actions.pullShort')}
							</Button>
						</>
					) : null}

					<Button
						type="button"
						size="icon-sm"
						variant={showSystemKeys ? 'secondary' : 'ghost'}
						disabled={!isConnected}
						onClick={() => {
							triggerTouchpadHaptic('key', prefs.hapticsEnabled)
							setShowSystemKeys((prev) => !prev)
						}}
						aria-label={t('common:touchpad.actions.toggleSystemKeys')}
						aria-expanded={showSystemKeys}
						className="min-h-10 min-w-10"
					>
						<LayoutGrid className="h-4 w-4" />
					</Button>

					<Button
						type="button"
						size="icon-sm"
						variant={showImeBar ? 'secondary' : 'ghost'}
						disabled={!isConnected}
						onClick={() => {
							setShowImeBar((prev) => {
								const next = !prev
								if (next) {
									window.setTimeout(() => imeInputRef.current?.focus(), 60)
								}
								return next
							})
						}}
						aria-label={t('common:touchpad.actions.toggleKeyboard')}
					>
						<Keyboard className="h-4 w-4" />
					</Button>

					<Popover>
						<PopoverTrigger
							render={
								<Button
									type="button"
									size="icon-sm"
									variant="ghost"
									aria-label={t('common:touchpad.actions.settings')}
								/>
							}
						>
							<SlidersHorizontal className="h-4 w-4" />
						</PopoverTrigger>
						<PopoverContent align="end" className="w-72 space-y-4">
							<div className="space-y-1.5">
								<div className="flex items-center justify-between text-xs font-medium">
									<span>{t('common:touchpad.settings.sensitivity')}</span>
									<span className="font-mono text-muted-foreground">
										{prefs.sensitivity.toFixed(1)}×
									</span>
								</div>
								<Slider
									min={0.5}
									max={3.0}
									step={0.1}
									value={[prefs.sensitivity]}
									onValueChange={(vals) => {
										const next = Array.isArray(vals) ? vals[0] : vals
										if (typeof next === 'number') {
											updatePrefs((p) => ({
												...p,
												sensitivity: clampSensitivity(next),
											}))
										}
									}}
								/>
							</div>

							<div className="space-y-1.5">
								<div className="flex items-center justify-between text-xs font-medium">
									<span>{t('common:touchpad.settings.scrollSpeed')}</span>
									<span className="font-mono text-muted-foreground">
										{prefs.scrollSpeed.toFixed(1)}×
									</span>
								</div>
								<Slider
									min={0.5}
									max={3.0}
									step={0.1}
									value={[prefs.scrollSpeed]}
									onValueChange={(vals) => {
										const next = Array.isArray(vals) ? vals[0] : vals
										if (typeof next === 'number') {
											updatePrefs((p) => ({
												...p,
												scrollSpeed: clampScrollSpeed(next),
											}))
										}
									}}
								/>
							</div>

							<div className="flex items-center justify-between gap-2">
								<div className="space-y-0.5">
									<div className="text-xs font-medium">
										{t('common:touchpad.settings.naturalScroll')}
									</div>
									<div className="text-[11px] text-muted-foreground">
										{t('common:touchpad.settings.naturalScrollHint')}
									</div>
								</div>
								<Switch
									checked={prefs.naturalScroll}
									onCheckedChange={(checked) =>
										updatePrefs((p) => ({ ...p, naturalScroll: checked }))
									}
								/>
							</div>

							<div className="flex items-center justify-between gap-2">
								<div className="space-y-0.5">
									<div className="text-xs font-medium">
										{t('common:touchpad.settings.pinchZoom')}
									</div>
									<div className="text-[11px] text-muted-foreground">
										{t('common:touchpad.settings.pinchZoomHint')}
									</div>
								</div>
								<Switch
									checked={prefs.pinchZoomEnabled}
									onCheckedChange={(checked) =>
										updatePrefs((p) => ({ ...p, pinchZoomEnabled: checked }))
									}
								/>
							</div>

							<div className="flex items-center justify-between gap-2">
								<div className="space-y-0.5">
									<div className="text-xs font-medium">
										{t('common:touchpad.settings.threeFingerGestures')}
									</div>
									<div className="text-[11px] text-muted-foreground">
										{t('common:touchpad.settings.threeFingerGesturesHint')}
									</div>
								</div>
								<Switch
									checked={prefs.threeFingerGesturesEnabled}
									onCheckedChange={(checked) =>
										updatePrefs((p) => ({
											...p,
											threeFingerGesturesEnabled: checked,
										}))
									}
								/>
							</div>

							<div className="flex items-center justify-between gap-2">
								<div className="space-y-0.5">
									<div className="text-xs font-medium">
										{t('common:touchpad.settings.haptics')}
									</div>
									<div className="text-[11px] text-muted-foreground">
										{t('common:touchpad.settings.hapticsHint')}
									</div>
								</div>
								<Switch
									checked={prefs.hapticsEnabled}
									onCheckedChange={(checked) =>
										updatePrefs((p) => ({ ...p, hapticsEnabled: checked }))
									}
								/>
							</div>

							<div className="flex items-center justify-between gap-2">
								<div className="space-y-0.5">
									<div className="text-xs font-medium">
										{t('common:touchpad.settings.autoPullOnDisconnect')}
									</div>
									<div className="text-[11px] text-muted-foreground">
										{t('common:touchpad.settings.autoPullHint')}
									</div>
								</div>
								<Switch
									checked={prefs.autoPullOnDisconnect}
									onCheckedChange={(checked) =>
										updatePrefs((p) => ({
											...p,
											autoPullOnDisconnect: checked,
										}))
									}
								/>
							</div>

							<div className="flex items-center justify-between gap-2 border-t border-border pt-3">
								<div className="space-y-0.5">
									<div className="text-xs font-medium">
										{t('common:touchpad.settings.allowRelay')}
									</div>
									<div className="text-[11px] text-muted-foreground">
										{t('common:touchpad.settings.allowRelayHint')}
									</div>
								</div>
								<Switch
									checked={prefs.allowRelay}
									disabled={isConnected || isConnecting}
									onCheckedChange={(checked) =>
										updatePrefs((p) => ({ ...p, allowRelay: checked }))
									}
								/>
							</div>
						</PopoverContent>
					</Popover>

					<Button
						type="button"
						size="icon-sm"
						variant="ghost"
						onClick={() => setFullscreen((v) => !v)}
						aria-label={
							fullscreen
								? t('common:touchpad.actions.exitFullscreen')
								: t('common:touchpad.actions.fullscreen')
						}
					>
						{fullscreen ? (
							<Minimize2 className="h-4 w-4" />
						) : (
							<Maximize2 className="h-4 w-4" />
						)}
					</Button>

					{isConnected || isConnecting ? (
						<Button
							type="button"
							size="xs"
							variant="destructive"
							onClick={() => void handleDisconnect()}
						>
							<Unplug className="h-3.5 w-3.5 mr-1" />
							{t('common:touchpad.actions.disconnect')}
						</Button>
					) : (
						<Button
							type="button"
							size="xs"
							disabled={
								!selectedTarget?.online ||
								(selectedTarget.transport === 'relay' && !prefs.allowRelay)
							}
							onClick={() => void handleConnect()}
						>
							<Wifi className="h-3.5 w-3.5 mr-1" />
							{t('common:touchpad.actions.connect')}
						</Button>
					)}
				</div>
			</div>

			{/* Status strip + horizontally scrollable modifier / shortcut bar */}
			<div className="flex items-center gap-1.5 overflow-x-auto no-scrollbar shrink-0 pb-0.5">
				<Badge
					variant={isConnected ? 'success' : 'secondary'}
					className="shrink-0 gap-1 text-[11px]"
				>
					{isConnected ? (
						<CheckCircle2 className="h-3 w-3" />
					) : isConnecting ? (
						<Loader2 className="h-3 w-3 animate-spin" />
					) : (
						<Touchpad className="h-3 w-3" />
					)}
					{isConnected
						? t('common:touchpad.status.connected', {
								device: kvmState.peerName || selectedTarget?.name || 'Desktop',
							})
						: isConnecting
							? t('common:touchpad.status.connecting')
							: t('common:touchpad.status.idle')}
				</Badge>

				{isConnected && kvmState.latencyMs !== null ? (
					<Badge variant="outline" className="shrink-0 text-[11px] font-mono">
						{kvmState.transport === 'relay'
							? t('common:touchpad.status.relayLatency', {
									ms: Math.round(kvmState.latencyMs),
								})
							: t('common:touchpad.status.directLatency', {
									ms: Math.round(kvmState.latencyMs),
								})}
					</Badge>
				) : null}

				{modifierButtons.map((m) => renderModifierChip(m.key, m.label))}

				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleKeyTap(HID_USAGE.ESCAPE)}
					className="shrink-0 rounded-full border border-border/80 bg-card/90 px-3 py-1.5 text-xs shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					Esc
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleKeyTap(HID_USAGE.TAB)}
					className="shrink-0 rounded-full border border-border/80 bg-card/90 px-3 py-1.5 text-xs shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					Tab
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleQuickShortcut('copy')}
					className="shrink-0 rounded-full border border-border/80 bg-card/90 px-3 py-1.5 text-xs shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					{t('common:touchpad.shortcuts.copy')} ({primaryModifierLabel}+C)
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleQuickShortcut('paste')}
					className="shrink-0 rounded-full border border-border/80 bg-card/90 px-3 py-1.5 text-xs shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					{t('common:touchpad.shortcuts.paste')} ({primaryModifierLabel}+V)
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleQuickShortcut('undo')}
					className="shrink-0 rounded-full border border-border/80 bg-card/90 px-3 py-1.5 text-xs shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					{t('common:touchpad.shortcuts.undo')}
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleQuickShortcut('appSwitch')}
					className="shrink-0 rounded-full border border-border/80 bg-card/90 px-3 py-1.5 text-xs shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					{t('common:touchpad.shortcuts.switchApp')}
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleKeyTap(HID_USAGE.ARROW_LEFT)}
					aria-label="Arrow Left"
					className="shrink-0 rounded-full border border-border/80 bg-card/90 p-1.5 shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					<ArrowLeft className="h-3.5 w-3.5" />
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleKeyTap(HID_USAGE.ARROW_UP)}
					aria-label="Arrow Up"
					className="shrink-0 rounded-full border border-border/80 bg-card/90 p-1.5 shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					<ArrowUp className="h-3.5 w-3.5" />
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleKeyTap(HID_USAGE.ARROW_DOWN)}
					aria-label="Arrow Down"
					className="shrink-0 rounded-full border border-border/80 bg-card/90 p-1.5 shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					<ArrowDown className="h-3.5 w-3.5" />
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleKeyTap(HID_USAGE.ARROW_RIGHT)}
					aria-label="Arrow Right"
					className="shrink-0 rounded-full border border-border/80 bg-card/90 p-1.5 shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					<ArrowRight className="h-3.5 w-3.5" />
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleKeyTap(HID_USAGE.BACKSPACE)}
					aria-label="Backspace"
					className="shrink-0 rounded-full border border-border/80 bg-card/90 p-1.5 shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					<Delete className="h-3.5 w-3.5" />
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onClick={() => handleKeyTap(HID_USAGE.ENTER)}
					aria-label="Enter"
					className="shrink-0 rounded-full border border-border/80 bg-card/90 p-1.5 shadow-2xs hover:bg-muted/70 disabled:opacity-45"
				>
					<CornerDownLeft className="h-3.5 w-3.5" />
				</button>
			</div>

			{/* Collapsible Liquid Glass quick system & navigation keys strip */}
			{showSystemKeys && isConnected ? (
				<div className="shrink-0 rounded-2xl border border-border/50 bg-background/70 p-2 backdrop-blur-md space-y-1.5">
					<div className="flex items-center gap-1.5 overflow-x-auto no-scrollbar">
						{TOUCHPAD_SYSTEM_KEYS.map((keyDef) => {
							const icon =
								keyDef.id === 'fullscreen' ? (
									<Maximize className="h-3.5 w-3.5 shrink-0" />
								) : keyDef.id === 'search' ? (
									<Search className="h-3.5 w-3.5 shrink-0" />
								) : keyDef.id === 'screenshot' ? (
									<Camera className="h-3.5 w-3.5 shrink-0" />
								) : keyDef.id === 'lock' ? (
									<Lock className="h-3.5 w-3.5 shrink-0" />
								) : null
							return (
								<button
									key={keyDef.id}
									type="button"
									disabled={!isConnected}
									onClick={() => handleSystemKey(keyDef.id)}
									className="shrink-0 min-h-10 min-w-10 inline-flex items-center justify-center gap-1.5 rounded-xl border border-border/50 bg-background/70 px-3 text-xs font-medium text-foreground shadow-2xs transition-all active:scale-[0.97] hover:bg-muted/70 disabled:opacity-45"
								>
									{icon}
									<span>{getSystemKeyLabel(keyDef.id)}</span>
								</button>
							)
						})}
					</div>
					<p className="px-1 text-[11px] text-muted-foreground">
						{t('common:touchpad.systemKeys.playPauseHint')}
					</p>
				</div>
			) : null}

			{/* Collapsible native Chinese/IME text bar */}
			{showImeBar ? (
				<div className="flex items-center gap-2 shrink-0">
					<Input
						ref={imeInputRef}
						value={imeText}
						disabled={!isConnected}
						onChange={(e) => setImeText(e.target.value)}
						onKeyDown={(e) => {
							if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
								e.preventDefault()
								handleSendImeText()
							}
						}}
						placeholder={t('common:touchpad.imePlaceholder')}
						className="flex-1 text-sm"
					/>
					<Button
						type="button"
						size="sm"
						disabled={!isConnected || imeText.length === 0}
						onClick={handleSendImeText}
					>
						<Send className="h-3.5 w-3.5 mr-1" />
						{t('common:touchpad.actions.sendText')}
					</Button>
				</div>
			) : null}

			{/* Main multi-touch trackpad surface */}
			<div
				role="application"
				aria-label={t('common:nav.touchpad')}
				onPointerDown={handlePadPointerDown}
				onPointerMove={handlePadPointerMove}
				onPointerUp={handlePadPointerUp}
				onPointerCancel={handlePadPointerCancel}
				onContextMenu={(e) => e.preventDefault()}
				className={cn(
					'relative flex-1 min-h-44 rounded-[22px] border touch-none select-none overflow-hidden transition-all flex flex-col items-center justify-center p-4 text-center',
					isConnected
						? isTouchingPad
							? 'border-primary/60 bg-primary/[0.04] shadow-[0_0_0_3px_color-mix(in_srgb,var(--primary)_12%,transparent)]'
							: 'border-border/80 bg-card/90 apple-card'
						: 'border-dashed border-border/80 bg-muted/20'
				)}
			>
				{isConnected && gestureHudLabel ? (
					<div
						aria-live="polite"
						className="pointer-events-none absolute top-3 left-1/2 z-20 -translate-x-1/2 rounded-full border border-border/50 bg-background/75 px-3.5 py-1.5 text-xs font-medium text-foreground shadow-sm backdrop-blur-md"
					>
						{gestureHudLabel}
					</div>
				) : null}

				<div
					aria-hidden
					className="pointer-events-none absolute inset-0 opacity-[0.18]"
					style={{
						backgroundImage:
							'radial-gradient(circle at 1px 1px, currentColor 1px, transparent 0)',
						backgroundSize: '20px 20px',
					}}
				/>

				{isConnected ? (
					<div className="pointer-events-none relative z-10 max-w-xs space-y-1.5 text-muted-foreground">
						<Touchpad className="mx-auto h-7 w-7 opacity-40" />
						<p className="text-xs font-medium text-foreground/80">
							{t('common:touchpad.canvas.activeTitle')}
						</p>
						<p className="text-[11px] leading-relaxed">
							{t('common:touchpad.canvas.gestureHint')}
						</p>
					</div>
				) : isConnecting ? (
					<div className="pointer-events-none relative z-10 max-w-xs space-y-2">
						<Loader2 className="mx-auto h-7 w-7 animate-spin text-primary" />
						<p className="text-sm font-medium">
							{t('common:touchpad.status.connecting')}
						</p>
						<p className="text-xs text-muted-foreground">
							{t('common:touchpad.canvas.awaitingAuthHint', {
								device: selectedTarget?.name ?? 'Desktop',
							})}
						</p>
					</div>
				) : (
					<div className="relative z-10 max-w-xs space-y-2.5">
						<Touchpad className="mx-auto h-8 w-8 text-muted-foreground/60" />
						<p className="text-sm font-medium">
							{selectedTarget
								? selectedTarget.online
									? t('common:touchpad.canvas.readyTitle', {
											device: selectedTarget.name,
										})
									: t('common:touchpad.canvas.offlineTitle', {
											device: selectedTarget.name,
										})
								: t('common:touchpad.canvas.emptyTitle')}
						</p>
						<p className="text-xs text-muted-foreground leading-relaxed">
							{selectedTarget &&
							selectedTarget.transport === 'relay' &&
							!prefs.allowRelay
								? t('common:touchpad.canvas.relayBlockedHint')
								: t('common:touchpad.canvas.idleHint')}
						</p>
						{selectedTarget?.online &&
						!(selectedTarget.transport === 'relay' && !prefs.allowRelay) ? (
							<Button
								type="button"
								size="sm"
								onClick={() => void handleConnect()}
							>
								<Wifi className="h-3.5 w-3.5 mr-1.5" />
								{t('common:touchpad.actions.connectToDevice', {
									device: selectedTarget.name,
								})}
							</Button>
						) : null}
					</div>
				)}
			</div>

			{/* Physical bottom Left / Right click buttons (support hold-to-drag) */}
			<div className="grid grid-cols-2 gap-2.5 shrink-0 h-14">
				<button
					type="button"
					disabled={!isConnected}
					onPointerDown={(e) => handleMouseButtonDown('left', e)}
					onPointerUp={(e) => handleMouseButtonUp('left', e)}
					onPointerCancel={(e) => handleMouseButtonUp('left', e)}
					onContextMenu={(e) => e.preventDefault()}
					className={cn(
						'touch-none select-none rounded-[16px] border text-[13px] font-medium transition-all active:scale-[0.99] disabled:opacity-45',
						leftButtonHeld
							? 'border-primary bg-primary/15 text-primary'
							: 'border-border/80 bg-card apple-card text-foreground active:bg-muted/80'
					)}
				>
					{t('common:touchpad.buttons.leftClick')}
				</button>
				<button
					type="button"
					disabled={!isConnected}
					onPointerDown={(e) => handleMouseButtonDown('right', e)}
					onPointerUp={(e) => handleMouseButtonUp('right', e)}
					onPointerCancel={(e) => handleMouseButtonUp('right', e)}
					onContextMenu={(e) => e.preventDefault()}
					className={cn(
						'touch-none select-none rounded-[16px] border text-[13px] font-medium transition-all active:scale-[0.99] disabled:opacity-45',
						rightButtonHeld
							? 'border-primary bg-primary/15 text-primary'
							: 'border-border/80 bg-card apple-card text-foreground active:bg-muted/80'
					)}
				>
					{t('common:touchpad.buttons.rightClick')}
				</button>
			</div>
		</div>
	)
}
