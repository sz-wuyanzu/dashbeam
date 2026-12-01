import {
	ArrowLeftRight,
	History,
	LayoutGrid,
	Mail,
	MessageSquare,
	Settings,
} from 'lucide-react'
import { NavLink, useLocation, useNavigate } from 'react-router-dom'
import { useTranslation } from '@/i18n'
import { IS_DESKTOP, IS_MOBILE, IS_TAURI } from '@/lib/platform'
import { cn } from '@/lib/utils'
import { useChatStore } from '@/store/chat-store'
import { useOtpStore } from '@/store/otp-store'
import { useReceiverContext } from '../receiver/ReceiverProvider'
import { useSenderContext } from '../sender/SenderProvider'

interface NavEntry {
	to: string
	labelKey: string
	icon: React.ComponentType<{ className?: string }>
	end?: boolean
	matchPrefix?: string
}

export function WorkbenchTopTransferPill() {
	const { t } = useTranslation()
	const navigate = useNavigate()
	const location = useLocation()
	const { isSharing, isTransporting, transferProgress, selectedPath } =
		useSenderContext()
	const { isReceiving, isTransporting: isRecvTransporting } =
		useReceiverContext()

	if (!IS_TAURI) return null

	const activeSend = isSharing || isTransporting
	const activeRecv = isReceiving || isRecvTransporting
	if (!activeSend && !activeRecv) return null
	if (location.pathname === '/transfer') return null

	const pct = transferProgress?.percentage
		? `${Math.round(transferProgress.percentage)}%`
		: null
	const label = activeSend
		? selectedPath?.split(/[/\\]/).pop() || t('common:send')
		: t('common:receive')

	return (
		<button
			type="button"
			onClick={() => navigate('/transfer')}
			className="inline-flex items-center gap-2 rounded-full border border-border bg-card/85 px-2.5 py-1 text-xs shadow-xs backdrop-blur hover:border-primary transition-colors cursor-pointer"
		>
			<span className="h-2 w-2 rounded-full bg-primary animate-pulse" />
			<span className="max-w-[140px] truncate font-medium">{label}</span>
			{pct ? (
				<span className="font-mono text-muted-foreground">{pct}</span>
			) : null}
		</button>
	)
}

export function DesktopWorkbenchRail() {
	const { t } = useTranslation()
	const location = useLocation()
	const otpCount = useOtpStore((s) => s.items.length)
	const chatUnread = useChatStore((s) => s.totalUnread)
	const { isSharing, isTransporting } = useSenderContext()
	const { isReceiving } = useReceiverContext()

	if (!IS_TAURI || IS_MOBILE) return null

	const transferActive = isSharing || isTransporting || isReceiving

	const workspaceItems: NavEntry[] = [
		{
			to: '/',
			labelKey: 'common:nav.overview',
			icon: LayoutGrid,
			end: true,
		},
		{
			to: '/transfer',
			labelKey: 'common:nav.transfer',
			icon: ArrowLeftRight,
		},
		{
			to: '/chat',
			labelKey: 'common:nav.chat',
			icon: MessageSquare,
		},
		...(IS_DESKTOP
			? [
					{
						to: '/otp',
						labelKey: 'common:nav.mailbox',
						icon: Mail,
					},
				]
			: []),
	]

	const systemItems: NavEntry[] = [
		{
			to: '/history',
			labelKey: 'common:nav.history',
			icon: History,
		},
		{
			to: '/settings',
			labelKey: 'common:nav.settings',
			icon: Settings,
			matchPrefix: '/settings',
		},
	]

	const renderLink = (item: NavEntry) => {
		const Icon = item.icon
		const isPrefixMatch = item.matchPrefix
			? location.pathname.startsWith(item.matchPrefix)
			: false

		return (
			<NavLink
				key={item.to}
				to={item.to}
				end={item.end}
				className={({ isActive }) => {
					const active = isActive || isPrefixMatch
					return cn(
						'relative flex w-full flex-col items-center gap-1 rounded-xl px-1.5 py-2 text-xs transition-colors',
						active
							? 'bg-card border border-border text-foreground font-medium shadow-2xs'
							: 'text-muted-foreground hover:text-foreground hover:bg-muted/50'
					)
				}}
			>
				<Icon className="h-4 w-4 shrink-0" />
				<span className="truncate max-w-full">{t(item.labelKey)}</span>
				{item.to === '/' && otpCount > 0 ? (
					<span className="absolute top-1.5 right-2 rounded-full bg-primary px-1 text-[10px] leading-tight text-primary-foreground">
						{otpCount}
					</span>
				) : null}
				{item.to === '/chat' && chatUnread > 0 ? (
					<span className="absolute top-1.5 right-2 rounded-full bg-primary px-1 text-[10px] leading-tight text-primary-foreground">
						{chatUnread > 99 ? '99+' : chatUnread}
					</span>
				) : null}
				{item.to === '/transfer' && transferActive ? (
					<span className="absolute top-2 right-2.5 h-2 w-2 rounded-full bg-primary" />
				) : null}
			</NavLink>
		)
	}

	return (
		<aside className="flex w-[74px] shrink-0 flex-col items-center justify-between border-r border-border bg-sidebar/70 px-1.5 py-3 select-none">
			<nav className="flex w-full flex-col items-center gap-1.5">
				{workspaceItems.map(renderLink)}
			</nav>
			<div className="flex w-full flex-col items-center gap-1.5 border-t border-border pt-2.5">
				{systemItems.map(renderLink)}
			</div>
		</aside>
	)
}

export function MobileWorkbenchBottomNav() {
	const { t } = useTranslation()
	const location = useLocation()
	const chatUnread = useChatStore((s) => s.totalUnread)
	const { isSharing, isTransporting } = useSenderContext()
	const { isReceiving } = useReceiverContext()

	if (!IS_TAURI || !IS_MOBILE) return null

	const transferActive = isSharing || isTransporting || isReceiving

	const items: NavEntry[] = [
		{
			to: '/',
			labelKey: 'common:nav.overview',
			icon: LayoutGrid,
			end: true,
		},
		{
			to: '/transfer',
			labelKey: 'common:nav.transfer',
			icon: ArrowLeftRight,
		},
		{
			to: '/chat',
			labelKey: 'common:nav.chat',
			icon: MessageSquare,
		},
		{
			to: '/history',
			labelKey: 'common:nav.history',
			icon: History,
		},
		{
			to: '/settings',
			labelKey: 'common:nav.settings',
			icon: Settings,
			matchPrefix: '/settings',
		},
	]

	return (
		<nav
			className="grid grid-cols-5 border-t border-border bg-background/85 backdrop-blur-md shrink-0"
			style={{
				paddingBottom: 'var(--safe-area-bottom)',
				paddingLeft: 'var(--safe-area-left)',
				paddingRight: 'var(--safe-area-right)',
			}}
		>
			{items.map((item) => {
				const Icon = item.icon
				const isPrefixMatch = item.matchPrefix
					? location.pathname.startsWith(item.matchPrefix)
					: false

				return (
					<NavLink
						key={item.to}
						to={item.to}
						end={item.end}
						className={({ isActive }) => {
							const active = isActive || isPrefixMatch
							return cn(
								'relative flex flex-col items-center justify-center gap-1 py-2 text-xs transition-colors',
								active
									? 'text-primary font-medium'
									: 'text-muted-foreground hover:text-foreground'
							)
						}}
					>
						<Icon className="h-4 w-4" />
						<span>{t(item.labelKey)}</span>
						{item.to === '/transfer' && transferActive ? (
							<span className="absolute top-1.5 right-4 h-2 w-2 rounded-full bg-primary" />
						) : null}
						{item.to === '/chat' && chatUnread > 0 ? (
							<span className="absolute top-1 right-3 rounded-full bg-primary px-1 text-[10px] leading-tight text-primary-foreground">
								{chatUnread > 99 ? '99+' : chatUnread}
							</span>
						) : null}
					</NavLink>
				)
			})}
		</nav>
	)
}
