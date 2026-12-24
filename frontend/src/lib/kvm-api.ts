import type {
	KvmActiveSessionStatus,
	KvmEdge,
	KvmEdgeGlowEvent,
	KvmPendingAuthRequest,
	KvmPermissionSettingsKind,
	KvmPermissionStatus,
	KvmPreferences,
	KvmStateSnapshot,
} from '@/lib/kvm-types'
import { invoke, listen, type UnlistenFn } from '@/lib/platform-api'

export function kvmGetState(): Promise<KvmStateSnapshot> {
	return invoke<KvmStateSnapshot>('kvm_get_state')
}

export function kvmUpdatePreferences(
	preferences: KvmPreferences
): Promise<KvmStateSnapshot> {
	return invoke<KvmStateSnapshot>('kvm_update_preferences', { preferences })
}

export function kvmUpdateRemoteLayout(
	remoteId: string,
	edge: KvmEdge,
	offset: number,
	enabled?: boolean | null
): Promise<KvmStateSnapshot> {
	return invoke<KvmStateSnapshot>('kvm_update_remote_layout', {
		remoteId,
		edge,
		offset,
		enabled: enabled ?? null,
	})
}

export function kvmCheckPermissions(): Promise<KvmPermissionStatus> {
	return invoke<KvmPermissionStatus>('kvm_check_permissions')
}

export function kvmRequestPermissions(): Promise<KvmPermissionStatus> {
	return invoke<KvmPermissionStatus>('kvm_request_permissions')
}

export function kvmOpenPermissionSettings(
	kind: KvmPermissionSettingsKind
): Promise<void> {
	return invoke<void>('kvm_open_permission_settings', { kind })
}

export function kvmRespondAuth(
	peerId: string,
	allow: boolean,
	remember: boolean
): Promise<KvmStateSnapshot> {
	return invoke<KvmStateSnapshot>('kvm_respond_auth', {
		peerId,
		allow,
		remember,
	})
}

export function kvmRevokeTrustedController(
	peerId: string
): Promise<KvmStateSnapshot> {
	return invoke<KvmStateSnapshot>('kvm_revoke_trusted_controller', { peerId })
}

export function kvmSwitchToRemote(remoteId: string): Promise<void> {
	return invoke<void>('kvm_switch_to_remote', { remoteId })
}

export function kvmReleaseControl(): Promise<KvmStateSnapshot> {
	return invoke<KvmStateSnapshot>('kvm_release_control')
}

export function kvmSendTextInput(text: string): Promise<void> {
	return invoke<void>('kvm_send_text_input', { text })
}

export function kvmPreviewEdgeGlow(
	edge: KvmEdge,
	anchorPercent: number,
	targetName: string
): Promise<void> {
	return invoke<void>('kvm_preview_edge_glow', {
		edge,
		anchorPercent,
		targetName,
	})
}

export function onKvmStateChanged(
	cb: (snapshot: KvmStateSnapshot) => void
): Promise<UnlistenFn> {
	return listen<KvmStateSnapshot>('kvm-state-changed', (e) => cb(e.payload))
}

export function onKvmSessionChanged(
	cb: (session: KvmActiveSessionStatus) => void
): Promise<UnlistenFn> {
	return listen<KvmActiveSessionStatus>('kvm-session-changed', (e) =>
		cb(e.payload)
	)
}

export function onKvmAuthRequest(
	cb: (request: KvmPendingAuthRequest) => void
): Promise<UnlistenFn> {
	return listen<KvmPendingAuthRequest>('kvm-auth-request', (e) => cb(e.payload))
}

export function onKvmEdgeGlow(
	cb: (event: KvmEdgeGlowEvent) => void
): Promise<UnlistenFn> {
	return listen<KvmEdgeGlowEvent>('kvm-edge-glow', (e) => cb(e.payload))
}
