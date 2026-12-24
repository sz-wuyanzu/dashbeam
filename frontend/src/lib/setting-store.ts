import type { StateStorage } from 'zustand/middleware'
import type { AppSettingsState } from '../store/app-setting'
import { DEFAULT_OTP_AUTO_CLEAR_SECONDS } from './otp'
import { IS_WEB } from './platform'
import { DEFAULT_WORKBENCH_NAV_ORDER } from './workbench-nav'

export const SETTING_FILE = 'settings.json'

export const defaultAppSettings: AppSettingsState = {
	minimizeToTray: true,
	startOnBoot: false,
	enableNotifications: true,
	darkMode: false,
	autoUpdate: true,
	showProgressOnIcon: false,
	downloadsPath: '',
	downloadsUri: '',
	defaultSavePath: '',
	windowsContextMenu: true,
	relayMode: 'default',
	relayUrls: [''],
	relayAuthToken: '',
	relayFallback: 'strict',
	discoveryMode: 'default',
	pkarrRelayUrl: '',
	dnsOrigin: '',
	proxyMode: 'system',
	proxyUrl: '',
	showBroadcastToggle: false,
	showRelayStatus: false,
	discoverability: 'everyone',
	autostartInitialized: false,
	enableTransferHistory: true,
	otpShowSystemNotification: true,
	otpAutoClearClipboardSeconds: DEFAULT_OTP_AUTO_CLEAR_SECONDS,
	floatingBallEnabled: true,
	floatingBallMode: 'orb',
	floatingBallPrivacy: false,
	workbenchNavOrder: [...DEFAULT_WORKBENCH_NAV_ORDER],
	mutedChatConversations: [],
}

const webSettingStorage: StateStorage = {
	getItem: async (name: string) => localStorage.getItem(name),
	setItem: async (name: string, value: string) => {
		localStorage.setItem(name, value)
	},
	removeItem: async (name: string) => {
		localStorage.removeItem(name)
	},
}

let tauriSettingStorage: StateStorage | null = null

async function getTauriSettingStorage(): Promise<StateStorage> {
	if (!tauriSettingStorage) {
		const { createTauriSettingStorage } = await import('./setting-store-tauri')
		tauriSettingStorage = createTauriSettingStorage()
	}
	return tauriSettingStorage
}

export const localSettingLazyStoreStorage: StateStorage = IS_WEB
	? webSettingStorage
	: {
			getItem: async (name: string) =>
				(await getTauriSettingStorage()).getItem(name),
			setItem: async (name: string, value: string) =>
				(await getTauriSettingStorage()).setItem(name, value),
			removeItem: async (name: string) =>
				(await getTauriSettingStorage()).removeItem(name),
		}
