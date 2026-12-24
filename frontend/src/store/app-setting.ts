import { useEffect, useState } from 'react'
import { create } from 'zustand'
import { createJSONStorage, persist } from 'zustand/middleware'
import {
	type ChatConversationKind,
	normalizeMutedChatConversations,
	toggleMutedChatConversation,
} from '../lib/chat'
import {
	MEDIA_STORE_DEFAULT_VERSION,
	migrateDownloadFolder,
} from '../lib/download-folder-migration'
import { normalizeOtpAutoClearSeconds } from '../lib/otp'
import { IS_DESKTOP } from '../lib/platform'
import { isFloatingWindowPathname } from '../lib/platformStyles'
import {
	defaultAppSettings,
	localSettingLazyStoreStorage,
} from '../lib/setting-store'
import {
	DEFAULT_WORKBENCH_NAV_ORDER,
	normalizeWorkbenchNavOrder,
} from '../lib/workbench-nav'

export type AppSettingsState = {
	minimizeToTray: boolean
	startOnBoot: boolean
	enableNotifications: boolean
	darkMode: boolean
	autoUpdate: boolean
	showProgressOnIcon: boolean
	downloadsPath: string
	downloadsUri: string
	/**
	 * Folder receives are written to on desktop when the receive page has no
	 * folder of its own. Empty means the system Downloads folder.
	 *
	 * Separate from `downloadsPath`, which on Android is the display form of the
	 * SAF folder the user picked and is cleared on every other platform.
	 */
	defaultSavePath: string
	windowsContextMenu: boolean
	relayMode: 'default' | 'custom' | 'disabled'
	relayUrls: string[]
	relayAuthToken: string
	relayFallback: 'strict' | 'public'
	discoveryMode: 'default' | 'custom'
	pkarrRelayUrl: string
	dnsOrigin: string
	proxyMode: 'system' | 'direct' | 'custom'
	proxyUrl: string
	showBroadcastToggle: boolean
	/**
	 * Whether the footer shows the relay status button. Off by default — the
	 * relay endpoint is plumbing most users never need to see.
	 */
	showRelayStatus: boolean
	/**
	 * Nearby/LAN discoverability, mirroring the engine's `Discoverability`.
	 * `init_node_service` reads this store's file before the node starts, so an
	 * `Off` choice never registers mDNS even briefly; `DeviceNodeSync` re-applies
	 * it once the node is ready, as a safety net.
	 */
	discoverability: 'everyone' | 'paired-only' | 'off'
	/**
	 * One-shot: the first-run "enable autostart" step has run. Records that we
	 * tried, not that it succeeded — neither a user who turned it back off nor a
	 * platform that refused should be asked again.
	 */
	autostartInitialized: boolean
	/**
	 * Whether finished transfers are written to the history page. Read Rust-side
	 * at recorder construction, so turning it off stops new rows immediately.
	 * Existing rows are left alone — disabling is not clearing.
	 */
	enableTransferHistory: boolean
	/**
	 * Whether extracted OTP codes also trigger an OS desktop notification with
	 * plaintext code when the window is in the background.
	 */
	otpShowSystemNotification: boolean
	/**
	 * Seconds after copying an OTP before attempting to clear it from the
	 * clipboard (0 disables auto-clear).
	 */
	otpAutoClearClipboardSeconds: number
	/** Desktop floating ball (air-drop orb + dynamic status capsule). */
	floatingBallEnabled: boolean
	floatingBallMode: FloatingBallMode
	/**
	 * Hides the floating windows from screenshots / screen sharing and masks
	 * OTP codes in the capsule until hover.
	 */
	floatingBallPrivacy: boolean
	/** Custom order of reorderable top-level entries in the desktop left rail. */
	workbenchNavOrder: string[]
	/**
	 * Canonical keys (`direct:<peer>` / `group:<id>`) for chat conversations
	 * and groups with Do Not Disturb enabled.
	 */
	mutedChatConversations: string[]
}

export type FloatingBallMode = 'orb' | 'strip'

export type AppSettingsActions = {
	setMinimizeToTray: (value: boolean) => void
	setStartOnBoot: (value: boolean) => void
	setEnableNotifications: (value: boolean) => void
	setDarkMode: (value: boolean) => void
	setAutoUpdate: (value: boolean) => void
	toggleShowProgressOnIcon?: (value: boolean) => void
	setDownloadsPath: (value: string) => void
	setDownloadsUri: (value: string) => void
	setDefaultSavePath: (value: string) => void
	setWindowsContextMenu: (value: boolean) => void
	setRelayMode: (value: 'default' | 'custom' | 'disabled') => void
	setRelayUrls: (value: string[]) => void
	setRelayAuthToken: (value: string) => void
	setRelayFallback: (value: 'strict' | 'public') => void
	setDiscoveryMode: (value: 'default' | 'custom') => void
	setPkarrRelayUrl: (value: string) => void
	setDnsOrigin: (value: string) => void
	setProxyMode: (value: 'system' | 'direct' | 'custom') => void
	setProxyUrl: (value: string) => void
	setShowBroadcastToggle: (value: boolean) => void
	setShowRelayStatus: (value: boolean) => void
	setDiscoverability: (value: 'everyone' | 'paired-only' | 'off') => void
	setAutostartInitialized: (value: boolean) => void
	setEnableTransferHistory: (value: boolean) => void
	setOtpShowSystemNotification: (value: boolean) => void
	setOtpAutoClearClipboardSeconds: (value: number) => void
	setFloatingBallEnabled: (value: boolean) => void
	setFloatingBallMode: (value: FloatingBallMode) => void
	setFloatingBallPrivacy: (value: boolean) => void
	setWorkbenchNavOrder: (order: string[]) => void
	resetWorkbenchNavOrder: () => void
	setChatConversationMuted: (
		kind: ChatConversationKind,
		id: string,
		muted: boolean
	) => void
	toggleChatConversationMuted: (kind: ChatConversationKind, id: string) => void
}

export type AppSettings = AppSettingsState & AppSettingsActions

const AppSettingsKey = 'app_settings'

/** Bumped whenever a persisted value needs correcting; see `migrateAppSettings`. */
const AppSettingsVersion = MEDIA_STORE_DEFAULT_VERSION

/**
 * v0 → v1: force `minimizeToTray` back to `true`. Nothing read this key until
 * the always-on-presence work landed, but `persist` has no `partialize`, so the
 * dead `false` default was written to disk the first time any setting changed.
 * Reading it as intent would turn "close hides to tray" into "close quits",
 * killing in-flight transfers on the first upgrade.
 *
 * v1 → v2: drop the stored Android download folder — see `migrateDownloadFolder`.
 *
 * Every other persisted value carries through untouched, and the new version is
 * written back during rehydration, so each step runs at most once per install.
 */
function migrateAppSettings(
	persistedState: unknown,
	version: number
): Partial<AppSettingsState> {
	// `persistedState` is whatever happened to be on disk — never assume a shape.
	const state =
		typeof persistedState === 'object' &&
		persistedState !== null &&
		!Array.isArray(persistedState)
			? (persistedState as Partial<AppSettingsState>)
			: {}

	const withDownloadFolder = migrateDownloadFolder(state, version)

	if (version < 1) {
		return { ...withDownloadFolder, minimizeToTray: true }
	}
	return withDownloadFolder
}

const shouldSkipAppSettingHydration =
	typeof window !== 'undefined' &&
	IS_DESKTOP &&
	isFloatingWindowPathname(window.location.pathname)

let appSettingsHydrationSettled = shouldSkipAppSettingHydration
const hydrationSettledListeners = new Set<() => void>()

function markAppSettingsHydrationSettled(): void {
	if (appSettingsHydrationSettled) return
	appSettingsHydrationSettled = true
	for (const listener of hydrationSettledListeners) {
		listener()
	}
	hydrationSettledListeners.clear()
}

export const useAppSettingStore = create<AppSettings>()(
	persist(
		(set) => ({
			...defaultAppSettings,
			setMinimizeToTray: (value: boolean) => set({ minimizeToTray: value }),
			setStartOnBoot: (value: boolean) => set({ startOnBoot: value }),
			setEnableNotifications: (value: boolean) =>
				set({ enableNotifications: value }),
			setDarkMode: (value: boolean) => set({ darkMode: value }),
			setAutoUpdate: (value: boolean) => set({ autoUpdate: value }),
			toggleShowProgressOnIcon: (value: boolean) =>
				set({ showProgressOnIcon: value }),
			setDownloadsPath: (value: string) => set({ downloadsPath: value }),
			setDownloadsUri: (value: string) => set({ downloadsUri: value }),
			setDefaultSavePath: (value: string) => set({ defaultSavePath: value }),
			setWindowsContextMenu: (value: boolean) =>
				set({ windowsContextMenu: value }),
			setRelayMode: (value: 'default' | 'custom' | 'disabled') =>
				set({ relayMode: value }),
			setRelayUrls: (value: string[]) => set({ relayUrls: value }),
			setRelayAuthToken: (value: string) => set({ relayAuthToken: value }),
			setRelayFallback: (value: 'strict' | 'public') =>
				set({ relayFallback: value }),
			setDiscoveryMode: (value: 'default' | 'custom') =>
				set({ discoveryMode: value }),
			setPkarrRelayUrl: (value: string) => set({ pkarrRelayUrl: value }),
			setDnsOrigin: (value: string) => set({ dnsOrigin: value }),
			setProxyMode: (value: 'system' | 'direct' | 'custom') =>
				set({ proxyMode: value }),
			setProxyUrl: (value: string) => set({ proxyUrl: value }),
			setShowBroadcastToggle: (value: boolean) =>
				set({ showBroadcastToggle: value }),
			setShowRelayStatus: (value: boolean) => set({ showRelayStatus: value }),
			setDiscoverability: (value: 'everyone' | 'paired-only' | 'off') =>
				set({ discoverability: value }),
			setAutostartInitialized: (value: boolean) =>
				set({ autostartInitialized: value }),
			setEnableTransferHistory: (value: boolean) =>
				set({ enableTransferHistory: value }),
			setOtpShowSystemNotification: (value: boolean) =>
				set({ otpShowSystemNotification: value }),
			setOtpAutoClearClipboardSeconds: (value: number) =>
				set({
					otpAutoClearClipboardSeconds: normalizeOtpAutoClearSeconds(value),
				}),
			setFloatingBallEnabled: (value: boolean) =>
				set({ floatingBallEnabled: value }),
			setFloatingBallMode: (value: FloatingBallMode) =>
				set({ floatingBallMode: value }),
			setFloatingBallPrivacy: (value: boolean) =>
				set({ floatingBallPrivacy: value }),
			setWorkbenchNavOrder: (order: string[]) =>
				set({ workbenchNavOrder: normalizeWorkbenchNavOrder(order) }),
			resetWorkbenchNavOrder: () =>
				set({ workbenchNavOrder: [...DEFAULT_WORKBENCH_NAV_ORDER] }),
			setChatConversationMuted: (
				kind: ChatConversationKind,
				id: string,
				muted: boolean
			) =>
				set((state) => ({
					mutedChatConversations: toggleMutedChatConversation(
						state.mutedChatConversations,
						kind,
						id,
						muted
					),
				})),
			toggleChatConversationMuted: (kind: ChatConversationKind, id: string) =>
				set((state) => ({
					mutedChatConversations: toggleMutedChatConversation(
						state.mutedChatConversations,
						kind,
						id
					),
				})),
		}),
		{
			name: AppSettingsKey,
			version: AppSettingsVersion,
			migrate: migrateAppSettings,
			storage: createJSONStorage(() => localSettingLazyStoreStorage),
			// Only the main webview reads or migrates application preferences.
			skipHydration: shouldSkipAppSettingHydration,
			merge: (persistedState, currentState) => {
				const persisted = (persistedState ?? {}) as Partial<AppSettings>
				return {
					...currentState,
					...persisted,
					workbenchNavOrder: normalizeWorkbenchNavOrder(
						persisted.workbenchNavOrder
					),
					mutedChatConversations: normalizeMutedChatConversations(
						persisted.mutedChatConversations
					),
					otpAutoClearClipboardSeconds: normalizeOtpAutoClearSeconds(
						persisted.otpAutoClearClipboardSeconds
					),
				}
			},
			// The Rust close handler seeds itself from `settings.json` during
			// `setup()`, before the webview rehydrates — push the hydrated value
			// across so a migration applies to this session, not just the next.
			onRehydrateStorage: () => (state, error) => {
				if (error) {
					console.warn('Failed to rehydrate app settings:', error)
				}
				markAppSettingsHydrationSettled()
				if (!state || !IS_DESKTOP) return
				void import('../lib/platform-api')
					.then(({ invoke }) =>
						invoke('set_background_on_close', {
							enabled: state.minimizeToTray,
						})
					)
					.catch((syncError) => {
						console.warn('Failed to sync minimizeToTray to backend:', syncError)
					})
				// The native host already seeded the floating window settings from this
				// same file. Replaying a cold-start snapshot here could undo a newer click.
			},
		}
	)
)

export function isAppSettingHydrated(): boolean {
	return appSettingsHydrationSettled || useAppSettingStore.persist.hasHydrated()
}

export function waitForAppSettingHydration(): Promise<void> {
	if (isAppSettingHydrated()) {
		return Promise.resolve()
	}
	return new Promise((resolve) => {
		const done = () => {
			unsubFinish()
			hydrationSettledListeners.delete(done)
			resolve()
		}
		const unsubFinish = useAppSettingStore.persist.onFinishHydration(done)
		hydrationSettledListeners.add(done)
		if (isAppSettingHydrated()) {
			done()
		}
	})
}

export function useAppSettingHydrated(): boolean {
	const [hydrated, setHydrated] = useState(isAppSettingHydrated)
	useEffect(() => {
		if (hydrated) return
		let cancelled = false
		void waitForAppSettingHydration().then(() => {
			if (!cancelled) setHydrated(true)
		})
		return () => {
			cancelled = true
		}
	}, [hydrated])
	return hydrated
}
