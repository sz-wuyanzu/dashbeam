import { invoke } from '@tauri-apps/api/core'
import { LazyStore } from '@tauri-apps/plugin-store'
import type { StateStorage } from 'zustand/middleware'
import { defaultAppSettings, SETTING_FILE } from './setting-store'

export type DataDirMode =
	| 'install_data'
	| 'fallback_from_read_only_install'
	| 'system_standard'

export interface AppDataDirInfo {
	dataDir: string
	settingsPath: string
	logDir: string | null
	mode: DataDirMode
	isInstallDir: boolean
	fallbackReason: string | null
	migratedFrom: string | null
}

async function resolveSettingsStorePath(): Promise<string> {
	try {
		const info = await invoke<AppDataDirInfo>('get_app_data_dir_info')
		if (info?.settingsPath) {
			return info.settingsPath
		}
	} catch (error) {
		console.warn(
			'Failed to resolve unified app data dir; falling back to default settings path:',
			error
		)
	}
	return SETTING_FILE
}

export function createTauriSettingStorage(): StateStorage {
	let storePromise: Promise<LazyStore> | null = null

	const getStore = () => {
		if (!storePromise) {
			storePromise = resolveSettingsStorePath().then(
				(storePath) =>
					new LazyStore(storePath, {
						autoSave: true,
						defaults: defaultAppSettings,
					})
			)
		}
		return storePromise
	}

	return {
		getItem: async (name: string) => {
			const store = await getStore()
			const value = await store.get<string>(name)
			return value || null
		},
		setItem: async (name: string, value: string) => {
			const store = await getStore()
			await store.set(name, value)
			await store.save()
		},
		removeItem: async (name: string) => {
			const store = await getStore()
			await store.delete(name)
			await store.save()
		},
	}
}
