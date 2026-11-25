import { useTranslation } from '@/i18n'
import type {
	MailAccountStatus,
	MailProxyView,
} from '@/lib/mail-watcher-api'
import { cn } from '@/lib/utils'

interface MailProxyBadgeProps {
	proxy: MailProxyView
	status?: MailAccountStatus
	className?: string
}

/**
 * Compact `Proxy` status pill displayed on mailbox entries that route IMAP
 * connections through an HTTP CONNECT or SOCKS5 proxy.
 * Green = tunnel verified, Red = proxy unreachable/error, Gray = pending/paused.
 */
export function MailProxyBadge({
	proxy,
	status,
	className,
}: MailProxyBadgeProps) {
	const { t } = useTranslation()
	if (proxy.proxyType === 'none') return null

	const typeLabel = proxy.proxyType === 'socks5' ? 'SOCKS5' : 'HTTP'
	const defaultPort = proxy.proxyType === 'socks5' ? 1080 : 7890
	const addr = `${proxy.host}:${proxy.port ?? defaultPort}`
	const state = status?.proxyState ?? 'unknown'

	const toneClass =
		state === 'ok'
			? 'border-emerald-500/45 bg-emerald-500/10 text-emerald-600 dark:text-emerald-400'
			: state === 'error'
				? 'border-destructive/50 bg-destructive/10 text-destructive'
				: 'border-border bg-muted/60 text-muted-foreground'

	const dotClass =
		state === 'ok'
			? 'bg-emerald-500'
			: state === 'error'
				? 'bg-destructive'
				: 'bg-muted-foreground/50'

	const title =
		state === 'ok'
			? t('common:otp.accounts.proxyTitleOk', { type: typeLabel, addr })
			: state === 'error'
				? t('common:otp.accounts.proxyTitleError', {
						type: typeLabel,
						addr,
						error: status?.proxyError ?? status?.lastError ?? '',
					})
				: t('common:otp.accounts.proxyTitleUnknown', {
						type: typeLabel,
						addr,
					})

	return (
		<span
			title={title}
			className={cn(
				'inline-flex items-center gap-1 rounded border px-1.5 py-0.5 text-[11px] font-medium leading-none shrink-0',
				toneClass,
				className
			)}
		>
			<span className={cn('h-1.5 w-1.5 rounded-full', dotClass)} />
			<span>{t('common:otp.accounts.proxyBadge')}</span>
		</span>
	)
}
