import {
	ArrowDown,
	ArrowLeft,
	ArrowRight,
	ArrowUp,
	BellOff,
	Sparkles,
	Undo2,
	Unplug,
} from 'lucide-react'
import { AnimatePresence, motion } from 'motion/react'
import { useState } from 'react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '@/components/ui/frame'
import { Switch } from '@/components/ui/switch'
import { useTranslation } from '@/i18n'
import type { KvmEdge, KvmEdgeFeedbackMode, KvmRole } from '@/lib/kvm-types'
import { cn } from '@/lib/utils'

export type KvmBallPreviewState = 'idle' | 'controlling' | 'controlled'

interface KvmFeedbackPreviewProps {
	kvmRole: KvmRole
	ballState: KvmBallPreviewState
	activePeerName: string | null
	activeLatencyMs: number | null
	edgeFeedbackMode: KvmEdgeFeedbackMode
	syncFloatingBall: boolean
	onEdgeFeedbackModeChange: (mode: KvmEdgeFeedbackMode) => void
	onSyncFloatingBallChange: (sync: boolean) => void
	onTriggerEdgeGlow: (edge: KvmEdge) => void
	onReleaseControl: () => void
	onSimulateBallState?: (state: KvmBallPreviewState) => void
}

export function KvmFeedbackPreview({
	kvmRole,
	ballState,
	activePeerName,
	activeLatencyMs,
	edgeFeedbackMode,
	syncFloatingBall,
	onEdgeFeedbackModeChange,
	onSyncFloatingBallChange,
	onTriggerEdgeGlow,
	onReleaseControl,
	onSimulateBallState,
}: KvmFeedbackPreviewProps) {
	const { t } = useTranslation()
	const [ballHovered, setBallHovered] = useState(false)
	const isSilent = edgeFeedbackMode === 'silent'
	const effectiveBallState: KvmBallPreviewState = syncFloatingBall
		? ballState
		: 'idle'
	const isExpanded = effectiveBallState !== 'idle' && ballHovered

	const peerDisplay =
		activePeerName ??
		(kvmRole === 'controller' ? 'Studio Win Desktop' : 'MacBook Pro 14"')

	return (
		<Frame>
			<FrameHeader>
				<div className="flex flex-wrap items-center justify-between gap-2">
					<div>
						<FrameTitle>{t('settings.kvm.feedback.title')}</FrameTitle>
						<FrameDescription>
							{t('settings.kvm.feedback.description')}
						</FrameDescription>
					</div>
					<Badge size="sm" variant={isSilent ? 'secondary' : 'info'}>
						{isSilent ? (
							<BellOff className="size-3" />
						) : (
							<Sparkles className="size-3" />
						)}
						{isSilent
							? t('settings.kvm.feedback.modeSilent')
							: t('settings.kvm.feedback.modeGlow')}
					</Badge>
				</div>
			</FrameHeader>

			<FramePanel className="space-y-5">
				{/* Live Floating Ball & Tray Capsule Stage */}
				<div className="relative overflow-hidden rounded-xl border border-border/80 bg-gradient-to-br from-slate-950 via-[#0e172a] to-slate-900 p-4 text-slate-100">
					{/* Subtle ambient grid */}
					<div
						aria-hidden="true"
						className="pointer-events-none absolute inset-0 opacity-25"
						style={{
							backgroundImage:
								'radial-gradient(circle at 1px 1px, rgba(148, 163, 184, 0.35) 1px, transparent 0)',
							backgroundSize: '18px 18px',
						}}
					/>

					<div className="relative flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
						<div className="space-y-1">
							<div className="flex items-center gap-2">
								<span className="font-medium text-slate-200 text-xs">
									{t('settings.kvm.feedback.ballPreviewTitle')}
								</span>
								{!syncFloatingBall && (
									<span className="rounded bg-white/10 px-1.5 py-0.5 text-[10px] text-slate-300">
										{t('settings.kvm.feedback.ballSyncPaused')}
									</span>
								)}
							</div>
							<p className="text-[11px] text-slate-400">
								{t('settings.kvm.feedback.ballPreviewHint')}
							</p>
						</div>

						{onSimulateBallState && (
							<div className="inline-flex items-center rounded-lg border border-white/10 bg-white/5 p-0.5 text-[11px]">
								{(
									[
										['idle', t('settings.kvm.feedback.stateIdle')],
										[
											'controlling',
											t('settings.kvm.feedback.stateControlling'),
										],
										['controlled', t('settings.kvm.feedback.stateControlled')],
									] as const
								).map(([state, label]) => (
									<button
										className={cn(
											'rounded-md px-2 py-1 font-medium transition-colors',
											ballState === state
												? 'bg-sky-400/20 text-sky-200'
												: 'text-slate-400 hover:text-slate-200'
										)}
										key={state}
										onClick={() => onSimulateBallState(state)}
										type="button"
									>
										{label}
									</button>
								))}
							</div>
						)}
					</div>

					{/* Authentic DashBeam Floating Ball Capsule Preview */}
					<div className="relative mt-4 flex min-h-16 items-center justify-center rounded-lg border border-white/8 bg-black/25 px-4 py-3">
						<motion.div
							className={cn(
								'flex items-center overflow-hidden rounded-[28px] border bg-[#131e31]/96 shadow-[inset_0_1px_rgba(255,255,255,0.12),0_8px_24px_rgba(4,9,20,0.45)] transition-colors',
								effectiveBallState === 'controlling'
									? 'border-sky-400/45'
									: effectiveBallState === 'controlled'
										? 'border-emerald-400/45'
										: 'border-slate-400/25'
							)}
							layout
							onPointerEnter={() => setBallHovered(true)}
							onPointerLeave={() => setBallHovered(false)}
							transition={{ type: 'spring', stiffness: 420, damping: 32 }}
						>
							{/* 52px Floating Ball Orb */}
							<div className="relative grid size-[52px] shrink-0 place-items-center">
								{effectiveBallState !== 'idle' && (
									<motion.svg
										animate={{ opacity: [0.45, 0.95, 0.45] }}
										aria-hidden="true"
										className="absolute inset-0 m-auto size-[90%] -rotate-90"
										transition={{
											duration: 2.2,
											repeat: Number.POSITIVE_INFINITY,
											ease: 'easeInOut',
										}}
										viewBox="0 0 46 46"
									>
										<title>Floating ball active ring</title>
										<circle
											cx="23"
											cy="23"
											fill="none"
											r="20.5"
											stroke={
												effectiveBallState === 'controlling'
													? '#71d4ff'
													: '#34d399'
											}
											strokeLinecap="round"
											strokeWidth="2.4"
										/>
									</motion.svg>
								)}
								<div className="grid size-8 place-items-center rounded-[11px] bg-gradient-to-br from-[#2389bc] to-[#5158ba] text-white shadow-sm">
									<svg
										aria-hidden="true"
										className="size-4"
										fill="none"
										stroke="currentColor"
										strokeLinecap="round"
										strokeLinejoin="round"
										strokeWidth="2"
										viewBox="0 0 24 24"
									>
										<title>DashBeam mark</title>
										<path d="M4 12h16" />
										<path d="m14 6 6 6-6 6" />
									</svg>
								</div>
							</div>

							{/* Expandable Status Capsule */}
							<AnimatePresence initial={false} mode="popLayout">
								{isExpanded && (
									<motion.div
										animate={{ opacity: 1, width: 'auto' }}
										className="flex items-center gap-2.5 pr-3"
										exit={{ opacity: 0, width: 0 }}
										initial={{ opacity: 0, width: 0 }}
										transition={{ duration: 0.22, ease: 'easeOut' }}
									>
										<div className="min-w-0 max-w-52">
											<div className="truncate font-semibold text-slate-100 text-xs">
												{effectiveBallState === 'controlling'
													? t('settings.kvm.feedback.capsuleControlling', {
															device: peerDisplay,
														})
													: t('settings.kvm.feedback.capsuleControlled', {
															device: peerDisplay,
														})}
											</div>
											<div className="truncate text-[11px] text-slate-300/80">
												{activeLatencyMs != null
													? t('settings.kvm.feedback.capsuleMetaWithLatency', {
															ms: Math.round(activeLatencyMs * 10) / 10,
														})
													: t('settings.kvm.feedback.capsuleMetaEscape')}
											</div>
										</div>

										<button
											className={cn(
												'inline-flex shrink-0 items-center gap-1 rounded-lg border px-2 py-1 font-medium text-[11px] transition-colors',
												effectiveBallState === 'controlled'
													? 'border-rose-400/35 bg-rose-500/20 text-rose-100 hover:bg-rose-500/30'
													: 'border-sky-300/30 bg-sky-400/15 text-sky-100 hover:bg-sky-400/25'
											)}
											onClick={onReleaseControl}
											type="button"
										>
											{effectiveBallState === 'controlled' ? (
												<>
													<Unplug className="size-3" />
													{t('settings.kvm.feedback.capsuleDisconnect')}
												</>
											) : (
												<>
													<Undo2 className="size-3" />
													{t('settings.kvm.feedback.capsuleReturn')}
												</>
											)}
										</button>
									</motion.div>
								)}
							</AnimatePresence>
						</motion.div>
					</div>
				</div>

				{/* Edge Glow Ripple Interactive Tester + Settings */}
				<div className="grid gap-4 sm:grid-cols-2">
					<div className="flex items-center justify-between gap-3 rounded-xl border bg-muted/25 px-3.5 py-3">
						<div className="space-y-0.5">
							<div className="font-medium text-sm">
								{t('settings.kvm.feedback.edgeGlowLabel')}
							</div>
							<div className="text-muted-foreground text-xs">
								{t('settings.kvm.feedback.edgeGlowDescription')}
							</div>
						</div>
						<Switch
							checked={!isSilent}
							onCheckedChange={(checked) =>
								onEdgeFeedbackModeChange(checked ? 'glow' : 'silent')
							}
						/>
					</div>

					<div className="flex items-center justify-between gap-3 rounded-xl border bg-muted/25 px-3.5 py-3">
						<div className="space-y-0.5">
							<div className="font-medium text-sm">
								{t('settings.kvm.feedback.syncBallLabel')}
							</div>
							<div className="text-muted-foreground text-xs">
								{t('settings.kvm.feedback.syncBallDescription')}
							</div>
						</div>
						<Switch
							checked={syncFloatingBall}
							onCheckedChange={onSyncFloatingBallChange}
						/>
					</div>
				</div>

				{/* 4-direction 300ms edge glow ripple preview buttons */}
				<div className="flex flex-wrap items-center justify-between gap-2 border-t pt-3">
					<span className="text-muted-foreground text-xs">
						{isSilent
							? t('settings.kvm.feedback.silentPreviewHint')
							: t('settings.kvm.feedback.triggerHint')}
					</span>
					<div className="flex flex-wrap items-center gap-1.5">
						{(
							[
								['left', ArrowLeft, t('settings.kvm.edges.left')],
								['right', ArrowRight, t('settings.kvm.edges.right')],
								['top', ArrowUp, t('settings.kvm.edges.top')],
								['bottom', ArrowDown, t('settings.kvm.edges.bottom')],
							] as const
						).map(([edge, Icon, label]) => (
							<Button
								disabled={isSilent}
								key={edge}
								onClick={() => onTriggerEdgeGlow(edge)}
								size="xs"
								variant="outline"
							>
								<Icon className="size-3" />
								{label}
							</Button>
						))}
					</div>
				</div>
			</FramePanel>
		</Frame>
	)
}
