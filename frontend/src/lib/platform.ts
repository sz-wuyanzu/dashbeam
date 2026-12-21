// VITE_APP_PLATFORM is a build-time hint (tauri vs web).
// TAURI_PLATFORM is injected by Vite define from TAURI_ENV_PLATFORM (OS target when on Tauri).
// Runtime detection wins: a plain browser must never call Tauri APIs even if the wrong
// dev script or env file was used (e.g. opening the Tauri Vite port in Safari).
//
// `import.meta.env` is undefined under plain Node (lib unit tests). Vite replaces
// these identifiers at build time; optional chaining keeps the Node path safe.
const appPlatform = import.meta.env?.VITE_APP_PLATFORM ?? ''
const platform = import.meta.env?.TAURI_PLATFORM ?? ''

function isTauriRuntime(): boolean {
	if (typeof window === 'undefined') {
		return appPlatform === 'tauri'
	}

	const w = window as Window & {
		__TAURI_INTERNALS__?: unknown
		__TAURI__?: unknown
	}

	return w.__TAURI_INTERNALS__ != null || w.__TAURI__ != null
}

export const IS_TAURI = isTauriRuntime()
export const IS_WEB = !IS_TAURI
export const IS_ANDROID = IS_TAURI && platform.includes('android')
export const IS_IOS = IS_TAURI && platform.includes('ios')
export const IS_MOBILE = IS_ANDROID || IS_IOS
export const IS_MACOS = IS_TAURI && platform.includes('darwin')
export const IS_WINDOWS = IS_TAURI && platform.includes('windows')
export const IS_LINUX = IS_TAURI && platform.includes('linux')
export const IS_DESKTOP =
	IS_TAURI && !IS_MOBILE && (IS_MACOS || IS_WINDOWS || IS_LINUX)
/** Local hosts file management is supported on macOS and Windows desktop builds. */
export const IS_HOSTS_SUPPORTED = IS_MACOS || IS_WINDOWS
/** IMAP mailbox OTP watcher is supported on desktop and mobile builds. */
export const IS_MAIL_WATCHER_SUPPORTED = IS_DESKTOP || IS_MOBILE
/** Cross-screen KVM (keyboard/mouse sharing) is supported on macOS and Windows desktop builds. */
export const IS_KVM_SUPPORTED = IS_MACOS || IS_WINDOWS
/** Show KVM settings on supported desktop builds and in local dev browser previews. */
export const SHOW_KVM_SETTINGS =
	IS_KVM_SUPPORTED || (IS_WEB && Boolean(import.meta.env?.DEV))
/** Remote touchpad + keyboard KVM controller is supported on mobile builds. */
export const IS_KVM_TOUCHPAD_SUPPORTED = IS_MOBILE
/** Show mobile touchpad route on mobile and in local dev browser previews. */
export const SHOW_KVM_TOUCHPAD =
	IS_KVM_TOUCHPAD_SUPPORTED || (IS_WEB && Boolean(import.meta.env?.DEV))
/** Persistent pairing node (host/join/invite) — every native app, not web. */
export const IS_PAIRING_CAPABLE = IS_DESKTOP || IS_MOBILE
/**
 * Nearby (mDNS LAN discovery) and the discoverability setting. Not iOS: iOS
 * drops the raw multicast socket mDNS uses unless the app holds the
 * Apple-approved com.apple.developer.networking.multicast entitlement. The
 * engine forces discoverability off there too (`effective_discoverability`).
 */
export const IS_NEARBY_CAPABLE = IS_PAIRING_CAPABLE && !IS_IOS

export const IS_FLATPAK =
	IS_TAURI && import.meta.env?.VITE_IS_FLATPAK === 'true'

/**
 * Android APKs are sideloaded from GitHub releases, so those builds check for
 * a newer release and open the GitHub Release page in the browser. A Play Store
 * build can disable this at build time with `VITE_ANDROID_UPDATE_CHECK=false`.
 */
export const IS_ANDROID_UPDATE_CHECK_ENABLED =
	IS_ANDROID && import.meta.env?.VITE_ANDROID_UPDATE_CHECK !== 'false'

/**
 * iOS IPAs are sideloaded from GitHub releases, so iOS builds also check the
 * GitHub Releases API and open the release page to download newer builds.
 */
export const IS_IOS_UPDATE_CHECK_ENABLED =
	IS_IOS && import.meta.env?.VITE_IOS_UPDATE_CHECK !== 'false'

/**
 * Whether this build has an in-app update checker at all. Flatpak updates
 * through `flatpak update` and store builds can opt out via env flags. The
 * periodic check and every surface that displays it share this flag so they
 * cannot drift.
 *
 * Windows portable is excluded too, but only at runtime (`useIsWindowsPortable`).
 */
export const IS_UPDATER_AVAILABLE =
	(IS_DESKTOP && !IS_FLATPAK) ||
	IS_ANDROID_UPDATE_CHECK_ENABLED ||
	IS_IOS_UPDATE_CHECK_ENABLED
