/**
 * Where a desktop receive writes its files.
 *
 * Three places can hold a folder, and they are not equal:
 *
 * 1. A folder picked on the receive page for this session. It wins, because the
 *    user chose it for the transfer in front of them.
 * 2. The default save folder from settings, which persists across launches.
 * 3. The system Downloads folder, when neither is set.
 *
 * Android and the web pick their folder by other means and keep their own
 * behaviour; this resolves desktop only. Displaying a path is a separate
 * concern, handled by `formatReceiveSavePath`.
 */

/** Where a folder came from, so the page can tell which one is in use. */
export type SavePathSource = 'picked' | 'default' | 'downloads' | 'none'

export type SavePathResolution = {
	/** Absolute folder, or an empty string when nothing could be resolved. */
	path: string
	source: SavePathSource
	/** True when the result is the Downloads folder. */
	isDownloads: boolean
}

const clean = (value: string | null | undefined): string => (value ?? '').trim()

/**
 * The folder for one receive.
 *
 * @param picked       Folder picked on the receive page this session
 * @param defaultPath  Default save folder from settings
 * @param downloads    The system Downloads folder, if it could be resolved
 */
export function resolveSavePath(
	picked: string | null | undefined,
	defaultPath: string | null | undefined,
	downloads: string | null | undefined
): SavePathResolution {
	const pickedPath = clean(picked)
	if (pickedPath) {
		return { path: pickedPath, source: 'picked', isDownloads: false }
	}

	const defaultFolder = clean(defaultPath)
	if (defaultFolder) {
		return { path: defaultFolder, source: 'default', isDownloads: false }
	}

	const downloadsPath = clean(downloads)
	if (downloadsPath) {
		return { path: downloadsPath, source: 'downloads', isDownloads: true }
	}

	return { path: '', source: 'none', isDownloads: false }
}

/**
 * What the receive page should show after the default folder changes in
 * settings while the page is open.
 *
 * The page follows the new default, unless the user picked a folder on the
 * page itself: that choice was made for the transfer in front of them and is
 * not overridden from somewhere they cannot see.
 */
export function savePathAfterDefaultChange(
	current: SavePathResolution,
	newDefaultPath: string | null | undefined,
	downloads: string | null | undefined
): SavePathResolution {
	if (current.source === 'picked') return current
	return resolveSavePath(null, newDefaultPath, downloads)
}
