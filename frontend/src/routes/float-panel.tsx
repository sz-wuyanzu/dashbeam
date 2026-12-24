import { getCurrentWebview } from '@tauri-apps/api/webview'
import {
	ArrowUpRight,
	Clipboard,
	FileUp,
	Keyboard,
	Link2,
	MessageCircle,
	Monitor,
	ScreenShare,
	UploadCloud,
	X,
	Zap,
} from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from '@/i18n'
import type { FloatRoute } from '@/lib/floating-ball'
import { useFloatingWindow } from '@/lib/floating-ball-api'
import {
	IS_HOSTS_SUPPORTED,
	IS_WINDOWS,
	SHOW_KVM_SETTINGS,
} from '@/lib/platform'
import { openDialog } from '@/lib/platform-api'
import { floatingDropPoint } from './float-coordinates'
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

const hide = () => void run('floating_ball_hide_panel')

export function FloatPanelPage() {
	const { t } = useTranslation()
	const { snapshot, placement, panelMode, panelVisible } = useFloatingWindow()
	useDeadline(snapshot.otp?.expiresAt)
	useDeadline(snapshot.feedback?.until)
	const dropping = panelMode === 'drop'
	const [highlight, setHighlight] = useState<string | null>(null)
	const [issue, setIssue] = useState('')
	const list = useRef<HTMLDivElement>(null)
	const overPanel = useRef(false)
	const overBall = useRef(false)
	const leave = useRef(0)
	const mode = useRef(panelMode)
	mode.current = panelMode
	const cancelLeave = useCallback(() => window.clearTimeout(leave.current), [])
	const closeAfterGap = useCallback(() => {
		cancelLeave()
		// The native windows have an 8px gap. A drag leaving one must have
		// time to enter the other before we dismiss the target window.
		leave.current = window.setTimeout(() => {
			if (!overBall.current && !overPanel.current && mode.current === 'drop')
				hide()
		}, 650)
	}, [cancelLeave])
	useEffect(() => {
		let live = true
		const listener = getCurrentWebview().listen<boolean>(
			'floating-drop-ball-hover',
			({ payload }) => {
				if (!live) return
				overBall.current = payload
				if (payload) cancelLeave()
				else closeAfterGap()
			}
		)
		return () => {
			live = false
			cancelLeave()
			void listener.then((stop) => stop()).catch(console.warn)
		}
	}, [cancelLeave, closeAfterGap])
	useEffect(() => {
		if (!panelVisible) {
			setHighlight(null)
			setIssue('')
			overPanel.current = false
			cancelLeave()
		}
	}, [panelVisible, cancelLeave])
	useEffect(() => {
		const onEscape = (e: KeyboardEvent) => {
			if (e.key === 'Escape') hide()
		}
		window.addEventListener('keydown', onEscape)
		return () => window.removeEventListener('keydown', onEscape)
	}, [])
	useNativeDrop((event) => {
		if (!dropping || !panelVisible) return
		if (event.type === 'leave') {
			overPanel.current = false
			setHighlight(null)
			closeAfterGap()
			return
		}
		overPanel.current = true
		overBall.current = false
		cancelLeave()
		const { x, y } = floatingDropPoint(
			event.position,
			IS_WINDOWS,
			window.devicePixelRatio
		)
		const scroller = list.current
		if (scroller && event.type === 'over') {
			const rect = scroller.getBoundingClientRect()
			if (
				y >= rect.top &&
				y <= rect.bottom &&
				x >= rect.left &&
				x < rect.right
			) {
				if (y > rect.bottom - 12) scroller.scrollTop += 8
				else if (y < rect.top + 12) scroller.scrollTop -= 8
			}
		}
		// Resolve at drop time (not the last hover). Empty chrome must not
		// silently share files to whichever device was hovered previously.
		const target = document
			.elementFromPoint(x, y)
			?.closest<HTMLElement>('[data-drop-target]')?.dataset.dropTarget
		setHighlight(target ?? null)
		if (event.type === 'drop') {
			if (target === 'link' && event.paths.length)
				act({ type: 'files', paths: event.paths })
			else if (
				target &&
				event.paths.length &&
				snapshot.devices.some((d) => d.id === target)
			)
				act({ type: 'files', paths: event.paths, peer: target })
			overPanel.current = false
			hide()
		}
	})
	const files = async (peer: string) => {
		try {
			const selected = await openDialog({ multiple: true })
			if (selected)
				act({
					type: 'files',
					paths: Array.isArray(selected) ? selected : [selected],
					peer,
				})
		} catch (error) {
			setIssue(t('floatingBall.feedback.failed', { error: String(error) }))
		}
	}
	const { devices, transfer, otp, kvm } = snapshot
	const navItems: Array<readonly [FloatRoute, string]> = [
		['/transfer', 'nav.transfer'],
		['/otp', 'nav.mailbox'],
		...(SHOW_KVM_SETTINGS ? ([['/kvm', 'nav.kvm']] as const) : []),
		...(IS_HOSTS_SUPPORTED ? ([['/hosts', 'nav.hosts']] as const) : []),
		['/settings', 'nav.settings'],
	]
	return (
		<main
			className="fb-panel"
			aria-label={t(
				dropping
					? 'floatingBall.drop.title'
					: 'settings.general.floatingBall.title'
			)}
		>
			<header className="fb-header">
				<span className="fb-panel-mark">
					{dropping ? <UploadCloud size={16} /> : <Zap size={15} />}
				</span>
				<div className="fb-copy">
					<strong>
						{dropping ? t('floatingBall.drop.title') : 'DashBeam'}
					</strong>
					<small>
						{dropping
							? t('floatingBall.panel.devices')
							: t('settings.general.systembar.trayDevicesOnline', {
									online: devices.filter((d) => d.online).length,
									total: devices.length,
								})}
					</small>
				</div>
				{!dropping && (
					<button
						type="button"
						className="fb-icon"
						title={t('floatingBall.panel.openMain')}
						aria-label={t('floatingBall.panel.openMain')}
						onClick={() => act({ type: 'navigate', route: '/' })}
					>
						<ArrowUpRight size={17} />
					</button>
				)}
				<button
					type="button"
					className="fb-icon"
					title={t('updater.close')}
					aria-label={t('updater.close')}
					onClick={hide}
				>
					<X size={15} />
				</button>
			</header>
			{dropping ? (
				<>
					<div className="fb-scroll fb-targets" ref={list}>
						{devices.map((device) => (
							<div
								key={device.id}
								className="fb-target"
								data-drop-target={device.id}
								data-hot={highlight === device.id}
							>
								<Monitor size={16} />
								<div className="fb-copy">
									<strong>
										{t('floatingBall.drop.toDevice', { name: device.name })}
									</strong>
									<small>
										{t(
											device.online
												? 'floatingBall.panel.online'
												: 'floatingBall.drop.offlineHint'
										)}
									</small>
								</div>
							</div>
						))}
						{!devices.length && (
							<p className="fb-empty">{t('floatingBall.drop.noDevices')}</p>
						)}
					</div>
					<div
						className="fb-target fb-link-target"
						data-drop-target="link"
						data-hot={highlight === 'link'}
					>
						<Link2 size={17} />
						<div className="fb-copy">
							<strong>{t('floatingBall.drop.shareLink')}</strong>
							<small>{t('floatingBall.drop.shareLinkDesc')}</small>
						</div>
					</div>
				</>
			) : (
				<>
					<div className="fb-scroll fb-workbench">
						{kvm && (
							<>
								<h2>{t('floatingBall.panel.kvmSection')}</h2>
								<div className="fb-device fb-kvm-card" data-role={kvm.role}>
									<div className="fb-copy">
										<strong>
											{t(
												kvm.role === 'controlling'
													? 'floatingBall.capsule.kvmControlling'
													: 'floatingBall.capsule.kvmControlled',
												{ device: kvm.peerName }
											)}
										</strong>
										<small>
											{[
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
												.join(' · ')}
										</small>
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
								</div>
							</>
						)}
						<h2>{t('floatingBall.panel.devices')}</h2>
						{devices.map((device) => (
							<div className="fb-device" key={device.id}>
								<div className="fb-copy">
									<strong>{device.name}</strong>
									<small>
										<i data-online={device.online} />
										{t(
											device.online
												? 'floatingBall.panel.online'
												: 'floatingBall.panel.offline'
										)}
										{device.queued > 0 && (
											<>
												{' '}
												·{' '}
												{t('floatingBall.panel.queued', {
													count: device.queued,
												})}
											</>
										)}
									</small>
								</div>
								{SHOW_KVM_SETTINGS && device.online && (
									<button
										type="button"
										className="fb-icon"
										title={t('floatingBall.panel.kvmSwitch', {
											defaultValue: 'Switch KVM screen',
										})}
										aria-label={`${device.name}: ${t(
											'floatingBall.panel.kvmSwitch',
											{
												defaultValue: 'Switch KVM screen',
											}
										)}`}
										onClick={() => act({ type: 'kvm-switch', peer: device.id })}
									>
										<ScreenShare size={15} />
									</button>
								)}
								<button
									type="button"
									className="fb-icon"
									title={t('floatingBall.panel.pickFiles')}
									aria-label={`${device.name}: ${t('floatingBall.panel.pickFiles')}`}
									onClick={() => void files(device.id)}
								>
									<FileUp size={15} />
								</button>
								<button
									type="button"
									className="fb-icon"
									title={t('floatingBall.panel.sendClipboard')}
									aria-label={`${device.name}: ${t('floatingBall.panel.sendClipboard')}`}
									onClick={() => act({ type: 'clipboard', peer: device.id })}
								>
									<Clipboard size={15} />
								</button>
								<button
									type="button"
									className="fb-icon"
									title={t('floatingBall.panel.openChat')}
									aria-label={`${device.name}: ${t('floatingBall.panel.openChat')}`}
									onClick={() =>
										act({ type: 'navigate', route: '/chat', peer: device.id })
									}
								>
									<MessageCircle size={15} />
								</button>
							</div>
						))}
						{!devices.length && (
							<p className="fb-empty">{t('floatingBall.panel.noDevices')}</p>
						)}
						<h2>{t('floatingBall.panel.latestOtp')}</h2>
						{otp && otp.expiresAt > Date.now() ? (
							<div className="fb-card fb-copy">
								<small>{otp.service}</small>
								<div className="fb-otp-row">
									<CodeButton
										key={`${otp.id}-${panelVisible}-${placement.privacy}`}
										otp={otp}
										privacy={placement.privacy}
									/>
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
											<Keyboard size={12} />
											<span>
												{t('floatingBall.capsule.typeToKvmShort', {
													defaultValue: 'Type',
												})}
											</span>
										</button>
									)}
								</div>
							</div>
						) : (
							<p className="fb-empty">{t('floatingBall.panel.noOtp')}</p>
						)}
						<h2>{t('floatingBall.panel.transfer')}</h2>
						{transfer ? (
							<div className="fb-card">
								<div className="fb-transfer">
									<div className="fb-copy">
										<strong>{transfer.name}</strong>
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
								</div>
								{!transfer.done && (
									<progress
										max={100}
										value={percent(transfer.percent)}
										aria-label={t('floatingBall.panel.transfer')}
									/>
								)}
							</div>
						) : (
							<p className="fb-empty">{t('floatingBall.panel.idle')}</p>
						)}
						{(issue ||
							(snapshot.feedback && snapshot.feedback.until > Date.now())) && (
							<p className="fb-notice" role="status">
								{issue || snapshot.feedback?.text}
							</p>
						)}
					</div>
					<nav className="fb-nav">
						{navItems.map(([route, label]) => (
							<button
								key={route}
								type="button"
								onClick={() => act({ type: 'navigate', route })}
							>
								{t(label)}
							</button>
						))}
					</nav>
				</>
			)}
		</main>
	)
}
