import { buttonVariants } from './ui/button'
import {
	CoffeeIcon,
	GithubIcon,
	GlobeIcon,
	MonitorSmartphone,
	SettingsIcon,
} from 'lucide-react'
import { useTranslation } from '@/i18n'
import {
	DONATE_LINK,
	GITHUB_REPO_LINK,
	VERSION_DISPLAY,
	WEBSITE_LINK,
} from '@/lib/version'
import { Separator } from './ui/separator'
import { Link } from 'react-router-dom'
import { handleExternalLinkClick } from '@/lib/openExternalUrl'
import { IS_PAIRING_CAPABLE, IS_TAURI } from '@/lib/platform'
import { cn } from '@/lib/utils'
import { useAppSettingStore } from '@/store/app-setting'
import { useSenderStore } from '@/store/sender-store'
import { RelayStatusButton } from './RelayStatusButton'

const CONTACTS = [
	{
		link: GITHUB_REPO_LINK,
		icon: <GithubIcon />,
		'aria-label': 'Github source code',
	},
	{
		link: DONATE_LINK,
		icon: <CoffeeIcon />,
		'aria-label': 'Buy me a coffee',
	},
	{
		link: WEBSITE_LINK,
		icon: <GlobeIcon />,
		'aria-label': 'DashBeam website',
	},
]

export function AppFooter() {
	const { t } = useTranslation()
	const isSharing = useSenderStore(
		(s) => s.viewState === 'SHARING' || s.viewState === 'TRANSPORTING'
	)
	const showRelayStatus = useAppSettingStore((s) => s.showRelayStatus)

	return (
		<div
			className="w-full min-h-9 items-center flex bg-background/72 border-t border-border/70 backdrop-blur-xl"
			style={{
				paddingTop: '0.375rem',
				paddingBottom: 'calc(0.375rem + var(--safe-area-bottom))',
				paddingLeft: 'calc(1rem + var(--safe-area-left))',
				paddingRight: 'calc(1rem + var(--safe-area-right))',
			}}
		>
			<div className="gap-1.5 flex-1 w-full flex items-center">
				<span className="text-xs font-medium tabular-nums text-muted-foreground/85 ml-0.5">
					{VERSION_DISPLAY}
				</span>
				<Separator
					className="hidden h-4 sm:block opacity-60"
					orientation="vertical"
				/>

				{CONTACTS.map((contact) => (
					<a
						key={contact.link}
						href={contact.link}
						onClick={(event) => handleExternalLinkClick(event, contact.link)}
						target="_blank"
						rel="noopener noreferrer"
						aria-label={contact['aria-label']}
						className={cn(
							buttonVariants({
								size: 'icon-xs',
								variant: 'ghost',
							}),
							'hidden sm:inline-flex text-muted-foreground hover:text-foreground'
						)}
					>
						{contact.icon}
					</a>
				))}
			</div>
			<div className="flex flex-1 items-center justify-end gap-1.5">
				{!IS_TAURI && IS_PAIRING_CAPABLE ? (
					isSharing ? (
						<span
							aria-disabled
							className={cn(
								buttonVariants({
									variant: 'ghost',
									size: 'sm',
								}),
								'pointer-events-none opacity-50 text-xs'
							)}
						>
							<MonitorSmartphone />
							{t('common:sender.pairDevice')}
						</span>
					) : (
						<Link
							to="/settings/devices"
							className={cn(
								buttonVariants({
									variant: 'ghost',
									size: 'sm',
								}),
								'text-xs'
							)}
						>
							<MonitorSmartphone />
							{t('common:sender.pairDevice')}
						</Link>
					)
				) : null}
				{showRelayStatus ? <RelayStatusButton /> : null}
				{!IS_TAURI ? (
					isSharing ? (
						<button
							type="button"
							disabled
							aria-label={t('settings.title')}
							className={cn(
								buttonVariants({
									size: 'icon-xs',
									variant: 'ghost',
								}),
								'pointer-events-none opacity-50'
							)}
						>
							<SettingsIcon />
						</button>
					) : (
						<Link
							to="/settings"
							className={buttonVariants({
								size: 'icon-xs',
								variant: 'ghost',
							})}
							aria-label={t('settings.title')}
						>
							<SettingsIcon />
						</Link>
					)
				) : null}
			</div>
		</div>
	)
}
