import { Loader2, Radio, ShieldCheck } from 'lucide-react'
import { useEffect, useMemo } from 'react'
import { Link } from 'react-router-dom'
import { useTranslation } from '@/i18n'
import { deviceTypeIcon } from '@/lib/device-icon'
import { getPairedSendCounts } from '@/lib/paired-send-counts'
import {
	deviceSubtitle,
	isPairedDeviceActive,
	isTrustedDevice,
	sortPairedDevicesForList,
} from '@/lib/pairing-api'
import { IS_NEARBY_CAPABLE } from '@/lib/platform'
import { listen } from '@/lib/platform-api'
import { startNearbyListeners, useNearbyStore } from '@/store/nearby-store'
import { Badge } from '../ui/badge'
import { Button } from '../ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '../ui/frame'
import { useSenderContext } from './SenderProvider'

/**
 * Persistent Paired Devices card inside `/transfer`, showing online status,
 * Trusted (auto-accept) badge, and one-click send (auto-starts sharing if files
 * are selected).
 */
export function TransferPairedDevicesCard() {
	const { t } = useTranslation()
	const {
		pairedDevices,
		pairedInviteStatus,
		isNodeReady,
		isNodeStatusPending,
		selectedPaths,
		ticket,
		isLoading,
		sendToPairedDevice,
		sendToNearbyDevice,
	} = useSenderContext()

	const nearbyDevices = useNearbyStore((s) => s.devices)
	const nearbyUnavailable = useNearbyStore((s) => s.unavailableReason)
	const hydrateNearby = useNearbyStore((s) => s.hydrate)

	useEffect(() => {
		if (!IS_NEARBY_CAPABLE) return

		let disposed = false
		let unlistenNearby: (() => void) | undefined
		let unlistenPaired: (() => void) | undefined

		void hydrateNearby()
		void startNearbyListeners().then((stop) => {
			if (disposed) stop()
			else unlistenNearby = stop
		})
		void listen('device-paired', () => void hydrateNearby()).then((stop) => {
			if (disposed) stop()
			else unlistenPaired = stop
		})

		return () => {
			disposed = true
			unlistenNearby?.()
			unlistenPaired?.()
		}
	}, [hydrateNearby])

	const sortedDevices = useMemo(
		() => sortPairedDevicesForList(pairedDevices, getPairedSendCounts()),
		[pairedDevices]
	)

	const activeCount = useMemo(
		() =>
			sortedDevices.filter((d) => isPairedDeviceActive(d) && d.online).length,
		[sortedDevices]
	)

	const hasFilesOrTicket = selectedPaths.length > 0 || Boolean(ticket)
	const anotherInviteInFlight = (endpointId: string) =>
		Object.entries(pairedInviteStatus).some(
			([id, status]) =>
				id !== endpointId && (status === 'sending' || status === 'sent')
		)

	return (
		<Frame className="w-full">
			<FrameHeader className="flex-row items-center justify-between gap-2">
				<div>
					<FrameTitle>{t('common:transfer.pairedPanel.title')}</FrameTitle>
					<FrameDescription>
						{t('common:transfer.pairedPanel.subtitle', {
							online: activeCount,
							total: sortedDevices.length,
						})}
					</FrameDescription>
				</div>
				<Link
					to="/settings/devices"
					className="text-xs text-primary hover:underline shrink-0"
				>
					{t('common:transfer.pairedPanel.manage')}
				</Link>
			</FrameHeader>
			<FramePanel className="space-y-2.5">
				{isNodeStatusPending && sortedDevices.length === 0 ? (
					<div className="flex items-center justify-center py-6 text-xs text-muted-foreground gap-2">
						<Loader2 className="h-3.5 w-3.5 animate-spin" />
						<span>{t('common:sender.pairedDevices.loading')}</span>
					</div>
				) : sortedDevices.length === 0 ? (
					<div className="rounded-[14px] border border-dashed border-border/80 bg-muted/20 px-4 py-6 text-center text-xs text-muted-foreground space-y-1.5">
						<p className="font-medium text-foreground">
							{t('common:sender.sharingActive.devices.emptyTitle')}
						</p>
						<p>{t('common:sender.sharingActive.devices.emptyHint')}</p>
						<Link
							to="/settings/devices"
							className="inline-block font-medium text-primary hover:underline underline-offset-2"
						>
							{t('common:sender.sharingActive.devices.manageInSettings')}
						</Link>
					</div>
				) : (
					<div className="space-y-2 max-h-[360px] overflow-y-auto pr-0.5">
						{sortedDevices.map((device) => {
							const Icon = deviceTypeIcon(device.device_type)
							const active = isPairedDeviceActive(device)
							const inviteStatus = pairedInviteStatus[device.endpoint_id]
							const isSending = inviteStatus === 'sending'
							const isSent = inviteStatus === 'sent'
							const trusted = isTrustedDevice(device)
							const disabled =
								!isNodeReady ||
								!active ||
								!device.online ||
								!hasFilesOrTicket ||
								isLoading ||
								isSending ||
								isSent ||
								anotherInviteInFlight(device.endpoint_id)

							const buttonLabel = isSending
								? t('common:sender.pairedDevices.sending')
								: isSent
									? t('common:transfer.pairedPanel.sent')
									: !device.online
										? t('common:transfer.pairedPanel.offline')
										: t('common:sender.pairedDevices.send')

							return (
								<div
									key={device.endpoint_id}
									className="flex items-center justify-between gap-2.5 rounded-[14px] border border-border/70 bg-muted/25 px-3 py-2.5 text-xs transition-colors hover:bg-muted/45"
								>
									<div className="flex items-center gap-2.5 min-w-0">
										<div className="relative flex h-9 w-9 shrink-0 items-center justify-center rounded-[10px] border border-border/75 bg-card text-foreground/80 shadow-2xs">
											<Icon className="h-4 w-4" />
											<span
												className={`absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2 border-card ${
													active && device.online
														? 'bg-[#34c759] dark:bg-[#30d158]'
														: 'bg-muted-foreground/40'
												}`}
											/>
										</div>
										<div className="min-w-0">
											<div className="flex items-center gap-1.5">
												<span className="truncate font-medium text-foreground">
													{device.display_name}
												</span>
												{trusted ? (
													<Badge variant="success" size="sm" className="gap-1">
														<ShieldCheck className="h-3 w-3" />
														{t('common:transfer.pairedPanel.trusted')}
													</Badge>
												) : null}
											</div>
											<p className="truncate text-[11.5px] text-muted-foreground">
												{deviceSubtitle(device)}
											</p>
										</div>
									</div>

									<Button
										type="button"
										size="sm"
										variant={
											isSent ? 'secondary' : !disabled ? 'default' : 'outline'
										}
										disabled={disabled}
										onClick={() => void sendToPairedDevice(device.endpoint_id)}
										className="shrink-0"
									>
										{isSending ? (
											<Loader2 className="h-3.5 w-3.5 animate-spin mr-1" />
										) : null}
										{buttonLabel}
									</Button>
								</div>
							)
						})}
					</div>
				)}

				{sortedDevices.length > 0 && !hasFilesOrTicket ? (
					<p className="text-xs text-muted-foreground pt-1">
						{t('common:transfer.pairedPanel.selectFilesHint')}
					</p>
				) : null}

				{IS_NEARBY_CAPABLE ? (
					<div className="pt-2.5 border-t border-border/70 space-y-2">
						<div className="flex items-center justify-between gap-2 text-xs text-muted-foreground">
							<span className="inline-flex items-center gap-1.5 font-medium">
								<Radio className="h-3.5 w-3.5" />
								{t('common:sender.sharingActive.devices.nearbySection')}
							</span>
						</div>
						{nearbyUnavailable ? (
							<p className="rounded-[14px] border border-dashed border-border/80 bg-muted/20 px-3 py-3 text-center text-xs text-muted-foreground">
								{nearbyUnavailable}
							</p>
						) : nearbyDevices.length === 0 ? (
							<p className="rounded-[14px] border border-dashed border-border/80 bg-muted/20 px-3 py-3 text-center text-xs text-muted-foreground">
								{t('common:sender.sharingActive.devices.nearbyEmpty')}
							</p>
						) : (
							<div className="space-y-1.5 max-h-[180px] overflow-y-auto pr-0.5">
								{nearbyDevices.map((device) => {
									const Icon = deviceTypeIcon(device.deviceType)
									const inviteStatus = pairedInviteStatus[device.endpointId]
									const isSending = inviteStatus === 'sending'
									const isSent = inviteStatus === 'sent'
									const label =
										device.identified && device.displayName
											? device.displayName
											: `${device.endpointId.slice(0, 8)}…`
									const disabled =
										!isNodeReady ||
										!hasFilesOrTicket ||
										isLoading ||
										isSending ||
										isSent ||
										anotherInviteInFlight(device.endpointId)
									const buttonLabel = isSending
										? t('common:sender.pairedDevices.sending')
										: isSent
											? t('common:transfer.pairedPanel.sent')
											: t('common:sender.pairedDevices.send')

									return (
										<div
											key={device.endpointId}
											className="flex items-center justify-between gap-2.5 rounded-[14px] border border-border/70 bg-muted/25 px-3 py-2.5 text-xs transition-colors hover:bg-muted/45"
										>
											<div className="flex items-center gap-2.5 min-w-0">
												<div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[10px] border border-border/75 bg-card text-foreground/80 shadow-2xs">
													<Icon className="h-4 w-4" />
												</div>
												<div className="flex items-center gap-1.5 min-w-0">
													<span className="truncate font-medium text-foreground">
														{label}
													</span>
													<Badge
														variant="warning"
														size="sm"
														className="shrink-0"
													>
														{t('common:settings.devices.nearby.unverified')}
													</Badge>
												</div>
											</div>
											<Button
												type="button"
												size="sm"
												variant={
													isSent
														? 'secondary'
														: !disabled
															? 'default'
															: 'outline'
												}
												disabled={disabled}
												onClick={() =>
													void sendToNearbyDevice(device.endpointId)
												}
												className="shrink-0"
											>
												{isSending ? (
													<Loader2 className="h-3.5 w-3.5 animate-spin mr-1" />
												) : null}
												{buttonLabel}
											</Button>
										</div>
									)
								})}
							</div>
						)}
					</div>
				) : null}
			</FramePanel>
		</Frame>
	)
}
