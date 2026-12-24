import { Search } from 'lucide-react'
import { useEffect } from 'react'
import { Outlet, useNavigate } from 'react-router-dom'
import { toastManager } from '@/components/ui/toast'
import { useIsWindowsPortable } from '@/hooks/use-windows-portable'
import { useTranslation } from '@/i18n'
import { COMMAND_PALETTE_OPEN_EVENT } from '@/lib/command-palette'
import {
	IS_ANDROID,
	IS_DESKTOP,
	IS_LINUX,
	IS_MACOS,
	IS_MAIL_WATCHER_SUPPORTED,
	IS_MOBILE,
	IS_PAIRING_CAPABLE,
	IS_TAURI,
	IS_UPDATER_AVAILABLE,
	IS_WEB,
	IS_WINDOWS,
	SHOW_KVM_SETTINGS,
} from '@/lib/platform'
import { invoke, listen, listenForReceiveLinks } from '@/lib/platform-api'
import { ticketFromReceiveLink } from '@/lib/receive-link'
import { relayFallbackToastDescriptionKey } from '@/lib/relay-fallback-toast'
import { cn } from '@/lib/utils'
import { useSenderStore } from '@/store/sender-store'
import { useTransferTabStore } from '@/store/transfer-tab-store'
import { useAutostartFirstRun } from '../../hooks/useAutostartFirstRun'
import { useTrayLabels } from '../../hooks/useTrayLabels'
import { AppFooter } from '../AppFooter'
import { GlobalCommandPalette } from '../command/GlobalCommandPalette'
import { FloatingBallBridge } from '../floating/FloatingBallBridge'
import { ChatGlobalSync } from '../chat/ChatGlobalSync'
import { AppUpdater } from '../common/AppUpdater'
import { OtpGlobalSync } from '../otp/OtpGlobalSync'
import { DeviceNodeSync } from '../pairing/DeviceNodeSync'
import { NearbyInviteDialog } from '../pairing/NearbyInviteDialog'
import { NearbyPairRequestDialog } from '../pairing/NearbyPairRequestDialog'
import { NearbyVerificationDialog } from '../pairing/NearbyVerificationDialog'
import { PairedInviteDialog } from '../pairing/PairedInviteDialog'
import {
	ReceiverProvider,
	useReceiverContext,
} from '../receiver/ReceiverProvider'
import { SenderProvider } from '../sender/SenderProvider'
import { WindowsContextMenuSync } from '../settings/system-tray/context-menu-toggle'
import { KvmGlobalAuthHost } from '../settings/kvm/KvmGlobalAuthHost'
import { TitleBar } from '../TitleBar'
import {
	DesktopWorkbenchRail,
	MobileWorkbenchBottomNav,
	WorkbenchTopTransferPill,
} from './AppShellNav'

function GlobalTransferIntentSync() {
	const { t } = useTranslation()
	const navigate = useNavigate()
	const { handleTicketChange } = useReceiverContext()
	const setSelectedPath = useSenderStore((state) => state.setSelectedPath)
	const setPathType = useSenderStore((state) => state.setPathType)
	const requestTab = useTransferTabStore((state) => state.requestTab)

	useEffect(() => {
		const applyReceiveLink = (url: string) => {
			const ticket = ticketFromReceiveLink(url)
			if (!ticket) return
			handleTicketChange(ticket)
			requestTab('receive')
			if (IS_TAURI) {
				navigate('/transfer')
			}
		}

		const unlisten = listenForReceiveLinks(applyReceiveLink)
		return () => {
			void unlisten.then((stop) => stop())
		}
	}, [handleTicketChange, navigate, requestTab])

	useEffect(() => {
		const applyIntent = async (path: string) => {
			setSelectedPath(path)
			requestTab('send')
			if (IS_TAURI) {
				navigate('/transfer')
			}
			try {
				const type = await invoke<string>('check_path_type', { path })
				setPathType(type as 'file' | 'directory')
			} catch {
				setPathType(null)
			}
		}

		invoke<string | null>('check_launch_intent')
			.then((path) => {
				if (path) void applyIntent(path)
			})
			.catch((e) => console.error('Failed to check launch intent:', e))

		const unlistenPromise = listen<string>('launch-intent', (event) => {
			if (event.payload) void applyIntent(event.payload)
		})

		const unlistenFellBackPromise = listen<string>(
			'relay-fell-back',
			(event) => {
				const descriptionKey = relayFallbackToastDescriptionKey(event.payload)
				if (!descriptionKey) return

				toastManager.add({
					title: t('footer.relay.fellBackToastTitle'),
					description: t(descriptionKey),
					type: 'warning',
				})
			}
		)

		return () => {
			void unlistenPromise.then((unlisten) => unlisten())
			void unlistenFellBackPromise.then((unlisten) => unlisten())
		}
	}, [navigate, requestTab, setPathType, setSelectedPath, t])

	return null
}

export function RootLayout() {
	const { t } = useTranslation('common')
	const { data: isWindowsPortable = false } = useIsWindowsPortable()
	useTrayLabels()
	useAutostartFirstRun()

	return (
		<SenderProvider>
			<ReceiverProvider>
				<GlobalTransferIntentSync />
				{IS_UPDATER_AVAILABLE && !isWindowsPortable && <AppUpdater />}
				{IS_WINDOWS && <WindowsContextMenuSync />}
				{IS_PAIRING_CAPABLE && <DeviceNodeSync />}
				{IS_PAIRING_CAPABLE && <PairedInviteDialog />}
				{IS_PAIRING_CAPABLE && <NearbyInviteDialog />}
				{IS_PAIRING_CAPABLE && <NearbyPairRequestDialog />}
				{IS_PAIRING_CAPABLE && <NearbyVerificationDialog />}
				{IS_PAIRING_CAPABLE && <ChatGlobalSync />}
				{IS_MAIL_WATCHER_SUPPORTED && <OtpGlobalSync />}
				{IS_DESKTOP && <FloatingBallBridge />}
				{IS_TAURI && SHOW_KVM_SETTINGS && <KvmGlobalAuthHost />}
				<GlobalCommandPalette />
				<main
					className={
						IS_WEB
							? 'h-full flex flex-col relative glass-background select-none overflow-hidden'
							: 'h-dvh flex flex-col relative glass-background select-none overflow-hidden'
					}
					style={
						IS_MOBILE
							? { height: 'var(--app-viewport-height, 100dvh)' }
							: undefined
					}
				>
					{IS_LINUX && !IS_ANDROID && <TitleBar title={t('appTitle')} />}

					{IS_MACOS && (
						<div
							className="h-9 shrink-0 flex items-center justify-end gap-2 px-4 border-b border-border/60 apple-vibrancy"
							data-tauri-drag-region
						>
							<WorkbenchTopTransferPill />
							<button
								type="button"
								onClick={() =>
									window.dispatchEvent(new Event(COMMAND_PALETTE_OPEN_EVENT))
								}
								aria-label={t('common:commandPalette.placeholder')}
								title={t('common:commandPalette.placeholder')}
								className="inline-flex items-center gap-1.5 h-6 rounded-full border border-[var(--glass-border)] bg-foreground/[0.045] hover:bg-foreground/[0.08] px-2.5 text-[11px] text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
							>
								<Search className="h-3 w-3" />
								<kbd className="font-sans text-[10px] tracking-tight opacity-80">
									⌘K
								</kbd>
							</button>
						</div>
					)}

					{IS_TAURI ? (
						<div className="flex flex-1 min-h-0">
							<DesktopWorkbenchRail />
							<div className="content-plane flex flex-1 min-w-0 min-h-0 flex-col">
								{!IS_MACOS ? (
									<div
										className={cn(
											'flex justify-end items-center gap-2 px-4 pt-2 empty:hidden',
											IS_MOBILE &&
												'pt-[calc(0.5rem+var(--safe-area-top))] pr-[calc(1rem+var(--safe-area-right))]'
										)}
									>
										<WorkbenchTopTransferPill />
										{IS_DESKTOP ? (
											<button
												type="button"
												onClick={() =>
													window.dispatchEvent(
														new Event(COMMAND_PALETTE_OPEN_EVENT)
													)
												}
												aria-label={t('common:commandPalette.placeholder')}
												title={t('common:commandPalette.placeholder')}
												className="inline-flex items-center gap-1.5 h-6 rounded-full border border-[var(--glass-border)] bg-foreground/[0.045] hover:bg-foreground/[0.08] px-2.5 text-[11px] text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
											>
												<Search className="h-3 w-3" />
												<kbd className="font-sans text-[10px] tracking-tight opacity-80">
													Ctrl+K
												</kbd>
											</button>
										) : null}
									</div>
								) : null}
								<Outlet />
							</div>
						</div>
					) : (
						<Outlet />
					)}

					<MobileWorkbenchBottomNav />
					{!(IS_TAURI && IS_MOBILE) ? <AppFooter /> : null}
				</main>
			</ReceiverProvider>
		</SenderProvider>
	)
}
