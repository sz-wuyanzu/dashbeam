import { getCurrentWebview, type DragDropEvent } from '@tauri-apps/api/webview'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from '@/i18n'
import { maskOtpCode, type Snapshot } from '@/lib/floating-ball'
import { sendAction } from '@/lib/floating-ball-api'
import { invoke } from '@/lib/platform-api'
import { formatFileSize } from '@/lib/utils'

export function run(command: string, args?: Record<string, unknown>) {
	return invoke(command, args).catch((error) => console.warn(command, error))
}

export function act(action: Parameters<typeof sendAction>[0]) {
	void sendAction(action).catch((error) =>
		console.warn('Floating window action failed', error)
	)
}

/** Keep native subscriptions stable across high-frequency progress snapshots. */
export function useNativeDrop(callback: (event: DragDropEvent) => void) {
	const latest = useRef(callback)
	latest.current = callback
	useEffect(() => {
		let active = true
		const stop = getCurrentWebview().onDragDropEvent(({ payload }) => {
			if (active) latest.current(payload)
		})
		return () => {
			active = false
			void stop.then((unlisten) => unlisten()).catch(console.warn)
		}
	}, [])
}

/** Expire stale UI even if IPC goes quiet. A separate timer per deadline
 * avoids periodic renders during long transfers or while the orb is idle. */
export function useDeadline(deadline: number | undefined) {
	const [, refresh] = useState(0)
	useEffect(() => {
		if (deadline === undefined || !Number.isFinite(deadline)) return
		const timer = window.setTimeout(
			() => refresh((n) => n + 1),
			Math.max(0, deadline - Date.now()) + 1
		)
		return () => window.clearTimeout(timer)
	}, [deadline])
}

export function CodeButton({
	otp,
	privacy,
}: {
	otp: NonNullable<Snapshot['otp']>
	privacy: boolean
}) {
	const { t } = useTranslation()
	const [revealedId, setRevealedId] = useState<string | null>(null)
	return (
		<button
			type="button"
			className="fb-code"
			aria-label={t('floatingBall.capsule.copy')}
			title={t('floatingBall.capsule.copy')}
			onPointerMove={(event) => {
				if (privacy && event.pointerType === 'mouse' && !event.buttons)
					setRevealedId(otp.id)
			}}
			onPointerLeave={() => setRevealedId(null)}
			onBlur={() => setRevealedId(null)}
			onClick={() => act({ type: 'copy-otp', id: otp.id })}
		>
			{privacy && revealedId !== otp.id ? maskOtpCode(otp.code) : otp.code}
			<span className="fb-code-copy">{t('floatingBall.capsule.copy')}</span>
		</button>
	)
}

export function percent(value: number) {
	return Number.isFinite(value)
		? Math.round(Math.max(0, Math.min(100, value)))
		: 0
}

export function TransferDetail({
	transfer,
}: {
	transfer: NonNullable<Snapshot['transfer']>
}) {
	const { t } = useTranslation()
	if (transfer.done)
		return (
			<span>
				{t(
					`floatingBall.capsule.${transfer.direction === 'send' ? 'sendDone' : 'receiveDone'}`,
					{ name: transfer.name }
				)}
			</span>
		)
	if (transfer.eta === null || !Number.isFinite(transfer.eta))
		return (
			<span>
				{percent(transfer.percent)}% · {formatFileSize(transfer.speed)}/s
			</span>
		)
	const seconds = Math.max(0, Math.ceil(transfer.eta))
	const eta = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
	return (
		<span>
			{t('floatingBall.capsule.speedEta', {
				speed: formatFileSize(transfer.speed),
				eta,
			})}
		</span>
	)
}
