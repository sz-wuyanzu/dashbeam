import { StopCircleIcon } from 'lucide-react'
import { type ReactNode, useEffect } from 'react'
import { useDragDrop } from '../../hooks/useDragDrop'
import { useSenderContext } from './SenderProvider'
import { useTranslation } from '../../i18n/react-i18next-compat'
import { useSenderStore } from '../../store/sender-store'
import { TransferSuccessScreen } from '../common/TransferSuccessScreen'
import {
	AlertDialog,
	AlertDialogClose,
	AlertDialogContent,
	AlertDialogDescription,
	AlertDialogFooter,
	AlertDialogHeader,
	AlertDialogTitle,
} from '../ui/alert-dialog'
import { Button } from '../ui/button'
import { DragDrop } from './DragDrop'
import { ShareActionCard } from './ShareActionCard'
import { SharingActiveCard } from './SharingActiveCard'

interface SenderProps {
	onTransferStateChange: (isSharing: boolean) => void
	isReceiving?: boolean
	onSwitchToSendTab?: () => void
}

function SuccessDropTarget({
	onFileSelect,
	onFilesSelect,
	dropEnabled,
	onNativeDropBeforeSelect,
	children,
}: {
	onFileSelect: (path: string, pathType?: 'file' | 'directory') => Promise<void>
	onFilesSelect: (
		paths: string[],
		pathType?: 'file' | 'directory'
	) => Promise<void>
	dropEnabled: boolean
	onNativeDropBeforeSelect?: () => void
	children: ReactNode
}) {
	const { isDragActive, dropzoneDragProps } = useDragDrop(
		onFileSelect,
		onFilesSelect,
		{
			enabled: dropEnabled,
			onNativeDropBeforeSelect,
		}
	)

	return (
		<div
			className={`flex-1 flex flex-col rounded-2xl transition-all duration-200 ${
				isDragActive ? 'ring-2 ring-primary/60 bg-primary/[0.04]' : ''
			}`}
			{...dropzoneDragProps}
		>
			{children}
		</div>
	)
}

export function Sender({
	onTransferStateChange,
	isReceiving = false,
	onSwitchToSendTab,
}: SenderProps) {
	const {
		viewState,
		isSharing,
		isTransporting,
		ticket,
		selectedPaths,
		selectedPath,
		pathType,
		isLoading,
		copySuccess,
		alertDialog,
		transferMetadata,
		transferProgress,
		isBroadcastMode,
		activeConnectionCount,
		pairedDevices,
		isNodeReady,
		isNodeStatusPending,
		pairedInviteStatus,
		onInvitePairedDevice,
		onInviteNearbyDevice,
		handleFileSelect,
		handleFilesSelect,
		clearSelectedPath,
		removeSelectedPath,
		startSharing,
		stopSharing,
		retryTransfer,
		copyTicket,
		closeAlert,
		resetForNewTransfer,
	} = useSenderContext()

	const { t } = useTranslation()
	const setIsBroadcastMode = useSenderStore((state) => state.setIsBroadcastMode)

	useEffect(() => {
		onTransferStateChange(isSharing)
	}, [isSharing, onTransferStateChange])

	// Reset broadcast mode to false when idle screen is shown
	useEffect(() => {
		if (viewState === 'IDLE' && isBroadcastMode) {
			setIsBroadcastMode(false)
		}
	}, [viewState, isBroadcastMode, setIsBroadcastMode])

	return (
		<div className="p-0 sm:p-6 space-y-6 relative h-[65dvh] sm:h-112 overflow-y-auto flex flex-col">
			{/* IDLE state: Show file selection UI */}
			{viewState === 'IDLE' && (
				<>
					<div className="text-center">
						<h2 className="text-xl font-semibold mb-2">
							{t('common:sender.title')}
						</h2>
						<p className="text-sm text-muted-foreground">
							{t('common:sender.subtitle')}
						</p>
					</div>
					<div className="space-y-4 flex-1 flex flex-col">
						<DragDrop
							onFileSelect={handleFileSelect}
							onFilesSelect={handleFilesSelect}
							selectedPaths={selectedPaths}
							selectedPath={selectedPath}
							isLoading={isLoading}
							onClearSelection={clearSelectedPath}
							onRemoveSelectedPath={removeSelectedPath}
							dropEnabled={!isReceiving}
							onNativeDropBeforeSelect={onSwitchToSendTab}
						/>

						<ShareActionCard
							selectedPaths={selectedPaths}
							selectedPath={selectedPath}
							isLoading={isLoading}
							onStartSharing={startSharing}
						/>
					</div>
				</>
			)}

			{/* SUCCESS state: Show transfer success screen (only in non-broadcast mode) */}
			{viewState === 'SUCCESS' && transferMetadata && !isBroadcastMode && (
				<SuccessDropTarget
					onFileSelect={handleFileSelect}
					onFilesSelect={handleFilesSelect}
					dropEnabled={!isReceiving}
					onNativeDropBeforeSelect={onSwitchToSendTab}
				>
					<TransferSuccessScreen
						metadata={transferMetadata}
						onDone={resetForNewTransfer}
						onRetry={
							transferMetadata.wasFailed && selectedPaths.length > 0
								? () => void retryTransfer()
								: undefined
						}
					/>
				</SuccessDropTarget>
			)}

			{/* SHARING or TRANSPORTING state: Show active sharing UI */}
			{/* In broadcast mode, only show SHARING state (skip TRANSPORTING) */}
			{(((viewState === 'SHARING' || viewState === 'TRANSPORTING') &&
				!isBroadcastMode) ||
				(viewState === 'SHARING' && isBroadcastMode)) && (
				<div className="flex-1 flex flex-col">
					<SharingActiveCard
						isSharing={isSharing}
						isLoading={isLoading}
						isTransporting={isTransporting && !isBroadcastMode}
						isCompleted={false}
						selectedPaths={selectedPaths}
						selectedPath={selectedPath}
						pathType={pathType}
						ticket={ticket}
						copySuccess={copySuccess}
						transferProgress={transferProgress}
						isBroadcastMode={isBroadcastMode}
						activeConnectionCount={activeConnectionCount}
						pairedDevices={pairedDevices}
						isNodeReady={isNodeReady}
						isNodeStatusPending={isNodeStatusPending}
						pairedInviteStatus={pairedInviteStatus}
						onInvitePairedDevice={onInvitePairedDevice}
						onInviteNearbyDevice={onInviteNearbyDevice}
						onStartSharing={startSharing}
						onStopSharing={stopSharing}
						onCopyTicket={copyTicket}
						onSetBroadcast={setIsBroadcastMode}
					/>
				</div>
			)}

			{/* Fallback: Show debug info if no view matches */}
			{viewState !== 'IDLE' &&
				viewState !== 'SUCCESS' &&
				viewState !== 'SHARING' &&
				viewState !== 'TRANSPORTING' && (
					<div className="text-center p-4 border border-red-500">
						<p className="text-red-500 font-bold">
							Unexpected view state: {viewState}
						</p>
						<p className="text-sm">
							isSharing={String(isSharing)}, isTransporting=
							{String(isTransporting)}
						</p>
					</div>
				)}

			<AlertDialog open={alertDialog.isOpen} onOpenChange={closeAlert}>
				<AlertDialogContent>
					<AlertDialogHeader>
						<AlertDialogTitle>{alertDialog.title}</AlertDialogTitle>
						<AlertDialogDescription>
							{alertDialog.description}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogClose
							onClick={closeAlert}
							render={
								<Button variant="secondary" size="sm">
									{t('common:cancel')}
								</Button>
							}
						/>
						<AlertDialogClose
							onClick={() => {
								stopSharing()
								closeAlert()
							}}
							render={
								<Button size="sm">
									{t('common:sender.stopSharing')}
									<StopCircleIcon />
								</Button>
							}
						/>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>
		</div>
	)
}
