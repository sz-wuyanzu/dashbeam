import {
	AlertCircle,
	Check,
	ChevronDown,
	ChevronRight,
	Pencil,
	Plus,
	Trash2,
	X,
} from 'lucide-react'
import { Fragment, useMemo, useState } from 'react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { useTranslation } from '@/i18n'
import {
	groupHostsRowsByIp,
	type HostsDraftRow,
	type HostsIpGroup,
	isValidIp,
	type RowValidation,
} from '@/lib/hosts-utils'
import { cn } from '@/lib/utils'

interface HostsIpGroupedViewProps {
	rows: HostsDraftRow[]
	totalRowsCount: number
	searchQuery: string
	validations: Map<string, RowValidation>
	disabled: boolean
	describeRowError: (v: RowValidation | undefined) => string
	onUpdateRow: <K extends keyof HostsDraftRow>(
		id: string,
		field: K,
		value: HostsDraftRow[K]
	) => void
	onToggleIpGroup: (
		group: HostsIpGroup<HostsDraftRow>,
		enabled: boolean
	) => void
	onRenameIpGroup: (group: HostsIpGroup<HostsDraftRow>, nextIp: string) => void
	onQuickAddForIp: (ip: string) => void
	onDeleteRow: (row: HostsDraftRow) => void
	onDeleteIpGroup: (group: HostsIpGroup<HostsDraftRow>) => void
	onClearFilters: () => void
}

export function HostsIpGroupedView({
	rows,
	totalRowsCount,
	searchQuery,
	validations,
	disabled,
	describeRowError,
	onUpdateRow,
	onToggleIpGroup,
	onRenameIpGroup,
	onQuickAddForIp,
	onDeleteRow,
	onDeleteIpGroup,
	onClearFilters,
}: HostsIpGroupedViewProps) {
	const { t } = useTranslation()
	const [expandedKeys, setExpandedKeys] = useState<Set<string>>(() => new Set())
	const [editingKey, setEditingKey] = useState<string | null>(null)
	const [draftIp, setDraftIp] = useState('')
	const [ipEditError, setIpEditError] = useState('')

	const ipGroups = useMemo(() => groupHostsRowsByIp(rows), [rows])
	const normalizedQuery = searchQuery.trim().toLowerCase()

	const toggleExpand = (key: string) => {
		setExpandedKeys((prev) => {
			const next = new Set(prev)
			if (next.has(key)) {
				next.delete(key)
			} else {
				next.add(key)
			}
			return next
		})
	}

	const startEditIp = (group: HostsIpGroup<HostsDraftRow>) => {
		if (disabled) return
		setEditingKey(group.key)
		setDraftIp(group.ip)
		setIpEditError('')
	}

	const cancelEditIp = () => {
		setEditingKey(null)
		setDraftIp('')
		setIpEditError('')
	}

	const commitEditIp = (group: HostsIpGroup<HostsDraftRow>) => {
		const trimmed = draftIp.trim()
		if (!isValidIp(trimmed)) {
			setIpEditError(t('settings.hosts.validation.invalidAddress'))
			return
		}
		if (trimmed !== group.ip) {
			onRenameIpGroup(group, trimmed)
		}
		cancelEditIp()
	}

	if (rows.length === 0) {
		return (
			<div className="px-4 py-10 text-center text-muted-foreground text-sm">
				{totalRowsCount === 0 ? (
					t('settings.hosts.table.emptyList')
				) : (
					<div className="flex flex-col items-center gap-2">
						<span>{t('settings.hosts.table.noMatches')}</span>
						<Button variant="ghost" size="xs" onClick={onClearFilters}>
							{t('settings.hosts.filters.clear')}
						</Button>
					</div>
				)}
			</div>
		)
	}

	return (
		<div className="space-y-2.5 p-3 sm:p-4">
			{ipGroups.map((group) => {
				const errorCount = group.rows.reduce(
					(acc, row) =>
						acc + (describeRowError(validations.get(row.id)) ? 1 : 0),
					0
				)
				const hasGroupError = errorCount > 0
				const isExpanded = expandedKeys.has(group.key) || hasGroupError
				const isEditing = editingKey === group.key
				const partialEnabled = !group.allEnabled && !group.noneEnabled
				const nextEnabled = !group.allEnabled
				const displayIp = group.ip || t('settings.hosts.ipGroups.missingIp')

				return (
					<div
						key={group.key}
						className={cn(
							'overflow-hidden rounded-xl border border-border/75 bg-background/60 backdrop-blur-md transition-colors',
							hasGroupError && 'border-destructive/45 bg-destructive/4',
							group.noneEnabled && !hasGroupError && 'bg-muted/20'
						)}
					>
						{/* Group header */}
						<div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2.5">
							<div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
								<Switch
									checked={group.allEnabled}
									aria-label={t('settings.hosts.ipGroups.toggleGroupAria', {
										ip: displayIp,
									})}
									disabled={disabled}
									onCheckedChange={() => onToggleIpGroup(group, nextEnabled)}
								/>

								<button
									type="button"
									onClick={() => toggleExpand(group.key)}
									aria-expanded={isExpanded}
									aria-label={
										isExpanded
											? t('settings.hosts.ipGroups.collapse')
											: t('settings.hosts.ipGroups.expand')
									}
									className="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground"
								>
									{isExpanded ? (
										<ChevronDown className="size-4" />
									) : (
										<ChevronRight className="size-4" />
									)}
								</button>

								<span
									className={cn(
										'size-1.5 shrink-0 rounded-full',
										hasGroupError
											? 'bg-[#ff3b30] dark:bg-[#ff453a]'
											: group.allEnabled
												? 'bg-[#34c759] dark:bg-[#30d158]'
												: partialEnabled
													? 'bg-[#ff9500] dark:bg-[#ff9f0a]'
													: 'bg-muted-foreground/45'
									)}
								/>

								{isEditing ? (
									<div className="flex flex-wrap items-center gap-1.5">
										<Input
											size="sm"
											nativeInput
											autoFocus
											className="h-7 w-44 font-mono text-xs"
											value={draftIp}
											aria-invalid={Boolean(ipEditError)}
											onChange={(e) => {
												setDraftIp(e.target.value)
												if (ipEditError) setIpEditError('')
											}}
											onKeyDown={(e) => {
												if (e.key === 'Enter') {
													e.preventDefault()
													commitEditIp(group)
												} else if (e.key === 'Escape') {
													e.preventDefault()
													cancelEditIp()
												}
											}}
											placeholder="127.0.0.1"
										/>
										<Button
											size="icon-xs"
											variant="secondary"
											aria-label={t('settings.hosts.ipGroups.saveIp')}
											onClick={() => commitEditIp(group)}
										>
											<Check className="size-3.5" />
										</Button>
										<Button
											size="icon-xs"
											variant="ghost"
											aria-label={t('settings.hosts.ipGroups.cancelIp')}
											onClick={cancelEditIp}
										>
											<X className="size-3.5" />
										</Button>
										{ipEditError && (
											<span className="text-[11px] font-medium text-destructive">
												{ipEditError}
											</span>
										)}
									</div>
								) : (
									<button
										type="button"
										disabled={disabled}
										title={t('settings.hosts.ipGroups.editIpTitle')}
										onClick={() => startEditIp(group)}
										className={cn(
											'group/ip inline-flex items-center gap-1.5 rounded-md px-1.5 py-0.5 font-mono text-[13px] font-semibold tracking-[-0.01em] transition-colors',
											'hover:bg-muted/60 disabled:cursor-not-allowed disabled:opacity-60',
											group.noneEnabled
												? 'text-muted-foreground'
												: 'text-foreground'
										)}
									>
										<span>{displayIp}</span>
										<Pencil className="size-3 text-muted-foreground opacity-0 transition-opacity group-hover/ip:opacity-100" />
									</button>
								)}

								<Badge
									size="sm"
									variant={partialEnabled ? 'warning' : 'secondary'}
								>
									<span className="font-mono">
										{group.allEnabled || group.noneEnabled
											? t('settings.hosts.ipGroups.hostCount', {
													count: group.totalCount,
												})
											: `${group.enabledCount}/${group.totalCount}`}
									</span>
								</Badge>

								{group.groups.slice(0, 3).map((profile) => (
									<Badge key={profile} size="sm" variant="outline">
										{profile}
									</Badge>
								))}
								{group.groups.length > 3 && (
									<Badge size="sm" variant="outline">
										+{group.groups.length - 3}
									</Badge>
								)}

								{hasGroupError && (
									<Badge size="sm" variant="error">
										<AlertCircle className="size-3" />
										{t('settings.hosts.ipGroups.errorBadge', {
											count: errorCount,
										})}
									</Badge>
								)}
							</div>

							<div className="flex shrink-0 items-center gap-1">
								<Button
									variant="ghost"
									size="xs"
									disabled={disabled}
									title={t('settings.hosts.ipGroups.addHostTitle', {
										ip: displayIp,
									})}
									onClick={() => onQuickAddForIp(group.ip || '127.0.0.1')}
								>
									<Plus className="size-3.5" />
									<span className="hidden sm:inline">
										{t('settings.hosts.ipGroups.addHost')}
									</span>
								</Button>
								<Button
									variant="ghost"
									size="xs"
									aria-expanded={isExpanded}
									onClick={() => toggleExpand(group.key)}
								>
									{isExpanded
										? t('settings.hosts.ipGroups.compact')
										: t('settings.hosts.ipGroups.details')}
								</Button>
								<Button
									variant="ghost"
									size="icon-xs"
									disabled={disabled}
									aria-label={t('settings.hosts.ipGroups.deleteGroupAria', {
										ip: displayIp,
									})}
									title={t('settings.hosts.ipGroups.deleteGroupAria', {
										ip: displayIp,
									})}
									className="text-muted-foreground hover:text-destructive"
									onClick={() => onDeleteIpGroup(group)}
								>
									<Trash2 className="size-3.5" />
								</Button>
							</div>
						</div>

						{/* Compact domain chips (default) */}
						{!isExpanded ? (
							<div className="flex flex-wrap items-center gap-1.5 border-t border-border/50 bg-card/35 px-3 py-2.5">
								{group.rows.map((row) => {
									const v = validations.get(row.id)
									const rowErr = describeRowError(v)
									const hasErr = Boolean(rowErr)
									const isMatch =
										normalizedQuery.length > 0 &&
										(row.host.toLowerCase().includes(normalizedQuery) ||
											row.note.toLowerCase().includes(normalizedQuery) ||
											row.group.toLowerCase().includes(normalizedQuery))
									const tooltipParts = [
										row.host || t('settings.hosts.ipGroups.emptyHost'),
										row.group ? `[${row.group}]` : '',
										row.note,
										row.imported ? t('settings.hosts.table.importedHint') : '',
										hasErr ? rowErr : '',
										t('settings.hosts.ipGroups.chipToggleHint'),
									].filter(Boolean)

									return (
										<div
											key={row.id}
											className={cn(
												'group/chip inline-flex max-w-full items-center gap-1 rounded-full border py-0.5 pl-2 pr-1 text-xs transition-colors',
												hasErr
													? 'border-destructive/50 bg-destructive/8 text-destructive'
													: row.enabled
														? 'border-border/80 bg-background/85 text-foreground shadow-2xs hover:border-emerald-500/45 hover:bg-emerald-500/6'
														: 'border-border/55 bg-muted/45 text-muted-foreground hover:bg-muted/70',
												isMatch &&
													'ring-2 ring-primary/45 ring-offset-1 ring-offset-background'
											)}
										>
											<button
												type="button"
												disabled={disabled}
												aria-pressed={row.enabled}
												title={tooltipParts.join(' · ')}
												onClick={() =>
													onUpdateRow(row.id, 'enabled', !row.enabled)
												}
												className="inline-flex min-w-0 items-center gap-1.5 py-0.5 font-mono text-[12px] disabled:cursor-not-allowed disabled:opacity-60"
											>
												<span
													className={cn(
														'size-1.5 shrink-0 rounded-full',
														hasErr
															? 'bg-[#ff3b30] dark:bg-[#ff453a]'
															: row.enabled
																? 'bg-[#34c759] dark:bg-[#30d158]'
																: 'bg-muted-foreground/45'
													)}
												/>
												<span
													className={cn(
														'max-w-60 truncate',
														!row.enabled &&
															'line-through decoration-muted-foreground/70'
													)}
												>
													{row.host || t('settings.hosts.ipGroups.emptyHost')}
												</span>
												{row.note && (
													<span className="hidden max-w-28 truncate font-sans text-[11px] text-muted-foreground sm:inline">
														{row.note}
													</span>
												)}
											</button>
											<button
												type="button"
												disabled={disabled}
												aria-label={t('settings.hosts.table.delete')}
												title={t('settings.hosts.table.delete')}
												onClick={() => onDeleteRow(row)}
												className="inline-flex size-4.5 shrink-0 items-center justify-center rounded-full text-muted-foreground/75 transition-colors hover:bg-destructive/15 hover:text-destructive disabled:cursor-not-allowed disabled:opacity-40"
											>
												<X className="size-3" />
											</button>
										</div>
									)
								})}
							</div>
						) : (
							/* Expanded detail editor table */
							<div className="overflow-x-auto border-t border-border/55 bg-card/30">
								<table className="w-full border-collapse text-sm">
									<thead>
										<tr className="border-b border-border/50 bg-muted/25 text-left text-[11.5px] font-medium text-muted-foreground">
											<th className="w-12 px-3 py-2">
												{t('settings.hosts.table.enabled')}
											</th>
											<th className="w-36 px-2 py-2">
												{t('settings.hosts.table.ip')}
											</th>
											<th className="min-w-44 px-2 py-2">
												{t('settings.hosts.table.host')}
											</th>
											<th className="w-32 px-2 py-2">
												{t('settings.hosts.table.group')}
											</th>
											<th className="min-w-40 px-2 py-2">
												{t('settings.hosts.table.note')}
											</th>
											<th className="w-10 px-2 py-2" />
										</tr>
									</thead>
									<tbody>
										{group.rows.map((row) => {
											const v = validations.get(row.id)
											const rowErrText = describeRowError(v)
											const hasRowErr = Boolean(rowErrText)
											return (
												<Fragment key={row.id}>
													<tr
														className={cn(
															'border-b border-border/45 transition-colors last:border-b-0 hover:bg-muted/20',
															hasRowErr && 'border-b-0 bg-destructive/4',
															!row.enabled && '[&_input]:text-muted-foreground'
														)}
													>
														<td className="px-3 py-1.5 align-middle">
															<Switch
																checked={row.enabled}
																aria-label={t('settings.hosts.table.enabled')}
																disabled={disabled}
																onCheckedChange={(checked) =>
																	onUpdateRow(row.id, 'enabled', checked)
																}
															/>
														</td>
														<td className="px-2 py-1.5 align-middle">
															<Input
																size="sm"
																nativeInput
																className="font-mono"
																value={row.ip}
																disabled={disabled}
																aria-invalid={v?.ipError !== null}
																onChange={(e) =>
																	onUpdateRow(row.id, 'ip', e.target.value)
																}
																placeholder="127.0.0.1"
															/>
														</td>
														<td className="px-2 py-1.5 align-middle">
															<Input
																size="sm"
																nativeInput
																className="font-mono"
																value={row.host}
																disabled={disabled}
																aria-invalid={v?.hostError !== null}
																onChange={(e) =>
																	onUpdateRow(row.id, 'host', e.target.value)
																}
																placeholder="app.local.test"
															/>
														</td>
														<td className="px-2 py-1.5 align-middle">
															<Input
																size="sm"
																nativeInput
																list="hosts-group-suggestions"
																value={row.group}
																disabled={disabled}
																onChange={(e) =>
																	onUpdateRow(row.id, 'group', e.target.value)
																}
																placeholder={t(
																	'settings.hosts.table.groupPlaceholder'
																)}
															/>
														</td>
														<td className="px-2 py-1.5 align-middle">
															<div className="flex items-center gap-1.5">
																<Input
																	size="sm"
																	nativeInput
																	value={row.note}
																	disabled={disabled}
																	onChange={(e) =>
																		onUpdateRow(row.id, 'note', e.target.value)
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
														<td className="px-2 py-1.5 text-right align-middle">
															<Button
																variant="ghost"
																size="icon-sm"
																disabled={disabled}
																aria-label={t('settings.hosts.table.delete')}
																title={t('settings.hosts.table.delete')}
																className="text-muted-foreground hover:text-destructive"
																onClick={() => onDeleteRow(row)}
															>
																<Trash2 className="size-4" />
															</Button>
														</td>
													</tr>
													{hasRowErr && (
														<tr className="border-b border-border/45 bg-destructive/4 last:border-b-0">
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
										})}
									</tbody>
								</table>
							</div>
						)}
					</div>
				)
			})}
		</div>
	)
}
