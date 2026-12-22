import {
	AlertCircle,
	FileText,
	Forward,
	Image as ImageIcon,
	Loader2,
	Search,
} from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { DeviceAvatar } from '@/components/common/DeviceAvatar'
import {
	GroupAvatar,
	type GroupAvatarMember,
} from '@/components/common/GroupAvatar'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { useTranslation } from '@/i18n'
import { formatChatMessagePreview } from '@/lib/chat'
import type {
	ChatGroupMessageRecord,
	ChatGroupSummary,
	ChatMessageRecord,
} from '@/lib/chat-api'
import { effectiveDisplayName, type PairedDevice } from '@/lib/pairing-api'
import { cn } from '@/lib/utils'
import { usePairingDataStore } from '@/store/pairing-data-store'

export type ForwardMode = 'individual' | 'merged'

export type ForwardTarget =
	| { kind: 'direct'; endpointId: string; name: string; online: boolean }
	| {
			kind: 'group'
			groupId: string
			name: string
			onlineMemberIds: string[]
	  }

interface ForwardMessagesDialogProps {
	open: boolean
	onOpenChange: (open: boolean) => void
	initialMode: ForwardMode
	messages: Array<ChatMessageRecord | ChatGroupMessageRecord>
	sourceTitle: string
	activeDevices: PairedDevice[]
	activeGroups: ChatGroupSummary[]
	selfEndpointId: string
	isTransferBusy: boolean
	onForward: (params: {
		mode: ForwardMode
		targets: ForwardTarget[]
		note: string
	}) => Promise<void>
}

export function ForwardMessagesDialog({
	open,
	onOpenChange,
	initialMode,
	messages,
	sourceTitle,
	activeDevices,
	activeGroups,
	selfEndpointId,
	isTransferBusy,
	onForward,
}: ForwardMessagesDialogProps) {
	const { t } = useTranslation()
	const thisDevice = usePairingDataStore((s) => s.thisDevice)
	const [mode, setMode] = useState<ForwardMode>(initialMode)
	const [query, setQuery] = useState('')
	const [selectedKeys, setSelectedKeys] = useState<string[]>([])
	const [note, setNote] = useState('')
	const [isSubmitting, setIsSubmitting] = useState(false)

	useEffect(() => {
		if (open) {
			setMode(messages.length > 1 ? initialMode : 'individual')
			setQuery('')
			setSelectedKeys([])
			setNote('')
			setIsSubmitting(false)
		}
	}, [open, initialMode, messages.length])

	const deviceById = useMemo(
		() => new Map(activeDevices.map((d) => [d.endpoint_id.toLowerCase(), d])),
		[activeDevices]
	)

	const normalizedQuery = query.trim().toLowerCase()

	const filteredGroups = useMemo(() => {
		return activeGroups.filter((summary) => {
			if (summary.group.left) return false
			if (!normalizedQuery) return true
			return summary.group.name.toLowerCase().includes(normalizedQuery)
		})
	}, [activeGroups, normalizedQuery])

	const filteredDevices = useMemo(() => {
		return activeDevices.filter((device) => {
			if (!normalizedQuery) return true
			return (
				effectiveDisplayName(device).toLowerCase().includes(normalizedQuery) ||
				device.display_name.toLowerCase().includes(normalizedQuery)
			)
		})
	}, [activeDevices, normalizedQuery])

	const toggleKey = (key: string) => {
		setSelectedKeys((prev) =>
			prev.includes(key) ? prev.filter((item) => item !== key) : [...prev, key]
		)
	}

	const attachmentCount = useMemo(
		() =>
			messages.filter((m) => m.kind === 'image' || m.kind === 'file').length,
		[messages]
	)
	const textCount = messages.length - attachmentCount

	const resolvedTargets = useMemo<ForwardTarget[]>(() => {
		const out: ForwardTarget[] = []
		const keySet = new Set(selectedKeys)

		for (const summary of activeGroups) {
			if (summary.group.left) continue
			const key = `group:${summary.group.id}`
			if (!keySet.has(key)) continue
			const onlineMemberIds = summary.group.members
				.map((m) => m.endpointId.toLowerCase())
				.filter(
					(id) => id !== selfEndpointId && Boolean(deviceById.get(id)?.online)
				)
			out.push({
				kind: 'group',
				groupId: summary.group.id,
				name: summary.group.name,
				onlineMemberIds,
			})
		}

		for (const device of activeDevices) {
			const lower = device.endpoint_id.toLowerCase()
			const key = `direct:${lower}`
			if (!keySet.has(key)) continue
			out.push({
				kind: 'direct',
				endpointId: device.endpoint_id,
				name: effectiveDisplayName(device),
				online: device.online,
			})
		}

		return out
	}, [activeDevices, activeGroups, deviceById, selectedKeys, selfEndpointId])

	const hasOfflineTarget = useMemo(
		() =>
			resolvedTargets.some((target) =>
				target.kind === 'direct'
					? !target.online
					: target.onlineMemberIds.length === 0
			),
		[resolvedTargets]
	)

	const previewSummary = useMemo(() => {
		if (messages.length === 0) return ''
		const first = messages[0]
		const preview = formatChatMessagePreview(first, {
			imageLabel: t('common:chat.attachmentImageTag'),
			fileLabel: t('common:chat.attachmentFileTag'),
			multiName: (name, count) =>
				t('common:chat.attachmentMultiName', { name, count }),
		})
		if (messages.length === 1) return preview
		return t('common:chat.forwardPreviewMulti', {
			source: sourceTitle,
			count: messages.length,
			first: preview,
		})
	}, [messages, sourceTitle, t])

	const canSubmit =
		resolvedTargets.length > 0 && messages.length > 0 && !isSubmitting

	const handleSubmit = async (e: React.FormEvent) => {
		e.preventDefault()
		if (!canSubmit) return
		setIsSubmitting(true)
		try {
			await onForward({
				mode,
				targets: resolvedTargets,
				note: note.trim(),
			})
			onOpenChange(false)
		} finally {
			setIsSubmitting(false)
		}
	}

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogContent className="max-w-md max-h-[86vh] flex flex-col">
				<form
					onSubmit={(e) => void handleSubmit(e)}
					className="flex min-h-0 flex-1 flex-col"
				>
					<DialogHeader>
						<DialogTitle className="flex items-center gap-2">
							<Forward className="h-4 w-4 text-primary" />
							{t('common:chat.forwardDialogTitle')}
						</DialogTitle>
						<DialogDescription>
							{t('common:chat.forwardDialogDesc', {
								count: messages.length,
							})}
						</DialogDescription>
					</DialogHeader>

					<div className="space-y-3 py-3 overflow-y-auto min-h-0 flex-1 pr-0.5">
						{/* Forward Mode Switch (for multi-message) */}
						{messages.length > 1 ? (
							<div className="grid grid-cols-2 gap-1 rounded-[10px] bg-foreground/[0.06] dark:bg-white/[0.08] p-[3px]">
								<button
									type="button"
									onClick={() => setMode('individual')}
									className={cn(
										'rounded-[7px] px-2.5 py-1.5 text-xs font-medium transition-all cursor-pointer',
										mode === 'individual'
											? 'bg-card text-foreground shadow-[0_1px_2px_rgba(0,0,0,0.08)] dark:bg-white/[0.16]'
											: 'text-muted-foreground hover:text-foreground'
									)}
								>
									{t('common:chat.forwardModeIndividual')}
								</button>
								<button
									type="button"
									onClick={() => setMode('merged')}
									className={cn(
										'rounded-[7px] px-2.5 py-1.5 text-xs font-medium transition-all cursor-pointer',
										mode === 'merged'
											? 'bg-card text-foreground shadow-[0_1px_2px_rgba(0,0,0,0.08)] dark:bg-white/[0.16]'
											: 'text-muted-foreground hover:text-foreground'
									)}
								>
									{t('common:chat.forwardModeMerged')}
								</button>
							</div>
						) : null}

						{/* Preview Box */}
						<div className="rounded-lg border border-border/80 bg-muted/30 px-3 py-2 space-y-1">
							<div className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
								<span>
									{mode === 'merged' && messages.length > 1
										? t('common:chat.forwardPreviewMergedLabel', {
												count: messages.length,
											})
										: t('common:chat.forwardPreviewLabel', {
												count: messages.length,
											})}
								</span>
								{attachmentCount > 0 ? (
									<span className="inline-flex items-center gap-1 font-medium text-foreground/80">
										{messages.some((m) => m.kind === 'image') ? (
											<ImageIcon className="h-3 w-3" />
										) : (
											<FileText className="h-3 w-3" />
										)}
										{t('common:chat.forwardAttachmentCount', {
											count: attachmentCount,
										})}
									</span>
								) : null}
							</div>
							<p className="text-xs text-foreground line-clamp-2 break-words">
								{previewSummary}
							</p>
						</div>

						{/* Contextual Attachment Hints */}
						{attachmentCount > 0 && mode === 'merged' ? (
							<div className="flex items-start gap-2 rounded-lg border border-border/80 bg-muted/40 px-3 py-2 text-[11px] text-muted-foreground">
								<AlertCircle className="h-3.5 w-3.5 mt-0.5 shrink-0" />
								<span>{t('common:chat.forwardMergedAttachmentHint')}</span>
							</div>
						) : attachmentCount > 0 &&
							(isTransferBusy ||
								(resolvedTargets.length > 0 && hasOfflineTarget)) ? (
							<div className="flex items-start gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-700 dark:text-amber-300">
								<AlertCircle className="h-3.5 w-3.5 mt-0.5 shrink-0" />
								<span>
									{isTransferBusy
										? t('common:chat.forwardTransferBusyHint')
										: textCount > 0
											? t('common:chat.forwardAttachmentOfflinePartialHint')
											: t('common:chat.forwardAttachmentOfflineOnlyHint')}
								</span>
							</div>
						) : null}

						{/* Target Search */}
						<div className="relative">
							<Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
							<Input
								nativeInput
								value={query}
								onChange={(e) => setQuery(e.target.value)}
								placeholder={t('common:chat.forwardSearchPlaceholder')}
								className="pl-8 h-8 text-xs"
							/>
						</div>

						{/* Target List */}
						<div className="max-h-56 overflow-y-auto rounded-lg border border-border divide-y divide-border">
							{filteredGroups.length === 0 && filteredDevices.length === 0 ? (
								<div className="px-3 py-6 text-center text-xs text-muted-foreground">
									{t('common:chat.forwardNoTargets')}
								</div>
							) : (
								<>
									{filteredGroups.map((summary) => {
										const group = summary.group
										const key = `group:${group.id}`
										const checked = selectedKeys.includes(key)
										const checkboxId = `forward-target-${key}`
										const onlineCount = group.members.filter(
											(m) =>
												m.endpointId.toLowerCase() !== selfEndpointId &&
												Boolean(
													deviceById.get(m.endpointId.toLowerCase())?.online
												)
										).length
										const avatarMembers: GroupAvatarMember[] =
											group.members.map((m) => {
												const mKey = m.endpointId.toLowerCase()
												if (selfEndpointId && mKey === selfEndpointId) {
													return {
														endpointId: m.endpointId,
														displayName:
															thisDevice?.display_name || m.displayName,
													}
												}
												const matched = deviceById.get(mKey)
												return {
													endpointId: m.endpointId,
													displayName: matched
														? effectiveDisplayName(matched)
														: m.displayName,
												}
											})
										return (
											<label
												key={key}
												htmlFor={checkboxId}
												className={cn(
													'flex items-center justify-between gap-2.5 px-3 py-2 cursor-pointer transition-colors',
													checked ? 'bg-accent/60' : 'hover:bg-muted/50'
												)}
											>
												<div className="flex items-center gap-2.5 min-w-0">
													<Checkbox
														id={checkboxId}
														checked={checked}
														onCheckedChange={() => toggleKey(key)}
													/>
													<GroupAvatar members={avatarMembers} size="sm" />
													<div className="min-w-0">
														<div className="truncate text-xs font-medium text-foreground">
															{group.name}
														</div>
														<div className="text-[10.5px] text-muted-foreground">
															{t('common:chat.groupMemberCountShort', {
																count: group.members.length,
															})}
														</div>
													</div>
												</div>
												<Badge
													variant={onlineCount > 0 ? 'default' : 'secondary'}
													className="text-[10px] shrink-0"
												>
													{t('common:chat.groupOnlineMembers', {
														online: onlineCount,
														total: group.members.length,
													})}
												</Badge>
											</label>
										)
									})}

									{filteredDevices.map((device) => {
										const lower = device.endpoint_id.toLowerCase()
										const key = `direct:${lower}`
										const checked = selectedKeys.includes(key)
										const checkboxId = `forward-target-${key}`
										const displayName = effectiveDisplayName(device)
										return (
											<label
												key={key}
												htmlFor={checkboxId}
												className={cn(
													'flex items-center justify-between gap-2.5 px-3 py-2 cursor-pointer transition-colors',
													checked ? 'bg-accent/60' : 'hover:bg-muted/50'
												)}
											>
												<div className="flex items-center gap-2.5 min-w-0">
													<Checkbox
														id={checkboxId}
														checked={checked}
														onCheckedChange={() => toggleKey(key)}
													/>
													<DeviceAvatar
														endpointId={device.endpoint_id}
														displayName={displayName}
														size="xs"
														online={device.online}
													/>
													<span className="truncate text-xs font-medium text-foreground">
														{displayName}
													</span>
												</div>
												<Badge
													variant={device.online ? 'default' : 'secondary'}
													className="text-[10px] shrink-0"
												>
													{device.online
														? t('common:chat.online')
														: t('common:chat.offline')}
												</Badge>
											</label>
										)
									})}
								</>
							)}
						</div>

						{/* Optional Note */}
						<div className="space-y-1">
							<Input
								nativeInput
								value={note}
								onChange={(e) => setNote(e.target.value)}
								placeholder={t('common:chat.forwardNotePlaceholder')}
								maxLength={500}
								className="h-8 text-xs"
							/>
						</div>
					</div>

					<DialogFooter className="border-t border-border pt-3">
						<Button
							type="button"
							variant="outline"
							size="sm"
							disabled={isSubmitting}
							onClick={() => onOpenChange(false)}
						>
							{t('common:cancel')}
						</Button>
						<Button type="submit" size="sm" disabled={!canSubmit}>
							{isSubmitting ? (
								<Loader2 className="h-3.5 w-3.5 animate-spin mr-1.5" />
							) : (
								<Forward className="h-3.5 w-3.5 mr-1.5" />
							)}
							{t('common:chat.forwardSubmitButton', {
								count: resolvedTargets.length,
							})}
						</Button>
					</DialogFooter>
				</form>
			</DialogContent>
		</Dialog>
	)
}
