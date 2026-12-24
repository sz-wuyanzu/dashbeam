import {
	AlertCircle,
	AlertTriangle,
	Code2,
	Download,
	FolderOpen,
	Globe,
	History,
	Info,
	Laptop,
	Layers,
	Loader2,
	Plus,
	RefreshCw,
	Save,
	Search,
	ShieldCheck,
	Table2,
	Trash2,
	Undo2,
} from 'lucide-react'
import {
	Fragment,
	useCallback,
	useEffect,
	useMemo,
	useRef,
	useState,
} from 'react'
import { HostsIpGroupedView } from '@/components/settings/hosts/HostsIpGroupedView'
import { HostsRemoteSubscribeDialog } from '@/components/settings/hosts/HostsRemoteSubscribeDialog'
import { HostsSourceEditor } from '@/components/settings/hosts/HostsSourceEditor'
import {
	AddEntriesDialog,
	BackupsDialog,
	DeleteEntryDialog,
	DeleteIpGroupDialog,
	VerifyResolutionDialog,
} from '@/components/settings/hosts/hosts-dialogs'
import {
	Alert,
	AlertAction,
	AlertDescription,
	AlertTitle,
} from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '@/components/ui/frame'
import { Input } from '@/components/ui/input'
import {
	Select,
	SelectContent,
	SelectItem,
	SelectTrigger,
	SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { toastManager } from '@/components/ui/toast'
import { useTranslation } from '@/i18n'
import {
	acceptHostsFile,
	flushHostsDns,
	type HostsBackupInfo,
	type HostsCommandError,
	type HostsSnapshot,
	type HostsVerifyResult,
	importHosts,
	loadHosts,
	openHostsLocation,
	parseHostsCommandError,
	restoreHostsBackup,
	saveHosts,
	verifyHostsEntries,
} from '@/lib/hosts-api'
import {
	BLOCK_BEGIN,
	BLOCK_END,
	countDraftChanges,
	countValidationErrors,
	deriveHostsActionState,
	extractSortedGroups,
	filterDraftRows,
	type HostsDraftRow,
	type HostsEntry,
	type HostsIpGroup,
	hasAnyValidationError,
	hostsCanonicalKey,
	normalizeIpGroupKey,
	type RowValidation,
	removeHostsRowsByIds,
	renderBlockPreviewLines,
	sanitizeSingleLine,
	summarizeHostsGroups,
	toDraftRows,
	toggleHostsGroup,
	toggleHostsRowsByIds,
	toSavableEntries,
	updateHostsRowsIp,
	validateAllRows,
} from '@/lib/hosts-utils'
import { cn } from '@/lib/utils'

const ALL_GROUPS = '__all__'

type BusyAction = 'save' | 'import' | 'restore' | 'accept' | 'flush' | null

interface AddDialogState {
	open: boolean
	initialIp: string
	initialGroup?: string
	quickLocal: boolean
}

export function HostsPage() {
	const { t, i18n } = useTranslation()
	const [loading, setLoading] = useState(true)
	const [loadError, setLoadError] = useState<string | null>(null)
	const [snapshot, setSnapshot] = useState<HostsSnapshot | null>(null)
	const [baseline, setBaseline] = useState<HostsDraftRow[]>([])
	const [rows, setRows] = useState<HostsDraftRow[]>([])
	const [searchQuery, setSearchQuery] = useState('')
	const [groupFilter, setGroupFilter] = useState(ALL_GROUPS)
	const [viewMode, setViewMode] = useState<'grouped' | 'table' | 'source'>(
		'grouped'
	)
	const [dismissedExternal, setDismissedExternal] = useState(false)
	const [busyAction, setBusyAction] = useState<BusyAction>(null)

	const [addDialog, setAddDialog] = useState<AddDialogState>({
		open: false,
		initialIp: '127.0.0.1',
		quickLocal: false,
	})
	const [remoteDialogOpen, setRemoteDialogOpen] = useState(false)
	const [deleteTarget, setDeleteTarget] = useState<HostsDraftRow | null>(null)
	const [deleteGroupTarget, setDeleteGroupTarget] =
		useState<HostsIpGroup<HostsDraftRow> | null>(null)
	const [backupsOpen, setBackupsOpen] = useState(false)
	const [verifyOpen, setVerifyOpen] = useState(false)
	const [verifyLoading, setVerifyLoading] = useState(false)
	const [verifyResults, setVerifyResults] = useState<HostsVerifyResult[]>([])

	const nextRowSeq = useRef(1)
	const snapshotSeq = useRef(1)

	const applySnapshot = useCallback((next: HostsSnapshot) => {
		const prefix = `snap-${snapshotSeq.current++}`
		const draft = toDraftRows(next.entries, prefix)
		setSnapshot(next)
		setBaseline(draft)
		setRows(draft.map((item) => ({ ...item })))
		setViewMode((prev) => (prev === 'source' ? 'grouped' : prev))
		setDismissedExternal(false)
		setLoadError(null)
	}, [])

	const formatTimestamp = useCallback(
		(unixSec: number) => {
			try {
				return new Intl.DateTimeFormat(i18n.language || undefined, {
					dateStyle: 'medium',
					timeStyle: 'short',
				}).format(new Date(unixSec * 1000))
			} catch {
				return new Date(unixSec * 1000).toLocaleString()
			}
		},
		[i18n.language]
	)

	const describeCommandError = useCallback(
		(err: HostsCommandError): string => {
			switch (err.code) {
				case 'cancelled':
					return t('settings.hosts.errors.cancelled')
				case 'needs_elevation':
					return t('settings.hosts.errors.needsElevation')
				case 'unsupported':
					return t('settings.hosts.errors.unsupported')
				case 'invalid_address':
					return t('settings.hosts.validation.invalidAddress')
				case 'reserved_hostname':
					return t('settings.hosts.validation.reservedHostname', {
						host: err.value ?? '',
					})
				case 'invalid_hostname':
					return err.value
						? t('settings.hosts.validation.invalidHostnameWithValue', {
								host: err.value,
							})
						: t('settings.hosts.validation.invalidHostname')
				case 'duplicate_in_list':
					return t('settings.hosts.validation.duplicateSimple', {
						host: err.value ?? '',
					})
				case 'defined_outside_block':
					return err.value
						? t('settings.hosts.validation.definedOutsideWithValue', {
								host: err.value,
							})
						: t('settings.hosts.validation.definedOutside')
				default:
					return err.message || t('settings.hosts.errors.generic')
			}
		},
		[t]
	)

	const fetchInitial = useCallback(async () => {
		setLoading(true)
		setLoadError(null)
		try {
			const data = await loadHosts()
			applySnapshot(data)
		} catch (raw) {
			const err = parseHostsCommandError(raw)
			setLoadError(describeCommandError(err))
		} finally {
			setLoading(false)
		}
	}, [applySnapshot, describeCommandError])

	useEffect(() => {
		void fetchInitial()
	}, [fetchInitial])

	const outsideHosts = snapshot?.outside_hosts ?? []
	const supported = snapshot?.supported ?? false

	const validations = useMemo(
		() => validateAllRows(rows, outsideHosts),
		[rows, outsideHosts]
	)
	const invalidCount = useMemo(
		() => countValidationErrors(validations),
		[validations]
	)
	const hasErrors = useMemo(
		() => hasAnyValidationError(validations),
		[validations]
	)

	const changeCount = useMemo(
		() => countDraftChanges(rows, baseline),
		[rows, baseline]
	)
	const isDirty = changeCount > 0
	const externalModified = Boolean(snapshot?.external_modified)
	const actionState = useMemo(
		() =>
			deriveHostsActionState({
				supported,
				isDirty,
				externalModified,
				hasErrors,
				busy: busyAction !== null,
			}),
		[busyAction, externalModified, hasErrors, isDirty, supported]
	)

	const groups = useMemo(() => extractSortedGroups(rows), [rows])
	const groupSummaries = useMemo(() => summarizeHostsGroups(rows), [rows])
	const effectiveGroupFilter =
		groupFilter !== ALL_GROUPS && groups.includes(groupFilter)
			? groupFilter
			: ALL_GROUPS

	const filteredRows = useMemo(
		() =>
			filterDraftRows(
				rows,
				searchQuery,
				effectiveGroupFilter === ALL_GROUPS ? '' : effectiveGroupFilter
			),
		[rows, searchQuery, effectiveGroupFilter]
	)

	const previewLines = useMemo(() => renderBlockPreviewLines(rows), [rows])

	const updateRow = useCallback(
		<K extends keyof HostsDraftRow>(
			id: string,
			field: K,
			value: HostsDraftRow[K]
		) => {
			setRows((prev) =>
				prev.map((row) => (row.id === id ? { ...row, [field]: value } : row))
			)
		},
		[]
	)

	const describeRowError = useCallback(
		(v: RowValidation | undefined): string => {
			if (!v) return ''
			const parts: string[] = []
			if (v.ipError === 'invalid_address') {
				parts.push(t('settings.hosts.validation.invalidAddress'))
			}
			switch (v.hostError) {
				case 'reserved_hostname':
					parts.push(t('settings.hosts.validation.reservedHostnameInline'))
					break
				case 'invalid_hostname':
					parts.push(t('settings.hosts.validation.invalidHostname'))
					break
				case 'duplicate_in_list':
					parts.push(
						t('settings.hosts.validation.duplicateInline', {
							state: v.duplicateEnabled
								? t('settings.hosts.state.enabled')
								: t('settings.hosts.state.disabled'),
						})
					)
					break
				case 'defined_outside_block':
					parts.push(t('settings.hosts.validation.definedOutside'))
					break
			}
			return parts.join(' · ')
		},
		[t]
	)

	const handleAddEntries = useCallback(
		(ip: string, hosts: string[], group: string) => {
			setRows((prev) => [
				...prev,
				...hosts.map((host) => ({
					id: `new-${nextRowSeq.current++}`,
					ip,
					host,
					note: '',
					group,
					enabled: true,
					imported: false,
				})),
			])
			toastManager.add({
				title: t('settings.hosts.toasts.added', { count: hosts.length }),
				type: 'success',
			})
		},
		[t]
	)

	const handleDeleteConfirm = useCallback(
		(target: HostsDraftRow) => {
			setRows((prev) => prev.filter((item) => item.id !== target.id))
			setDeleteTarget(null)
			toastManager.add({
				title: t('settings.hosts.toasts.deleted', {
					host: target.host || target.ip,
				}),
				type: 'info',
			})
		},
		[t]
	)

	const handleRevert = useCallback(() => {
		setRows(baseline.map((item) => ({ ...item })))
		setViewMode((prev) => (prev === 'source' ? 'grouped' : prev))
		toastManager.add({
			title: t('settings.hosts.toasts.reverted'),
			type: 'info',
		})
	}, [baseline, t])

	const handleToggleGroup = useCallback(
		(groupName: string, nextEnabled: boolean, count: number) => {
			if (!supported || busyAction !== null) return
			setRows((prev) => toggleHostsGroup(prev, groupName, nextEnabled))
			const label = groupName || t('settings.hosts.groups.ungrouped')
			toastManager.add({
				title: t('settings.hosts.toasts.groupToggled', {
					group: label,
					count,
				}),
				type: 'info',
			})
		},
		[busyAction, supported, t]
	)

	const handleToggleIpGroup = useCallback(
		(group: HostsIpGroup<HostsDraftRow>, nextEnabled: boolean) => {
			if (!supported || busyAction !== null) return
			const ids = new Set(group.rows.map((r) => r.id))
			setRows((prev) => toggleHostsRowsByIds(prev, ids, nextEnabled))
			toastManager.add({
				title: t('settings.hosts.toasts.ipGroupToggled', {
					ip: group.ip || t('settings.hosts.ipGroups.missingIp'),
					count: group.totalCount,
				}),
				type: 'info',
			})
		},
		[busyAction, supported, t]
	)

	const handleRenameIpGroup = useCallback(
		(group: HostsIpGroup<HostsDraftRow>, nextIp: string) => {
			if (!supported || busyAction !== null) return
			const ids = new Set(group.rows.map((r) => r.id))
			const nextKey = normalizeIpGroupKey(nextIp)
			const willMerge = rows.some(
				(row) => !ids.has(row.id) && normalizeIpGroupKey(row.ip) === nextKey
			)
			setRows((prev) => updateHostsRowsIp(prev, ids, nextIp))
			toastManager.add({
				title: willMerge
					? t('settings.hosts.toasts.ipGroupMerged', {
							ip: nextIp.trim(),
							count: group.totalCount,
						})
					: t('settings.hosts.toasts.ipGroupRenamed', {
							ip: nextIp.trim(),
							count: group.totalCount,
						}),
				type: 'success',
			})
		},
		[busyAction, rows, supported, t]
	)

	const handleDeleteIpGroupConfirm = useCallback(() => {
		if (!deleteGroupTarget) return
		const ids = new Set(deleteGroupTarget.rows.map((r) => r.id))
		const ipLabel =
			deleteGroupTarget.ip || t('settings.hosts.ipGroups.missingIp')
		const count = deleteGroupTarget.totalCount
		setRows((prev) => removeHostsRowsByIds(prev, ids))
		setDeleteGroupTarget(null)
		toastManager.add({
			title: t('settings.hosts.toasts.ipGroupDeleted', {
				ip: ipLabel,
				count,
			}),
			type: 'info',
		})
	}, [deleteGroupTarget, t])

	const handleApplySource = useCallback(
		(entries: HostsEntry[]) => {
			setRows((prev) => {
				const prevByKey = new Map<string, HostsDraftRow>()
				for (const item of prev) {
					prevByKey.set(hostsCanonicalKey(item), item)
				}
				return entries.map((entry) => {
					const existing = prevByKey.get(hostsCanonicalKey(entry))
					if (existing) {
						return {
							...entry,
							id: existing.id,
							imported: existing.imported,
						}
					}
					return {
						...entry,
						id: `src-${nextRowSeq.current++}`,
					}
				})
			})
			setViewMode('grouped')
			toastManager.add({
				title: t('settings.hosts.toasts.sourceApplied', {
					count: entries.length,
				}),
				type: 'success',
			})
		},
		[t]
	)

	const handleApplyRemoteGroup = useCallback(
		(group: string, entries: HostsEntry[]) => {
			const normalizedGroup = sanitizeSingleLine(group)
			setRows((prev) => {
				const others = prev.filter(
					(row) => sanitizeSingleLine(row.group) !== normalizedGroup
				)
				const prevGroupByKey = new Map<string, HostsDraftRow>()
				for (const row of prev) {
					if (sanitizeSingleLine(row.group) === normalizedGroup) {
						prevGroupByKey.set(hostsCanonicalKey(row), row)
					}
				}
				const nextGroupRows: HostsDraftRow[] = entries.map((entry) => {
					const normalizedEntry = { ...entry, group: normalizedGroup }
					const existing = prevGroupByKey.get(
						hostsCanonicalKey(normalizedEntry)
					)
					return existing
						? {
								...normalizedEntry,
								id: existing.id,
								imported: existing.imported,
							}
						: {
								...normalizedEntry,
								id: `remote-${nextRowSeq.current++}`,
							}
				})
				return [...others, ...nextGroupRows]
			})
			setViewMode('grouped')
			toastManager.add({
				title: t('settings.hosts.toasts.remoteApplied', {
					group: normalizedGroup,
					count: entries.length,
				}),
				type: 'success',
			})
		},
		[t]
	)

	const handleSave = useCallback(async () => {
		if (!supported || busyAction !== null || !actionState.needsApply) return
		if (hasErrors) {
			toastManager.add({
				title: t('settings.hosts.toasts.fixErrorsFirst', {
					count: invalidCount,
				}),
				type: 'error',
			})
			return
		}
		setBusyAction('save')
		try {
			const next = await saveHosts(toSavableEntries(rows))
			applySnapshot(next)
			toastManager.add({
				title: t('settings.hosts.toasts.savedTitle'),
				description: t('settings.hosts.toasts.savedDescription'),
				type: 'success',
			})
		} catch (raw) {
			const err = parseHostsCommandError(raw)
			if (err.code === 'cancelled') {
				toastManager.add({
					title: t('settings.hosts.errors.cancelled'),
					type: 'info',
				})
			} else {
				toastManager.add({
					title: t('settings.hosts.toasts.saveFailed'),
					description: describeCommandError(err),
					type: 'error',
				})
				// If an external edit introduced a conflict outside the block,
				// refresh outside_hosts without discarding the user's draft rows.
				if (err.code === 'defined_outside_block') {
					loadHosts()
						.then((fresh) => {
							setSnapshot((prev) =>
								prev
									? {
											...prev,
											outside_hosts: fresh.outside_hosts,
											external_modified: fresh.external_modified,
											file_entries: fresh.file_entries,
										}
									: fresh
							)
						})
						.catch(() => {})
				}
			}
		} finally {
			setBusyAction(null)
		}
	}, [
		actionState.needsApply,
		applySnapshot,
		busyAction,
		describeCommandError,
		hasErrors,
		invalidCount,
		rows,
		supported,
		t,
	])

	const handleImport = useCallback(async () => {
		if (!supported || busyAction !== null || isDirty) return
		setBusyAction('import')
		try {
			const next = await importHosts()
			applySnapshot(next)
			toastManager.add({
				title: t('settings.hosts.toasts.importedTitle'),
				description: t('settings.hosts.toasts.importedDescription'),
				type: 'success',
			})
		} catch (raw) {
			const err = parseHostsCommandError(raw)
			toastManager.add({
				title:
					err.code === 'cancelled'
						? t('settings.hosts.errors.cancelled')
						: t('settings.hosts.toasts.importFailed'),
				description:
					err.code === 'cancelled' ? undefined : describeCommandError(err),
				type: err.code === 'cancelled' ? 'info' : 'error',
			})
		} finally {
			setBusyAction(null)
		}
	}, [applySnapshot, busyAction, describeCommandError, isDirty, supported, t])

	const handleAcceptFile = useCallback(async () => {
		if (busyAction !== null) return
		setBusyAction('accept')
		try {
			const next = await acceptHostsFile()
			applySnapshot(next)
			toastManager.add({
				title: t('settings.hosts.toasts.acceptedFile'),
				type: 'success',
			})
		} catch (raw) {
			const err = parseHostsCommandError(raw)
			toastManager.add({
				title: t('settings.hosts.errors.generic'),
				description: describeCommandError(err),
				type: 'error',
			})
		} finally {
			setBusyAction(null)
		}
	}, [applySnapshot, busyAction, describeCommandError, t])

	const handleRestoreBackup = useCallback(
		async (backup: HostsBackupInfo) => {
			if (!supported || busyAction !== null) return
			setBusyAction('restore')
			try {
				const next = await restoreHostsBackup(backup.name)
				applySnapshot(next)
				setBackupsOpen(false)
				toastManager.add({
					title: t('settings.hosts.toasts.restoredTitle'),
					description: t('settings.hosts.toasts.restoredDescription', {
						time: formatTimestamp(backup.created_at),
					}),
					type: 'success',
				})
			} catch (raw) {
				const err = parseHostsCommandError(raw)
				toastManager.add({
					title:
						err.code === 'cancelled'
							? t('settings.hosts.errors.cancelled')
							: t('settings.hosts.toasts.restoreFailed'),
					description:
						err.code === 'cancelled' ? undefined : describeCommandError(err),
					type: err.code === 'cancelled' ? 'info' : 'error',
				})
			} finally {
				setBusyAction(null)
			}
		},
		[
			applySnapshot,
			busyAction,
			describeCommandError,
			formatTimestamp,
			supported,
			t,
		]
	)

	const handleFlushDns = useCallback(async () => {
		if (!supported || busyAction !== null) return
		setBusyAction('flush')
		try {
			await flushHostsDns()
			toastManager.add({
				title: t('settings.hosts.toasts.dnsFlushed'),
				type: 'success',
			})
		} catch (raw) {
			const err = parseHostsCommandError(raw)
			toastManager.add({
				title:
					err.code === 'cancelled'
						? t('settings.hosts.errors.cancelled')
						: t('settings.hosts.toasts.dnsFlushFailed'),
				description:
					err.code === 'cancelled' ? undefined : describeCommandError(err),
				type: err.code === 'cancelled' ? 'info' : 'error',
			})
		} finally {
			setBusyAction(null)
		}
	}, [busyAction, describeCommandError, supported, t])

	const handleOpenLocation = useCallback(async () => {
		try {
			await openHostsLocation()
		} catch (raw) {
			const err = parseHostsCommandError(raw)
			toastManager.add({
				title: t('settings.hosts.toasts.openLocationFailed'),
				description: describeCommandError(err),
				type: 'error',
			})
		}
	}, [describeCommandError, t])

	const runVerification = useCallback(async () => {
		setVerifyLoading(true)
		try {
			const res = await verifyHostsEntries(toSavableEntries(rows))
			setVerifyResults(res)
		} catch (raw) {
			const err = parseHostsCommandError(raw)
			toastManager.add({
				title: t('settings.hosts.toasts.verifyFailed'),
				description: describeCommandError(err),
				type: 'error',
			})
		} finally {
			setVerifyLoading(false)
		}
	}, [describeCommandError, rows, t])

	const handleOpenVerify = useCallback(() => {
		setVerifyOpen(true)
		void runVerification()
	}, [runVerification])

	const pendingImportHostsPreview = useMemo(() => {
		if (!snapshot?.pending_import.length) return ''
		const sample = snapshot.pending_import
			.slice(0, 3)
			.map((e) => e.host)
			.join(', ')
		return snapshot.pending_import.length > 3 ? `${sample} …` : sample
	}, [snapshot?.pending_import])

	return (
		<>
			<div className="flex-1 min-h-0 overflow-y-auto">
				<div className="mx-auto flex w-full max-w-5xl flex-col gap-4 px-4 py-5 pb-12 sm:px-6">
					{/* Page header */}
					<div className="flex flex-wrap items-start justify-between gap-3">
						<div className="min-w-0 flex-1 space-y-1">
							<h1 className="font-heading font-semibold text-[22px] tracking-[-0.02em] leading-tight">
								{t('settings.hosts.title')}
							</h1>
							<p className="text-muted-foreground text-[13px]">
								{t('settings.hosts.description')}
							</p>
							{snapshot?.hosts_path && (
								<div className="pt-0.5">
									<code className="rounded-full border border-border/75 bg-card/85 px-2.5 py-0.5 font-mono text-[11.5px] text-muted-foreground shadow-2xs">
										{snapshot.hosts_path}
									</code>
								</div>
							)}
						</div>
						<div className="flex flex-wrap items-center gap-2">
							<Button
								variant="outline"
								size="sm"
								onClick={() => void handleOpenLocation()}
							>
								<FolderOpen className="size-4" />
								{t('settings.hosts.actions.openLocation')}
							</Button>
							<Button
								variant="outline"
								size="sm"
								onClick={() => setBackupsOpen(true)}
								disabled={!snapshot}
							>
								<History className="size-4" />
								{t('settings.hosts.actions.backups')}
								{snapshot && snapshot.backups.length > 0 && (
									<Badge size="sm" variant="secondary">
										{snapshot.backups.length}
									</Badge>
								)}
							</Button>
							<Button
								variant="outline"
								size="sm"
								disabled={!supported || busyAction !== null}
								onClick={() => setRemoteDialogOpen(true)}
							>
								<Globe className="size-4" />
								{t('settings.hosts.actions.subscribeUrl')}
							</Button>
							<Button
								size="sm"
								disabled={!supported || busyAction !== null}
								onClick={() =>
									setAddDialog({
										open: true,
										initialIp: '127.0.0.1',
										initialGroup: '',
										quickLocal: false,
									})
								}
							>
								<Plus className="size-4" />
								{t('settings.hosts.actions.addEntry')}
							</Button>
						</div>
					</div>

					{/* Loading / error / status banners */}
					{loading && !snapshot ? (
						<Frame>
							<FramePanel className="flex items-center justify-center gap-2 py-12 text-muted-foreground text-sm">
								<Loader2 className="size-4 animate-spin" />
								<span>{t('loading')}</span>
							</FramePanel>
						</Frame>
					) : (
						<>
							{loadError && (
								<Alert variant="error">
									<AlertCircle />
									<AlertTitle>
										{t('settings.hosts.errors.loadFailed')}
									</AlertTitle>
									<AlertDescription>{loadError}</AlertDescription>
									<AlertAction>
										<Button
											size="sm"
											variant="outline"
											onClick={() => void fetchInitial()}
										>
											{t('settings.hosts.actions.retry')}
										</Button>
									</AlertAction>
								</Alert>
							)}

							{snapshot && !snapshot.supported && (
								<Alert variant="warning">
									<AlertTriangle />
									<AlertTitle>
										{t('settings.hosts.unsupported.title')}
									</AlertTitle>
									<AlertDescription>
										{t('settings.hosts.unsupported.description')}
									</AlertDescription>
								</Alert>
							)}

							{snapshot?.supported &&
								!snapshot.imported &&
								snapshot.pending_import.length > 0 && (
									<Alert variant="info">
										<Info />
										<AlertTitle>
											{t('settings.hosts.banners.pendingImportTitle', {
												count: snapshot.pending_import.length,
											})}
										</AlertTitle>
										<AlertDescription>
											<span>
												{t('settings.hosts.banners.pendingImportDescription', {
													hosts: pendingImportHostsPreview,
												})}
											</span>
											{isDirty && (
												<span className="text-xs text-warning-foreground">
													{t('settings.hosts.banners.saveBeforeImportHint')}
												</span>
											)}
										</AlertDescription>
										<AlertAction>
											<Button
												size="sm"
												disabled={!actionState.canImport}
												onClick={() => void handleImport()}
											>
												{busyAction === 'import' ? (
													<Loader2 className="size-4 animate-spin" />
												) : (
													<Download className="size-4" />
												)}
												{t('settings.hosts.banners.importAction')}
											</Button>
										</AlertAction>
									</Alert>
								)}

							{snapshot?.external_modified && !dismissedExternal && (
								<Alert variant="warning">
									<AlertTriangle />
									<AlertTitle>
										{t('settings.hosts.banners.externalModifiedTitle')}
									</AlertTitle>
									<AlertDescription>
										{t('settings.hosts.banners.externalModifiedDescription')}
									</AlertDescription>
									<AlertAction>
										<Button
											size="sm"
											variant="outline"
											disabled={busyAction !== null}
											onClick={() => {
												setDismissedExternal(true)
												toastManager.add({
													title: t('settings.hosts.toasts.keptLocalList'),
													type: 'info',
												})
											}}
										>
											{t('settings.hosts.banners.keepCurrent')}
										</Button>
										<Button
											size="sm"
											disabled={busyAction !== null}
											onClick={() => void handleAcceptFile()}
										>
											{busyAction === 'accept' && (
												<Loader2 className="size-4 animate-spin" />
											)}
											{t('settings.hosts.banners.useFileContent')}
										</Button>
									</AlertAction>
								</Alert>
							)}

							{/* Entries card */}
							<Frame>
								<FrameHeader className="flex-row flex-wrap items-center justify-between gap-3">
									<div className="space-y-0.5">
										<FrameTitle className="flex items-center gap-2">
											<span>{t('settings.hosts.entries.title')}</span>
											<Badge size="sm" variant="secondary">
												{rows.length}
											</Badge>
										</FrameTitle>
										<FrameDescription className="text-xs">
											{snapshot?.last_applied_at
												? t('settings.hosts.entries.lastApplied', {
														time: formatTimestamp(snapshot.last_applied_at),
													})
												: t('settings.hosts.entries.neverApplied')}
										</FrameDescription>
									</div>
									<div className="flex flex-wrap items-center gap-2">
										<div
											role="tablist"
											className="inline-flex items-center rounded-lg border border-border/75 bg-background/75 p-0.5 backdrop-blur-md"
										>
											<Button
												role="tab"
												aria-selected={viewMode === 'grouped'}
												variant={viewMode === 'grouped' ? 'secondary' : 'ghost'}
												size="xs"
												onClick={() => setViewMode('grouped')}
											>
												<Layers className="size-3.5" />
												{t('settings.hosts.actions.groupedMode')}
											</Button>
											<Button
												role="tab"
												aria-selected={viewMode === 'table'}
												variant={viewMode === 'table' ? 'secondary' : 'ghost'}
												size="xs"
												onClick={() => setViewMode('table')}
											>
												<Table2 className="size-3.5" />
												{t('settings.hosts.actions.tableMode')}
											</Button>
											<Button
												role="tab"
												aria-selected={viewMode === 'source'}
												variant={viewMode === 'source' ? 'secondary' : 'ghost'}
												size="xs"
												onClick={() => setViewMode('source')}
											>
												<Code2 className="size-3.5" />
												{t('settings.hosts.actions.sourceMode')}
											</Button>
										</div>

										{viewMode !== 'source' && (
											<>
												<div className="relative">
													<Search className="pointer-events-none absolute top-1/2 left-2.5 z-10 size-3.5 -translate-y-1/2 text-muted-foreground" />
													<Input
														size="sm"
														nativeInput
														type="search"
														className="w-48 [&_input]:pl-7"
														value={searchQuery}
														onChange={(e) => setSearchQuery(e.target.value)}
														placeholder={t(
															'settings.hosts.filters.searchPlaceholder'
														)}
													/>
												</div>

												<Select
													value={effectiveGroupFilter}
													onValueChange={(value) =>
														setGroupFilter(value ?? ALL_GROUPS)
													}
												>
													<SelectTrigger size="sm" className="w-36 min-w-32">
														<SelectValue>
															{effectiveGroupFilter === ALL_GROUPS
																? t('settings.hosts.filters.allGroups')
																: effectiveGroupFilter}
														</SelectValue>
													</SelectTrigger>
													<SelectContent>
														<SelectItem value={ALL_GROUPS}>
															{t('settings.hosts.filters.allGroups')}
														</SelectItem>
														{groups.map((group) => (
															<SelectItem key={group} value={group}>
																{group}
															</SelectItem>
														))}
													</SelectContent>
												</Select>
											</>
										)}

										<Button
											variant="outline"
											size="sm"
											disabled={!supported || busyAction !== null}
											onClick={() =>
												setAddDialog({
													open: true,
													initialIp: '127.0.0.1',
													initialGroup: '',
													quickLocal: true,
												})
											}
										>
											<Laptop className="size-3.5" />
											{t('settings.hosts.actions.quickLocal')}
										</Button>
									</div>
								</FrameHeader>

								{groupSummaries.length > 0 && (
									<div className="flex flex-wrap items-center gap-2 border-b border-border/60 bg-background/50 px-4 py-2.5 backdrop-blur-md">
										<span className="text-xs font-medium text-muted-foreground">
											{t('settings.hosts.groups.barLabel')}
										</span>
										{groupSummaries.map((summary) => {
											const label =
												summary.name || t('settings.hosts.groups.ungrouped')
											const allEnabled = summary.enabled === summary.total
											const noneEnabled = summary.enabled === 0
											const nextEnabled = !allEnabled
											return (
												<button
													key={summary.name || '__ungrouped__'}
													type="button"
													disabled={!supported || busyAction !== null}
													aria-pressed={allEnabled}
													title={t('settings.hosts.groups.toggleTitle', {
														group: label,
													})}
													onClick={() =>
														handleToggleGroup(
															summary.name,
															nextEnabled,
															summary.total
														)
													}
													className={cn(
														'inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs transition-colors',
														'disabled:cursor-not-allowed disabled:opacity-50',
														allEnabled
															? 'border-emerald-500/35 bg-emerald-500/10 text-foreground hover:bg-emerald-500/15'
															: noneEnabled
																? 'border-border/75 bg-card/75 text-muted-foreground hover:bg-muted/60 hover:text-foreground'
																: 'border-amber-500/35 bg-amber-500/10 text-foreground hover:bg-amber-500/15'
													)}
												>
													<span
														className={cn(
															'size-1.5 shrink-0 rounded-full',
															allEnabled
																? 'bg-[#34c759] dark:bg-[#30d158]'
																: noneEnabled
																	? 'bg-muted-foreground/50'
																	: 'bg-[#ff9500] dark:bg-[#ff9f0a]'
														)}
													/>
													<span className="max-w-36 truncate font-medium">
														{label}
													</span>
													<span className="font-mono text-[11px] text-muted-foreground">
														{summary.enabled}/{summary.total}
													</span>
												</button>
											)
										})}
									</div>
								)}

								<FramePanel className="overflow-hidden p-0 sm:p-0">
									{viewMode === 'source' ? (
										<HostsSourceEditor
											rows={rows}
											disabled={!supported || busyAction !== null}
											onApply={handleApplySource}
										/>
									) : viewMode === 'grouped' ? (
										<HostsIpGroupedView
											rows={filteredRows}
											totalRowsCount={rows.length}
											searchQuery={searchQuery}
											validations={validations}
											disabled={!supported || busyAction !== null}
											describeRowError={describeRowError}
											onUpdateRow={updateRow}
											onToggleIpGroup={handleToggleIpGroup}
											onRenameIpGroup={handleRenameIpGroup}
											onQuickAddForIp={(ip) =>
												setAddDialog({
													open: true,
													initialIp: ip,
													initialGroup:
														effectiveGroupFilter === ALL_GROUPS
															? ''
															: effectiveGroupFilter,
													quickLocal: false,
												})
											}
											onDeleteRow={setDeleteTarget}
											onDeleteIpGroup={(group) => {
												if (group.totalCount === 1) {
													setDeleteTarget(group.rows[0])
												} else {
													setDeleteGroupTarget(group)
												}
											}}
											onClearFilters={() => {
												setSearchQuery('')
												setGroupFilter(ALL_GROUPS)
											}}
										/>
									) : (
										<div className="overflow-x-auto">
											<table className="w-full border-collapse text-sm">
												<thead>
													<tr className="border-b bg-muted/30 text-left text-xs font-medium text-muted-foreground">
														<th className="w-14 px-3 py-2.5">
															{t('settings.hosts.table.enabled')}
														</th>
														<th className="w-40 px-2 py-2.5">
															{t('settings.hosts.table.ip')}
														</th>
														<th className="min-w-44 px-2 py-2.5">
															{t('settings.hosts.table.host')}
														</th>
														<th className="w-32 px-2 py-2.5">
															{t('settings.hosts.table.group')}
														</th>
														<th className="min-w-40 px-2 py-2.5">
															{t('settings.hosts.table.note')}
														</th>
														<th className="w-11 px-2 py-2.5" />
													</tr>
												</thead>
												<tbody>
													{filteredRows.length === 0 ? (
														<tr>
															<td
																colSpan={6}
																className="px-4 py-10 text-center text-muted-foreground text-sm"
															>
																{rows.length === 0 ? (
																	t('settings.hosts.table.emptyList')
																) : (
																	<div className="flex flex-col items-center gap-2">
																		<span>
																			{t('settings.hosts.table.noMatches')}
																		</span>
																		<Button
																			variant="ghost"
																			size="xs"
																			onClick={() => {
																				setSearchQuery('')
																				setGroupFilter(ALL_GROUPS)
																			}}
																		>
																			{t('settings.hosts.filters.clear')}
																		</Button>
																	</div>
																)}
															</td>
														</tr>
													) : (
														filteredRows.map((row) => {
															const v = validations.get(row.id)
															const rowErrText = describeRowError(v)
															const hasRowErr = Boolean(rowErrText)
															return (
																<Fragment key={row.id}>
																	<tr
																		className={cn(
																			'border-b transition-colors hover:bg-muted/20',
																			hasRowErr &&
																				'border-b-0 bg-destructive/4',
																			!row.enabled &&
																				'[&_input]:text-muted-foreground'
																		)}
																	>
																		<td className="px-3 py-2 align-middle">
																			<Switch
																				checked={row.enabled}
																				aria-label={t(
																					'settings.hosts.table.enabled'
																				)}
																				disabled={
																					!supported || busyAction !== null
																				}
																				onCheckedChange={(checked) =>
																					updateRow(row.id, 'enabled', checked)
																				}
																			/>
																		</td>
																		<td className="px-2 py-2 align-middle">
																			<Input
																				size="sm"
																				nativeInput
																				className="font-mono"
																				value={row.ip}
																				disabled={
																					!supported || busyAction !== null
																				}
																				aria-invalid={v?.ipError !== null}
																				onChange={(e) =>
																					updateRow(
																						row.id,
																						'ip',
																						e.target.value
																					)
																				}
																				placeholder="127.0.0.1"
																			/>
																		</td>
																		<td className="px-2 py-2 align-middle">
																			<Input
																				size="sm"
																				nativeInput
																				className="font-mono"
																				value={row.host}
																				disabled={
																					!supported || busyAction !== null
																				}
																				aria-invalid={v?.hostError !== null}
																				onChange={(e) =>
																					updateRow(
																						row.id,
																						'host',
																						e.target.value
																					)
																				}
																				placeholder="app.local.test"
																			/>
																		</td>
																		<td className="px-2 py-2 align-middle">
																			<Input
																				size="sm"
																				nativeInput
																				list="hosts-group-suggestions"
																				value={row.group}
																				disabled={
																					!supported || busyAction !== null
																				}
																				onChange={(e) =>
																					updateRow(
																						row.id,
																						'group',
																						e.target.value
																					)
																				}
																				placeholder={t(
																					'settings.hosts.table.groupPlaceholder'
																				)}
																			/>
																		</td>
																		<td className="px-2 py-2 align-middle">
																			<div className="flex items-center gap-1.5">
																				<Input
																					size="sm"
																					nativeInput
																					value={row.note}
																					disabled={
																						!supported || busyAction !== null
																					}
																					onChange={(e) =>
																						updateRow(
																							row.id,
																							'note',
																							e.target.value
																						)
																					}
																					placeholder={t(
																						'settings.hosts.table.notePlaceholder'
																					)}
																				/>
																				{row.imported && (
																					<Badge
																						size="sm"
																						variant="secondary"
																						title={t(
																							'settings.hosts.table.importedHint'
																						)}
																					>
																						{t('settings.hosts.table.imported')}
																					</Badge>
																				)}
																			</div>
																		</td>
																		<td className="px-2 py-2 text-right align-middle">
																			<Button
																				variant="ghost"
																				size="icon-sm"
																				disabled={
																					!supported || busyAction !== null
																				}
																				aria-label={t(
																					'settings.hosts.table.delete'
																				)}
																				title={t('settings.hosts.table.delete')}
																				className="text-muted-foreground hover:text-destructive"
																				onClick={() => setDeleteTarget(row)}
																			>
																				<Trash2 className="size-4" />
																			</Button>
																		</td>
																	</tr>
																	{hasRowErr && (
																		<tr className="border-b bg-destructive/4">
																			<td />
																			<td
																				colSpan={5}
																				className="px-2 pb-2 text-xs font-medium text-destructive"
																			>
																				<span className="inline-flex items-center gap-1.5">
																					<AlertCircle className="size-3.5 shrink-0" />
																					<span>{rowErrText}</span>
																				</span>
																			</td>
																		</tr>
																	)}
																</Fragment>
															)
														})
													)}
												</tbody>
											</table>
										</div>
									)}
									<datalist id="hosts-group-suggestions">
										{groups.map((group) => (
											<option key={group} value={group} />
										))}
									</datalist>
								</FramePanel>
							</Frame>

							{/* Read-only block preview */}
							<Frame>
								<FrameHeader className="flex-row flex-wrap items-center justify-between gap-3">
									<div className="space-y-0.5">
										<FrameTitle>{t('settings.hosts.preview.title')}</FrameTitle>
										<FrameDescription className="text-xs">
											{t('settings.hosts.preview.description')}
										</FrameDescription>
									</div>
									<div className="flex items-center gap-2">
										<Badge size="sm" variant="info">
											{t('settings.hosts.preview.readonly')}
										</Badge>
										<Button
											variant="outline"
											size="sm"
											disabled={!snapshot}
											onClick={handleOpenVerify}
										>
											<ShieldCheck className="size-3.5" />
											{t('settings.hosts.actions.verify')}
										</Button>
									</div>
								</FrameHeader>
								<FramePanel className="space-y-2.5">
									<pre className="overflow-x-auto rounded-lg border bg-muted/40 p-3.5 font-mono text-xs leading-relaxed">
										<div className="text-muted-foreground">
											{t('settings.hosts.preview.outsideUntouchedComment')}
										</div>
										<div className="font-medium text-blue-600 dark:text-blue-400">
											{BLOCK_BEGIN}
										</div>
										{previewLines.length === 0 ? (
											<div className="text-muted-foreground">
												{t('settings.hosts.preview.emptyBlockComment')}
											</div>
										) : (
											previewLines.map((line) => (
												<div
													key={line.key}
													className={cn(
														line.disabled
															? 'text-muted-foreground/75'
															: 'text-foreground'
													)}
												>
													{line.text}
												</div>
											))
										)}
										<div className="font-medium text-blue-600 dark:text-blue-400">
											{BLOCK_END}
										</div>
									</pre>
									<p className="text-muted-foreground text-xs">
										{t('settings.hosts.preview.footerHelp')}
									</p>
								</FramePanel>
							</Frame>

							{/* Sticky bottom action bar */}
							<div className="sticky bottom-3 z-10 flex flex-wrap items-center justify-between gap-3 rounded-[16px] glass-overlay apple-surface-elevated px-4 py-3">
								<div className="flex items-center gap-2 text-[13px]">
									<span
										className={cn(
											'size-2 shrink-0 rounded-full',
											actionState.footerStatus === 'errors'
												? 'bg-[#ff3b30] dark:bg-[#ff453a]'
												: actionState.footerStatus === 'synced'
													? 'bg-[#34c759] dark:bg-[#30d158]'
													: 'bg-[#ff9500] dark:bg-[#ff9f0a]'
										)}
									/>
									<span
										className={cn(
											actionState.footerStatus === 'errors'
												? 'font-medium text-destructive'
												: actionState.footerStatus === 'synced'
													? 'text-muted-foreground'
													: 'font-medium text-foreground'
										)}
									>
										{actionState.footerStatus === 'errors'
											? t('settings.hosts.footer.invalidCount', {
													count: invalidCount,
												})
											: actionState.footerStatus === 'dirty'
												? t('settings.hosts.footer.unsavedCount', {
														count: changeCount,
													})
												: actionState.footerStatus === 'out_of_sync'
													? t('settings.hosts.footer.outOfSync')
													: t('settings.hosts.footer.allApplied')}
									</span>
								</div>

								<div className="flex flex-wrap items-center gap-2">
									<Button
										variant="outline"
										size="sm"
										disabled={!actionState.canRevert}
										onClick={handleRevert}
									>
										<Undo2 className="size-3.5" />
										{t('settings.hosts.footer.revert')}
									</Button>
									<Button
										variant="outline"
										size="sm"
										disabled={!actionState.canFlushDns}
										onClick={() => void handleFlushDns()}
									>
										{busyAction === 'flush' ? (
											<Loader2 className="size-3.5 animate-spin" />
										) : (
											<RefreshCw className="size-3.5" />
										)}
										{t('settings.hosts.footer.flushDns')}
									</Button>
									<Button
										size="sm"
										disabled={!actionState.canSave}
										onClick={() => void handleSave()}
									>
										{busyAction === 'save' ? (
											<Loader2 className="size-3.5 animate-spin" />
										) : (
											<Save className="size-3.5" />
										)}
										{t('settings.hosts.footer.saveAndApply')}
									</Button>
								</div>
							</div>
						</>
					)}
				</div>
			</div>

			<AddEntriesDialog
				open={addDialog.open}
				onOpenChange={(open) => setAddDialog((prev) => ({ ...prev, open }))}
				initialIp={addDialog.initialIp}
				initialGroup={addDialog.initialGroup}
				title={
					addDialog.quickLocal
						? t('settings.hosts.actions.quickLocal')
						: t('settings.hosts.addDialog.title')
				}
				description={
					addDialog.quickLocal
						? t('settings.hosts.addDialog.quickLocalDescription')
						: t('settings.hosts.addDialog.description')
				}
				existingRows={rows}
				outsideHosts={outsideHosts}
				onAdd={handleAddEntries}
			/>

			<HostsRemoteSubscribeDialog
				open={remoteDialogOpen}
				onOpenChange={setRemoteDialogOpen}
				existingRows={rows}
				supported={supported}
				onApplyGroup={handleApplyRemoteGroup}
			/>

			<DeleteEntryDialog
				entry={deleteTarget}
				onOpenChange={(open) => {
					if (!open) setDeleteTarget(null)
				}}
				onConfirm={handleDeleteConfirm}
			/>

			<DeleteIpGroupDialog
				ip={
					deleteGroupTarget
						? deleteGroupTarget.ip || t('settings.hosts.ipGroups.missingIp')
						: null
				}
				count={deleteGroupTarget?.totalCount ?? 0}
				onOpenChange={(open) => {
					if (!open) setDeleteGroupTarget(null)
				}}
				onConfirm={handleDeleteIpGroupConfirm}
			/>

			<BackupsDialog
				open={backupsOpen}
				onOpenChange={setBackupsOpen}
				backups={snapshot?.backups ?? []}
				supported={supported}
				restoring={busyAction === 'restore'}
				formatTimestamp={formatTimestamp}
				onRestore={handleRestoreBackup}
			/>

			<VerifyResolutionDialog
				open={verifyOpen}
				onOpenChange={setVerifyOpen}
				loading={verifyLoading}
				results={verifyResults}
				hasUnsavedChanges={actionState.verifyHasUnsavedChanges}
				onRerun={() => void runVerification()}
			/>
		</>
	)
}
