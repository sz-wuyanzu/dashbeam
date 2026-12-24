import { History as HistoryIcon, Loader2, Search, X } from 'lucide-react'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { AppAlertDialog } from '../components/AppAlertDialog'
import { BackArrowIcon } from '../components/back-arrow-icon'
import { TransferHistoryRow } from '../components/history/TransferHistoryRow'
import {
	AlertDialog,
	AlertDialogContent,
	AlertDialogDescription,
	AlertDialogFooter,
	AlertDialogHeader,
	AlertDialogTitle,
} from '../components/ui/alert-dialog'
import { Button } from '../components/ui/button'
import {
	Empty,
	EmptyDescription,
	EmptyHeader,
	EmptyMedia,
	EmptyTitle,
} from '../components/ui/empty'
import { Frame } from '../components/ui/frame'
import { Input } from '../components/ui/input'
import { ScrollArea } from '../components/ui/scroll-area'
import {
	Select,
	SelectItem,
	SelectPopup,
	SelectTrigger,
	SelectValue,
} from '../components/ui/select'
import { toastManager } from '../components/ui/toast'
import { useTranslation } from '../i18n'
import { resolveAndroidOpenTarget } from '../lib/history-open-target'
import { listPairedDevices } from '../lib/pairing-api'
import {
	IS_ANDROID,
	IS_IOS,
	IS_PAIRING_CAPABLE,
	IS_TAURI,
} from '../lib/platform'
import { listen, revealItemInDir, type UnlistenFn } from '../lib/platform-api'
import { formatReceiveSavePath } from '../lib/receive-save-path'
import {
	filterHistoryRecords,
	groupTransferHistoryByDate,
	summarizeTransferItems,
	TRANSFER_DIRECTION_FILTERS,
	TRANSFER_STATUS_FILTERS,
	type TransferDirectionFilter,
	type TransferHistoryDateGroup,
	type TransferRecord,
	type TransferStatusFilter,
} from '../lib/transfer-history'
import {
	clearTransferHistory,
	clearTransferTempData,
	deleteTransferRecord,
	getTransferTempData,
	listTransferHistory,
	type TransferTempData,
	transferOpenTarget,
} from '../lib/transfer-history-api'
import { cn, formatFileSize } from '../lib/utils'
import { openDownloadFolder, openDownloadTarget } from '../plugins/nativeUtils'
import { useTransferTabStore } from '../store/transfer-tab-store'

interface KnownDevice {
	endpoint_id: string
	display_name: string
}

export function HistoryPage() {
	const { t, i18n } = useTranslation()
	const navigate = useNavigate()
	const requestTab = useTransferTabStore((state) => state.requestTab)
	const [records, setRecords] = useState<TransferRecord[]>([])
	const [pairedDevices, setPairedDevices] = useState<KnownDevice[]>([])
	const [tempData, setTempData] = useState<Record<string, TransferTempData>>({})
	const [status, setStatus] = useState<TransferStatusFilter>('all')
	const [direction, setDirection] = useState<TransferDirectionFilter>('all')
	const [searchQuery, setSearchQuery] = useState('')
	const [isLoading, setIsLoading] = useState(true)
	const [isBusy, setIsBusy] = useState(false)
	const [confirmClearAll, setConfirmClearAll] = useState(false)
	const [pendingRemove, setPendingRemove] = useState<TransferRecord | null>(
		null
	)
	const [missingTarget, setMissingTarget] = useState<TransferRecord | null>(
		null
	)

	const refresh = useCallback(async () => {
		const rows = await listTransferHistory()
		setRecords(rows)

		// Stat'd live, not trusted from the row — a store can vanish any time.
		const reclaimable = rows.filter((row) => row.resumableStorePath)
		const stats = await Promise.all(
			reclaimable.map(async (row) => {
				try {
					return [row.id, await getTransferTempData(row.id)] as const
				} catch {
					return null
				}
			})
		)
		setTempData(Object.fromEntries(stats.filter((entry) => entry !== null)))
	}, [])

	useEffect(() => {
		let cancelled = false
		const load = async () => {
			try {
				const devices = IS_PAIRING_CAPABLE
					? await listPairedDevices().catch(() => [])
					: []
				if (!cancelled) {
					setPairedDevices(devices as KnownDevice[])
				}
				await refresh()
			} catch (error) {
				console.error('Failed to load transfer history:', error)
			} finally {
				if (!cancelled) {
					setIsLoading(false)
				}
			}
		}
		void load()
		return () => {
			cancelled = true
		}
	}, [refresh])

	// A trusted device can land a transfer while this list is open. The shell
	// announces a row only once it is terminal, so this re-reads the store
	// rather than tracking transfer state of its own.
	useEffect(() => {
		let cancelled = false
		let unlisten: UnlistenFn | undefined
		void listen('transfer-history-updated', () => {
			refresh().catch((error) => {
				console.error('Failed to refresh transfer history:', error)
			})
		}).then((fn) => {
			// Resolved after unmount: nothing left to notify, so drop it.
			if (cancelled) {
				fn()
				return
			}
			unlisten = fn
		})
		return () => {
			cancelled = true
			unlisten?.()
		}
	}, [refresh])

	const hasActiveFilters =
		status !== 'all' || direction !== 'all' || searchQuery.trim().length > 0

	const visible = useMemo(
		() =>
			filterHistoryRecords(
				records,
				{ status, direction, query: searchQuery },
				pairedDevices
			),
		[records, status, direction, searchQuery, pairedDevices]
	)

	const groups = useMemo(() => groupTransferHistoryByDate(visible), [visible])

	const monthFormatter = useMemo(
		() =>
			new Intl.DateTimeFormat(i18n.language, {
				year: 'numeric',
				month: 'long',
			}),
		[i18n.language]
	)

	const formatGroupLabel = useCallback(
		(group: TransferHistoryDateGroup) => {
			if (group.kind === 'today') return t('common:history.groups.today')
			if (group.kind === 'yesterday')
				return t('common:history.groups.yesterday')
			if (group.kind === 'thisWeek') return t('common:history.groups.thisWeek')
			if (group.kind === 'earlier') return t('common:history.groups.earlier')
			const first = group.records[0]
			if (first) {
				return monthFormatter.format(new Date(first.startedAt))
			}
			return group.label ?? t('common:history.groups.earlier')
		},
		[monthFormatter, t]
	)

	const handleResetFilters = () => {
		setStatus('all')
		setDirection('all')
		setSearchQuery('')
	}

	const handleRetry = useCallback(
		(record: TransferRecord) => {
			const summary = summarizeTransferItems(record)
			const name =
				summary.kind === 'named'
					? summary.name
					: summary.kind === 'counted'
						? t('common:history.row.items', { count: summary.count })
						: t('common:history.row.unknownItem')

			const targetRoute = IS_TAURI ? '/transfer' : '/'
			requestTab(record.direction)
			navigate(targetRoute)

			toastManager.add({
				title: t(
					record.direction === 'send'
						? 'common:history.row.retrySendHint'
						: 'common:history.row.retryReceiveHint',
					{ name }
				),
				type: 'info',
			})
		},
		[navigate, requestTab, t]
	)

	const handleRemove = async (id: string) => {
		setIsBusy(true)
		try {
			await deleteTransferRecord(id)
			await refresh()
			setPendingRemove(null)
		} catch (error) {
			console.error(error)
			toastManager.add({
				title: t('common:history.removeFailed'),
				type: 'error',
			})
		} finally {
			setIsBusy(false)
		}
	}

	/**
	 * Android paths are labels rather than locations, so there the row's own
	 * recorded target is followed and the system reports what it cannot open.
	 * Everywhere else the destination is checked first: a folder that outlived
	 * the files it held would otherwise open to nothing.
	 */
	const handleOpen = async (record: TransferRecord) => {
		try {
			if (IS_ANDROID) {
				const target = resolveAndroidOpenTarget(record)
				if (!target) {
					setMissingTarget(record)
					return
				}
				if (target.kind === 'folder') {
					await openDownloadFolder(target.treeUri)
				} else {
					await openDownloadTarget('', target.relativePath)
				}
				return
			}

			const path = await transferOpenTarget(record.id)
			if (!path) {
				setMissingTarget(record)
				return
			}
			// The opener plugin can't reveal files on iOS.
			if (IS_IOS) await openDownloadTarget(path)
			else await revealItemInDir(path)
		} catch (error) {
			console.error(error)
			toastManager.add({
				title: t('common:history.row.openFailed'),
				type: 'error',
			})
		}
	}

	const handleClearTempData = async (id: string) => {
		setIsBusy(true)
		try {
			await clearTransferTempData(id)
			await refresh()
			toastManager.add({
				title: t('common:history.temp.cleared'),
				type: 'success',
			})
		} catch (error) {
			console.error(error)
			toastManager.add({
				title:
					error instanceof Error
						? error.message
						: t('common:history.temp.clearFailed'),
				type: 'error',
			})
		} finally {
			setIsBusy(false)
		}
	}

	const handleClearAll = async () => {
		setIsBusy(true)
		try {
			await clearTransferHistory()
			await refresh()
			setConfirmClearAll(false)
			toastManager.add({
				title: t('common:history.clearAllDone'),
				type: 'success',
			})
		} catch (error) {
			console.error(error)
			toastManager.add({
				title: t('common:history.clearAllFailed'),
				type: 'error',
			})
		} finally {
			setIsBusy(false)
		}
	}

	return (
		<div className="flex min-h-0 flex-1 flex-col">
			{/* RootLayout paints a `z-10` drag region over the top 40px on macOS:
			    `z-20` lets presses reach these controls, `pointer-events-none`
			    keeps the gap between them draggable. */}
			<div className="pointer-events-none relative z-20 flex items-center justify-between gap-2 pt-[calc(1.5rem+var(--safe-area-top))] pl-[calc(1rem+var(--safe-area-left))] pr-[calc(1rem+var(--safe-area-right))]">
				{/* Arrow and title are one target, matching the settings header. */}
				<Link
					to="/"
					className="pointer-events-auto flex min-w-0 items-center gap-2 rounded-[10px] px-2 py-1 transition-colors hover:bg-foreground/[0.05] dark:hover:bg-white/[0.07] outline-none focus-visible:ring-2 focus-visible:ring-ring"
				>
					<BackArrowIcon size={18} className="text-muted-foreground" />
					<h1 className="truncate font-heading font-semibold text-[20px] tracking-[-0.018em]">
						{t('common:history.title')}
					</h1>
				</Link>
				{records.length > 0 && (
					<Button
						className="pointer-events-auto"
						variant="outline"
						size="xs"
						disabled={isBusy}
						onClick={() => setConfirmClearAll(true)}
					>
						{t('common:history.clearAll')}
					</Button>
				)}
			</div>

			<div className="flex min-h-0 flex-1 flex-col gap-3 pt-3 pl-[calc(1rem+var(--safe-area-left))] pr-[calc(1rem+var(--safe-area-right))]">
				<div className="flex flex-col gap-2 rounded-[14px] border border-[var(--glass-border)] bg-[var(--glass-chrome-bg)] p-2 shadow-[inset_0_0.5px_0_var(--glass-specular)] backdrop-blur-xl backdrop-saturate-[185%]">
					<div className="flex flex-wrap items-center gap-2">
						<fieldset
							aria-label={t('common:history.filters.directionLabel')}
							className="m-0 inline-flex h-8 shrink-0 items-center rounded-[9px] border border-border/70 bg-foreground/[0.04] p-0.5 sm:h-7 dark:bg-white/[0.05]"
						>
							{TRANSFER_DIRECTION_FILTERS.map((option) => {
								const active = direction === option
								return (
									<button
										key={option}
										type="button"
										aria-pressed={active}
										onClick={() => setDirection(option)}
										className={cn(
											'inline-flex h-full cursor-pointer items-center rounded-[7px] px-2.5 font-medium text-xs transition-[background-color,color,box-shadow] duration-150 outline-none focus-visible:ring-2 focus-visible:ring-primary/40',
											active
												? 'bg-card text-foreground shadow-[0_0.5px_2px_rgba(0,0,0,0.08)] dark:bg-white/[0.14]'
												: 'text-muted-foreground hover:text-foreground'
										)}
									>
										{t(`common:history.filters.direction.${option}`)}
									</button>
								)
							})}
						</fieldset>

						<Select
							value={status}
							onValueChange={(value) => {
								if (value) setStatus(value as TransferStatusFilter)
							}}
						>
							<SelectTrigger size="sm" className="w-36 shrink-0">
								<SelectValue placeholder={t('common:history.filters.all')}>
									{(value: string | null) =>
										t(`common:history.filters.${value ?? 'all'}`)
									}
								</SelectValue>
							</SelectTrigger>
							<SelectPopup>
								{TRANSFER_STATUS_FILTERS.map((option) => (
									<SelectItem key={option} value={option}>
										{t(`common:history.filters.${option}`)}
									</SelectItem>
								))}
							</SelectPopup>
						</Select>

						<div className="relative flex min-w-44 flex-1 items-center gap-1 rounded-[9px] border border-border/80 bg-card/80 pl-2 pr-1 text-foreground shadow-[inset_0_0.5px_1px_rgba(0,0,0,0.04)] transition-[border-color,box-shadow] duration-150 has-focus-visible:border-primary/70 has-focus-visible:ring-[3px] has-focus-visible:ring-primary/22 dark:bg-white/[0.06] dark:shadow-[inset_0_0.5px_0_rgba(255,255,255,0.06)]">
							<Search
								className="size-3.5 shrink-0 text-muted-foreground"
								aria-hidden="true"
							/>
							<Input
								nativeInput
								unstyled
								size="sm"
								type="search"
								value={searchQuery}
								onChange={(event) => setSearchQuery(event.target.value)}
								placeholder={t('common:history.filters.searchPlaceholder')}
								aria-label={t('common:history.filters.searchPlaceholder')}
								className="min-w-0 flex-1 text-sm sm:text-[13px]"
							/>
							{searchQuery.length > 0 && (
								<Button
									variant="ghost"
									size="icon-xs"
									className="size-6 shrink-0 rounded-[6px] text-muted-foreground hover:text-foreground sm:size-5"
									aria-label={t('common:history.filters.clearSearch')}
									onClick={() => setSearchQuery('')}
								>
									<X className="size-3.5" />
								</Button>
							)}
						</div>
					</div>

					<div className="flex items-center justify-between gap-2 px-0.5 text-muted-foreground text-xs">
						<span>
							{t('common:history.filters.count', { count: visible.length })}
						</span>
						{hasActiveFilters && (
							<Button
								variant="ghost"
								size="xs"
								className="h-6 px-2 text-xs text-foreground"
								onClick={handleResetFilters}
							>
								<X className="size-3" />
								{t('common:history.filters.reset')}
							</Button>
						)}
					</div>
				</div>

				<div className="min-h-0 flex-1">
					<ScrollArea className="h-full">
						{isLoading ? (
							<div
								role="status"
								aria-busy="true"
								className="flex items-center gap-2 py-8 text-muted-foreground text-sm"
							>
								<Loader2 className="h-4 w-4 animate-spin" />
								{t('common:loading')}
							</div>
						) : visible.length === 0 ? (
							<Empty className="py-10">
								<EmptyHeader>
									<EmptyMedia variant="icon">
										<HistoryIcon />
									</EmptyMedia>
									<EmptyTitle>{t('common:history.empty.title')}</EmptyTitle>
									<EmptyDescription>
										{hasActiveFilters
											? t('common:history.empty.filtered')
											: t('common:history.empty.description')}
									</EmptyDescription>
								</EmptyHeader>
								{hasActiveFilters && (
									<Button
										variant="outline"
										size="xs"
										onClick={handleResetFilters}
									>
										{t('common:history.filters.reset')}
									</Button>
								)}
							</Empty>
						) : (
							<div className="flex flex-col gap-4 pb-12">
								{groups.map((group) => (
									<section key={group.key} className="flex flex-col gap-2">
										<div className="sticky top-0 z-10 flex items-center justify-between rounded-[8px] bg-background/75 px-2 py-1.5 backdrop-blur-md">
											<h2 className="font-medium text-muted-foreground text-xs tracking-tight">
												{formatGroupLabel(group)}
											</h2>
											<span className="text-[11px] text-muted-foreground/75 tabular-nums">
												{group.records.length}
											</span>
										</div>
										<Frame>
											{group.records.map((record) => (
												<TransferHistoryRow
													key={record.id}
													record={record}
													pairedDevices={pairedDevices}
													tempData={tempData[record.id]}
													onOpen={handleOpen}
													onRemove={setPendingRemove}
													onClearTempData={handleClearTempData}
													onRetry={handleRetry}
													isBusy={isBusy}
												/>
											))}
										</Frame>
									</section>
								))}
							</div>
						)}
					</ScrollArea>
				</div>
			</div>

			<AlertDialog open={confirmClearAll} onOpenChange={setConfirmClearAll}>
				<AlertDialogContent>
					<AlertDialogHeader>
						<AlertDialogTitle>
							{t('common:history.clearAllConfirmTitle')}
						</AlertDialogTitle>
						<AlertDialogDescription>
							{t('common:history.clearAllConfirmBody')}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<Button
							variant="outline"
							onClick={() => setConfirmClearAll(false)}
							disabled={isBusy}
						>
							{t('common:cancel')}
						</Button>
						<Button
							variant="destructive"
							onClick={handleClearAll}
							disabled={isBusy}
						>
							{t('common:history.clearAll')}
						</Button>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>

			<AlertDialog
				open={pendingRemove !== null}
				onOpenChange={(open) => {
					if (!open) setPendingRemove(null)
				}}
			>
				<AlertDialogContent>
					<AlertDialogHeader>
						<AlertDialogTitle>
							{t('common:history.row.removeConfirmTitle')}
						</AlertDialogTitle>
						{/* Deleting a row also reclaims its partial store, so a row
						    holding one gets the stronger warning. */}
						<AlertDialogDescription>
							{pendingRemove && tempData[pendingRemove.id]?.exists
								? t('common:history.row.removeConfirmBodyResumable', {
										size: formatFileSize(tempData[pendingRemove.id].sizeBytes),
									})
								: t('common:history.row.removeConfirmBody')}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<Button
							variant="outline"
							onClick={() => setPendingRemove(null)}
							disabled={isBusy}
						>
							{t('common:cancel')}
						</Button>
						<Button
							variant="destructive"
							onClick={() => {
								if (pendingRemove) void handleRemove(pendingRemove.id)
							}}
							disabled={isBusy}
						>
							{t('common:history.row.remove')}
						</Button>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>

			<AppAlertDialog
				isOpen={missingTarget !== null}
				title={t('common:history.row.missingTitle')}
				description={t('common:history.row.missingBody', {
					path:
						formatReceiveSavePath(missingTarget?.savePath) ||
						t('common:history.row.unknownDestination'),
				})}
				type="error"
				onClose={() => setMissingTarget(null)}
			/>
		</div>
	)
}
