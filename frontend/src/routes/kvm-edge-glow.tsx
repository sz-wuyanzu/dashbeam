import { getCurrentWebview } from '@tauri-apps/api/webview'
import { AnimatePresence, motion } from 'motion/react'
import { useEffect, useRef, useState } from 'react'
import type { KvmEdgeGlowEvent } from '@/lib/kvm-types'
import { IS_TAURI } from '@/lib/platform'

const EDGE_GLOW_CLEAR_DELAY_MS = 420

/**
 * Transparent click-through overlay route mounted in the native `kvm-edge-glow`
 * strip window (`38px` logical thickness along the active screen edge).
 */
export function KvmEdgeGlowPage() {
	const [event, setEvent] = useState<KvmEdgeGlowEvent | null>(null)
	const lastIdRef = useRef<number | null>(null)
	const timerRef = useRef<number | null>(null)

	useEffect(() => {
		if (!IS_TAURI) return
		let disposed = false
		let unlisten: (() => void) | null = null

		const trigger = (payload: KvmEdgeGlowEvent) => {
			// Backend emits both globally on the app and directly to this window.
			if (lastIdRef.current === payload.id) return
			lastIdRef.current = payload.id
			setEvent(payload)

			if (timerRef.current !== null) {
				window.clearTimeout(timerRef.current)
			}
			timerRef.current = window.setTimeout(() => {
				timerRef.current = null
				if (!disposed) {
					setEvent((prev) => (prev?.id === payload.id ? null : prev))
				}
			}, EDGE_GLOW_CLEAR_DELAY_MS)
		}

		void getCurrentWebview()
			.listen<KvmEdgeGlowEvent>('kvm-edge-glow', ({ payload }) => {
				if (!disposed) trigger(payload)
			})
			.then((fn) => {
				if (disposed) fn()
				else unlisten = fn
			})
			.catch(console.warn)

		return () => {
			disposed = true
			if (timerRef.current !== null) {
				window.clearTimeout(timerRef.current)
				timerRef.current = null
			}
			unlisten?.()
		}
	}, [])

	return (
		<div
			aria-hidden="true"
			className="pointer-events-none fixed inset-0 overflow-hidden select-none bg-transparent"
		>
			<AnimatePresence>
				{event && <NativeEdgeRipple key={event.id} event={event} />}
			</AnimatePresence>
		</div>
	)
}

function NativeEdgeRipple({ event }: { event: KvmEdgeGlowEvent }) {
	const anchor = Math.min(92, Math.max(8, event.anchorPercent))
	const isReturn = event.direction === 'return-local'

	const glowColor = isReturn
		? 'rgba(52, 211, 153, 0.52)'
		: 'rgba(56, 189, 248, 0.58)'
	const coreColor = isReturn
		? 'rgba(167, 243, 208, 0.92)'
		: 'rgba(186, 230, 253, 0.95)'

	if (event.edge === 'right' || event.edge === 'left') {
		const isRight = event.edge === 'right'
		return (
			<motion.div
				animate={{ opacity: [0, 0.95, 0], scaleY: [0.62, 1.06, 1.18] }}
				className="absolute inset-0"
				exit={{ opacity: 0 }}
				initial={{ opacity: 0, scaleY: 0.5 }}
				style={{
					transformOrigin: `${isRight ? 'right' : 'left'} ${anchor}%`,
				}}
				transition={{ duration: 0.34, ease: [0.22, 1, 0.36, 1] }}
			>
				<div
					className="absolute inset-0"
					style={{
						background: `radial-gradient(ellipse 100% 24% at ${isRight ? '100%' : '0%'} ${anchor}%, ${glowColor} 0%, rgba(56, 189, 248, 0.14) 48%, transparent 82%)`,
					}}
				/>
				<div
					className="absolute w-[3px] rounded-full"
					style={{
						[isRight ? 'right' : 'left']: 0,
						top: `calc(${anchor}% - 110px)`,
						height: '220px',
						background: `linear-gradient(to bottom, transparent, ${coreColor} 50%, transparent)`,
						boxShadow: `0 0 18px 2px ${glowColor}`,
					}}
				/>
			</motion.div>
		)
	}

	const isBottom = event.edge === 'bottom'
	return (
		<motion.div
			animate={{ opacity: [0, 0.95, 0], scaleX: [0.62, 1.06, 1.18] }}
			className="absolute inset-0"
			exit={{ opacity: 0 }}
			initial={{ opacity: 0, scaleX: 0.5 }}
			style={{
				transformOrigin: `${anchor}% ${isBottom ? 'bottom' : 'top'}`,
			}}
			transition={{ duration: 0.34, ease: [0.22, 1, 0.36, 1] }}
		>
			<div
				className="absolute inset-0"
				style={{
					background: `radial-gradient(ellipse 24% 100% at ${anchor}% ${isBottom ? '100%' : '0%'}, ${glowColor} 0%, rgba(56, 189, 248, 0.14) 48%, transparent 82%)`,
				}}
			/>
			<div
				className="absolute h-[3px] rounded-full"
				style={{
					[isBottom ? 'bottom' : 'top']: 0,
					left: `calc(${anchor}% - 120px)`,
					width: '240px',
					background: `linear-gradient(to right, transparent, ${coreColor} 50%, transparent)`,
					boxShadow: `0 0 18px 2px ${glowColor}`,
				}}
			/>
		</motion.div>
	)
}
