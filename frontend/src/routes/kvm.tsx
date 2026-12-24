import {
	ArrowLeftRight,
	CheckCircle2,
	Clipboard,
	Globe,
	Keyboard,
	Laptop,
	Lock,
	Monitor,
	Mouse,
	ShieldAlert,
	ShieldCheck,
	SlidersHorizontal,
	Smartphone,
	Sparkles,
	Trash2,
	Unplug,
	Wifi,
	WifiOff,
} from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { KvmAuthDialog } from '@/components/settings/kvm/KvmAuthDialog'
import { KvmEdgeGlowOverlay } from '@/components/settings/kvm/KvmEdgeGlowOverlay'
import {
	type KvmBallPreviewState,
	KvmFeedbackPreview,
} from '@/components/settings/kvm/KvmFeedbackPreview'
import { KvmHotkeyEditor } from '@/components/settings/kvm/KvmHotkeyEditor'
import { KvmLayoutCanvas } from '@/components/settings/kvm/KvmLayoutCanvas'
import { KvmOsIcon } from '@/components/settings/kvm/KvmOsIcon'
import {
	Alert,
	AlertAction,
	AlertDescription,
	AlertTitle,
} from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '@/components/ui/frame'
import { Kbd, KbdGroup } from '@/components/ui/kbd'
import { Slider } from '@/components/ui/slider'
import { Switch } from '@/components/ui/switch'
import { toastManager } from '@/components/ui/toast'
import { useTranslation } from '@/i18n'
import {
	kvmCheckPermissions,
	kvmGetState,
	kvmOpenPermissionSettings,
	kvmPreviewEdgeGlow,
	kvmReleaseControl,
	kvmRequestPermissions,
	kvmRevokeTrustedController,
	kvmSwitchToRemote,
	kvmUpdatePreferences,
	kvmUpdateRemoteLayout,
	onKvmSessionChanged,
	onKvmStateChanged,
} from '@/lib/kvm-api'
import {
	DEFAULT_PANIC_HOTKEY,
	DEFAULT_QUICK_SWITCH_HOTKEY,
	eventMatchesHotkeyChord,
	KVM_MAX_IMAGE_CLIPBOARD_MB,
	splitHotkeyTokens,
} from '@/lib/kvm-hotkeys'
import { alignedOffsetForEdge, getLogicalSize } from '@/lib/kvm-layout'
import type {
	KvmActiveSessionStatus,
	KvmEdge,
	KvmEdgeGlowEvent,
	KvmOs,
	KvmPendingAuthRequest,
	KvmPermissionSettingsKind,
	KvmPermissionStatus,
	KvmPreferences,
	KvmRole,
	KvmScreen,
	KvmStateSnapshot,
	KvmTrustedController,
} from '@/lib/kvm-types'
import { IS_MACOS, IS_TAURI, SHOW_KVM_SETTINGS } from '@/lib/platform'
import { cn } from '@/lib/utils'

const INITIAL_LOCAL_SCREEN: KvmScreen = {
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

function createInitialRemotes(): KvmScreen[] {
	const localSize = getLogicalSize(INITIAL_LOCAL_SCREEN)
	const win4kBase = {
		widthPx: 3840,
		heightPx: 2160,
		scaleFactor: 1.5,
	}
	const winLaptopBase = {
		widthPx: 1920,
		heightPx: 1080,
		scaleFactor: 1.25,
	}
	return [
		{
			id: 'remote-win-4k',
			name: 'Studio Win Desktop',
			os: 'windows',
			isLocal: false,
			...win4kBase,
			edge: 'right',
			// Bottom-aligned against the taller 4K monitor to showcase proportional alignment
			offset: alignedOffsetForEdge(
				localSize,
				getLogicalSize(win4kBase),
				'right',
				'end'
			),
			online: true,
			transport: 'direct',
			latencyMs: 1.8,
			authorized: true,
			enabled: true,
		},
		{
			id: 'remote-win-laptop',
			name: 'ThinkPad X1',
			os: 'windows',
			isLocal: false,
			...winLaptopBase,
			edge: 'left',
			offset: alignedOffsetForEdge(
				localSize,
				getLogicalSize(winLaptopBase),
				'left',
				'center'
			),
			online: true,
			transport: 'direct',
			latencyMs: 2.6,
			authorized: true,
			enabled: true,
		},
	]
}

const INITIAL_PREFS: KvmPreferences = {
	enabled: true,
	role: 'controller',
	allowRelay: false,
	allowMobileController: true,
	clipboardSync: true,
	clipboardMaxKb: 256,
	swapCmdCtrl: true,
	edgeFeedbackMode: 'glow',
	syncFloatingBall: true,
	cornerDeadZonePx: 48,
	edgeDwellMs: 0,
	quickSwitchHotkey: 'Ctrl+Alt+S',
	panicHotkey: 'Ctrl+Alt+Shift+Esc',
	residualCursorMode: 'park',
	invertScroll: false,
	scrollSpeed: 1.0,
}

const INITIAL_TRUSTED_CONTROLLERS: KvmTrustedController[] = [
	{
		id: 'ctrl-mac-mini',
		name: 'Mac Studio M4',
		os: 'macos',
		fingerprint: '4F9A · 8C21',
		trustedAt: '2026-12-12 10:18',
		lastConnectedAt: '2026-12-16 14:20',
		transport: 'direct',
		latencyMs: 1.4,
		online: true,
	},
]

const SCROLL_PRESETS = [0.8, 1.0, 1.5, 2.0] as const

/** Real Tauri backend on a supported desktop; otherwise the interactive demo. */
const isLiveMode = IS_TAURI && SHOW_KVM_SETTINGS

interface ActiveControllerView {
	id: string
	name: string
	os: KvmOs
	latencyMs: number | null
}

export function KvmPage() {
	const { t } = useTranslation()
	const [prefs, setPrefsState] = useState<KvmPreferences>(INITIAL_PREFS)
	const [remotes, setRemotes] = useState<KvmScreen[]>(() =>
		isLiveMode ? [] : createInitialRemotes()
	)
	const [selectedRemoteId, setSelectedRemoteId] = useState<string | null>(
		isLiveMode ? null : 'remote-win-4k'
	)
	const [activeScreenId, setActiveScreenId] = useState<string>(
		INITIAL_LOCAL_SCREEN.id
	)
	const [demoPermissionGranted, setPermissionGranted] = useState(true)
	const [edgeGlowEvent, setEdgeGlowEvent] = useState<KvmEdgeGlowEvent | null>(
		null
	)

	// Controlled-side Demo state
	const [trustedControllers, setTrustedControllers] = useState<
		KvmTrustedController[]
	>(isLiveMode ? [] : INITIAL_TRUSTED_CONTROLLERS)
	const [pendingAuthRequest, setPendingAuthRequest] =
		useState<KvmPendingAuthRequest | null>(null)
	const [activeController, setActiveController] = useState<{
		id: string
		name: string
		latencyMs: number
	} | null>(null)

	// ── Live backend wiring (Tauri) ───────────────────────────────────────
	const [liveLocalScreen, setLiveLocalScreen] = useState<KvmScreen | null>(null)
	const [permissions, setPermissions] = useState<KvmPermissionStatus | null>(
		null
	)
	const [session, setSession] = useState<KvmActiveSessionStatus | null>(null)
	const [runtimeError, setRuntimeError] = useState<string | null>(null)
	const [isCheckingPermissions, setIsCheckingPermissions] = useState(false)
	const prefsRef = useRef(prefs)
	const remotesRef = useRef(remotes)
	remotesRef.current = remotes
	const prefsDirtyRef = useRef(false)
	const prefsTimerRef = useRef<number | undefined>(undefined)
	const recordingHotkeyRef = useRef(false)
	const handleHotkeyRecordingChange = useCallback((recording: boolean) => {
		recordingHotkeyRef.current = recording
	}, [])
	const dirtyRemotesRef = useRef(new Set<string>())
	const remoteTimersRef = useRef(new Map<string, number>())

	const reportActionError = useCallback(
		(error: unknown) => {
			toastManager.add({
				type: 'error',
				title: t('settings.kvm.errors.actionFailed', {
					message: error instanceof Error ? error.message : String(error),
				}),
			})
		},
		[t]
	)

	const applySnapshot = useCallback((snap: KvmStateSnapshot) => {
		setLiveLocalScreen(snap.localScreen)
		setPermissions(snap.permissions)
		setSession(snap.session)
		setRuntimeError(snap.runtimeError)
		setTrustedControllers(snap.trustedControllers)
		// Never overwrite preferences/layout the user is still editing.
		if (!prefsDirtyRef.current) {
			prefsRef.current = snap.preferences
			setPrefsState(snap.preferences)
		}
		const desktopRemotes = snap.remotes.filter((r) => r.os !== 'android')
		setRemotes((prev) =>
			desktopRemotes.map((remote) =>
				dirtyRemotesRef.current.has(remote.id)
					? (prev.find((p) => p.id === remote.id) ?? remote)
					: remote
			)
		)
		setSelectedRemoteId((current) =>
			current && desktopRemotes.some((r) => r.id === current)
				? current
				: (desktopRemotes[0]?.id ?? null)
		)
	}, [])

	useEffect(() => {
		if (!isLiveMode) return
		let disposed = false
		const stops: Array<() => void> = []
		const keep = (stop: () => void) => {
			if (disposed) stop()
			else stops.push(stop)
		}
		void onKvmStateChanged((snap) => {
			if (!disposed) applySnapshot(snap)
		})
			.then(keep)
			.catch(() => {})
		void onKvmSessionChanged((next) => {
			if (!disposed) setSession(next)
		})
			.then(keep)
			.catch(() => {})
		void kvmGetState()
			.then((snap) => {
				if (!disposed) applySnapshot(snap)
			})
			.catch((error: unknown) => {
				if (!disposed) setRuntimeError(String(error))
			})
		return () => {
			disposed = true
			for (const stop of stops) stop()
		}
	}, [applySnapshot])

	// Flush edits that are still debounced when leaving the page.
	useEffect(
		() => () => {
			if (!isLiveMode) return
			window.clearTimeout(prefsTimerRef.current)
			for (const timer of remoteTimersRef.current.values()) {
				window.clearTimeout(timer)
			}
			if (prefsDirtyRef.current) {
				void kvmUpdatePreferences(prefsRef.current).catch(() => {})
			}
			for (const id of dirtyRemotesRef.current) {
				const remote = remotesRef.current.find((r) => r.id === id)
				if (remote?.edge) {
					void kvmUpdateRemoteLayout(
						id,
						remote.edge,
						remote.offset,
						remote.enabled
					).catch(() => {})
				}
			}
		},
		[]
	)

	const setPrefs = useCallback(
		(updater: KvmPreferences | ((prev: KvmPreferences) => KvmPreferences)) => {
			const next =
				typeof updater === 'function' ? updater(prefsRef.current) : updater
			prefsRef.current = next
			setPrefsState(next)
			if (!isLiveMode) return
			prefsDirtyRef.current = true
			window.clearTimeout(prefsTimerRef.current)
			prefsTimerRef.current = window.setTimeout(() => {
				const toSave = prefsRef.current
				kvmUpdatePreferences(toSave)
					.then((snap) => {
						if (prefsRef.current === toSave) prefsDirtyRef.current = false
						applySnapshot(snap)
					})
					.catch((error: unknown) => {
						if (prefsRef.current === toSave) prefsDirtyRef.current = false
						reportActionError(error)
						void kvmGetState()
							.then(applySnapshot)
							.catch(() => {})
					})
			}, 150)
		},
		[applySnapshot, reportActionError]
	)

	const handleUpdateRemotes = useCallback(
		(next: KvmScreen[]) => {
			const prev = remotesRef.current
			remotesRef.current = next
			setRemotes(next)
			if (!isLiveMode) return
			for (const remote of next) {
				const before = prev.find((r) => r.id === remote.id)
				if (!before || !remote.edge) continue
				if (
					before.edge === remote.edge &&
					before.offset === remote.offset &&
					before.enabled === remote.enabled
				) {
					continue
				}
				const remoteId = remote.id
				dirtyRemotesRef.current.add(remoteId)
				window.clearTimeout(remoteTimersRef.current.get(remoteId))
				remoteTimersRef.current.set(
					remoteId,
					window.setTimeout(() => {
						remoteTimersRef.current.delete(remoteId)
						const sent = remotesRef.current.find((r) => r.id === remoteId)
						if (!sent?.edge) {
							dirtyRemotesRef.current.delete(remoteId)
							return
						}
						kvmUpdateRemoteLayout(
							remoteId,
							sent.edge,
							sent.offset,
							sent.enabled
						)
							.then((snap) => {
								const latest = remotesRef.current.find((r) => r.id === remoteId)
								if (
									latest &&
									latest.edge === sent.edge &&
									latest.offset === sent.offset &&
									latest.enabled === sent.enabled
								) {
									dirtyRemotesRef.current.delete(remoteId)
								}
								applySnapshot(snap)
							})
							.catch((error: unknown) => {
								dirtyRemotesRef.current.delete(remoteId)
								reportActionError(error)
								void kvmGetState()
									.then(applySnapshot)
									.catch(() => {})
							})
					}, 120)
				)
			}
		},
		[applySnapshot, reportActionError]
	)

	const localScreen = liveLocalScreen ?? INITIAL_LOCAL_SCREEN
	const livePeerRemote =
		session?.phase === 'controlling' && session.peerId
			? remotes.find(
					(r) => r.id.toLowerCase() === session.peerId?.toLowerCase()
				)
			: undefined
	const effectiveActiveScreenId = isLiveMode
		? (livePeerRemote?.id ?? localScreen.id)
		: activeScreenId
	const effectiveActiveController = useMemo<ActiveControllerView | null>(() => {
		if (isLiveMode) {
			if (session?.phase === 'controlled' && session.peerName) {
				return {
					id: session.peerId ?? '',
					name: session.peerName,
					os: session.peerOs ?? 'macos',
					latencyMs: session.latencyMs,
				}
			}
			return null
		}
		return activeController ? { ...activeController, os: 'macos' } : null
	}, [activeController, session])

	let livePermissionGranted = true
	if (permissions) {
		if (IS_MACOS) {
			livePermissionGranted =
				prefs.role === 'controlled'
					? permissions.accessibilityGranted
					: permissions.accessibilityGranted &&
						permissions.inputMonitoringGranted
		} else {
			livePermissionGranted = permissions.supported
		}
	}
	const permissionGranted = isLiveMode
		? livePermissionGranted
		: demoPermissionGranted

	useEffect(() => {
		if (!isLiveMode || !IS_MACOS) return
		const handleFocus = () => {
			void kvmCheckPermissions()
				.then(setPermissions)
				.catch(() => {})
		}
		window.addEventListener('focus', handleFocus)
		return () => window.removeEventListener('focus', handleFocus)
	}, [])

	const fireEdgeGlow = useCallback(
		(
			edge: KvmEdge,
			anchorPercent = 50,
			targetName = 'Studio Win Desktop',
			direction: 'enter-remote' | 'return-local' = 'enter-remote'
		) => {
			setEdgeGlowEvent({
				id: Date.now() + Math.random(),
				edge,
				anchorPercent,
				targetName,
				direction,
			})
		},
		[]
	)

	const handleCompleteGlow = useCallback((id: number) => {
		setEdgeGlowEvent((curr) => (curr?.id === id ? null : curr))
	}, [])

	const handlePanicReturn = useCallback(() => {
		if (isLiveMode) {
			if (
				!session ||
				(session.phase !== 'controlling' && session.phase !== 'controlled')
			) {
				return
			}
			const wasControlled = session.phase === 'controlled'
			const device = session.peerName ?? ''
			void kvmReleaseControl()
				.then((snap) => {
					applySnapshot(snap)
					toastManager.add({
						type: 'info',
						title: wasControlled
							? t('settings.kvm.toasts.disconnectedController', { device })
							: t('settings.kvm.toasts.returnedLocal'),
					})
				})
				.catch(reportActionError)
			return
		}
		if (prefs.role === 'controller') {
			if (activeScreenId !== INITIAL_LOCAL_SCREEN.id) {
				const currentRemote = remotes.find((r) => r.id === activeScreenId)
				setActiveScreenId(INITIAL_LOCAL_SCREEN.id)
				fireEdgeGlow(
					currentRemote?.edge ?? 'right',
					50,
					INITIAL_LOCAL_SCREEN.name,
					'return-local'
				)
				toastManager.add({
					type: 'info',
					title: t('settings.kvm.toasts.returnedLocal'),
				})
			}
		} else if (activeController) {
			const name = activeController.name
			setActiveController(null)
			toastManager.add({
				type: 'info',
				title: t('settings.kvm.toasts.disconnectedController', {
					device: name,
				}),
			})
		}
	}, [
		activeController,
		activeScreenId,
		applySnapshot,
		fireEdgeGlow,
		prefs.role,
		remotes,
		reportActionError,
		session,
		t,
	])

	const activeRemote = useMemo(
		() => remotes.find((r) => r.id === effectiveActiveScreenId) ?? null,
		[remotes, effectiveActiveScreenId]
	)

	const ballState: KvmBallPreviewState = useMemo(() => {
		if (!prefs.enabled) return 'idle'
		if (isLiveMode) {
			if (session?.phase === 'controlling') return 'controlling'
			return session?.phase === 'controlled' ? 'controlled' : 'idle'
		}
		if (prefs.role === 'controller') {
			return activeRemote ? 'controlling' : 'idle'
		}
		return activeController ? 'controlled' : 'idle'
	}, [prefs.enabled, prefs.role, activeRemote, activeController, session])
	const controllingPeerName =
		(isLiveMode ? session?.peerName : activeRemote?.name) ?? ''
	const controlledPeerName =
		(isLiveMode ? session?.peerName : activeController?.name) ?? ''

	const handleRoleSwitch = (nextRole: KvmRole) => {
		if (nextRole === prefs.role) return
		setPrefs((prev) => ({ ...prev, role: nextRole }))
		setActiveScreenId(INITIAL_LOCAL_SCREEN.id)
		setActiveController(null)
	}

	const handleScreenCrossed = useCallback(
		(event: {
			toScreenId: string
			edge: KvmEdge
			anchorPercent: number
			targetName: string
			direction: 'enter-remote' | 'return-local'
			clipboardSkippedConcealed: boolean
		}) => {
			setActiveScreenId(event.toScreenId)
			fireEdgeGlow(
				event.edge,
				event.anchorPercent,
				event.targetName,
				event.direction
			)
		},
		[fireEdgeGlow]
	)

	const handleQuickSwitchNext = useCallback(() => {
		const reachable = remotes.filter(
			(r) =>
				r.online &&
				r.enabled &&
				(r.transport === 'direct' ||
					(r.transport === 'relay' && prefs.allowRelay))
		)
		const cycle = [localScreen, ...reachable]
		const idx = cycle.findIndex((s) => s.id === effectiveActiveScreenId)
		const next = cycle[(idx + 1) % cycle.length]
		if (!next || next.id === effectiveActiveScreenId) return

		if (isLiveMode) {
			if (next.isLocal) {
				void kvmReleaseControl().then(applySnapshot).catch(reportActionError)
			} else {
				void kvmSwitchToRemote(next.id).catch(reportActionError)
			}
			return
		}

		const isReturn = next.id === INITIAL_LOCAL_SCREEN.id
		const edge: KvmEdge = isReturn
			? (activeRemote?.edge ?? 'right')
			: (next.edge ?? 'right')
		setActiveScreenId(next.id)
		fireEdgeGlow(
			edge,
			50,
			next.name,
			isReturn ? 'return-local' : 'enter-remote'
		)
	}, [
		activeRemote?.edge,
		applySnapshot,
		effectiveActiveScreenId,
		fireEdgeGlow,
		localScreen,
		prefs.allowRelay,
		remotes,
		reportActionError,
	])

	// Real keyboard listener for configured panic escape and quick-switch hotkeys inside the Demo
	useEffect(() => {
		// Live mode: the Rust backend owns the global hotkeys.
		if (isLiveMode) return
		const onKeyDown = (e: KeyboardEvent) => {
			if (recordingHotkeyRef.current) return
			if (eventMatchesHotkeyChord(e, prefs.panicHotkey)) {
				e.preventDefault()
				handlePanicReturn()
				return
			}
			if (
				prefs.enabled &&
				prefs.role === 'controller' &&
				eventMatchesHotkeyChord(e, prefs.quickSwitchHotkey)
			) {
				e.preventDefault()
				handleQuickSwitchNext()
			}
		}
		window.addEventListener('keydown', onKeyDown)
		return () => window.removeEventListener('keydown', onKeyDown)
	}, [
		handlePanicReturn,
		handleQuickSwitchNext,
		prefs.enabled,
		prefs.panicHotkey,
		prefs.quickSwitchHotkey,
		prefs.role,
	])

	const handleSimulateBallState = (state: KvmBallPreviewState) => {
		if (state === 'idle') {
			setActiveScreenId(INITIAL_LOCAL_SCREEN.id)
			setActiveController(null)
			return
		}
		if (state === 'controlling') {
			setPrefs((prev) => ({ ...prev, enabled: true, role: 'controller' }))
			const target = remotes[0]
			if (target) {
				setActiveScreenId(target.id)
				fireEdgeGlow(target.edge ?? 'right', 50, target.name, 'enter-remote')
			}
			return
		}
		setPrefs((prev) => ({ ...prev, enabled: true, role: 'controlled' }))
		setActiveScreenId(INITIAL_LOCAL_SCREEN.id)
		setActiveController({
			id: 'ctrl-macbook-pro',
			name: 'MacBook Pro 14"',
			latencyMs: 1.8,
		})
		fireEdgeGlow('left', 50, 'MacBook Pro 14"', 'enter-remote')
	}

	const openSimulatedAuthDialog = (
		transport: 'direct' | 'relay' = 'direct'
	) => {
		setPendingAuthRequest({
			id: transport === 'direct' ? 'req-macbook-pro' : 'req-office-mac',
			name: transport === 'direct' ? 'MacBook Pro 14"' : 'Office MacBook Air',
			os: 'macos',
			fingerprint: transport === 'direct' ? '7B3E · 19D4' : 'A20C · 66F8',
			transport,
			latencyMs: transport === 'direct' ? 1.8 : 31.2,
		})
	}

	const handleAllowAuth = (
		request: KvmPendingAuthRequest,
		remember: boolean
	) => {
		setPendingAuthRequest(null)
		setPrefs((prev) => ({ ...prev, enabled: true, role: 'controlled' }))
		setActiveController({
			id: request.id,
			name: request.name,
			latencyMs: request.latencyMs,
		})
		if (remember) {
			setTrustedControllers((prev) => {
				if (prev.some((c) => c.id === request.id)) return prev
				return [
					{
						id: request.id,
						name: request.name,
						os: request.os,
						fingerprint: request.fingerprint,
						trustedAt: t('settings.kvm.controlled.justNow'),
						lastConnectedAt: t('settings.kvm.controlled.justNow'),
						transport: request.transport,
						latencyMs: request.latencyMs,
						online: true,
					},
					...prev,
				]
			})
		}
		fireEdgeGlow('left', 50, request.name, 'enter-remote')
		toastManager.add({
			type: 'success',
			title: t('settings.kvm.toasts.authAllowed', { device: request.name }),
			description: remember
				? t('settings.kvm.toasts.authRemembered')
				: t('settings.kvm.toasts.authOnce'),
		})
	}

	const handleDenyAuth = () => {
		if (!pendingAuthRequest) return
		const name = pendingAuthRequest.name
		setPendingAuthRequest(null)
		toastManager.add({
			type: 'info',
			title: t('settings.kvm.toasts.authDenied', { device: name }),
		})
	}

	const handleRevokeTrusted = (controller: KvmTrustedController) => {
		if (isLiveMode) {
			void kvmRevokeTrustedController(controller.id)
				.then((snap) => {
					applySnapshot(snap)
					toastManager.add({
						type: 'info',
						title: t('settings.kvm.toasts.revokedTrust', {
							device: controller.name,
						}),
					})
				})
				.catch(reportActionError)
			return
		}
		setTrustedControllers((prev) => prev.filter((c) => c.id !== controller.id))
		if (activeController?.id === controller.id) {
			setActiveController(null)
		}
		toastManager.add({
			type: 'info',
			title: t('settings.kvm.toasts.revokedTrust', { device: controller.name }),
		})
	}

	const handleSwitchToRemote = (remoteId: string) => {
		void kvmSwitchToRemote(remoteId).catch(reportActionError)
	}

	const resetRemoteLayout = () => {
		if (!isLiveMode) {
			const initialRemotes = createInitialRemotes()
			setRemotes(initialRemotes)
			return
		}
		const localSize = getLogicalSize(localScreen)
		handleUpdateRemotes(
			remotes.map((remote) =>
				remote.edge
					? {
							...remote,
							offset: alignedOffsetForEdge(
								localSize,
								getLogicalSize(remote),
								remote.edge,
								'center'
							),
						}
					: remote
			)
		)
	}

	const handlePreviewGlow = (edge: KvmEdge, targetName: string) => {
		if (isLiveMode) {
			void kvmPreviewEdgeGlow(edge, 50, targetName).catch(reportActionError)
			return
		}
		fireEdgeGlow(edge, 50, targetName, 'enter-remote')
	}

	const handleRequestPermissions = () => {
		setIsCheckingPermissions(true)
		void kvmRequestPermissions()
			.then(setPermissions)
			.catch(reportActionError)
			.finally(() => setIsCheckingPermissions(false))
	}

	const handleRecheckPermissions = () => {
		setIsCheckingPermissions(true)
		void kvmCheckPermissions()
			.then(setPermissions)
			.catch(reportActionError)
			.finally(() => setIsCheckingPermissions(false))
	}

	const handleOpenPermissionSettings = (kind: KvmPermissionSettingsKind) => {
		void kvmOpenPermissionSettings(kind).catch(reportActionError)
	}

	if (isLiveMode && !liveLocalScreen) {
		return (
			<div className="flex-1 min-h-0 overflow-y-auto">
				<div className="mx-auto flex w-full max-w-5xl flex-col gap-4 px-4 py-5 pb-12 sm:px-6">
					<Frame>
						<FrameHeader>
							<FrameTitle>{t('settings.kvm.title')}</FrameTitle>
							<FrameDescription>
								{runtimeError ?? t('settings.kvm.loading')}
							</FrameDescription>
						</FrameHeader>
					</Frame>
				</div>
			</div>
		)
	}

	if (!SHOW_KVM_SETTINGS) {
		return (
			<div className="flex-1 min-h-0 overflow-y-auto">
				<div className="mx-auto flex w-full max-w-5xl flex-col gap-4 px-4 py-5 pb-12 sm:px-6">
					<Frame>
						<FrameHeader>
							<FrameTitle>{t('settings.kvm.title')}</FrameTitle>
							<FrameDescription>
								{t('settings.kvm.unsupported.description')}
							</FrameDescription>
						</FrameHeader>
						<FramePanel>
							<Alert variant="warning">
								<ShieldAlert className="size-4" />
								<AlertTitle>{t('settings.kvm.unsupported.title')}</AlertTitle>
								<AlertDescription>
									{t('settings.kvm.unsupported.description')}
								</AlertDescription>
							</Alert>
						</FramePanel>
					</Frame>
				</div>
			</div>
		)
	}

	return (
		<>
			{/* Real 300ms subtle edge glow overlay on viewport edges */}
			{!isLiveMode && (
				<KvmEdgeGlowOverlay
					event={edgeGlowEvent}
					onComplete={handleCompleteGlow}
					silent={prefs.edgeFeedbackMode === 'silent'}
				/>
			)}
			{/* Controlled-side first-time authorization dialog */}
			{!isLiveMode && (
				<KvmAuthDialog
					onAllow={handleAllowAuth}
					onDeny={handleDenyAuth}
					request={pendingAuthRequest}
				/>
			)}
			<div className="flex-1 min-h-0 overflow-y-auto">
				<div className="mx-auto flex w-full max-w-5xl flex-col gap-4 px-4 py-5 pb-12 sm:px-6">
					{/* Interactive Demo Preview Banner */}
					{!isLiveMode && (
						<Alert variant="info">
							<Sparkles className="size-4" />
							<AlertTitle>{t('settings.kvm.demoBanner.title')}</AlertTitle>
							<AlertDescription className="flex flex-wrap items-center justify-between gap-2">
								<span>{t('settings.kvm.demoBanner.description')}</span>
								<div className="flex flex-wrap items-center gap-1.5">
									<Button
										onClick={() => openSimulatedAuthDialog('direct')}
										size="xs"
										variant="outline"
									>
										{t('settings.kvm.demoBanner.previewAuth')}
									</Button>
									<Button
										onClick={() =>
											fireEdgeGlow(
												'right',
												52,
												'Studio Win Desktop',
												'enter-remote'
											)
										}
										size="xs"
										variant="outline"
									>
										{t('settings.kvm.demoBanner.previewGlow')}
									</Button>
								</div>
							</AlertDescription>
						</Alert>
					)}
					{isLiveMode && runtimeError && (
						<Alert variant="warning">
							<ShieldAlert className="size-4" />
							<AlertTitle>{t('settings.kvm.errors.runtimeTitle')}</AlertTitle>
							<AlertDescription>{runtimeError}</AlertDescription>
						</Alert>
					)}
					{/* Hero Frame: Enable Toggle + Fixed Role Switcher + System Permission Card */}
					<Frame>
						<FrameHeader>
							<div className="flex flex-wrap items-start justify-between gap-3">
								<div>
									<div className="flex flex-wrap items-center gap-2">
										<FrameTitle className="font-heading text-[20px] tracking-[-0.02em]">
											{t('settings.kvm.title')}
										</FrameTitle>
										<Badge
											size="sm"
											variant={
												!prefs.enabled
													? 'secondary'
													: ballState === 'controlling'
														? 'info'
														: ballState === 'controlled'
															? 'success'
															: 'outline'
											}
										>
											{!prefs.enabled
												? t('settings.kvm.status.disabled')
												: ballState === 'controlling'
													? t('settings.kvm.status.controlling', {
															device: controllingPeerName,
														})
													: ballState === 'controlled'
														? t('settings.kvm.status.controlled', {
																device: controlledPeerName,
															})
														: t('settings.kvm.status.ready')}
										</Badge>
									</div>
									<FrameDescription className="mt-0.5">
										{t('settings.kvm.description')}
									</FrameDescription>
								</div>

								<div className="flex items-center gap-2.5">
									<span className="text-muted-foreground text-xs">
										{prefs.enabled
											? t('settings.kvm.status.on')
											: t('settings.kvm.status.off')}
									</span>
									<Switch
										checked={prefs.enabled}
										onCheckedChange={(checked) => {
											setPrefs((prev) => ({ ...prev, enabled: checked }))
											if (!checked) {
												setActiveScreenId(INITIAL_LOCAL_SCREEN.id)
												setActiveController(null)
											}
										}}
									/>
								</div>
							</div>
						</FrameHeader>

						<FramePanel className="space-y-4">
							{/* Fixed Role Selector: Controller vs Controlled */}
							<div className="space-y-2">
								<div className="font-medium text-xs text-muted-foreground">
									{t('settings.kvm.role.label')}
								</div>
								<div className="grid gap-3 sm:grid-cols-2">
									{(
										[
											{
												id: 'controller' as const,
												icon: Laptop,
												title: t('settings.kvm.role.controllerTitle'),
												badge: t('settings.kvm.role.controllerBadge'),
												desc: t('settings.kvm.role.controllerDescription'),
											},
											{
												id: 'controlled' as const,
												icon: Monitor,
												title: t('settings.kvm.role.controlledTitle'),
												badge: t('settings.kvm.role.controlledBadge'),
												desc: t('settings.kvm.role.controlledDescription'),
											},
										] as const
									).map((item) => {
										const Icon = item.icon
										const selected = prefs.role === item.id
										return (
											<button
												className={cn(
													'group relative flex cursor-pointer items-start gap-3 rounded-[16px] border p-4 text-left transition-all',
													selected
														? 'border-primary/50 bg-primary/[0.08] shadow-2xs ring-1 ring-primary/20 dark:bg-primary/[0.14]'
														: 'border-border/75 bg-card/60 hover:border-foreground/20 hover:bg-muted/35'
												)}
												key={item.id}
												onClick={() => handleRoleSwitch(item.id)}
												type="button"
											>
												<div
													className={cn(
														'flex size-9 shrink-0 items-center justify-center rounded-[10px] border transition-colors',
														selected
															? 'border-primary/25 bg-primary/15 text-primary'
															: 'border-border/70 bg-muted/50 text-muted-foreground'
													)}
												>
													<Icon className="size-4.5" />
												</div>
												<div className="min-w-0 flex-1 space-y-1">
													<div className="flex items-center justify-between gap-2">
														<span className="font-semibold text-sm">
															{item.title}
														</span>
														<Badge
															size="sm"
															variant={selected ? 'info' : 'secondary'}
														>
															{item.badge}
														</Badge>
													</div>
													<p className="text-muted-foreground text-xs leading-relaxed">
														{item.desc}
													</p>
												</div>
											</button>
										)
									})}
								</div>
							</div>

							{/* System Permission Readiness Strip (interactive simulation for macOS Accessibility) */}
							<div
								className={cn(
									'flex flex-wrap items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 text-xs',
									permissionGranted
										? 'border-emerald-500/25 bg-emerald-500/6 text-foreground'
										: 'border-amber-500/35 bg-amber-500/8 text-foreground'
								)}
							>
								<div className="flex min-w-0 items-center gap-2.5">
									{permissionGranted ? (
										<CheckCircle2 className="size-4 shrink-0 text-emerald-500" />
									) : (
										<ShieldAlert className="size-4 shrink-0 text-amber-500" />
									)}
									<div className="min-w-0">
										<span className="font-medium">
											{permissionGranted
												? t('settings.kvm.permissions.grantedTitle')
												: t('settings.kvm.permissions.missingTitle')}
										</span>
										<span className="ml-1.5 text-muted-foreground">
											{permissionGranted
												? t('settings.kvm.permissions.grantedDescription')
												: t('settings.kvm.permissions.missingDescription')}
										</span>
										{isLiveMode && IS_MACOS && permissions && (
											<div className="mt-0.5 text-muted-foreground">
												{t('settings.kvm.permissions.macosDetail', {
													accessibility: permissions.accessibilityGranted
														? t('settings.kvm.permissions.statusGranted')
														: t('settings.kvm.permissions.statusMissing'),
													inputMonitoring: permissions.inputMonitoringGranted
														? t('settings.kvm.permissions.statusGranted')
														: t('settings.kvm.permissions.statusMissing'),
												})}
											</div>
										)}
										{isLiveMode &&
											IS_MACOS &&
											!permissionGranted &&
											permissions?.needsRestartHint && (
												<div className="mt-0.5 text-amber-600 dark:text-amber-400">
													{t('settings.kvm.permissions.restartHint')}
												</div>
											)}
										{isLiveMode && IS_MACOS && !permissionGranted && (
											<div className="mt-0.5 text-muted-foreground">
												{t('settings.kvm.permissions.upgradeHint')}
											</div>
										)}
										{isLiveMode && !IS_MACOS && (
											<div
												className={cn(
													'mt-0.5',
													permissions?.elevated
														? 'text-emerald-600 dark:text-emerald-400'
														: 'text-amber-600 dark:text-amber-400'
												)}
											>
												{permissions?.elevated
													? t('settings.kvm.permissions.windowsElevatedNote')
													: t('settings.kvm.permissions.windowsUipiNote')}
											</div>
										)}
									</div>
								</div>

								{isLiveMode ? (
									IS_MACOS && (
										<div className="flex flex-wrap items-center gap-1.5">
											{!permissionGranted && (
												<>
													<Button
														disabled={isCheckingPermissions}
														onClick={handleRequestPermissions}
														size="xs"
													>
														{t('settings.kvm.permissions.requestAccess')}
													</Button>
													<Button
														onClick={() =>
															handleOpenPermissionSettings('accessibility')
														}
														size="xs"
														variant="outline"
													>
														{t('settings.kvm.permissions.openAccessibility')}
													</Button>
													{prefs.role === 'controller' && (
														<Button
															onClick={() =>
																handleOpenPermissionSettings('input_monitoring')
															}
															size="xs"
															variant="outline"
														>
															{t(
																'settings.kvm.permissions.openInputMonitoring'
															)}
														</Button>
													)}
												</>
											)}
											<Button
												disabled={isCheckingPermissions}
												onClick={handleRecheckPermissions}
												size="xs"
												variant="ghost"
											>
												{t('settings.kvm.permissions.recheck')}
											</Button>
										</div>
									)
								) : (
									<Button
										onClick={() => setPermissionGranted((prev) => !prev)}
										size="xs"
										variant={permissionGranted ? 'ghost' : 'outline'}
									>
										{permissionGranted
											? t('settings.kvm.permissions.simulateMissing')
											: t('settings.kvm.permissions.openSystemSettings')}
									</Button>
								)}
							</div>

							{/* macOS Secure Input Diagnostic Hint */}
							{isLiveMode && IS_MACOS && permissions?.secureInputEnabled && (
								<Alert variant="warning">
									<Lock />
									<AlertTitle>
										{t('settings.kvm.permissions.secureInputTitle')}
									</AlertTitle>
									<AlertDescription>
										{permissions.secureInputApp
											? t(
													'settings.kvm.permissions.secureInputDescriptionWithApp',
													{ app: permissions.secureInputApp }
												)
											: t(
													'settings.kvm.permissions.secureInputDescriptionGeneric'
												)}
									</AlertDescription>
									<AlertAction>
										<Button
											disabled={isCheckingPermissions}
											onClick={handleRecheckPermissions}
											size="xs"
											variant="outline"
										>
											{t('settings.kvm.permissions.recheck')}
										</Button>
									</AlertAction>
								</Alert>
							)}

							{/* Mobile Touchpad Controller Admission (shared across Controller & Controlled roles) */}
							<div className="flex items-center justify-between gap-4 rounded-xl border bg-muted/25 px-3.5 py-2.5">
								<div className="flex min-w-0 items-start gap-2.5">
									<Smartphone className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
									<div className="min-w-0 space-y-0.5">
										<div className="font-medium text-sm">
											{t('settings.kvm.mobileController.label')}
										</div>
										<div className="text-muted-foreground text-xs">
											{t('settings.kvm.mobileController.description')}
										</div>
									</div>
								</div>
								<Switch
									checked={prefs.allowMobileController}
									onCheckedChange={(checked) =>
										setPrefs((prev) => ({
											...prev,
											allowMobileController: checked,
										}))
									}
								/>
							</div>
						</FramePanel>
					</Frame>
					{/* CONTROLLER VIEW */}
					{prefs.role === 'controller' ? (
						<>
							{/* 1. Proportional Magnetic Snap Screen Layout Canvas + Crossing Playground */}
							<KvmLayoutCanvas
								activeScreenId={effectiveActiveScreenId}
								allowRelay={prefs.allowRelay}
								clipboardSync={prefs.clipboardSync}
								cornerDeadZonePx={prefs.cornerDeadZonePx}
								edgeDwellMs={0}
								localScreen={localScreen}
								onPanicReturn={handlePanicReturn}
								onQuickSwitchNext={handleQuickSwitchNext}
								onResetLayout={() => {
									resetRemoteLayout()
									setActiveScreenId(INITIAL_LOCAL_SCREEN.id)
									toastManager.add({
										type: 'info',
										title: t('settings.kvm.toasts.layoutReset'),
									})
								}}
								onScreenCrossed={handleScreenCrossed}
								onSelectRemote={setSelectedRemoteId}
								isLiveMode={isLiveMode}
								onSwitchToRemote={handleSwitchToRemote}
								onUpdateRemotes={handleUpdateRemotes}
								remoteScreens={remotes}
								residualCursorMode={prefs.residualCursorMode}
								selectedRemoteId={selectedRemoteId}
							/>

							{/* 2. Floating Ball Synergy & 300ms Edge Glow Feedback */}
							<KvmFeedbackPreview
								activeLatencyMs={
									isLiveMode
										? (session?.latencyMs ?? null)
										: (activeRemote?.latencyMs ?? null)
								}
								activePeerName={
									isLiveMode
										? (session?.peerName ?? null)
										: (activeRemote?.name ?? null)
								}
								ballState={ballState}
								edgeFeedbackMode={prefs.edgeFeedbackMode}
								onEdgeFeedbackModeChange={(mode) =>
									setPrefs((prev) => ({ ...prev, edgeFeedbackMode: mode }))
								}
								onReleaseControl={handlePanicReturn}
								onSimulateBallState={
									isLiveMode ? undefined : handleSimulateBallState
								}
								onSyncFloatingBallChange={(sync) =>
									setPrefs((prev) => ({ ...prev, syncFloatingBall: sync }))
								}
								onTriggerEdgeGlow={(edge) =>
									handlePreviewGlow(
										edge,
										activeRemote?.name ??
											remotes[0]?.name ??
											'Studio Win Desktop'
									)
								}
								kvmRole="controller"
								syncFloatingBall={prefs.syncFloatingBall}
							/>

							{/* 3. Edge Crossing Feel, Residual Cursor & Hotkeys */}
							<Frame>
								<FrameHeader>
									<div className="flex items-center gap-2">
										<SlidersHorizontal className="size-4 text-muted-foreground" />
										<FrameTitle>{t('settings.kvm.crossing.title')}</FrameTitle>
									</div>
									<FrameDescription>
										{t('settings.kvm.crossing.description')}
									</FrameDescription>
								</FrameHeader>
								<FramePanel className="space-y-5">
									{/* 48px Corner Dead Zone & Residual Cursor Mode */}
									<div className="grid gap-3 sm:grid-cols-2">
										<div className="flex items-center justify-between gap-3 rounded-xl border bg-muted/25 px-3.5 py-3">
											<div className="space-y-0.5">
												<div className="font-medium text-sm">
													{t('settings.kvm.crossing.deadZoneLabel')}
												</div>
												<div className="text-muted-foreground text-xs">
													{t('settings.kvm.crossing.deadZoneDescription')}
												</div>
											</div>
											<Switch
												checked={prefs.cornerDeadZonePx > 0}
												onCheckedChange={(checked) =>
													setPrefs((prev) => ({
														...prev,
														cornerDeadZonePx: checked ? 48 : 0,
													}))
												}
											/>
										</div>

										<div className="flex flex-col justify-between gap-2 rounded-xl border bg-muted/25 px-3.5 py-3">
											<div className="space-y-0.5">
												<div className="font-medium text-sm">
													{t('settings.kvm.crossing.residualLabel')}
												</div>
												<div className="text-muted-foreground text-xs">
													{t('settings.kvm.crossing.residualDescription')}
												</div>
											</div>
											<div className="inline-flex w-fit items-center rounded-lg border bg-background p-0.5 text-xs">
												{(
													[
														['park', t('settings.kvm.crossing.residualPark')],
														['stay', t('settings.kvm.crossing.residualStay')],
													] as const
												).map(([val, label]) => (
													<button
														className={cn(
															'rounded-md px-2.5 py-1 font-medium transition-colors',
															prefs.residualCursorMode === val
																? 'bg-primary text-primary-foreground'
																: 'text-muted-foreground hover:text-foreground'
														)}
														key={val}
														onClick={() =>
															setPrefs((prev) => ({
																...prev,
																residualCursorMode: val,
															}))
														}
														type="button"
													>
														{label}
													</button>
												))}
											</div>
										</div>
									</div>

									{/* Hotkeys Row */}
									<div className="grid gap-3 border-t pt-4 sm:grid-cols-2">
										<KvmHotkeyEditor
											defaultValue={DEFAULT_QUICK_SWITCH_HOTKEY}
											description={t(
												'settings.kvm.crossing.quickSwitchDescription'
											)}
											icon={
												<Keyboard className="size-3.5 shrink-0 text-muted-foreground" />
											}
											label={t('settings.kvm.crossing.quickSwitchLabel')}
											onRecordingChange={handleHotkeyRecordingChange}
											onSave={(nextHotkey) =>
												setPrefs((prev) => ({
													...prev,
													quickSwitchHotkey: nextHotkey,
												}))
											}
											otherHotkey={prefs.panicHotkey}
											value={prefs.quickSwitchHotkey}
										/>

										<KvmHotkeyEditor
											defaultValue={DEFAULT_PANIC_HOTKEY}
											description={t('settings.kvm.crossing.panicDescription')}
											icon={
												<ShieldCheck className="size-3.5 shrink-0 text-rose-500" />
											}
											label={t('settings.kvm.crossing.panicLabel')}
											onRecordingChange={handleHotkeyRecordingChange}
											onSave={(nextHotkey) =>
												setPrefs((prev) => ({
													...prev,
													panicHotkey: nextHotkey,
												}))
											}
											otherHotkey={prefs.quickSwitchHotkey}
											tone="danger"
											value={prefs.panicHotkey}
										/>
									</div>
								</FramePanel>
							</Frame>

							{/* 4. Cross-OS Input, Scroll Tuning & Clipboard Sync */}
							<Frame>
								<FrameHeader>
									<div className="flex items-center gap-2">
										<Mouse className="size-4 text-muted-foreground" />
										<FrameTitle>{t('settings.kvm.input.title')}</FrameTitle>
									</div>
									<FrameDescription>
										{t('settings.kvm.input.description')}
									</FrameDescription>
								</FrameHeader>

								<FramePanel className="space-y-5">
									{/* Cmd <-> Ctrl Auto-Swap */}
									<div className="flex items-center justify-between gap-4">
										<div className="space-y-1">
											<div className="flex flex-wrap items-center gap-2">
												<span className="font-medium text-sm">
													{t('settings.kvm.input.swapCmdCtrlLabel')}
												</span>
												<Badge size="sm" variant="outline">
													<ArrowLeftRight className="size-3" />⌘ Cmd ⇄ Ctrl
												</Badge>
											</div>
											<p className="text-muted-foreground text-xs">
												{t('settings.kvm.input.swapCmdCtrlDescription')}
											</p>
										</div>
										<Switch
											checked={prefs.swapCmdCtrl}
											onCheckedChange={(checked) =>
												setPrefs((prev) => ({ ...prev, swapCmdCtrl: checked }))
											}
										/>
									</div>

									{/* Scroll Direction & Speed Multiplier (0.5x - 3.0x) */}
									<div className="space-y-3 border-t pt-4">
										<div className="flex items-center justify-between gap-4">
											<div className="space-y-0.5">
												<div className="font-medium text-sm">
													{t('settings.kvm.input.invertScrollLabel')}
												</div>
												<div className="text-muted-foreground text-xs">
													{t('settings.kvm.input.invertScrollDescription')}
												</div>
											</div>
											<Switch
												checked={prefs.invertScroll}
												onCheckedChange={(checked) =>
													setPrefs((prev) => ({
														...prev,
														invertScroll: checked,
													}))
												}
											/>
										</div>

										<div className="space-y-2 rounded-xl border bg-muted/25 p-3.5">
											<div className="flex flex-wrap items-center justify-between gap-2">
												<div>
													<div className="font-medium text-sm">
														{t('settings.kvm.input.scrollSpeedLabel')}
													</div>
													<div className="text-muted-foreground text-xs">
														{t('settings.kvm.input.scrollSpeedDescription')}
													</div>
												</div>
												<div className="flex items-center gap-1.5">
													{SCROLL_PRESETS.map((preset) => (
														<button
															className={cn(
																'rounded-md border px-2 py-0.5 font-mono text-[11px] transition-colors',
																Math.abs(prefs.scrollSpeed - preset) < 0.05
																	? 'border-primary bg-primary text-primary-foreground'
																	: 'bg-background text-muted-foreground hover:text-foreground'
															)}
															key={preset}
															onClick={() =>
																setPrefs((prev) => ({
																	...prev,
																	scrollSpeed: preset,
																}))
															}
															type="button"
														>
															{preset.toFixed(1)}×
														</button>
													))}
												</div>
											</div>
											<Slider
												max={3.0}
												min={0.5}
												onValueChange={(value) => {
													const next = Array.isArray(value) ? value[0] : value
													setPrefs((prev) => ({
														...prev,
														scrollSpeed: Math.round(next * 10) / 10,
													}))
												}}
												step={0.1}
												value={prefs.scrollSpeed}
											/>
										</div>
									</div>

									{/* Text & PNG Image Clipboard Sync + Concealed Password Filter */}
									<div className="space-y-2.5 border-t pt-4">
										<div className="flex items-center justify-between gap-4">
											<div className="space-y-0.5">
												<div className="flex flex-wrap items-center gap-2 font-medium text-sm">
													<Clipboard className="size-3.5 text-muted-foreground" />
													<span>{t('settings.kvm.clipboard.label')}</span>
													<Badge size="sm" variant="outline">
														{t('settings.kvm.clipboard.limitsBadge', {
															kb: prefs.clipboardMaxKb,
															imageMb: KVM_MAX_IMAGE_CLIPBOARD_MB,
														})}
													</Badge>
												</div>
												<div className="text-muted-foreground text-xs">
													{t('settings.kvm.clipboard.description', {
														kb: prefs.clipboardMaxKb,
														imageMb: KVM_MAX_IMAGE_CLIPBOARD_MB,
													})}
												</div>
											</div>
											<Switch
												checked={prefs.clipboardSync}
												onCheckedChange={(checked) =>
													setPrefs((prev) => ({
														...prev,
														clipboardSync: checked,
													}))
												}
											/>
										</div>

										<div className="flex items-center gap-2 rounded-lg border border-emerald-500/20 bg-emerald-500/6 px-3 py-2 text-xs text-muted-foreground">
											<Lock className="size-3.5 shrink-0 text-emerald-600 dark:text-emerald-400" />
											<span>{t('settings.kvm.clipboard.privacyNote')}</span>
										</div>
									</div>
								</FramePanel>
							</Frame>
						</>
					) : (
						/* CONTROLLED VIEW */
						<>
							{/* 1. Active Controlled Status + First-Time Authorization Ritual Simulator */}
							<Frame>
								<FrameHeader>
									<div className="flex flex-wrap items-center justify-between gap-2">
										<div>
											<FrameTitle>
												{t('settings.kvm.controlled.statusTitle')}
											</FrameTitle>
											<FrameDescription>
												{t('settings.kvm.controlled.statusDescription')}
											</FrameDescription>
										</div>
										{!isLiveMode && (
											<div className="flex flex-wrap items-center gap-1.5">
												<Button
													onClick={() => openSimulatedAuthDialog('direct')}
													size="xs"
													variant="outline"
												>
													{t('settings.kvm.controlled.simulateDirectRequest')}
												</Button>
												<Button
													onClick={() => openSimulatedAuthDialog('relay')}
													size="xs"
													variant="outline"
												>
													{t(
														'settings.kvm.controlled.simulateRelayRequest'
													)}{' '}
												</Button>{' '}
											</div>
										)}
									</div>
								</FrameHeader>

								<FramePanel>
									{effectiveActiveController ? (
										<div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-emerald-500/35 bg-emerald-500/8 p-4">
											<div className="flex items-center gap-3">
												<div className="flex size-10 shrink-0 items-center justify-center rounded-xl border border-emerald-500/30 bg-background text-emerald-600 dark:text-emerald-400">
													<KvmOsIcon
														className="size-5"
														os={effectiveActiveController.os}
													/>
												</div>
												<div>
													<div className="font-semibold text-sm">
														{t('settings.kvm.controlled.activeBy', {
															device: effectiveActiveController.name,
														})}
													</div>
													<div className="mt-0.5 text-muted-foreground text-xs">
														{effectiveActiveController.latencyMs != null
															? t('settings.kvm.controlled.activeMeta', {
																	ms:
																		Math.round(
																			effectiveActiveController.latencyMs * 10
																		) / 10,
																})
															: t(
																	'settings.kvm.controlled.activeMetaNoLatency'
																)}
													</div>
												</div>
											</div>

											<div className="flex items-center gap-2">
												<KbdGroup className="hidden sm:inline-flex">
													{splitHotkeyTokens(prefs.panicHotkey).map((token) => (
														<Kbd key={token}>{token}</Kbd>
													))}
												</KbdGroup>
												<Button
													onClick={handlePanicReturn}
													size="sm"
													variant="destructive"
												>
													<Unplug className="size-3.5" />
													{t('settings.kvm.controlled.disconnectNow')}
												</Button>
											</div>
										</div>
									) : (
										<div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-dashed bg-muted/25 p-4">
											<div className="space-y-0.5">
												<div className="font-medium text-sm">
													{t('settings.kvm.controlled.waitingTitle')}
												</div>
												<div className="text-muted-foreground text-xs">
													{t('settings.kvm.controlled.waitingDescription')}
												</div>
											</div>
											<Badge size="sm" variant="outline">
												<Wifi className="size-3" />
												{t('settings.kvm.transport.directOnlyBadge')}
											</Badge>
										</div>
									)}
								</FramePanel>
							</Frame>

							{/* 2. Trusted Controllers Whitelist */}
							<Frame>
								<FrameHeader>
									<FrameTitle>
										{t('settings.kvm.controlled.whitelistTitle')}
									</FrameTitle>
									<FrameDescription>
										{t('settings.kvm.controlled.whitelistDescription')}
									</FrameDescription>
								</FrameHeader>
								<FramePanel>
									{trustedControllers.length === 0 ? (
										<div className="rounded-xl border border-dashed bg-muted/20 px-4 py-8 text-center text-muted-foreground text-xs">
											{isLiveMode
												? t('settings.kvm.controlled.whitelistEmptyLive')
												: t('settings.kvm.controlled.whitelistEmpty')}
										</div>
									) : (
										<div className="divide-y rounded-xl border bg-background">
											{trustedControllers.map((ctrl) => (
												<div
													className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
													key={ctrl.id}
												>
													<div className="flex min-w-0 items-center gap-3">
														<div className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-muted/35">
															<KvmOsIcon className="size-4" os={ctrl.os} />
														</div>
														<div className="min-w-0">
															<div className="flex flex-wrap items-center gap-2">
																<span className="truncate font-semibold text-sm">
																	{ctrl.name}
																</span>
																<Badge
																	size="sm"
																	variant={
																		ctrl.transport === 'direct'
																			? 'success'
																			: ctrl.transport === 'relay'
																				? 'warning'
																				: 'secondary'
																	}
																>
																	{ctrl.transport === 'direct' ? (
																		<Wifi className="size-3" />
																	) : ctrl.transport === 'relay' ? (
																		<Globe className="size-3" />
																	) : (
																		<WifiOff className="size-3" />
																	)}
																	{ctrl.latencyMs != null
																		? ctrl.transport === 'direct'
																			? t(
																					'settings.kvm.transport.directWithLatency',
																					{
																						ms:
																							Math.round(ctrl.latencyMs * 10) /
																							10,
																					}
																				)
																			: t(
																					'settings.kvm.transport.relayWithLatency',
																					{
																						ms:
																							Math.round(ctrl.latencyMs * 10) /
																							10,
																					}
																				)
																		: t('settings.kvm.transport.offline')}
																</Badge>
															</div>
															<div className="mt-0.5 font-mono text-[11px] text-muted-foreground">
																{ctrl.fingerprint} ·{' '}
																{t('settings.kvm.controlled.trustedSince', {
																	time: ctrl.trustedAt,
																})}
															</div>
														</div>
													</div>

													<Button
														onClick={() => handleRevokeTrusted(ctrl)}
														size="xs"
														variant="outline"
													>
														<Trash2 className="size-3.5" />
														{t('settings.kvm.controlled.revoke')}
													</Button>
												</div>
											))}
										</div>
									)}
								</FramePanel>
							</Frame>

							{/* 3. Floating Ball & Edge Glow Preview for Controlled Mode */}
							<KvmFeedbackPreview
								activeLatencyMs={effectiveActiveController?.latencyMs ?? null}
								activePeerName={effectiveActiveController?.name ?? null}
								ballState={ballState}
								edgeFeedbackMode={prefs.edgeFeedbackMode}
								onEdgeFeedbackModeChange={(mode) =>
									setPrefs((prev) => ({ ...prev, edgeFeedbackMode: mode }))
								}
								onReleaseControl={handlePanicReturn}
								onSimulateBallState={
									isLiveMode ? undefined : handleSimulateBallState
								}
								onSyncFloatingBallChange={(sync) =>
									setPrefs((prev) => ({ ...prev, syncFloatingBall: sync }))
								}
								onTriggerEdgeGlow={(edge) =>
									handlePreviewGlow(
										edge,
										effectiveActiveController?.name ?? 'MacBook Pro 14"'
									)
								}
								kvmRole="controlled"
								syncFloatingBall={prefs.syncFloatingBall}
							/>

							{/* 4. Receiving Clipboard Policy */}
							<Frame>
								<FrameHeader>
									<FrameTitle>{t('settings.kvm.clipboard.title')}</FrameTitle>
									<FrameDescription>
										{t('settings.kvm.clipboard.controlledDescription')}
									</FrameDescription>
								</FrameHeader>
								<FramePanel className="space-y-3">
									<div className="flex items-center justify-between gap-4">
										<div className="space-y-0.5">
											<div className="flex flex-wrap items-center gap-2 font-medium text-sm">
												<span>{t('settings.kvm.clipboard.label')}</span>
												<Badge size="sm" variant="outline">
													{t('settings.kvm.clipboard.limitsBadge', {
														kb: prefs.clipboardMaxKb,
														imageMb: KVM_MAX_IMAGE_CLIPBOARD_MB,
													})}
												</Badge>
											</div>
											<div className="text-muted-foreground text-xs">
												{t('settings.kvm.clipboard.description', {
													kb: prefs.clipboardMaxKb,
													imageMb: KVM_MAX_IMAGE_CLIPBOARD_MB,
												})}
											</div>
										</div>
										<Switch
											checked={prefs.clipboardSync}
											onCheckedChange={(checked) =>
												setPrefs((prev) => ({
													...prev,
													clipboardSync: checked,
												}))
											}
										/>
									</div>
									<div className="flex items-center gap-2 rounded-lg border border-emerald-500/20 bg-emerald-500/6 px-3 py-2 text-xs text-muted-foreground">
										<Lock className="size-3.5 shrink-0 text-emerald-600 dark:text-emerald-400" />
										<span>{t('settings.kvm.clipboard.privacyNote')}</span>
									</div>
								</FramePanel>
							</Frame>
						</>
					)}
					{/* Shared Network Policy Frame (LAN Direct default + opt-in Relay toggle) */}
					<Frame>
						<FrameHeader>
							<div className="flex flex-wrap items-center justify-between gap-2">
								<div>
									<FrameTitle>{t('settings.kvm.network.title')}</FrameTitle>
									<FrameDescription>
										{t('settings.kvm.network.description')}
									</FrameDescription>
								</div>
								<Badge
									size="sm"
									variant={prefs.allowRelay ? 'warning' : 'success'}
								>
									{prefs.allowRelay ? (
										<Globe className="size-3" />
									) : (
										<Wifi className="size-3" />
									)}
									{prefs.allowRelay
										? t('settings.kvm.network.relayEnabledBadge')
										: t('settings.kvm.transport.directOnlyBadge')}
								</Badge>
							</div>
						</FrameHeader>
						<FramePanel className="space-y-3">
							<div className="flex items-center justify-between gap-4">
								<div className="space-y-0.5">
									<div className="font-medium text-sm">
										{t('settings.kvm.network.allowRelayLabel')}
									</div>
									<div className="text-muted-foreground text-xs">
										{t('settings.kvm.network.allowRelayDescription')}
									</div>
								</div>
								<Switch
									checked={prefs.allowRelay}
									onCheckedChange={(checked) =>
										setPrefs((prev) => ({ ...prev, allowRelay: checked }))
									}
								/>
							</div>
							<div className="rounded-lg bg-muted/40 px-3 py-2 text-muted-foreground text-xs">
								{t('settings.kvm.network.encryptionNote')}
							</div>
						</FramePanel>
					</Frame>
				</div>
			</div>
		</>
	)
}
