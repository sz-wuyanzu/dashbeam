import { useCallback, useEffect, useRef, useState } from 'react'
import { useNodeCapability } from '@/hooks/useNodeCapability'
import {
	applyPresencePatch,
	usePairedDeviceEvents,
} from '@/hooks/usePairedDeviceEvents'
import { incrementPairedSendCount } from '@/lib/paired-send-counts'
import {
	type ChatInviteAttachment,
	inviteNearbyDevice,
	invitePairedDevice,
	isPairedDeviceActive,
	listPairedDevices,
	type PairedDevice,
} from '@/lib/pairing-api'
import { IS_PAIRING_CAPABLE } from '@/lib/platform'
import { invoke, listen, type UnlistenFn } from '@/lib/platform-api'
import {
	getWebPreviewErrorMessage,
	isWebPreviewError,
} from '@/lib/web-preview-error'
import { useNearbyStore } from '@/store/nearby-store'
import { useNearbyVerificationStore } from '@/store/nearby-verification-store'
import { toastManager } from '../components/ui/toast'
import { useTranslation } from '../i18n/react-i18next-compat'
import { getDiscoveryConfigArg } from '../lib/discovery'
import { getProxyConfigArg } from '../lib/proxy'
import { getRelayConfigArg } from '../lib/relay'
import { copyTextToClipboard } from '../lib/utils'
import { useSenderStore } from '../store/sender-store'
import type { TransferMetadata, TransferProgress } from '../types/transfer'
import type { AlertType } from '../types/ui'
import {
	parseCompletionPayload,
	parseProgressPayload,
} from '../lib/transfer-events'

export type PairedInviteStatus = 'sending' | 'sent' | 'failed'

export interface SendToPairedOptions {
	chatAttachment?: ChatInviteAttachment | null
	suppressToast?: boolean
	suppressErrorToast?: boolean
	allowMultipleRecipients?: boolean
}

export interface UseSenderReturn {
	// View state (replaces isSharing, isTransporting, isCompleted)
	viewState: 'IDLE' | 'SHARING' | 'TRANSPORTING' | 'SUCCESS'

	// Derived states for backward compatibility
	isSharing: boolean
	isTransporting: boolean
	isCompleted: boolean

	ticket: string | null
	selectedPaths: string[]
	selectedPath: string | null
	pathType: 'file' | 'directory' | null
	isLoading: boolean
	copySuccess: boolean
	alertDialog: any
	transferMetadata: TransferMetadata | null
	transferProgress: TransferProgress | null
	isBroadcastMode: boolean
	activeConnectionCount: number
	pairedDevices: PairedDevice[]
	isNodeReady: boolean
	isNodeStatusPending?: boolean
	pairedInviteStatus: Record<string, PairedInviteStatus>
	onInvitePairedDevice: (
		endpointId: string,
		ticketOverride?: string,
		options?: SendToPairedOptions
	) => Promise<boolean>
	onInviteNearbyDevice: (
		endpointId: string,
		ticketOverride?: string
	) => Promise<boolean>
	/**
	 * One-click send to a paired device: starts sharing first when files are
	 * selected but no ticket has been minted yet, then delivers the invite.
	 */
	sendToPairedDevice: (
		endpointId: string,
		options?: SendToPairedOptions
	) => Promise<boolean>
	/**
	 * Mints a single share ticket (if not already active) and delivers invites
	 * concurrently to multiple paired group members.
	 */
	sendToPairedGroup: (
		endpointIds: string[],
		options?: Omit<SendToPairedOptions, 'allowMultipleRecipients'>,
		onMemberStatus?: (endpointId: string, status: PairedInviteStatus) => void
	) => Promise<Record<string, boolean>>
	/**
	 * One-click pair + send to an unpaired nearby device.
	 */
	sendToNearbyDevice: (endpointId: string) => Promise<boolean>

	handleFileSelect: (
		path: string,
		pathType?: 'file' | 'directory'
	) => Promise<void>
	handleFilesSelect: (
		paths: string[],
		pathType?: 'file' | 'directory'
	) => Promise<void>
	clearSelectedPath: () => void
	removeSelectedPath: (path: string) => void
	startSharing: () => Promise<string | null>
	stopSharing: () => Promise<void>
	retryTransfer: () => Promise<void>
	copyTicket: () => Promise<void>
	showAlert: (title: string, description: string, type?: AlertType) => void
	closeAlert: () => void
	resetForNewTransfer: () => Promise<void>
}

export function useSender(): UseSenderReturn {
	const { t } = useTranslation()

	// Get store state and actions
	const {
		viewState,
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
		setViewState,
		setTicket,
		setSelectedPaths,
		addSelectedPaths,
		removeSelectedPath: removeSelectedPathFromStore,
		setPathType,
		setIsLoading,
		setCopySuccess,
		setTransferMetadata,
		setTransferProgress,
		setIsBroadcastMode,
		showAlert,
		closeAlert,
		resetToIdle,
		resetForBroadcast,
		setActiveConnectionCount,
	} = useSenderStore()

	const [pairedDevices, setPairedDevices] = useState<PairedDevice[]>([])
	const [pairedInviteStatus, setPairedInviteStatus] = useState<
		Record<string, PairedInviteStatus>
	>({})
	const pairedInviteStatusRef = useRef<Record<string, PairedInviteStatus>>({})
	const { isNodeReady, isNodeStatusPending } = useNodeCapability()

	const clearAllInviteStatuses = useCallback(() => {
		pairedInviteStatusRef.current = {}
		setPairedInviteStatus({})
	}, [])

	const setInviteStatus = useCallback(
		(endpointId: string, status: PairedInviteStatus | null) => {
			const prev = pairedInviteStatusRef.current
			let next: Record<string, PairedInviteStatus>
			if (status === null) {
				if (!(endpointId in prev)) return
				next = { ...prev }
				delete next[endpointId]
			} else {
				next = { ...prev, [endpointId]: status }
			}
			pairedInviteStatusRef.current = next
			setPairedInviteStatus(next)
		},
		[]
	)

	const refreshPairedDevices = useCallback(async () => {
		if (!IS_PAIRING_CAPABLE) {
			setPairedDevices([])
			return
		}
		try {
			setPairedDevices(await listPairedDevices())
		} catch (error) {
			console.error('Failed to load paired devices:', error)
		}
	}, [])

	useEffect(() => {
		void refreshPairedDevices()
	}, [refreshPairedDevices])

	useEffect(() => {
		if (!ticket) {
			clearAllInviteStatuses()
		}
	}, [clearAllInviteStatuses, ticket])

	usePairedDeviceEvents({
		onPresence: useCallback((payload) => {
			applyPresencePatch(setPairedDevices, payload)
		}, []),
		onUnpaired: useCallback(() => {}, []),
		onRefresh: refreshPairedDevices,
	})

	// Refs for event listeners
	const latestProgressRef = useRef<TransferProgress | null>(null)
	const transferStartTimeRef = useRef<number | null>(null)
	const progressUpdateIntervalRef = useRef<ReturnType<
		typeof setInterval
	> | null>(null)
	const wasManuallyStoppedRef = useRef(false)
	const selectedPathRef = useRef<string | null>(null)
	const pathTypeRef = useRef<'file' | 'directory' | null>(null)

	useEffect(() => {
		selectedPathRef.current = selectedPath
	}, [selectedPath])

	useEffect(() => {
		pathTypeRef.current = pathType
	}, [pathType])

	useEffect(() => {
		let disposed = false
		let unlistenStart: UnlistenFn | undefined
		let unlistenProgress: UnlistenFn | undefined
		let unlistenComplete: UnlistenFn | undefined
		let unlistenFailed: UnlistenFn | undefined
		let unlistenActiveCount: UnlistenFn | undefined
		let unlistenDevicePaired: UnlistenFn | undefined
		let unlistenInviteResponse: UnlistenFn | undefined

		const safeUnlisten = (unlisten?: UnlistenFn) => {
			if (unlisten) {
				unlisten()
			}
		}

		const setupListeners = async () => {
			const nextUnlistenActiveCount = await listen(
				'active-connection-count',
				(event: any) => {
					try {
						const count = parseInt(event.payload as string, 10)
						if (!Number.isNaN(count)) {
							setActiveConnectionCount(count)
						}
					} catch (error) {
						console.error(
							'Failed to parse active connection count event:',
							error
						)
					}
				}
			)
			if (disposed) {
				nextUnlistenActiveCount()
			} else {
				unlistenActiveCount = nextUnlistenActiveCount
			}

			const nextUnlistenDevicePaired = await listen('device-paired', () => {
				void refreshPairedDevices()
			})
			if (disposed) {
				nextUnlistenDevicePaired()
			} else {
				unlistenDevicePaired = nextUnlistenDevicePaired
			}

			const nextUnlistenInviteResponse = await listen(
				'paired-invite-response',
				(event: { payload: unknown }) => {
					try {
						const payload =
							typeof event.payload === 'string'
								? (JSON.parse(event.payload) as {
										endpoint_id: string
										response: string
									})
								: (event.payload as {
										endpoint_id: string
										response: string
									})
						if (!payload?.endpoint_id) return
						setInviteStatus(payload.endpoint_id, null)
					} catch {
						// Ignore malformed invite response payloads
					}
				}
			)
			if (disposed) {
				nextUnlistenInviteResponse()
			} else {
				unlistenInviteResponse = nextUnlistenInviteResponse
			}

			const nextUnlistenStart = await listen('transfer-started', () => {
				const storeState = useSenderStore.getState()

				transferStartTimeRef.current = Date.now()
				latestProgressRef.current = null

				// In broadcast mode, stay in SHARING state instead of transitioning to TRANSPORTING
				if (storeState.isBroadcastMode) {
					setTransferProgress(null)
					setTransferMetadata(null)
					wasManuallyStoppedRef.current = false

					if (progressUpdateIntervalRef.current) {
						clearInterval(progressUpdateIntervalRef.current)
					}
					progressUpdateIntervalRef.current = setInterval(() => {
						const currentViewState = useSenderStore.getState().viewState
						if (latestProgressRef.current && currentViewState === 'SHARING') {
							setTransferProgress(latestProgressRef.current)
						}
					}, 50)
				} else {
					setViewState('TRANSPORTING')
					setTransferProgress(null)
					setTransferMetadata(null)
					wasManuallyStoppedRef.current = false

					if (progressUpdateIntervalRef.current) {
						clearInterval(progressUpdateIntervalRef.current)
					}
					progressUpdateIntervalRef.current = setInterval(() => {
						const currentViewState = useSenderStore.getState().viewState
						if (
							latestProgressRef.current &&
							currentViewState === 'TRANSPORTING'
						) {
							setTransferProgress(latestProgressRef.current)
						}
					}, 50)
				}
			})
			if (disposed) {
				nextUnlistenStart()
			} else {
				unlistenStart = nextUnlistenStart
			}

			const nextUnlistenProgress = await listen(
				'transfer-progress',
				(event: any) => {
					try {
						const storeState = useSenderStore.getState()
						const canAcceptProgress =
							storeState.viewState === 'TRANSPORTING' ||
							(storeState.isBroadcastMode && storeState.viewState === 'SHARING')
						if (!canAcceptProgress) {
							return
						}

						// The engine already windows the speed and derives the ETA
						// from it; averaging again here only adds lag.
						const progress = parseProgressPayload(event.payload as string)
						if (progress) {
							latestProgressRef.current = progress
						}
					} catch (error) {
						console.error('Failed to parse progress event:', error)
					}
				}
			)
			if (disposed) {
				nextUnlistenProgress()
			} else {
				unlistenProgress = nextUnlistenProgress
			}

			const nextUnlistenComplete = await listen(
				'transfer-completed',
				async (event: any) => {
					const storeState = useSenderStore.getState()

					// Guard: Skip if manually stopped
					if (wasManuallyStoppedRef.current) {
						return
					}

					// Guard: Skip if already reset to IDLE (delayed event after reset)
					if (storeState.viewState === 'IDLE') {
						return
					}

					// Guard: Skip if selectedPath is null in store (already reset)
					if (!storeState.selectedPath) {
						return
					}

					// Guard: Skip stale completion for a non-active transfer session.
					// In normal mode completion is only valid while actively transporting.
					if (
						!storeState.isBroadcastMode &&
						storeState.viewState !== 'TRANSPORTING'
					) {
						return
					}

					if (progressUpdateIntervalRef.current) {
						clearInterval(progressUpdateIntervalRef.current)
						progressUpdateIntervalRef.current = null
					}

					if (latestProgressRef.current) {
						setTransferProgress(latestProgressRef.current)
					}

					await new Promise((resolve) => setTimeout(resolve, 10))

					const endTime = Date.now()
					// Prefer the engine's wire time: the wall clock here also
					// covers connection setup and the completion debounce.
					const completion = parseCompletionPayload(event?.payload)
					const duration =
						completion?.durationMs ??
						(transferStartTimeRef.current
							? endTime - transferStartTimeRef.current
							: 0)

					const currentPath = selectedPathRef.current
					const currentPathType = pathTypeRef.current
					const currentBroadcastMode = storeState.isBroadcastMode

					// Use store's selectedPath as source of truth (not the ref)
					const pathToUse = storeState.selectedPath || currentPath
					if (pathToUse) {
						const fileName = pathToUse.split('/').pop() || 'Unknown'
						const estimatedFileSize = latestProgressRef.current?.totalBytes || 0
						const pathTypeToUse = storeState.pathType || currentPathType
						const itemCount = storeState.selectedPaths.length
						const shouldResolveExactSize = itemCount <= 1

						setTransferMetadata({
							fileName,
							fileSize: estimatedFileSize,
							duration,
							startTime: transferStartTimeRef.current || endTime,
							endTime,
							pathType: pathTypeToUse,
							itemCount,
						})

						// Check if broadcast mode is enabled
						if (currentBroadcastMode) {
							// In broadcast mode: reset to listening state after a brief delay
							// Note: active connection count is now managed by active-connection-count event
							setTimeout(() => {
								resetForBroadcast()
								latestProgressRef.current = null
								transferStartTimeRef.current = null
							}, 2000)
						} else {
							// Normal mode: show success screen
							setViewState('SUCCESS')
							setTransferProgress(null)
						}

						try {
							if (shouldResolveExactSize) {
								const fileSize = await invoke<number>('get_file_size', {
									path: pathToUse,
								})
								// A queued share may already have replaced this session.
								if (useSenderStore.getState().ticket !== storeState.ticket)
									return
								setTransferMetadata({
									fileName,
									fileSize,
									duration,
									startTime: transferStartTimeRef.current || endTime,
									endTime,
									pathType: pathTypeToUse,
									itemCount,
								})
							}
						} catch (error) {
							console.error(
								'[useSender] transfer-completed: failed to get file size:',
								error
							)
						}
					} else {
						// This should never happen now due to guards above, but log if it does
						console.error(
							'[useSender] transfer-completed: no path available to set metadata',
							{
								selectedPathRef: selectedPathRef.current,
								storeSelectedPath: storeState.selectedPath,
								storeViewState: storeState.viewState,
								storeHasMetadata: !!storeState.transferMetadata,
								wasManuallyStopped: wasManuallyStoppedRef.current,
								stackTrace: new Error().stack,
							}
						)
						// Don't set SUCCESS without metadata - just log the error
						// The guards above should prevent this path from being reached
					}
				}
			)
			if (disposed) {
				nextUnlistenComplete()
			} else {
				unlistenComplete = nextUnlistenComplete
			}

			const nextUnlistenFailed = await listen('transfer-failed', async () => {
				const storeState = useSenderStore.getState()

				// Guard: Skip if manually stopped
				if (wasManuallyStoppedRef.current) {
					return
				}

				// Guard: Skip if already reset to IDLE (delayed event after reset)
				if (storeState.viewState === 'IDLE') {
					return
				}

				// Guard: Skip if selectedPath is null in store (already reset)
				if (!storeState.selectedPath) {
					return
				}

				// Guard: Skip stale failed event for a non-active transfer session.
				if (
					!storeState.isBroadcastMode &&
					storeState.viewState !== 'TRANSPORTING'
				) {
					return
				}

				if (progressUpdateIntervalRef.current) {
					clearInterval(progressUpdateIntervalRef.current)
					progressUpdateIntervalRef.current = null
				}

				const currentPath = selectedPathRef.current
				const currentPathType = pathTypeRef.current
				const pathToUse = storeState.selectedPath || currentPath
				const pathTypeToUse = storeState.pathType || currentPathType

				// In broadcast mode, reset to SHARING instead of showing SUCCESS
				if (storeState.isBroadcastMode) {
					// Note: active connection count is now managed by active-connection-count event
					resetForBroadcast()
					latestProgressRef.current = null
					transferStartTimeRef.current = null
					return
				}

				const endTime = Date.now()
				const duration = transferStartTimeRef.current
					? endTime - transferStartTimeRef.current
					: 0

				if (pathToUse) {
					const fileName = pathToUse.split('/').pop() || 'Unknown'
					const itemCount = storeState.selectedPaths.length
					setTransferMetadata({
						fileName,
						fileSize: 0,
						duration,
						startTime: transferStartTimeRef.current || endTime,
						endTime,
						wasFailed: true,
						pathType: pathTypeToUse,
						itemCount,
					})
					setViewState('SUCCESS')
					setTransferProgress(null)
				} else {
					console.warn(
						'[useSender] transfer-failed: NO PATH AVAILABLE - this should not happen due to guards!'
					)
					// Don't set SUCCESS without metadata - guards should prevent this
				}
			})
			if (disposed) {
				nextUnlistenFailed()
			} else {
				unlistenFailed = nextUnlistenFailed
			}
		}

		setupListeners().catch((error) => {
			console.error('Failed to set up event listeners:', error)
		})

		return () => {
			disposed = true
			if (progressUpdateIntervalRef.current) {
				clearInterval(progressUpdateIntervalRef.current)
				progressUpdateIntervalRef.current = null
			}
			safeUnlisten(unlistenStart)
			safeUnlisten(unlistenProgress)
			safeUnlisten(unlistenComplete)
			safeUnlisten(unlistenFailed)
			safeUnlisten(unlistenActiveCount)
			safeUnlisten(unlistenDevicePaired)
			safeUnlisten(unlistenInviteResponse)
			unlistenStart = undefined
			unlistenProgress = undefined
			unlistenComplete = undefined
			unlistenFailed = undefined
			unlistenActiveCount = undefined
			unlistenDevicePaired = undefined
			unlistenInviteResponse = undefined
		}
	}, [
		setViewState,
		setTransferMetadata,
		setTransferProgress,
		resetForBroadcast,
		setActiveConnectionCount,
		refreshPairedDevices,
		setInviteStatus,
	])

	const handleFilesSelect = async (
		paths: string[],
		providedPathType?: 'file' | 'directory'
	) => {
		if (!paths.length) {
			return
		}

		addSelectedPaths(paths)
		const nextSelectedCount = useSenderStore.getState().selectedPaths.length

		if (nextSelectedCount > 1) {
			setPathType(null)
			return
		}

		if (providedPathType) {
			setPathType(providedPathType)
			return
		}

		if (pathTypeRef.current) {
			return
		}

		try {
			const type = await invoke<string>('check_path_type', { path: paths[0] })
			setPathType(type as 'file' | 'directory')
		} catch (error) {
			console.error('Failed to check path type:', error)
			setPathType(null)
		}
	}

	const handleFileSelect = async (
		path: string,
		providedPathType?: 'file' | 'directory'
	) => {
		await handleFilesSelect([path], providedPathType)
	}

	const clearSelectedPath = () => {
		setSelectedPaths([])
		setPathType(null)
	}

	const removeSelectedPath = (path: string) => {
		removeSelectedPathFromStore(path)
		const remaining = useSenderStore.getState().selectedPaths

		if (remaining.length === 0) {
			setPathType(null)
			return
		}

		if (remaining.length === 1) {
			invoke<string>('check_path_type', { path: remaining[0] })
				.then((type) => {
					setPathType(type as 'file' | 'directory')
				})
				.catch((error) => {
					console.error('Failed to check path type:', error)
					setPathType(null)
				})
			return
		}

		setPathType(null)
	}

	const startSharing = async (): Promise<string | null> => {
		const pathsToShare = useSenderStore.getState().selectedPaths
		if (!pathsToShare.length) {
			console.warn(
				'[useSender] startSharing: no selectedPaths, returning early'
			)
			return null
		}

		try {
			clearAllInviteStatuses()
			setViewState('IDLE')
			setTransferMetadata(null)
			setTransferProgress(null)
			setActiveConnectionCount(0)
			transferStartTimeRef.current = null
			wasManuallyStoppedRef.current = false
			latestProgressRef.current = null

			setIsLoading(true)
			const result = await invoke<string>('send_items', {
				paths: pathsToShare,
				relay: getRelayConfigArg(),
				discovery: getDiscoveryConfigArg(),
				proxy: getProxyConfigArg(),
			})
			setTicket(result)
			setViewState('SHARING')
			return result
		} catch (error) {
			console.error('[useSender] startSharing: failed:', error)
			showAlert(
				t('common:errors.sharingFailed'),
				isWebPreviewError(error)
					? getWebPreviewErrorMessage(
							error,
							t('common:webPreview.transferUnavailable')
						)
					: `${t('common:errors.sharingFailedDesc')}: ${error}`,
				'error'
			)
			return null
		} finally {
			setIsLoading(false)
		}
	}

	const stopSharing = async () => {
		// Always disable broadcast mode when stopping
		setIsBroadcastMode(false)

		try {
			const storeState = useSenderStore.getState()
			const wasActiveTransfer =
				storeState.viewState === 'TRANSPORTING' &&
				!storeState.transferMetadata?.wasStopped &&
				!storeState.transferMetadata?.wasFailed
			const isCompletedTransfer =
				storeState.viewState === 'SUCCESS' && storeState.transferMetadata

			const currentSelectedPath = storeState.selectedPath
			const currentTransferStartTime = transferStartTimeRef.current

			if (wasActiveTransfer && currentSelectedPath) {
				// In broadcast mode, reset to SHARING instead of showing SUCCESS
				if (storeState.isBroadcastMode) {
					wasManuallyStoppedRef.current = true

					if (progressUpdateIntervalRef.current) {
						clearInterval(progressUpdateIntervalRef.current)
						progressUpdateIntervalRef.current = null
					}

					resetForBroadcast()
					latestProgressRef.current = null
					transferStartTimeRef.current = null
				} else {
					wasManuallyStoppedRef.current = true

					if (progressUpdateIntervalRef.current) {
						clearInterval(progressUpdateIntervalRef.current)
						progressUpdateIntervalRef.current = null
					}

					const endTime = Date.now()
					const fileName = currentSelectedPath.split('/').pop() || 'Unknown'
					const currentPathType = pathTypeRef.current
					const itemCount = storeState.selectedPaths.length

					const stoppedMetadata: TransferMetadata = {
						fileName,
						fileSize: 0,
						duration: 0,
						startTime: currentTransferStartTime || endTime,
						endTime,
						wasStopped: true,
						pathType: currentPathType,
						itemCount,
					}

					setTransferMetadata(stoppedMetadata)
					setViewState('SUCCESS')
					latestProgressRef.current = null
					transferStartTimeRef.current = null
				}
			}

			if (isCompletedTransfer) {
				// Keep SUCCESS until the previous native sharing slot is free. A
				// caller can start the next queued attachment as soon as this resolves.
				await invoke('stop_sharing')
				wasManuallyStoppedRef.current = false
				clearAllInviteStatuses()
				resetToIdle()
				transferStartTimeRef.current = null
				latestProgressRef.current = null

				return
			}

			await invoke('stop_sharing')

			// If no active transfer (just sharing, waiting for acceptance), reset to idle
			if (!wasActiveTransfer || !currentSelectedPath) {
				wasManuallyStoppedRef.current = false
				clearAllInviteStatuses()
				setActiveConnectionCount(0)
				resetToIdle()
				transferStartTimeRef.current = null
				latestProgressRef.current = null
				return
			}

			clearAllInviteStatuses()
			setTicket(null)
			setSelectedPaths([])
			setPathType(null)
			setTransferProgress(null)
			transferStartTimeRef.current = null
			latestProgressRef.current = null
		} catch (error) {
			console.error('Failed to stop sharing:', error)
			showAlert(
				t('common:errors.stopSharingFailed'),
				`${t('common:errors.stopSharingFailedDesc')}: ${error}`,
				'error'
			)
		}
	}

	const resetForNewTransfer = async () => {
		await stopSharing()
	}

	const retryTransfer = async () => {
		const storeState = useSenderStore.getState()
		const pathsToRetry = [...storeState.selectedPaths]
		const pathTypeToRetry = storeState.pathType
		if (!pathsToRetry.length) {
			await resetForNewTransfer()
			return
		}
		try {
			await invoke('stop_sharing')
		} catch {
			// Best-effort clear of the failed share slot before re-sharing.
		}
		setSelectedPaths(pathsToRetry)
		setPathType(pathTypeToRetry)
		await startSharing()
	}

	const resolveShareTotalSize = async (): Promise<number> => {
		const latestFileSize = useSenderStore.getState().transferMetadata?.fileSize
		if (latestFileSize) return latestFileSize
		try {
			const paths = useSenderStore.getState().selectedPaths
			const sizes = await Promise.all(
				paths.map((path) =>
					invoke<number>('get_file_size', { path }).catch(() => 0)
				)
			)
			return sizes.reduce((sum, size) => sum + size, 0)
		} catch {
			return 0
		}
	}

	const onInvitePairedDevice = async (
		endpointId: string,
		ticketOverride?: string,
		options?: SendToPairedOptions
	): Promise<boolean> => {
		const activeTicket = ticketOverride ?? useSenderStore.getState().ticket
		if (!activeTicket) {
			return false
		}
		if (!isNodeReady) {
			toastManager.add({
				title: t('common:settings.devices.nodeUnavailableTitle'),
				description: t('common:settings.devices.nodeUnavailableHint'),
				type: 'error',
			})
			return false
		}
		const currentStatuses = pairedInviteStatusRef.current
		if (currentStatuses[endpointId] === 'sending') return false
		if (!options?.allowMultipleRecipients) {
			const anotherInviteInFlight = Object.entries(currentStatuses).some(
				([id, status]) =>
					id !== endpointId && (status === 'sending' || status === 'sent')
			)
			if (anotherInviteInFlight || currentStatuses[endpointId] === 'sent') {
				return false
			}
		}

		const device =
			pairedDevices.find((d) => d.endpoint_id === endpointId) ?? null
		const deviceName =
			device?.display_name ?? t('common:sender.pairedDevices.unknownPeer')
		if (device && (!isPairedDeviceActive(device) || !device.online)) {
			return false
		}
		incrementPairedSendCount(endpointId)
		const fileCount = Math.max(
			useSenderStore.getState().selectedPaths.length,
			1
		)
		setInviteStatus(endpointId, 'sending')
		try {
			const totalSize = await resolveShareTotalSize()
			const delivered = await invitePairedDevice(
				endpointId,
				activeTicket,
				fileCount,
				totalSize,
				options?.chatAttachment ?? null
			)
			if (delivered) {
				setInviteStatus(endpointId, 'sent')
				if (!options?.suppressToast) {
					toastManager.add({
						title: t('common:sender.pairedDevices.inviteSentTo', {
							name: deviceName,
						}),
						description: t('common:sender.pairedDevices.inviteSentDesc'),
						type: 'success',
					})
				}
				return true
			}
			setInviteStatus(endpointId, 'failed')
			if (!options?.suppressErrorToast) {
				toastManager.add({
					title: t('common:sender.pairedDevices.inviteFailed'),
					description: t('common:sender.pairedDevices.deviceUnreachable'),
					type: 'error',
				})
			}
			setTimeout(() => setInviteStatus(endpointId, null), 4000)
			return false
		} catch (error) {
			setInviteStatus(endpointId, 'failed')
			if (!options?.suppressErrorToast) {
				toastManager.add({
					title: t('common:sender.pairedDevices.inviteFailed'),
					description: String(error),
					type: 'error',
				})
			}
			setTimeout(() => setInviteStatus(endpointId, null), 4000)
			return false
		}
	}

	const oneClickShareLockRef = useRef(false)

	const sendWithOneClickShare = async (
		endpointId: string,
		deliverInvite: (id: string, activeTicket: string) => Promise<boolean>
	): Promise<boolean> => {
		if (oneClickShareLockRef.current || useSenderStore.getState().isLoading) {
			return false
		}
		const currentState = useSenderStore.getState()
		if (currentState.ticket) {
			return deliverInvite(endpointId, currentState.ticket)
		}
		if (!currentState.selectedPaths.length) {
			return false
		}
		oneClickShareLockRef.current = true
		try {
			const mintedTicket = await startSharing()
			if (!mintedTicket) {
				return false
			}
			return await deliverInvite(endpointId, mintedTicket)
		} finally {
			oneClickShareLockRef.current = false
		}
	}

	const sendToPairedDevice = (
		endpointId: string,
		options?: SendToPairedOptions
	): Promise<boolean> =>
		sendWithOneClickShare(endpointId, (id, activeTicket) =>
			onInvitePairedDevice(id, activeTicket, options)
		)

	const sendToPairedGroup = async (
		endpointIds: string[],
		options?: Omit<SendToPairedOptions, 'allowMultipleRecipients'>,
		onMemberStatus?: (endpointId: string, status: PairedInviteStatus) => void
	): Promise<Record<string, boolean>> => {
		const uniqueIds = Array.from(
			new Set(endpointIds.map((id) => id.trim().toLowerCase()).filter(Boolean))
		)
		const outcomes: Record<string, boolean> = {}
		if (
			uniqueIds.length === 0 ||
			oneClickShareLockRef.current ||
			useSenderStore.getState().isLoading
		) {
			return outcomes
		}
		const currentState = useSenderStore.getState()
		let activeTicket = currentState.ticket
		if (!activeTicket) {
			if (!currentState.selectedPaths.length) {
				return outcomes
			}
			oneClickShareLockRef.current = true
			try {
				activeTicket = await startSharing()
			} finally {
				oneClickShareLockRef.current = false
			}
		}
		if (!activeTicket) {
			return outcomes
		}
		await Promise.all(
			uniqueIds.map(async (id) => {
				onMemberStatus?.(id, 'sending')
				const ok = await onInvitePairedDevice(id, activeTicket, {
					...options,
					allowMultipleRecipients: true,
					suppressToast: true,
					suppressErrorToast: true,
				})
				outcomes[id] = ok
				onMemberStatus?.(id, ok ? 'sent' : 'failed')
			})
		)
		return outcomes
	}

	const onInviteNearbyDevice = async (
		endpointId: string,
		ticketOverride?: string
	): Promise<boolean> => {
		const activeTicket = ticketOverride ?? useSenderStore.getState().ticket
		if (!activeTicket) {
			return false
		}
		if (!isNodeReady) {
			toastManager.add({
				title: t('common:settings.devices.nodeUnavailableTitle'),
				description: t('common:settings.devices.nodeUnavailableHint'),
				type: 'error',
			})
			return false
		}
		const currentStatuses = pairedInviteStatusRef.current
		if (currentStatuses[endpointId] === 'sending') return false
		const anotherInviteInFlight = Object.entries(currentStatuses).some(
			([id, status]) =>
				id !== endpointId && (status === 'sending' || status === 'sent')
		)
		if (anotherInviteInFlight || currentStatuses[endpointId] === 'sent') {
			return false
		}

		const nearbyDevices = useNearbyStore.getState().devices
		const nearby = nearbyDevices.find((d) => d.endpointId === endpointId)
		const nearbyName =
			nearby?.displayName ??
			(endpointId
				? `${endpointId.slice(0, 8)}…`
				: t('common:sender.pairedDevices.unknownPeer'))
		const fileCount = Math.max(
			useSenderStore.getState().selectedPaths.length,
			1
		)
		setInviteStatus(endpointId, 'sending')
		try {
			const totalSize = await resolveShareTotalSize()
			const delivered = await inviteNearbyDevice(
				endpointId,
				activeTicket,
				fileCount,
				totalSize
			)
			if (delivered) {
				setInviteStatus(endpointId, 'sent')
				toastManager.add({
					title: t('common:sender.pairedDevices.inviteSentTo', {
						name: nearbyName,
					}),
					description: t('common:sender.pairedDevices.inviteSentDesc'),
					type: 'success',
				})
				// The receiver is being asked to check this code against our
				// screen. Only on confirmed delivery — a code for an invite that
				// never arrived is worse than none.
				useNearbyVerificationStore
					.getState()
					.show({ endpointId, name: nearbyName })
				return true
			}
			setInviteStatus(endpointId, 'failed')
			toastManager.add({
				title: t('common:sender.pairedDevices.inviteFailed'),
				description: t('common:settings.devices.nearby.inviteFailed'),
				type: 'error',
			})
			setTimeout(() => setInviteStatus(endpointId, null), 4000)
			return false
		} catch (error) {
			setInviteStatus(endpointId, 'failed')
			toastManager.add({
				title: t('common:sender.pairedDevices.inviteFailed'),
				description: String(error),
				type: 'error',
			})
			setTimeout(() => setInviteStatus(endpointId, null), 4000)
			return false
		}
	}

	const sendToNearbyDevice = (endpointId: string): Promise<boolean> =>
		sendWithOneClickShare(endpointId, onInviteNearbyDevice)

	const copyTicket = async () => {
		if (ticket) {
			try {
				await copyTextToClipboard(ticket)
				setCopySuccess(true)
				setTimeout(() => setCopySuccess(false), 2000)
			} catch (error) {
				console.error('Failed to copy ticket:', error)
				showAlert(
					t('common:errors.copyFailed'),
					`${t('common:errors.copyFailedDesc')}: ${error}`,
					'error'
				)
			}
		}
	}

	// Derived states for backward compatibility
	const isSharing = viewState === 'SHARING' || viewState === 'TRANSPORTING'
	const isTransporting = viewState === 'TRANSPORTING'
	const isCompleted = viewState === 'SUCCESS'

	return {
		viewState,
		isSharing,
		isTransporting,
		isCompleted,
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
		sendToPairedDevice,
		sendToPairedGroup,
		sendToNearbyDevice,

		handleFileSelect,
		handleFilesSelect,
		clearSelectedPath,
		removeSelectedPath,
		startSharing,
		stopSharing,
		retryTransfer,
		copyTicket,
		showAlert,
		closeAlert,
		resetForNewTransfer,
	}
}
