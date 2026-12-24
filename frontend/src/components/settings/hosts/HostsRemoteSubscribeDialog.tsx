import { AlertCircle, Globe, Loader2 } from 'lucide-react'
import { useCallback, useEffect, useMemo, useState } from 'react'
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
import { useTranslation } from '@/i18n'
import {
	fetchRemoteHosts,
	parseHostsCommandError,
	type RemoteHostsResponse,
} from '@/lib/hosts-api'
import {
	deriveRemoteGroupName,
	diffHostsRows,
	type HostsDraftRow,
	type HostsEntry,
	parseHostsSourceText,
	type RemoteHostsUrlErrorCode,
	sanitizeSingleLine,
	validateRemoteHostsUrl,
} from '@/lib/hosts-utils'

const PREVIEW_ROW_LIMIT = 50

interface HostsRemoteSubscribeDialogProps {
	open: boolean
	onOpenChange: (open: boolean) => void
	existingRows: HostsDraftRow[]
	supported: boolean
	onApplyGroup: (group: string, entries: HostsEntry[]) => void
}

export function HostsRemoteSubscribeDialog({
	open,
	onOpenChange,
	existingRows,
	supported,
	onApplyGroup,
}: HostsRemoteSubscribeDialogProps) {
	const { t } = useTranslation()
	const [urlInput, setUrlInput] = useState('')
	const [groupInput, setGroupInput] = useState('')
	const [fetching, setFetching] = useState(false)
	const [fetchError, setFetchError] = useState('')
	const [response, setResponse] = useState<RemoteHostsResponse | null>(null)

	useEffect(() => {
		if (open) {
			setUrlInput('')
			setGroupInput('')
			setFetching(false)
			setFetchError('')
			setResponse(null)
		}
	}, [open])

	const describeUrlError = useCallback(
		(code: RemoteHostsUrlErrorCode): string => {
			switch (code) {
				case 'empty':
					return t('settings.hosts.remoteDialog.errEmpty')
				case 'invalid_url':
					return t('settings.hosts.remoteDialog.errInvalidUrl')
				case 'unsupported_scheme':
					return t('settings.hosts.remoteDialog.errUnsupportedScheme')
				case 'credentials_not_allowed':
					return t('settings.hosts.remoteDialog.errCredentials')
				case 'blocked_host':
					return t('settings.hosts.remoteDialog.errBlockedHost')
			}
		},
		[t]
	)

	const urlCheck = useMemo(() => validateRemoteHostsUrl(urlInput), [urlInput])

	const resolvedGroup = useMemo(() => {
		const manual = sanitizeSingleLine(groupInput)
		if (manual) return manual
		if (response) return deriveRemoteGroupName(response.url)
		return deriveRemoteGroupName(urlInput)
	}, [groupInput, response, urlInput])

	const parsed = useMemo(() => {
		if (!response) return null
		return parseHostsSourceText(response.content)
	}, [response])

	const targetEntries = useMemo<HostsEntry[]>(() => {
		if (!parsed) return []
		return parsed.rows.map((entry) => ({
			...entry,
			group: resolvedGroup,
		}))
	}, [parsed, resolvedGroup])

	const existingInGroup = useMemo(
		() =>
			existingRows.filter(
				(row) => sanitizeSingleLine(row.group) === resolvedGroup
			),
		[existingRows, resolvedGroup]
	)

	const diff = useMemo(
		() => diffHostsRows(existingInGroup, targetEntries),
		[existingInGroup, targetEntries]
	)

	const handleFetch = useCallback(async () => {
		if (!urlCheck.ok) {
			setFetchError(describeUrlError(urlCheck.code))
			return
		}
		setFetching(true)
		setFetchError('')
		setResponse(null)
		try {
			const res = await fetchRemoteHosts(urlCheck.url)
			setResponse(res)
			if (!sanitizeSingleLine(groupInput)) {
				setGroupInput(deriveRemoteGroupName(res.url))
			}
		} catch (raw) {
			const err = parseHostsCommandError(raw)
			setFetchError(err.message || t('settings.hosts.remoteDialog.fetchFailed'))
		} finally {
			setFetching(false)
		}
	}, [describeUrlError, groupInput, t, urlCheck])

	const handleApply = useCallback(() => {
		if (!supported || !parsed || targetEntries.length === 0) return
		onApplyGroup(resolvedGroup, targetEntries)
		onOpenChange(false)
	}, [
		onApplyGroup,
		onOpenChange,
		parsed,
		resolvedGroup,
		supported,
		targetEntries,
	])

	const previewSlice = targetEntries.slice(0, PREVIEW_ROW_LIMIT)
	const remainingCount = Math.max(0, targetEntries.length - previewSlice.length)

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogPopup
				centered
				className="max-w-2xl bg-background/75 backdrop-blur-md"
			>
				<DialogHeader>
					<DialogTitle className="flex items-center gap-2">
						<Globe className="size-4 text-muted-foreground" />
						<span>{t('settings.hosts.remoteDialog.title')}</span>
					</DialogTitle>
					<DialogDescription>
						{t('settings.hosts.remoteDialog.description')}
					</DialogDescription>
				</DialogHeader>

				<DialogPanel className="space-y-4">
					<div className="grid gap-3 sm:grid-cols-[1fr_11rem]">
						<div className="space-y-1.5">
							<Label htmlFor="hosts-remote-url">
								{t('settings.hosts.remoteDialog.urlLabel')}
							</Label>
							<Input
								id="hosts-remote-url"
								nativeInput
								type="url"
								className="font-mono"
								value={urlInput}
								disabled={fetching}
								onChange={(e) => {
									setUrlInput(e.target.value)
									if (fetchError) setFetchError('')
								}}
								onKeyDown={(e) => {
									if (e.key === 'Enter') {
										e.preventDefault()
										void handleFetch()
									}
								}}
								placeholder={t('settings.hosts.remoteDialog.urlPlaceholder')}
							/>
						</div>

						<div className="space-y-1.5">
							<Label htmlFor="hosts-remote-group">
								{t('settings.hosts.remoteDialog.groupLabel')}
							</Label>
							<Input
								id="hosts-remote-group"
								nativeInput
								list="hosts-group-suggestions"
								value={groupInput}
								disabled={fetching}
								onChange={(e) => setGroupInput(e.target.value)}
								placeholder={t('settings.hosts.remoteDialog.groupPlaceholder')}
							/>
						</div>
					</div>

					<div className="flex flex-wrap items-center justify-between gap-2">
						<div className="text-xs text-destructive">
							{urlInput.trim() && !urlCheck.ok
								? describeUrlError(urlCheck.code)
								: fetchError || null}
						</div>
						<Button
							variant="outline"
							size="sm"
							disabled={fetching || !urlCheck.ok}
							onClick={() => void handleFetch()}
						>
							{fetching ? (
								<Loader2 className="size-3.5 animate-spin" />
							) : (
								<Globe className="size-3.5" />
							)}
							{fetching
								? t('settings.hosts.remoteDialog.fetching')
								: t('settings.hosts.remoteDialog.fetchPreview')}
						</Button>
					</div>

					{response && parsed && (
						<div className="space-y-3 rounded-xl border border-border/75 bg-background/60 p-3">
							<div className="flex flex-wrap items-center gap-2 text-xs">
								<Badge size="sm" variant="secondary">
									{t('settings.hosts.remoteDialog.bytesMeta', {
										bytes: response.bytes,
									})}
								</Badge>
								<Badge size="sm" variant="info">
									{t('settings.hosts.remoteDialog.parsedCount', {
										count: parsed.rows.length,
									})}
								</Badge>
								{parsed.skippedLines.length > 0 && (
									<Badge size="sm" variant="outline">
										{t('settings.hosts.source.skippedCount', {
											count: parsed.skippedLines.length,
										})}
									</Badge>
								)}
								{parsed.errors.length > 0 && (
									<Badge size="sm" variant="error">
										{t('settings.hosts.source.errorCount', {
											count: parsed.errors.length,
										})}
									</Badge>
								)}
								<span className="font-mono text-[11.5px] text-muted-foreground">
									{t('settings.hosts.source.diffSummary', {
										added: diff.added,
										removed: diff.removed,
										modified: diff.modified,
										toggled: diff.toggled,
									})}
								</span>
							</div>

							{targetEntries.length === 0 ? (
								<div className="flex items-center gap-2 py-4 text-xs text-muted-foreground">
									<AlertCircle className="size-4 shrink-0" />
									<span>{t('settings.hosts.remoteDialog.emptyPreview')}</span>
								</div>
							) : (
								<div className="max-h-56 overflow-y-auto rounded-lg border bg-card/60">
									<table className="w-full border-collapse text-xs">
										<thead className="sticky top-0 border-b bg-muted/60 text-left text-muted-foreground backdrop-blur-sm">
											<tr>
												<th className="w-16 px-2.5 py-1.5 font-medium">
													{t('settings.hosts.table.enabled')}
												</th>
												<th className="w-32 px-2 py-1.5 font-medium">
													{t('settings.hosts.table.ip')}
												</th>
												<th className="px-2 py-1.5 font-medium">
													{t('settings.hosts.table.host')}
												</th>
												<th className="px-2 py-1.5 font-medium">
													{t('settings.hosts.table.note')}
												</th>
											</tr>
										</thead>
										<tbody className="divide-y">
											{previewSlice.map((entry) => (
												<tr
													key={`${entry.ip}-${entry.host}-${entry.enabled}`}
													className={
														entry.enabled
															? 'text-foreground'
															: 'text-muted-foreground'
													}
												>
													<td className="px-2.5 py-1.5">
														{entry.enabled
															? t('settings.hosts.state.enabled')
															: t('settings.hosts.state.disabled')}
													</td>
													<td className="px-2 py-1.5 font-mono">{entry.ip}</td>
													<td className="px-2 py-1.5 font-mono">
														{entry.host}
													</td>
													<td className="px-2 py-1.5 text-muted-foreground">
														{entry.note}
													</td>
												</tr>
											))}
										</tbody>
									</table>
									{remainingCount > 0 && (
										<div className="border-t bg-muted/30 px-2.5 py-1.5 text-center text-xs text-muted-foreground">
											{t('settings.hosts.remoteDialog.moreRows', {
												count: remainingCount,
											})}
										</div>
									)}
								</div>
							)}

							<p className="text-xs text-muted-foreground">
								{t('settings.hosts.remoteDialog.replaceHint', {
									group: resolvedGroup,
								})}
							</p>
						</div>
					)}
				</DialogPanel>

				<DialogFooter>
					<DialogClose render={<Button variant="outline" />}>
						{t('cancel')}
					</DialogClose>
					<Button
						disabled={!supported || !parsed || targetEntries.length === 0}
						onClick={handleApply}
					>
						{t('settings.hosts.remoteDialog.applyToDraft')}
					</Button>
				</DialogFooter>
			</DialogPopup>
		</Dialog>
	)
}
