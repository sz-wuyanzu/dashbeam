import { Check, Copy, Mail, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useTranslation } from '@/i18n'
import { floatingNotificationsAvailable } from '@/lib/floating-notification'
import {
	getMailRules,
	listMailAccounts,
	listMailStatuses,
	type MailAccountStatus,
} from '@/lib/mail-watcher-api'
import {
	formatOtpCountdown,
	formatOtpReceivedTime,
	isCopyLatestOtpShortcut,
	type OtpItem,
} from '@/lib/otp'
import { copyOtpWithAutoClear } from '@/lib/otp-clipboard'
import { IS_MACOS, IS_MAIL_WATCHER_SUPPORTED, IS_MOBILE } from '@/lib/platform'
import { listen, type UnlistenFn } from '@/lib/platform-api'
import { sendSystemNotification } from '@/lib/systemNotification'
import { useAppSettingStore } from '@/store/app-setting'
import { useOtpStore } from '@/store/otp-store'
import { Button } from '../ui/button'
import { toastManager } from '../ui/toast'

/**
 * Global OTP listener + floating notification card (desktop & Android).
 * Keeps mailbox status hydrated and prunes expired 10-minute OTPs across routes.
 */
export function OtpGlobalSync() {
	const { t } = useTranslation()
	const overlayItem = useOtpStore((s) => s.overlayItem)
	const itemsCount = useOtpStore((s) => s.items.length)
	const dismissOverlay = useOtpStore((s) => s.dismissOverlay)
	const pruneExpired = useOtpStore((s) => s.pruneExpired)
	const [copied, setCopied] = useState(false)
	const [, setTick] = useState(0)

	useEffect(() => {
		if (!IS_MAIL_WATCHER_SUPPORTED) return

		let disposed = false
		let unlistenOtp: UnlistenFn | undefined
		let unlistenStatus: UnlistenFn | undefined

		const hydrate = async () => {
			try {
				const [accounts, statuses, rules] = await Promise.all([
					listMailAccounts(),
					listMailStatuses(),
					getMailRules(),
				])
				if (disposed) return
				const store = useOtpStore.getState()
				store.setAccounts(accounts)
				store.setStatuses(statuses)
				store.setRules(rules)
				store.setHasHydrated(true)
			} catch (error) {
				console.error('Failed to hydrate mail watcher state:', error)
			}
		}

		void hydrate()

		void listen<OtpItem>('otp-received', (event) => {
			if (disposed || !event.payload) return
			useOtpStore.getState().pushOtp(event.payload)
			setCopied(false)

			if (
				useAppSettingStore.getState().otpShowSystemNotification &&
				!floatingNotificationsAvailable()
			) {
				void sendSystemNotification({
					title: t('common:otp.notificationTitle', {
						service: event.payload.service,
					}),
					body: event.payload.senderEmail
						? t('common:otp.notificationBodyWithSender', {
								code: event.payload.code,
								sender: event.payload.senderEmail,
								mailbox: event.payload.accountLabel,
							})
						: t('common:otp.notificationBody', {
								code: event.payload.code,
								mailbox: event.payload.accountLabel,
							}),
				})
			}
		}).then((stop) => {
			if (disposed) stop()
			else unlistenOtp = stop
		})

		void listen<MailAccountStatus[]>('mail-watcher-status', (event) => {
			if (disposed || !Array.isArray(event.payload)) return
			useOtpStore.getState().setStatuses(event.payload)
		}).then((stop) => {
			if (disposed) stop()
			else unlistenStatus = stop
		})

		return () => {
			disposed = true
			unlistenOtp?.()
			unlistenStatus?.()
		}
	}, [t])

	useEffect(() => {
		if (!IS_MAIL_WATCHER_SUPPORTED) return
		if (itemsCount === 0 && !overlayItem) return

		const timer = window.setInterval(() => {
			pruneExpired()
			setTick((n) => n + 1)
		}, 1000)

		return () => window.clearInterval(timer)
	}, [itemsCount, overlayItem, pruneExpired])

	useEffect(() => {
		if (!IS_MAIL_WATCHER_SUPPORTED) return
		const isMac =
			IS_MACOS ||
			(typeof navigator !== 'undefined' && /mac/i.test(navigator.userAgent))

		const handleKeyDown = (event: KeyboardEvent) => {
			if (event.defaultPrevented || event.isComposing) return
			if (!isCopyLatestOtpShortcut(event, isMac)) return

			const now = Date.now()
			const latest = useOtpStore
				.getState()
				.items.filter((item) => item.expiresAt > now)
				.reduce<OtpItem | null>(
					(best, item) =>
						!best || item.receivedAt > best.receivedAt ? item : best,
					null
				)
			if (!latest) return

			event.preventDefault()
			const delaySeconds =
				useAppSettingStore.getState().otpAutoClearClipboardSeconds
			void copyOtpWithAutoClear(latest.code, delaySeconds)
				.then(() => {
					toastManager.add({
						title: t('common:otp.toast.copiedLatest', {
							service: latest.service,
						}),
						type: 'success',
					})
				})
				.catch((error) => {
					console.error('Failed to copy latest OTP:', error)
				})
		}

		window.addEventListener('keydown', handleKeyDown)
		return () => window.removeEventListener('keydown', handleKeyDown)
	}, [t])

	if (!IS_MAIL_WATCHER_SUPPORTED || !overlayItem) {
		return null
	}

	const handleCopy = async () => {
		try {
			await copyOtpWithAutoClear(
				overlayItem.code,
				useAppSettingStore.getState().otpAutoClearClipboardSeconds
			)
			setCopied(true)
			window.setTimeout(() => setCopied(false), 1500)
		} catch (error) {
			console.error('Failed to copy OTP:', error)
		}
	}

	return (
		<div
			className="fixed top-3 right-3 left-3 sm:left-auto sm:top-12 sm:right-4 z-50 sm:w-80 rounded-xl border border-primary/50 bg-card/95 p-3.5 shadow-xl backdrop-blur-md"
			style={IS_MOBILE ? { marginTop: 'var(--safe-area-top)' } : undefined}
		>
			<div className="flex items-start justify-between gap-2">
				<div className="flex items-center gap-2 min-w-0">
					<span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-primary/15 text-primary">
						<Mail className="h-3.5 w-3.5" />
					</span>
					<span className="truncate text-xs font-semibold">
						{t('common:otp.overlayTitle', { service: overlayItem.service })}
					</span>
				</div>
				<button
					type="button"
					onClick={dismissOverlay}
					aria-label={t('common:close')}
					className="rounded p-0.5 text-muted-foreground hover:text-foreground cursor-pointer"
				>
					<X className="h-3.5 w-3.5" />
				</button>
			</div>

			<div className="mt-2.5 flex items-center justify-between gap-3 rounded-lg border border-border bg-muted/50 px-3 py-2">
				<div className="min-w-0 space-y-0.5">
					<div className="font-mono text-xl font-bold tracking-widest text-foreground">
						{overlayItem.code}
					</div>
					{overlayItem.senderEmail ? (
						<div
							className="truncate text-xs text-muted-foreground"
							title={overlayItem.senderEmail}
						>
							{t('common:otp.fromSender', {
								sender: overlayItem.senderEmail,
							})}
						</div>
					) : null}
					<div className="truncate text-[11px] text-muted-foreground">
						{overlayItem.accountLabel} ·{' '}
						<span className="font-mono">
							{formatOtpReceivedTime(overlayItem.receivedAt)}
						</span>{' '}
						·{' '}
						<span className="font-mono">
							{formatOtpCountdown(overlayItem.expiresAt)}
						</span>
					</div>
				</div>
				<Button
					type="button"
					size="sm"
					onClick={handleCopy}
					className="shrink-0"
				>
					{copied ? (
						<>
							<Check className="h-3.5 w-3.5 mr-1" />
							{t('common:otp.copied')}
						</>
					) : (
						<>
							<Copy className="h-3.5 w-3.5 mr-1" />
							{t('common:otp.copy')}
						</>
					)}
				</Button>
			</div>
		</div>
	)
}
