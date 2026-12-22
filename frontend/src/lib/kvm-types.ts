export type KvmRole = 'controller' | 'controlled'

export type KvmOs = 'macos' | 'windows' | 'android'

export type KvmEdge = 'left' | 'right' | 'top' | 'bottom'

export type KvmTransportPath = 'direct' | 'relay' | 'offline'

export type KvmEdgeFeedbackMode = 'glow' | 'silent'

export type KvmResidualCursorMode = 'park' | 'stay'

export type KvmAlignDetent = 'start' | 'center' | 'end' | null

export interface KvmScreen {
	id: string
	name: string
	os: KvmOs
	isLocal: boolean
	/** Physical pixel width (e.g. 3024 for 14" MacBook Pro Retina) */
	widthPx: number
	/** Physical pixel height (e.g. 1964) */
	heightPx: number
	/** Display scale factor (e.g. 2.0 on Retina, 1.5 on 4K Windows) */
	scaleFactor: number
	/** Which edge of the local screen this remote display is snapped to */
	edge?: KvmEdge
	/**
	 * Logical offset along the shared edge relative to the local screen's
	 * top-left corner:
	 * - For 'left' / 'right': remote.y - local.y
	 * - For 'top' / 'bottom': remote.x - local.x
	 */
	offset: number
	online: boolean
	transport: KvmTransportPath
	latencyMs: number | null
	authorized: boolean
	enabled: boolean
}

export interface KvmLogicalSize {
	width: number
	height: number
}

export interface KvmScreenRect {
	id: string
	x: number
	y: number
	width: number
	height: number
}

export interface KvmSharedSeam {
	remoteId: string
	edge: KvmEdge
	/** Shared line coordinate on the perpendicular axis (x for left/right, y for top/bottom) */
	axisPos: number
	/** Full overlapping interval along the shared edge (in logical coordinates) */
	overlapStart: number
	overlapEnd: number
	/** Passable crossing interval after subtracting local corner dead-zones */
	activeStart: number
	activeEnd: number
	/** Local screen corner dead-zone segments that overlap the seam */
	deadZones: Array<{ start: number; end: number }>
}

export interface KvmSnapGuide {
	orientation: 'horizontal' | 'vertical'
	position: number
	detent: Exclude<KvmAlignDetent, null>
}

export interface KvmSnapResult {
	edge: KvmEdge
	offset: number
	detent: KvmAlignDetent
	guide: KvmSnapGuide | null
}

export interface KvmCrossingResult {
	allowed: boolean
	reason: 'ok' | 'corner_dead_zone' | 'outside_seam'
	/** Normalized 0..1 position along target screen edge */
	targetNormalized: number
	/** Target landing point in logical canvas coordinates */
	targetPoint: { x: number; y: number }
}

export interface KvmPreferences {
	enabled: boolean
	role: KvmRole
	allowRelay: boolean
	allowMobileController: boolean
	clipboardSync: boolean
	clipboardMaxKb: number
	swapCmdCtrl: boolean
	edgeFeedbackMode: KvmEdgeFeedbackMode
	syncFloatingBall: boolean
	cornerDeadZonePx: number
	edgeDwellMs: number
	quickSwitchHotkey: string
	panicHotkey: string
	residualCursorMode: KvmResidualCursorMode
	invertScroll: boolean
	scrollSpeed: number
}

export interface KvmTrustedController {
	id: string
	name: string
	os: KvmOs
	fingerprint: string
	trustedAt: string
	lastConnectedAt: string
	transport: KvmTransportPath
	latencyMs: number | null
	online: boolean
}

export interface KvmPendingAuthRequest {
	id: string
	name: string
	os: KvmOs
	fingerprint: string
	transport: KvmTransportPath
	latencyMs: number
}

export interface KvmEdgeGlowEvent {
	id: number
	edge: KvmEdge
	/** 0..100 percentage along that edge */
	anchorPercent: number
	targetName: string
	direction: 'enter-remote' | 'return-local'
}

export type KvmPermissionSettingsKind = 'accessibility' | 'input_monitoring'

export interface KvmPermissionStatus {
	supported: boolean
	platform: string
	accessibilityGranted: boolean
	inputMonitoringGranted: boolean
	needsRestartHint: boolean
	elevated?: boolean
	secureInputEnabled?: boolean
	secureInputApp?: string | null
}

export type KvmSessionPhase =
	| 'idle'
	| 'connecting'
	| 'controlling'
	| 'controlled'

export interface KvmActiveSessionStatus {
	phase: KvmSessionPhase
	peerId: string | null
	peerName: string | null
	peerOs: KvmOs | null
	transport: KvmTransportPath
	latencyMs: number | null
	entryEdge: KvmEdge | null
	detail: string | null
}

export interface KvmStateSnapshot {
	supported: boolean
	platform: string
	permissions: KvmPermissionStatus
	localScreen: KvmScreen
	remotes: KvmScreen[]
	preferences: KvmPreferences
	trustedControllers: KvmTrustedController[]
	pendingAuth: KvmPendingAuthRequest | null
	session: KvmActiveSessionStatus
	runtimeError: string | null
}
