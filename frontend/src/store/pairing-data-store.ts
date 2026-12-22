import { create } from 'zustand'
import { IS_PAIRING_CAPABLE } from '@/lib/platform'
import {
	getAllAvatars,
	getAvatarDataUrl,
	getDeviceInfo,
	getPairingTicket,
	listPairedDevices,
	type DeviceInfo,
	type PairedDevice,
} from '@/lib/pairing-api'
import { normalizeEndpointId } from '@/lib/avatar-utils'
import {
	isNodeStatusSettled,
	useNodeCapabilityStore,
} from '@/store/node-capability-store'

type PairingDataState = {
	devices: PairedDevice[]
	thisDevice: DeviceInfo | null
	/** Stable pairing code for this device (valid across restarts). */
	pairingCode: string | null
	/** Map of lowercased endpoint_id -> data URL for cached custom avatars. */
	avatars: Record<string, string>
	/** Map of lowercased endpoint_id -> avatar_hash currently loaded in `avatars`. */
	avatarHashes: Record<string, string | null>
	/** True after the first hydrate attempt when the node is ready (or pairing is unavailable). */
	hasHydrated: boolean
	setDevices: (
		devices: PairedDevice[] | ((prev: PairedDevice[]) => PairedDevice[])
	) => void
	setThisDevice: (device: DeviceInfo | null) => void
	setAvatarDataUrl: (
		endpointId: string,
		avatarHash: string | null,
		dataUrl: string | null
	) => void
	refreshAvatarFor: (
		endpointId: string,
		expectedHash?: string | null
	) => Promise<void>
	applyDeviceProfileUpdate: (info: DeviceInfo) => void
	applyPairedDeviceProfileUpdate: (device: PairedDevice) => void
	hydrate: () => Promise<void>
}

export const usePairingDataStore = create<PairingDataState>((set, get) => ({
	devices: [],
	thisDevice: null,
	pairingCode: null,
	avatars: {},
	avatarHashes: {},
	hasHydrated: !IS_PAIRING_CAPABLE,
	setDevices: (devices) =>
		set((state) => ({
			devices: typeof devices === 'function' ? devices(state.devices) : devices,
		})),
	setThisDevice: (thisDevice) => set({ thisDevice }),
	setAvatarDataUrl: (endpointId, avatarHash, dataUrl) => {
		const id = normalizeEndpointId(endpointId)
		if (!id) return
		set((state) => {
			const nextAvatars = { ...state.avatars }
			const nextHashes = { ...state.avatarHashes }
			if (dataUrl) {
				nextAvatars[id] = dataUrl
				nextHashes[id] = avatarHash ?? null
			} else {
				delete nextAvatars[id]
				nextHashes[id] = null
			}
			return { avatars: nextAvatars, avatarHashes: nextHashes }
		})
	},
	refreshAvatarFor: async (endpointId, expectedHash) => {
		if (!IS_PAIRING_CAPABLE) return
		const id = normalizeEndpointId(endpointId)
		if (!id) return
		try {
			const dataUrl = await getAvatarDataUrl(id)
			set((state) => {
				const nextAvatars = { ...state.avatars }
				const nextHashes = { ...state.avatarHashes }
				if (dataUrl) {
					nextAvatars[id] = dataUrl
					if (expectedHash !== undefined) {
						nextHashes[id] = expectedHash
					}
				} else {
					delete nextAvatars[id]
					nextHashes[id] = null
				}
				return { avatars: nextAvatars, avatarHashes: nextHashes }
			})
		} catch (error) {
			console.warn(`Failed to refresh avatar for ${id}:`, error)
		}
	},
	applyDeviceProfileUpdate: (info) => {
		const id = normalizeEndpointId(info.endpoint_id)
		const nextHash = info.avatar_hash ?? null
		const prevHash = get().avatarHashes[id] ?? null
		const hasCached = Boolean(get().avatars[id])

		set((state) => {
			if (!nextHash) {
				const nextAvatars = { ...state.avatars }
				const nextHashes = { ...state.avatarHashes }
				delete nextAvatars[id]
				nextHashes[id] = null
				return {
					thisDevice: info,
					avatars: nextAvatars,
					avatarHashes: nextHashes,
				}
			}
			return { thisDevice: info }
		})

		if (nextHash && (nextHash !== prevHash || !hasCached)) {
			void get().refreshAvatarFor(id, nextHash)
		}
	},
	applyPairedDeviceProfileUpdate: (device) => {
		const id = normalizeEndpointId(device.endpoint_id)
		const nextHash = device.avatar_hash ?? null
		const prevHash = get().avatarHashes[id] ?? null
		const hasCached = Boolean(get().avatars[id])

		set((state) => {
			const nextDevices = state.devices.map((entry) =>
				normalizeEndpointId(entry.endpoint_id) === id ? device : entry
			)
			if (!nextHash) {
				const nextAvatars = { ...state.avatars }
				const nextHashes = { ...state.avatarHashes }
				delete nextAvatars[id]
				nextHashes[id] = null
				return {
					devices: nextDevices,
					avatars: nextAvatars,
					avatarHashes: nextHashes,
				}
			}
			return { devices: nextDevices }
		})

		if (nextHash && (nextHash !== prevHash || !hasCached)) {
			void get().refreshAvatarFor(id, nextHash)
		}
	},
	hydrate: async () => {
		if (!IS_PAIRING_CAPABLE) {
			set({
				devices: [],
				thisDevice: null,
				pairingCode: null,
				avatars: {},
				avatarHashes: {},
				hasHydrated: true,
			})
			return
		}

		const { nodeStatus, hasResolved } = useNodeCapabilityStore.getState()
		if (!hasResolved) return
		if (nodeStatus.status === 'starting' || !isNodeStatusSettled(nodeStatus)) {
			// Node still booting — keep previous data and wait for ready.
			return
		}
		if (nodeStatus.status !== 'ready') {
			set({
				devices: [],
				thisDevice: null,
				pairingCode: null,
				avatars: {},
				avatarHashes: {},
				hasHydrated: true,
			})
			return
		}

		try {
			const [devices, thisDevice, pairingCode, rawAvatars] = await Promise.all([
				listPairedDevices(),
				getDeviceInfo(),
				getPairingTicket().catch((error) => {
					console.error('Failed to load pairing ticket:', error)
					return null
				}),
				getAllAvatars().catch((error) => {
					console.warn('Failed to load avatars:', error)
					return {} as Record<string, string>
				}),
			])

			const avatars: Record<string, string> = {}
			for (const [key, url] of Object.entries(rawAvatars)) {
				const id = normalizeEndpointId(key)
				if (id && url) {
					avatars[id] = url
				}
			}

			const avatarHashes: Record<string, string | null> = {}
			if (thisDevice) {
				const selfId = normalizeEndpointId(thisDevice.endpoint_id)
				avatarHashes[selfId] = thisDevice.avatar_hash ?? null
			}
			for (const device of devices) {
				const peerId = normalizeEndpointId(device.endpoint_id)
				avatarHashes[peerId] = device.avatar_hash ?? null
			}

			set({
				devices,
				thisDevice,
				pairingCode,
				avatars,
				avatarHashes,
				hasHydrated: true,
			})
		} catch (error) {
			console.error('Failed to hydrate pairing data:', error)
			// Still mark hydrated so the UI can settle rather than spinning forever.
			set({ hasHydrated: true })
		}
	},
}))

/** Kick off node status + pairing preload without needing a mounted consumer. */
export async function preloadPairingData() {
	if (!IS_PAIRING_CAPABLE) return
	await useNodeCapabilityStore.getState().refresh()
	await usePairingDataStore.getState().hydrate()
}

/** How long an invite-routing decision waits on cold start before proceeding
 * with whatever `devices` snapshot exists. */
const HYDRATION_WAIT_MAX_MS = 10_000

/**
 * Resolves once pairing data has hydrated (immediately if it already has).
 *
 * `devices` starts empty and nothing awaits `preloadPairingData`, so an invite
 * can arrive first. Callers that route on `devices` must await this, or a
 * paired sender gets misrouted to the Nearby fingerprint dialog.
 */
export function pairingDataHydrated(): Promise<void> {
	if (usePairingDataStore.getState().hasHydrated) return Promise.resolve()

	return new Promise((resolve) => {
		let settled = false
		const finish = () => {
			if (settled) return
			settled = true
			clearTimeout(timer)
			unsubscribe()
			resolve()
		}
		const unsubscribe = usePairingDataStore.subscribe((state) => {
			if (state.hasHydrated) finish()
		})
		const timer = setTimeout(finish, HYDRATION_WAIT_MAX_MS)
	})
}
