import { History } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import {
	Tabs,
	TabsContent,
	TabsList,
	TabsTrigger,
} from '@/components/animate-ui/components/tabs'
import * as SingleLayoutPage from '@/components/common/SingleLayoutPage'
import { Receiver } from '@/components/receiver/Receiver'
import { Sender } from '@/components/sender/Sender'
import { TransferPairedDevicesCard } from '@/components/sender/TransferPairedDevicesCard'
import { Frame, FrameHeader, FramePanel } from '@/components/ui/frame'
import { useTranslation } from '@/i18n'
import { IS_PAIRING_CAPABLE, IS_TAURI } from '@/lib/platform'
import { useTransferTabStore } from '@/store/transfer-tab-store'

export function IndexPage() {
	const [activeTab, setActiveTab] = useState<'send' | 'receive'>('send')
	const [isSharing, setIsSharing] = useState(false)
	const [isReceiving, setIsReceiving] = useState(false)
	const { t } = useTranslation()

	const requestedTab = useTransferTabStore((state) => state.requestedTab)
	const clearRequestedTab = useTransferTabStore(
		(state) => state.clearRequestedTab
	)

	useEffect(() => {
		if (requestedTab) {
			setActiveTab(requestedTab)
			clearRequestedTab()
		}
	}, [requestedTab, clearRequestedTab])

	const handleSwitchToSendTab = useCallback(() => {
		setActiveTab('send')
	}, [])

	const transferCard = (
		<Frame>
			<Tabs
				value={activeTab}
				onValueChange={(v) => setActiveTab(v as 'send' | 'receive')}
			>
				<FrameHeader>
					<TabsList className="w-full">
						<TabsTrigger disabled={isReceiving} value="send">
							{t('common:send')}
						</TabsTrigger>
						<TabsTrigger disabled={isSharing} value="receive">
							{t('common:receive')}
						</TabsTrigger>
					</TabsList>
				</FrameHeader>
				<FramePanel>
					<TabsContent
						forceMount
						value="send"
						className="data-[state=inactive]:hidden"
					>
						<Sender
							onTransferStateChange={setIsSharing}
							isReceiving={isReceiving}
							onSwitchToSendTab={handleSwitchToSendTab}
						/>
					</TabsContent>
					<TabsContent
						forceMount
						value="receive"
						className="data-[state=inactive]:hidden"
					>
						<Receiver onTransferStateChange={setIsReceiving} />
					</TabsContent>
				</FramePanel>
			</Tabs>
		</Frame>
	)

	if (!IS_TAURI) {
		return (
			<SingleLayoutPage.SingleLayoutPage>
				<div className="max-w-2xl mx-auto w-full pt-8 sm:pt-0">
					{transferCard}
				</div>
			</SingleLayoutPage.SingleLayoutPage>
		)
	}

	return (
		<div className="mx-auto w-full max-w-5xl flex-1 overflow-y-auto pb-6 pt-[calc(1.25rem+var(--safe-area-top))] pl-[calc(1rem+var(--safe-area-left))] pr-[calc(1rem+var(--safe-area-right))] sm:pl-[calc(1.5rem+var(--safe-area-left))] sm:pr-[calc(1.5rem+var(--safe-area-right))] space-y-4">
			<div className="flex items-center justify-end">
				<Link
					to="/history"
					className="inline-flex items-center gap-1.5 rounded-full border border-border/80 bg-card/90 px-3 py-1.5 text-xs font-medium text-muted-foreground shadow-2xs hover:text-foreground hover:border-border hover:bg-card transition-all"
				>
					<History className="h-3.5 w-3.5" />
					<span>{t('common:nav.history')}</span>
				</Link>
			</div>
			<div
				className={
					IS_PAIRING_CAPABLE
						? 'grid grid-cols-1 lg:grid-cols-5 gap-5 items-start'
						: 'max-w-2xl mx-auto w-full'
				}
			>
				<div className={IS_PAIRING_CAPABLE ? 'lg:col-span-3' : 'w-full'}>
					{transferCard}
				</div>
				{IS_PAIRING_CAPABLE ? (
					<div className="lg:col-span-2">
						<TransferPairedDevicesCard />
					</div>
				) : null}
			</div>
		</div>
	)
}
