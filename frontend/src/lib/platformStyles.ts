import { IS_LINUX, IS_MACOS, IS_TAURI, IS_WEB, IS_WINDOWS } from './platform'

/** Max width for the framed web app shell (Tauri default window is 1024). */
export const WEB_APP_MAX_WIDTH = 1024
export const WEB_APP_MAX_HEIGHT = 660
export const WEB_APP_PORTAL_ID = 'web-app-portal'

export function getWebAppOverlayContainer(): HTMLElement | undefined {
	if (!IS_WEB) {
		return undefined
	}
	return document.getElementById(WEB_APP_PORTAL_ID) ?? undefined
}

export function getPlatformAlpha(): number {
	if (!IS_TAURI) return 1

	if (IS_MACOS) return 0.4

	if (IS_WINDOWS || IS_LINUX) return 1

	return 1
}

export const FLOATING_BALL_PATH = '/float'
export const FLOATING_PANEL_PATH = '/float-panel'
export const KVM_EDGE_GLOW_PATH = '/kvm-edge-glow'

/** True for desktop overlay / floating windows routed outside RootLayout. */
export function isFloatingWindowPathname(pathname: string): boolean {
	const base = (import.meta.env.BASE_URL || '/').replace(/\/$/, '')
	const relative =
		base && pathname.startsWith(base) ? pathname.slice(base.length) : pathname
	const normalized = relative.replace(/\/+$/, '') || '/'
	return (
		normalized === FLOATING_BALL_PATH ||
		normalized === FLOATING_PANEL_PATH ||
		normalized === KVM_EDGE_GLOW_PATH
	)
}

export function initializePlatformStyles(): void {
	const root = document.documentElement

	// Must run before React mounts so the transparent window never flashes an
	// opaque background on its first frame.
	if (IS_TAURI && isFloatingWindowPathname(window.location.pathname)) {
		root.classList.add('floating-window-shell')
		document.body.classList.add('floating-window-shell')
		root.style.setProperty('--body-bg', 'transparent')
		return
	}

	if (IS_WEB) {
		document.body.classList.add('web-app-shell')
		root.style.setProperty('--web-app-max-width', `${WEB_APP_MAX_WIDTH}px`)
		root.style.setProperty('--web-app-max-height', `${WEB_APP_MAX_HEIGHT}px`)
	}

	if (IS_TAURI && (IS_MACOS || IS_WINDOWS)) {
		root.classList.add('desktop-glass-shell')
		document.body.classList.add('desktop-glass-shell')
		root.style.setProperty('--body-bg', 'transparent')
	}
}
