import { useEffect } from 'react'
import { IS_DESKTOP } from '../lib/platform'
import { useThemeStore } from '../store'
import {
	APP_THEMES,
	isNamedTheme,
	resolveColorMode,
	type AppTheme,
} from '../types/app'

type Props = {
	children: React.ReactNode
}

const APP_THEME_CHANGED_EVENT = 'app-theme-changed'
const THEME_STORAGE_KEY = 'active-theme'

function isValidAppTheme(value: unknown): value is AppTheme {
	return (
		typeof value === 'string' &&
		(APP_THEMES as readonly string[]).includes(value)
	)
}

function prefersDarkScheme() {
	return window.matchMedia('(prefers-color-scheme: dark)').matches
}

function applyTheme(theme: AppTheme, setIsDark: (isDark: boolean) => void) {
	const resolved = resolveColorMode(theme, prefersDarkScheme())
	const root = document.documentElement

	root.classList.toggle('dark', resolved === 'dark')
	root.classList.toggle('light', resolved === 'light')

	if (isNamedTheme(theme)) {
		root.dataset.theme = theme
	} else {
		delete root.dataset.theme
	}

	setIsDark(resolved === 'dark')
	return resolved
}

export function AppThemeProvider({ children }: Props) {
	const theme = useThemeStore((state) => state.activeTheme)
	const setIsDark = useThemeStore((state) => state.setIsDark)

	useEffect(() => {
		const resolved = applyTheme(theme, setIsDark)

		if (IS_DESKTOP) {
			void (async () => {
				try {
					const { getCurrentWindow } = await import('@tauri-apps/api/window')
					const win = getCurrentWindow()
					if (win.label === 'main') {
						await win.setTheme(theme === 'auto' ? null : resolved)
						const { emit } = await import('@tauri-apps/api/event')
						await emit(APP_THEME_CHANGED_EVENT, { theme })
					}
				} catch {
					// Ignore in environments without window theme permission or API.
				}
			})()
		}

		if (theme === 'auto') {
			const mq = window.matchMedia('(prefers-color-scheme: dark)')
			const handler = () => applyTheme('auto', setIsDark)
			mq.addEventListener('change', handler)
			return () => mq.removeEventListener('change', handler)
		}
	}, [theme, setIsDark])

	// Keep floating windows and secondary webviews synchronized across all 19 themes.
	useEffect(() => {
		const handleStorage = (event: StorageEvent) => {
			if (event.key !== THEME_STORAGE_KEY) return
			void useThemeStore.persist.rehydrate()
		}
		window.addEventListener('storage', handleStorage)

		let disposed = false
		let unlisten: (() => void) | undefined

		if (IS_DESKTOP) {
			void (async () => {
				try {
					const { getCurrentWindow } = await import('@tauri-apps/api/window')
					if (getCurrentWindow().label === 'main') return
					const { listen } = await import('@tauri-apps/api/event')
					const off = await listen<{ theme?: unknown }>(
						APP_THEME_CHANGED_EVENT,
						(event) => {
							const next = event.payload?.theme
							if (
								isValidAppTheme(next) &&
								useThemeStore.getState().activeTheme !== next
							) {
								useThemeStore.getState().setTheme(next)
							}
						}
					)
					if (disposed) {
						off()
					} else {
						unlisten = off
					}
				} catch {
					// Ignore if event listener is unavailable.
				}
			})()
		}

		return () => {
			disposed = true
			window.removeEventListener('storage', handleStorage)
			unlisten?.()
		}
	}, [])

	return <>{children}</>
}
