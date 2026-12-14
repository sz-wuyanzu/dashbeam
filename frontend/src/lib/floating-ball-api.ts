import { emitTo, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { useEffect, useState } from 'react'
import {
	emptySnapshot,
	floatingConfigWriter,
	type FloatConfig,
	type FloatingAction,
	type Snapshot,
} from './floating-ball'
import { invoke } from './platform-api'
import { copyTextToClipboard } from './utils'

import { useAppSettingStore } from '@/store/app-setting'

export interface Placement extends FloatConfig {
	dockSide: 'none' | 'left' | 'right'
	expandDirection: 'left' | 'right'
	capsuleExpanded: boolean
	mainFocused: boolean
	panelMode: 'drop' | 'panel'
	panelVisible: boolean
}
const initialPlacement: Placement = {
	enabled: false,
	mode: 'orb',
	privacy: true,
	dockSide: 'none',
	expandDirection: 'left',
	capsuleExpanded: false,
	mainFocused: true,
	panelMode: 'panel',
	panelVisible: false,
}
export const updateFloatingConfig = floatingConfigWriter(
	() => {
		const s = useAppSettingStore.getState()
		return {
			enabled: s.floatingBallEnabled,
			mode: s.floatingBallMode,
			privacy: s.floatingBallPrivacy,
		}
	},
	async (config) => {
		const actual = await invoke<Placement>('set_floating_ball_config', {
			config,
		})
		useAppSettingStore.setState({
			floatingBallEnabled: actual.enabled,
			floatingBallMode: actual.mode,
			floatingBallPrivacy: actual.privacy,
		})
	}
)
export async function copyFloatingText(text: string) {
	if (!(await invoke<boolean>('floating_ball_copy_text', { text })))
		await copyTextToClipboard(text)
}
export function sendAction(action: FloatingAction) {
	return emitTo('main', 'floating-ball-action', action)
}

/** Install listeners before asking for a snapshot. Retry only during startup:
 * the native host can create all three webviews in any order. */
export function useFloatingWindow() {
	const [snapshot, setSnapshot] = useState(emptySnapshot)
	const [placement, setPlacement] = useState(initialPlacement)
	useEffect(() => {
		let disposed = false
		let handshake: number | undefined
		const stops: UnlistenFn[] = []
		const attach = async <T>(name: string, handler: (payload: T) => void) => {
			const stop = await listen<T>(
				name,
				({ payload }) => {
					if (!disposed) handler(payload)
				},
				{ target: getCurrentWebview().label }
			)
			if (disposed) stop()
			else stops.push(stop)
		}
		const request = () =>
			void emitTo(
				'main',
				'floating-ball-request-sync',
				getCurrentWebview().label
			).catch(console.warn)
		const setup = async () => {
			await Promise.all([
				attach('floating-host-ready', request),
				attach<Snapshot>('floating-ball-sync', (state) => {
					window.clearInterval(handshake)
					setSnapshot(state)
				}),
				attach<Placement>('floating-ball-state', setPlacement),
				attach<boolean>('main-window-focus', (mainFocused) =>
					setPlacement((prev) => ({ ...prev, mainFocused }))
				),
				attach<Placement['panelMode']>('floating-panel-mode', (panelMode) =>
					setPlacement((prev) => ({ ...prev, panelMode }))
				),
				attach<boolean>('floating-panel-visibility', (panelVisible) =>
					setPlacement((prev) => ({ ...prev, panelVisible }))
				),
			])
			if (disposed) return
			handshake = window.setInterval(request, 1000)
			request()
			const state = await invoke<Placement>('get_floating_ball_state')
			if (!disposed) setPlacement(state)
		}
		void setup().catch(console.warn)
		return () => {
			disposed = true
			window.clearInterval(handshake)
			for (const stop of stops) stop()
		}
	}, [])
	return {
		snapshot,
		placement,
		panelMode: placement.panelMode,
		panelVisible: placement.panelVisible,
	}
}
