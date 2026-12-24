import {
	AlertTriangle,
	CheckCircle2,
	Loader2,
	RefreshCw,
	RotateCcw,
	XCircle,
} from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from '@/i18n'
import type { HostsBackupInfo, HostsVerifyResult } from '@/lib/hosts-api'
import {
	buildVerifyResultKeys,
	type HostsDraftRow,
	sanitizeSingleLine,
	validateBatchAdd,
} from '@/lib/hosts-utils'
import {
	AlertDialog,
	AlertDialogClose,
	AlertDialogDescription,
	AlertDialogFooter,
	AlertDialogHeader,
	AlertDialogPopup,
	AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
	Dialog,
	DialogClose,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogPanel,
	DialogPopup,
	DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Textarea } from '@/components/ui/textarea'

interface AddEntriesDialogProps {
	open: boolean
	onOpenChange: (open: boolean) => void
	initialIp: string
	initialGroup?: string
	title: string
	description: string
	existingRows: HostsDraftRow[]
	outsideHosts: string[]
	onAdd: (ip: string, hosts: string[], group: string) => void
}

export function AddEntriesDialog({
	open,
	onOpenChange,
	initialIp,
	initialGroup = '',
	title,
	description,
	existingRows,
	outsideHosts,
	onAdd,
}: AddEntriesDialogProps) {
	const { t } = useTranslation()
	const [ip, setIp] = useState(initialIp)
	const [hostsText, setHostsText] = useState('')
	const [group, setGroup] = useState(initialGroup)
	const [error, setError] = useState('')

	useEffect(() => {
		if (open) {
			setIp(initialIp || '127.0.0.1')
			setHostsText('')
			setGroup(initialGroup)
			setError('')
		}
	}, [open, initialIp, initialGroup])

	const handleSubmit = () => {
		const check = validateBatchAdd(ip, hostsText, existingRows, outsideHosts)
		if (!check.ok) {
			switch (check.code) {
				case 'invalid_address':
					setError(t('settings.hosts.validation.invalidAddress'))
					return
				case 'empty_hosts':
					setError(t('settings.hosts.addDialog.emptyHosts'))
					return
				case 'reserved_hostname':
					setError(
						t('settings.hosts.validation.reservedHostname', {
							host: check.value ?? '',
						})
					)
					return
				case 'invalid_hostname':
					setError(
						t('settings.hosts.validation.invalidHostnameWithValue', {
							host: check.value ?? '',
						})
					)
					return
				case 'duplicate_in_batch':
					setError(
						t('settings.hosts.addDialog.duplicateInBatch', {
							host: check.value ?? '',
						})
					)
					return
				case 'duplicate_in_list':
					setError(
						t('settings.hosts.validation.duplicateInList', {
							host: check.value ?? '',
							state: check.duplicateEnabled
								? t('settings.hosts.state.enabled')
								: t('settings.hosts.state.disabled'),
						})
					)
					return
				case 'defined_outside_block':
					setError(
						t('settings.hosts.validation.definedOutsideWithValue', {
							host: check.value ?? '',
						})
					)
					return
			}
		}

		onAdd(check.ip, check.hosts, sanitizeSingleLine(group))
		onOpenChange(false)
	}

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogPopup centered>
				<DialogHeader>
					<DialogTitle>{title}</DialogTitle>
					<DialogDescription>{description}</DialogDescription>
				</DialogHeader>
				<DialogPanel className="space-y-4">
					<div className="space-y-1.5">
						<Label htmlFor="hosts-add-ip">{t('settings.hosts.table.ip')}</Label>
						<Input
							id="hosts-add-ip"
							nativeInput
							className="font-mono"
							value={ip}
							onChange={(e) => {
								setIp(e.target.value)
								if (error) setError('')
							}}
							placeholder="127.0.0.1"
						/>
					</div>

					<div className="space-y-1.5">
						<Label htmlFor="hosts-add-domains">
							{t('settings.hosts.addDialog.hostsLabel')}
						</Label>
						<Textarea
							id="hosts-add-domains"
							className="font-mono"
							rows={4}
							value={hostsText}
							onChange={(e) => {
								setHostsText(e.target.value)
								if (error) setError('')
							}}
							onKeyDown={(e) => {
								if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
									e.preventDefault()
									handleSubmit()
								}
							}}
							placeholder={'app.local.test\napi.local.test'}
							autoFocus
						/>
					</div>

					<div className="space-y-1.5">
						<Label htmlFor="hosts-add-group">
							{t('settings.hosts.addDialog.groupLabel')}
						</Label>
						<Input
							id="hosts-add-group"
							nativeInput
							list="hosts-group-suggestions"
							value={group}
							onChange={(e) => setGroup(e.target.value)}
							placeholder={t('settings.hosts.addDialog.groupPlaceholder')}
						/>
					</div>

					{error && (
						<p className="text-destructive text-xs font-medium">{error}</p>
					)}
				</DialogPanel>
				<DialogFooter>
					<DialogClose render={<Button variant="outline" />}>
						{t('cancel')}
					</DialogClose>
					<Button onClick={handleSubmit}>
						{t('settings.hosts.addDialog.confirm')}
					</Button>
				</DialogFooter>
			</DialogPopup>
		</Dialog>
	)
}

interface DeleteEntryDialogProps {
	entry: HostsDraftRow | null
	onOpenChange: (open: boolean) => void
	onConfirm: (entry: HostsDraftRow) => void
}

export function DeleteEntryDialog({
	entry,
	onOpenChange,
	onConfirm,
}: DeleteEntryDialogProps) {
	const { t } = useTranslation()
	const lastEntryRef = useRef<HostsDraftRow | null>(null)
	if (entry) {
		lastEntryRef.current = entry
	}
	const displayEntry = entry ?? lastEntryRef.current

	return (
		<AlertDialog open={entry !== null} onOpenChange={onOpenChange}>
			<AlertDialogPopup>
				<AlertDialogHeader>
					<AlertDialogTitle>
						{t('settings.hosts.deleteDialog.title')}
					</AlertDialogTitle>
					<AlertDialogDescription>
						{t('settings.hosts.deleteDialog.description', {
							host: displayEntry?.host || displayEntry?.ip || '',
						})}
					</AlertDialogDescription>
				</AlertDialogHeader>
				<AlertDialogFooter>
					<AlertDialogClose render={<Button variant="outline" />}>
						{t('cancel')}
					</AlertDialogClose>
					<Button
						variant="destructive"
						onClick={() => {
							if (entry) onConfirm(entry)
						}}
					>
						{t('settings.hosts.deleteDialog.confirm')}
					</Button>
				</AlertDialogFooter>
			</AlertDialogPopup>
		</AlertDialog>
	)
}

interface DeleteIpGroupDialogProps {
	ip: string | null
	count: number
	onOpenChange: (open: boolean) => void
	onConfirm: () => void
}

export function DeleteIpGroupDialog({
	ip,
	count,
	onOpenChange,
	onConfirm,
}: DeleteIpGroupDialogProps) {
	const { t } = useTranslation()
	const lastRef = useRef<{ ip: string; count: number }>({ ip: '', count: 0 })
	if (ip !== null) {
		lastRef.current = { ip, count }
	}
	const display = ip !== null ? { ip, count } : lastRef.current

	return (
		<AlertDialog open={ip !== null} onOpenChange={onOpenChange}>
			<AlertDialogPopup>
				<AlertDialogHeader>
					<AlertDialogTitle>
						{t('settings.hosts.deleteGroupDialog.title', {
							ip: display.ip,
						})}
					</AlertDialogTitle>
					<AlertDialogDescription>
						{t('settings.hosts.deleteGroupDialog.description', {
							ip: display.ip,
							count: display.count,
						})}
					</AlertDialogDescription>
				</AlertDialogHeader>
				<AlertDialogFooter>
					<AlertDialogClose render={<Button variant="outline" />}>
						{t('cancel')}
					</AlertDialogClose>
					<Button variant="destructive" onClick={onConfirm}>
						{t('settings.hosts.deleteGroupDialog.confirm')}
					</Button>
				</AlertDialogFooter>
			</AlertDialogPopup>
		</AlertDialog>
	)
}

interface BackupsDialogProps {
	open: boolean
	onOpenChange: (open: boolean) => void
	backups: HostsBackupInfo[]
	supported: boolean
	restoring: boolean
	formatTimestamp: (unixSec: number) => string
	onRestore: (backup: HostsBackupInfo) => Promise<void>
}

export function BackupsDialog({
	open,
	onOpenChange,
	backups,
	supported,
	restoring,
	formatTimestamp,
	onRestore,
}: BackupsDialogProps) {
	const { t } = useTranslation()
	const [pendingRestore, setPendingRestore] = useState<HostsBackupInfo | null>(
		null
	)
	const lastRestoreRef = useRef<HostsBackupInfo | null>(null)
	if (pendingRestore) {
		lastRestoreRef.current = pendingRestore
	}
	const displayRestore = pendingRestore ?? lastRestoreRef.current

	useEffect(() => {
		if (!open) setPendingRestore(null)
	}, [open])

	return (
		<>
			<Dialog open={open} onOpenChange={onOpenChange}>
				<DialogPopup centered>
					<DialogHeader>
						<DialogTitle>{t('settings.hosts.backupsDialog.title')}</DialogTitle>
						<DialogDescription>
							{t('settings.hosts.backupsDialog.description')}
						</DialogDescription>
					</DialogHeader>
					<DialogPanel>
						{backups.length === 0 ? (
							<div className="py-8 text-center text-sm text-muted-foreground">
								{t('settings.hosts.backupsDialog.empty')}
							</div>
						) : (
							<div className="divide-y rounded-lg border">
								{backups.map((backup, index) => (
									<div
										key={backup.name}
										className="flex items-center justify-between gap-3 px-3.5 py-2.5"
									>
										<div className="min-w-0">
											<div className="flex items-center gap-2 text-sm font-medium">
												<span>{formatTimestamp(backup.created_at)}</span>
												{index === 0 && (
													<Badge size="sm" variant="info">
														{t('settings.hosts.backupsDialog.latest')}
													</Badge>
												)}
											</div>
											<div className="text-xs text-muted-foreground">
												{t('settings.hosts.backupsDialog.entryCount', {
													count: backup.entry_count,
												})}
											</div>
										</div>
										<Button
											size="sm"
											variant="outline"
											disabled={!supported || restoring}
											onClick={() => setPendingRestore(backup)}
										>
											<RotateCcw className="size-3.5" />
											{t('settings.hosts.backupsDialog.restore')}
										</Button>
									</div>
								))}
							</div>
						)}
					</DialogPanel>
					<DialogFooter>
						<DialogClose render={<Button variant="outline" />}>
							{t('settings.hosts.actions.close')}
						</DialogClose>
					</DialogFooter>
				</DialogPopup>
			</Dialog>

			<AlertDialog
				open={pendingRestore !== null}
				onOpenChange={(nextOpen) => {
					if (!nextOpen && !restoring) setPendingRestore(null)
				}}
			>
				<AlertDialogPopup>
					<AlertDialogHeader>
						<AlertDialogTitle>
							{t('settings.hosts.backupsDialog.confirmTitle')}
						</AlertDialogTitle>
						<AlertDialogDescription>
							{t('settings.hosts.backupsDialog.confirmDescription', {
								time: displayRestore
									? formatTimestamp(displayRestore.created_at)
									: '',
							})}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogClose
							render={<Button variant="outline" disabled={restoring} />}
						>
							{t('cancel')}
						</AlertDialogClose>
						<Button
							variant="destructive"
							disabled={restoring}
							onClick={() => {
								if (!pendingRestore) return
								const target = pendingRestore
								void onRestore(target).finally(() => {
									setPendingRestore(null)
								})
							}}
						>
							{restoring && <Loader2 className="size-4 animate-spin" />}
							{t('settings.hosts.backupsDialog.confirmAction')}
						</Button>
					</AlertDialogFooter>
				</AlertDialogPopup>
			</AlertDialog>
		</>
	)
}

interface VerifyResolutionDialogProps {
	open: boolean
	onOpenChange: (open: boolean) => void
	loading: boolean
	results: HostsVerifyResult[]
	hasUnsavedChanges: boolean
	onRerun: () => void
}

export function VerifyResolutionDialog({
	open,
	onOpenChange,
	loading,
	results,
	hasUnsavedChanges,
	onRerun,
}: VerifyResolutionDialogProps) {
	const { t } = useTranslation()
	const keyedResults = buildVerifyResultKeys(results)

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogPopup centered className="max-w-xl">
				<DialogHeader>
					<DialogTitle>{t('settings.hosts.verifyDialog.title')}</DialogTitle>
					<DialogDescription>
						{t('settings.hosts.verifyDialog.description')}
					</DialogDescription>
				</DialogHeader>
				<DialogPanel className="space-y-3">
					{hasUnsavedChanges && (
						<div className="rounded-lg border border-warning/32 bg-warning/8 px-3 py-2 text-xs text-warning-foreground">
							{t('settings.hosts.verifyDialog.unsavedHint')}
						</div>
					)}

					{loading ? (
						<div className="flex items-center justify-center gap-2 py-8 text-sm text-muted-foreground">
							<Loader2 className="size-4 animate-spin" />
							<span>{t('settings.hosts.verifyDialog.checking')}</span>
						</div>
					) : keyedResults.length === 0 ? (
						<div className="py-8 text-center text-sm text-muted-foreground">
							{t('settings.hosts.verifyDialog.empty')}
						</div>
					) : (
						<div className="divide-y rounded-lg border">
							{keyedResults.map(({ key, item }) => (
								<div
									key={key}
									className="flex items-start gap-2.5 px-3.5 py-2.5 text-sm"
								>
									{item.matched ? (
										<CheckCircle2 className="mt-0.5 size-4 shrink-0 text-emerald-600 dark:text-emerald-400" />
									) : item.resolved_ips.length > 0 ? (
										<AlertTriangle className="mt-0.5 size-4 shrink-0 text-amber-600 dark:text-amber-400" />
									) : (
										<XCircle className="mt-0.5 size-4 shrink-0 text-destructive" />
									)}

									<div className="min-w-0 flex-1 space-y-0.5">
										<div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 font-mono text-xs">
											<span className="font-medium text-foreground">
												{item.host}
											</span>
											<span className="text-muted-foreground">→</span>
											{item.resolved_ips.length > 0 ? (
												<span
													className={
														item.matched
															? 'text-emerald-600 dark:text-emerald-400'
															: 'text-amber-600 dark:text-amber-400'
													}
												>
													{item.resolved_ips.join(', ')}
												</span>
											) : (
												<span className="text-destructive">
													{t('settings.hosts.verifyDialog.unresolved')}
												</span>
											)}
										</div>
										{!item.matched && (
											<div className="text-xs text-muted-foreground">
												{t('settings.hosts.verifyDialog.expected', {
													ip: item.expected_ip,
												})}
												{item.error ? ` · ${item.error}` : ''}
											</div>
										)}
									</div>
								</div>
							))}
						</div>
					)}
				</DialogPanel>
				<DialogFooter>
					<Button variant="outline" disabled={loading} onClick={onRerun}>
						<RefreshCw className={loading ? 'size-4 animate-spin' : 'size-4'} />
						{t('settings.hosts.verifyDialog.rerun')}
					</Button>
					<DialogClose render={<Button />}>
						{t('settings.hosts.actions.done')}
					</DialogClose>
				</DialogFooter>
			</DialogPopup>
		</Dialog>
	)
}
