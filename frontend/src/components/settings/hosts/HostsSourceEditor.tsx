import { AlertCircle, Check, Layers, RotateCcw, Sparkles } from 'lucide-react'
import { useCallback, useMemo, useState } from 'react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Textarea } from '@/components/ui/textarea'
import { useTranslation } from '@/i18n'
import {
	diffHostsRows,
	type HostsDraftRow,
	type HostsEntry,
	type ParsedHostsLineError,
	parseHostsSourceText,
	serializeHostsToSource,
} from '@/lib/hosts-utils'

interface HostsSourceEditorProps {
	rows: HostsDraftRow[]
	disabled: boolean
	onApply: (entries: HostsEntry[]) => void
}

export function HostsSourceEditor({
	rows,
	disabled,
	onApply,
}: HostsSourceEditorProps) {
	const { t } = useTranslation()
	const [sourceText, setSourceText] = useState(() =>
		serializeHostsToSource(rows)
	)

	const parsed = useMemo(() => parseHostsSourceText(sourceText), [sourceText])
	const diff = useMemo(
		() => diffHostsRows(rows, parsed.rows),
		[rows, parsed.rows]
	)
	const hasDiff =
		diff.added > 0 || diff.removed > 0 || diff.modified > 0 || diff.toggled > 0
	const hasErrors = parsed.errors.length > 0

	const describeLineError = useCallback(
		(err: ParsedHostsLineError): string => {
			switch (err.code) {
				case 'invalid_address':
					return t('settings.hosts.source.errInvalidAddress', {
						value: err.value ?? '',
					})
				case 'missing_host':
					return t('settings.hosts.source.errMissingHost')
				case 'reserved_hostname':
					return t('settings.hosts.source.errReservedHostname', {
						value: err.value ?? '',
					})
				case 'invalid_hostname':
					return t('settings.hosts.source.errInvalidHostname', {
						value: err.value ?? '',
					})
				case 'duplicate_hostname':
					return t('settings.hosts.source.errDuplicateHostname', {
						value: err.value ?? '',
					})
			}
		},
		[t]
	)

	const handleFormat = useCallback(() => {
		if (hasErrors) return
		setSourceText(serializeHostsToSource(parsed.rows))
	}, [hasErrors, parsed.rows])

	const handleCompactFormat = useCallback(() => {
		if (hasErrors) return
		setSourceText(serializeHostsToSource(parsed.rows, { compactByIp: true }))
	}, [hasErrors, parsed.rows])

	const handleReset = useCallback(() => {
		setSourceText(serializeHostsToSource(rows))
	}, [rows])

	const handleApply = useCallback(() => {
		if (disabled || hasErrors) return
		onApply(parsed.rows)
	}, [disabled, hasErrors, onApply, parsed.rows])

	return (
		<div className="space-y-3 p-4">
			<div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-border/75 bg-background/75 px-3 py-2 backdrop-blur-md">
				<div className="flex flex-wrap items-center gap-2 text-xs">
					<Badge size="sm" variant="secondary">
						{t('settings.hosts.source.validSummary', {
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
					{hasErrors && (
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

				<div className="flex flex-wrap items-center gap-1.5">
					<Button
						variant="outline"
						size="xs"
						disabled={disabled || hasErrors}
						onClick={handleFormat}
					>
						<Sparkles className="size-3.5" />
						{t('settings.hosts.source.format')}
					</Button>
					<Button
						variant="outline"
						size="xs"
						disabled={disabled || hasErrors}
						title={t('settings.hosts.source.compactByIpHint')}
						onClick={handleCompactFormat}
					>
						<Layers className="size-3.5" />
						{t('settings.hosts.source.compactByIp')}
					</Button>
					<Button
						variant="outline"
						size="xs"
						disabled={disabled}
						onClick={handleReset}
					>
						<RotateCcw className="size-3.5" />
						{t('settings.hosts.source.resetFromTable')}
					</Button>
					<Button
						size="xs"
						disabled={disabled || hasErrors || !hasDiff}
						onClick={handleApply}
					>
						<Check className="size-3.5" />
						{t('settings.hosts.source.applyToDraft')}
					</Button>
				</div>
			</div>

			<Textarea
				className="min-h-[320px] resize-y bg-background/75 font-mono text-xs leading-relaxed backdrop-blur-md"
				spellCheck={false}
				disabled={disabled}
				value={sourceText}
				onChange={(e) => setSourceText(e.target.value)}
				placeholder={t('settings.hosts.source.placeholder')}
			/>

			{hasErrors && (
				<div className="max-h-40 space-y-1 overflow-y-auto rounded-lg border border-destructive/30 bg-destructive/5 px-3 py-2 text-xs text-destructive">
					{parsed.errors.map((err) => (
						<div
							key={`${err.line}-${err.code}-${err.value ?? err.text}`}
							className="flex items-start gap-1.5"
						>
							<AlertCircle className="mt-0.5 size-3.5 shrink-0" />
							<span className="font-mono">
								{t('settings.hosts.source.lineError', {
									line: err.line,
									reason: describeLineError(err),
								})}
							</span>
						</div>
					))}
				</div>
			)}

			<p className="text-muted-foreground text-xs">
				{t('settings.hosts.source.hint')}
			</p>
		</div>
	)
}
