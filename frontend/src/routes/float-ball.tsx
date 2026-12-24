import { emitTo } from '@tauri-apps/api/event'
import { Check, MessageCircle, UploadCloud, Zap } from 'lucide-react'
import { type PointerEvent, useEffect, useRef, useState } from 'react'
import { useTranslation } from '@/i18n'
import {
	COMPLETION_CAPSULE_MS,
	NOTIFICATION_CAPSULE_MS,
	selectCapsule,
	TRANSFER_INTRO_MS,
} from '@/lib/floating-ball'
import { useFloatingWindow } from '@/lib/floating-ball-api'
import { formatFileSize } from '@/lib/utils'
import {
	act,
	CodeButton,
	percent,
	run,
	TransferDetail,
	useDeadline,
	useNativeDrop,
} from './float-shared'
import './float-windows.css'

const togglePanel = () => run('floating_ball_toggle_panel', { mode: 'panel' })
const signalDrag = (over: boolean) =>
	void emitTo('float-panel', 'floating-drop-ball-hover', over).catch(
		console.warn
	)

/** Serialize native begin/update/end even when pointerup beats an IPC response. */
function useBallPointer(expandLeft: boolean, baseWidth: number) {
	const gesture = useRef<{
		id: number
		x: number
		y: number
		grabX: number
		grabY: number
		dragged: boolean
		second: boolean
	} | null>(null)
	const [dragging, setDragging] = useState(false)
	const single = useRef(0)
	const chain = useRef(Promise.resolve<unknown>(undefined))
	const nextDelta = useRef<{ screenDx: number; screenDy: number } | null>(null)
	const raf = useRef(0)
	const queue = (command: string, args?: Record<string, unknown>) => {
		chain.current = chain.current.then(() => run(command, args))
	}
	const flush = () => {
		cancelAnimationFrame(raf.current)
		raf.current = 0
		if (nextDelta.current) queue('floating_ball_update_drag', nextDelta.current)
		nextDelta.current = null
	}
	useEffect(
		() => () => {
			window.clearTimeout(single.current)
			cancelAnimationFrame(raf.current)
			if (gesture.current?.dragged)
				void chain.current.then(() => run('floating_ball_end_drag'))
		},
		[]
	)
	const finish = (
		event: PointerEvent<HTMLButtonElement>,
		cancelled = false
	) => {
		const current = gesture.current
		if (!current || event.pointerId !== current.id) return
		gesture.current = null
		if (current.dragged) {
			// A release can arrive at a new coordinate without an intervening move.
			// Preserve the last real move on a lost capture or pointercancel.
			if (!cancelled)
				nextDelta.current = {
					screenDx: event.screenX - current.x,
					screenDy: event.screenY - current.y,
				}
			flush()
			queue('floating_ball_end_drag')
			void chain.current.then(() => setDragging(false))
		} else if (!cancelled) {
			if (current.second) {
				void run('focus_main_window')
			} else {
				single.current = window.setTimeout(() => {
					single.current = 0
					void togglePanel()
				}, 180)
			}
		}
	}
	return {
		dragging,
		props: {
			onPointerDown(event: PointerEvent<HTMLButtonElement>) {
				if (!event.isPrimary || event.button !== 0) return
				const second = single.current !== 0
				window.clearTimeout(single.current)
				single.current = 0
				gesture.current = {
					second,
					id: event.pointerId,
					x: event.screenX,
					y: event.screenY,
					// Offset within the collapsed anchor at the instant of the press,
					// not the cursor location when the native IPC eventually executes.
					grabX:
						event.clientX -
						(expandLeft ? Math.max(0, window.innerWidth - baseWidth) : 0),
					grabY: event.clientY,
					dragged: false,
				}
				event.currentTarget.setPointerCapture(event.pointerId)
			},
			onPointerMove(event: PointerEvent<HTMLButtonElement>) {
				const current = gesture.current
				if (!current || current.id !== event.pointerId) return
				const dx = event.screenX - current.x,
					dy = event.screenY - current.y
				if (!current.dragged) {
					if (Math.hypot(dx, dy) < 5) return
					current.dragged = true
					setDragging(true)
					window.clearTimeout(single.current)
					single.current = 0
					queue('floating_ball_begin_drag', {
						grabX: current.grabX,
						grabY: current.grabY,
					})
				}
				nextDelta.current = { screenDx: dx, screenDy: dy }
				if (!raf.current) raf.current = requestAnimationFrame(flush)
			},
			onPointerUp: (e: PointerEvent<HTMLButtonElement>) => finish(e),
			onLostPointerCapture: (e: PointerEvent<HTMLButtonElement>) =>
				finish(e, true),
			onPointerCancel: (e: PointerEvent<HTMLButtonElement>) => finish(e, true),
			onClick: (e: React.MouseEvent<HTMLButtonElement>) => {
				if (e.detail === 0) void togglePanel()
			},
		},
	}
}

export function FloatBallPage() {
	const { t } = useTranslation()
	const { snapshot, placement, panelVisible } = useFloatingWindow()
	const { dragging, props } = useBallPointer(
		placement.expandDirection === 'left',
		placement.mode === 'strip' ? 44 : 64
	)
	const [hover, setHover] = useState(false)
	const [dropHover, setDropHover] = useState(false)
	const intent = useRef(0)
	const requestedDrop = useRef(false)
	const transfer = snapshot.transfer
	const now = Date.now()
	const capsule =
		!dragging && !dropHover && !panelVisible && placement.enabled
			? selectCapsule(snapshot, placement.mainFocused, hover, now)
			: null
	const expanded = capsule !== null
	useEffect(() => {
		// Request geometry only on state transitions, never for each progress sample.
		if (
			!dragging &&
			placement.enabled &&
			expanded !== placement.capsuleExpanded
		) {
			void run('floating_ball_set_capsule_expanded', { expanded })
		}
	}, [expanded, placement.capsuleExpanded, placement.enabled, dragging])
	useDeadline(
		transfer
			? transfer.startedAt +
					(transfer.done ? COMPLETION_CAPSULE_MS : TRANSFER_INTRO_MS)
			: undefined
	)
	useDeadline(snapshot.otp?.expiresAt)
	useDeadline(
		snapshot.invite?.notifiedAt != null
			? snapshot.invite.notifiedAt + NOTIFICATION_CAPSULE_MS
			: undefined
	)
	useDeadline(
		snapshot.otpActive && snapshot.otp?.notifiedAt != null
			? snapshot.otp.notifiedAt + NOTIFICATION_CAPSULE_MS
			: undefined
	)
	useDeadline(
		snapshot.chat?.notifiedAt != null
			? snapshot.chat.notifiedAt + NOTIFICATION_CAPSULE_MS
			: undefined
	)
	useDeadline(snapshot.feedback?.until)
	useEffect(() => () => window.clearTimeout(intent.current), [])
	useNativeDrop((event) => {
		if (event.type === 'over' || event.type === 'enter') {
			setDropHover(true)
			if (!intent.current && !requestedDrop.current) {
				signalDrag(true)
				intent.current = window.setTimeout(() => {
					requestedDrop.current = true
					intent.current = 0
					void run('floating_ball_toggle_panel', {
						mode: 'drop',
						forceVisible: true,
					})
				}, 150)
			}
			return
		}
		window.clearTimeout(intent.current)
		intent.current = 0
		setDropHover(false)
		signalDrag(false)
		requestedDrop.current = false
		if (event.type === 'drop' && event.paths.length) {
			act({ type: 'files', paths: event.paths })
			void run('floating_ball_hide_panel')
		}
	})
	const progress = transfer && !transfer.done ? percent(transfer.percent) : null
	const { invite, otp, chat, feedback, kvm } = snapshot
	const asleep =
		!hover &&
		!dragging &&
		!dropHover &&
		!expanded &&
		!panelVisible &&
		progress === null &&
		!kvm &&
		!invite
	const kvmTitle = kvm
		? t(
				kvm.role === 'controlling'
					? 'floatingBall.capsule.kvmControlling'
					: 'floatingBall.capsule.kvmControlled',
				{ device: kvm.peerName }
			)
		: ''
	const kvmMeta = kvm
		? [
				t(
					kvm.transport === 'relay'
						? 'floatingBall.capsule.kvmRelay'
						: 'floatingBall.capsule.kvmDirect'
				),
				kvm.latencyMs != null
					? t('floatingBall.capsule.kvmMeta', {
							ms: Math.round(kvm.latencyMs * 10) / 10,
						})
					: null,
			]
				.filter(Boolean)
				.join(' · ')
		: ''
	const transferTitle = transfer
		? t(
				`floatingBall.capsule.${transfer.direction === 'send' ? 'sending' : 'receiving'}`
			)
		: ''
	return (
		<main
			className="fb-stage"
			data-expand={placement.expandDirection}
			data-mode={placement.mode}
			onPointerLeave={() => setHover(false)}
			onContextMenu={(e) => {
				e.preventDefault()
				void run('floating_ball_show_context_menu', {
					labels: {
						openMain: t('floatingBall.menu.openMain'),
						switchMode: t('floatingBall.menu.switchMode'),
						togglePrivacy: t('floatingBall.menu.togglePrivacy'),
						sendClipboard: t('floatingBall.menu.sendClipboard'),
						openOtp: t('floatingBall.menu.openOtp'),
						openChat: t('floatingBall.menu.openChat'),
						hideBall: t('floatingBall.menu.hide'),
						quitApp: t('floatingBall.menu.quit'),
					},
				})
			}}
		>
			<div
				className="fb-shell"
				data-expanded={expanded}
				data-sleep={asleep ? placement.dockSide : 'none'}
				data-drop={dropHover}
				data-kvm={kvm?.role ?? 'none'}
				data-invite={invite ? 'true' : 'false'}
				onPointerEnter={() => setHover(true)}
			>
				<button
					type="button"
					{...props}
					className="fb-trigger"
					aria-label={
						invite
							? t('floatingBall.capsule.inviteTitle', {
									sender: invite.sender,
								})
							: t('settings.general.floatingBall.title')
					}
					aria-expanded={panelVisible}
					title={
						progress == null
							? invite
								? t('floatingBall.capsule.inviteTitle', {
										sender: invite.sender,
									})
								: kvm
									? kvmTitle
									: 'DashBeam'
							: `${transferTitle} · ${progress}%`
					}
				>
					{progress !== null ? (
						<>
							<svg viewBox="0 0 48 48" className="fb-ring" aria-hidden="true">
								<circle cx="24" cy="24" r="21" pathLength="100" />
								<circle
									cx="24"
									cy="24"
									r="21"
									pathLength="100"
									strokeDasharray={`${progress} 100`}
								/>
							</svg>
							<span className="fb-percent">{progress}%</span>
						</>
					) : (
						<span className="fb-logo">
							{dropHover ? (
								<UploadCloud size={18} />
							) : (
								<Zap size={19} fill="currentColor" />
							)}
						</span>
					)}
					{invite ? (
						<span className="fb-unread fb-invite-badge" aria-hidden="true">
							{Math.min(99, Math.max(1, invite.count))}
						</span>
					) : snapshot.chat?.count ? (
						<span className="fb-unread">
							{Math.min(99, snapshot.chat.count)}
						</span>
					) : null}
				</button>
				{expanded && (
					<div className="fb-capsule floating-capsule-in">
						{capsule === 'invite' && invite && (
							<>
								<div className="fb-copy">
									<strong>
										{t('floatingBall.capsule.inviteTitle', {
											sender: invite.sender,
										})}
									</strong>
									<small>
										{t(
											invite.size
												? 'floatingBall.capsule.inviteBody'
												: 'floatingBall.capsule.inviteBodyNoSize',
											{ count: invite.count, size: formatFileSize(invite.size) }
										)}
									</small>
								</div>
								<button
									type="button"
									className="fb-chip"
									onClick={() =>
										act({ type: 'invite', id: invite.id, accept: false })
									}
								>
									{t('floatingBall.capsule.decline')}
								</button>
								<button
									type="button"
									className="fb-chip fb-accent"
									onClick={() =>
										act({ type: 'invite', id: invite.id, accept: true })
									}
								>
									{t('floatingBall.capsule.accept')}
								</button>
							</>
						)}
						{capsule === 'otp' && otp && (
							<>
								<div className="fb-copy">
									<small>
										{t('floatingBall.capsule.otpTitle', {
											service: otp.service,
										})}
									</small>
									<CodeButton
										key={`${otp.id}-${placement.privacy}`}
										otp={otp}
										privacy={placement.privacy}
									/>
								</div>
								{kvm?.role === 'controlling' && (
									<button
										type="button"
										className="fb-chip fb-accent fb-otp-type"
										title={t('floatingBall.capsule.typeToKvm', {
											defaultValue: 'Type to KVM',
										})}
										aria-label={t('floatingBall.capsule.typeToKvm', {
											defaultValue: 'Type to KVM',
										})}
										onClick={() => act({ type: 'kvm-type-otp', id: otp.id })}
									>
										{t('floatingBall.capsule.typeToKvmShort', {
											defaultValue: 'Type',
										})}
									</button>
								)}
							</>
						)}
						{capsule === 'chat' && chat && (
							<button
								type="button"
								className="fb-open-chat"
								onClick={() =>
									act({
										type: 'navigate',
										route: '/chat',
										peer: chat.peer || undefined,
										groupId: chat.groupId,
									})
								}
							>
								<div className="fb-copy">
									<small>
										{t('floatingBall.capsule.chatTitle', {
											sender: chat.sender,
										})}
									</small>
									<strong>{chat.preview}</strong>
								</div>
								<MessageCircle size={15} />
							</button>
						)}
						{(capsule === 'transfer' || capsule === 'done') && transfer && (
							<>
								<div className="fb-copy">
									<strong>
										{transfer.done ? transfer.name : transferTitle}
									</strong>
									<small>
										<TransferDetail transfer={transfer} />
									</small>
								</div>
								{transfer.done ? (
									transfer.direction === 'receive' && (
										<button
											type="button"
											className="fb-chip"
											onClick={() => act({ type: 'open-location' })}
										>
											{t('floatingBall.capsule.openLocation')}
										</button>
									)
								) : (
									<button
										type="button"
										className="fb-chip"
										onClick={() =>
											act({ type: 'cancel', direction: transfer.direction })
										}
									>
										{t('floatingBall.capsule.cancel')}
									</button>
								)}
							</>
						)}
						{capsule === 'kvm' && kvm && (
							<>
								<div className="fb-copy">
									<strong>{kvmTitle}</strong>
									<small>{kvmMeta}</small>
								</div>
								<button
									type="button"
									className="fb-chip fb-danger"
									onClick={() => act({ type: 'kvm-release' })}
								>
									{t(
										kvm.role === 'controlling'
											? 'floatingBall.capsule.kvmRelease'
											: 'floatingBall.capsule.kvmDisconnect'
									)}
								</button>
							</>
						)}
						{capsule === 'feedback' && feedback && (
							<div className="fb-feedback" role="status">
								<Check size={15} />
								<span>{feedback.text}</span>
							</div>
						)}
					</div>
				)}
			</div>
		</main>
	)
}
