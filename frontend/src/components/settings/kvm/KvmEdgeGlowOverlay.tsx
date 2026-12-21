import { AnimatePresence, motion } from 'motion/react'
import { useEffect } from 'react'
import type { KvmEdgeGlowEvent } from '@/lib/kvm-types'

interface KvmEdgeGlowOverlayProps {
	event: KvmEdgeGlowEvent | null
	silent: boolean
	onComplete: (id: number) => void
}

/**
 * Renders a restrained, click-through ~320ms luminous soft edge ripple along
 * the viewport boundary at the exact crossing anchor point.
 */
export function KvmEdgeGlowOverlay({
	event,
	silent,
	onComplete,
}: KvmEdgeGlowOverlayProps) {
	useEffect(() => {
		if (!event) return
		const timer = window.setTimeout(() => {
			onComplete(event.id)
		}, 380)
		return () => window.clearTimeout(timer)
	}, [event, onComplete])

	if (silent) return null

	return (
		<div
			aria-hidden="true"
			className="pointer-events-none fixed inset-0 z-50 overflow-hidden"
		>
			<AnimatePresence>
				{event && <EdgeRipple key={event.id} event={event} />}
			</AnimatePresence>
		</div>
	)
}

function EdgeRipple({ event }: { event: KvmEdgeGlowEvent }) {
	const anchor = Math.min(88, Math.max(12, event.anchorPercent))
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
				className="absolute inset-y-0 w-24"
				exit={{ opacity: 0 }}
				initial={{ opacity: 0, scaleY: 0.5 }}
				style={{
					[isRight ? 'right' : 'left']: 0,
					transformOrigin: `${isRight ? 'right' : 'left'} ${anchor}%`,
				}}
				transition={{ duration: 0.34, ease: [0.22, 1, 0.36, 1] }}
			>
				{/* Soft radial bloom into the viewport */}
				<div
					className="absolute inset-0"
					style={{
						background: `radial-gradient(ellipse 100% 34% at ${isRight ? '100%' : '0%'} ${anchor}%, ${glowColor} 0%, rgba(56, 189, 248, 0.14) 45%, transparent 78%)`,
					}}
				/>
				{/* Crisp hairline luminous edge core */}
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
			className="absolute inset-x-0 h-24"
			exit={{ opacity: 0 }}
			initial={{ opacity: 0, scaleX: 0.5 }}
			style={{
				[isBottom ? 'bottom' : 'top']: 0,
				transformOrigin: `${anchor}% ${isBottom ? 'bottom' : 'top'}`,
			}}
			transition={{ duration: 0.34, ease: [0.22, 1, 0.36, 1] }}
		>
			<div
				className="absolute inset-0"
				style={{
					background: `radial-gradient(ellipse 34% 100% at ${anchor}% ${isBottom ? '100%' : '0%'}, ${glowColor} 0%, rgba(56, 189, 248, 0.14) 45%, transparent 78%)`,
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
