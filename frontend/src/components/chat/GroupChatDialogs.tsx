import { BellOff, Loader2, LogOut, Trash2, UserPlus, Users } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { DeviceAvatar } from '@/components/common/DeviceAvatar'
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
import { Switch } from '@/components/ui/switch'
import { toastManager } from '@/components/ui/toast'
import { useTranslation } from '@/i18n'
import type { ChatGroupRecord } from '@/lib/chat-api'
import { effectiveDisplayName, type PairedDevice } from '@/lib/pairing-api'
import { cn } from '@/lib/utils'
import { usePairingDataStore } from '@/store/pairing-data-store'

interface CreateGroupDialogProps {
	open: boolean
	onOpenChange: (open: boolean) => void
	activeDevices: PairedDevice[]
	onCreateGroup: (
		name: string,
		memberEndpointIds: string[]
	) => Promise<ChatGroupRecord>
	onCreated: (group: ChatGroupRecord) => void
}

export function CreateGroupDialog({
	open,
	onOpenChange,
	activeDevices,
	onCreateGroup,
	onCreated,
}: CreateGroupDialogProps) {
	const { t } = useTranslation()
	const [name, setName] = useState('')
	const [selectedIds, setSelectedIds] = useState<string[]>([])
	const [isSubmitting, setIsSubmitting] = useState(false)

	useEffect(() => {
		if (!open) {
			setName('')
			setSelectedIds([])
			setIsSubmitting(false)
		}
	}, [open])

	const toggleDevice = (endpointId: string) => {
		const key = endpointId.toLowerCase()
		setSelectedIds((prev) =>
			prev.includes(key) ? prev.filter((id) => id !== key) : [...prev, key]
		)
	}

	const canSubmit =
		name.trim().length > 0 && selectedIds.length >= 1 && !isSubmitting

	const handleSubmit = async (e: React.FormEvent) => {
		e.preventDefault()
		if (!canSubmit) return
		setIsSubmitting(true)
		try {
			const group = await onCreateGroup(name.trim(), selectedIds)
			onOpenChange(false)
			onCreated(group)
		} catch (error) {
			toastManager.add({
				title: t('common:chat.createGroupFailed'),
				description: error instanceof Error ? error.message : undefined,
				type: 'error',
			})
		} finally {
			setIsSubmitting(false)
		}
	}

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogContent className="max-w-md">
				<form onSubmit={(e) => void handleSubmit(e)}>
					<DialogHeader>
						<DialogTitle className="flex items-center gap-2">
							<Users className="h-4 w-4 text-primary" />
							{t('common:chat.createGroupTitle')}
						</DialogTitle>
						<DialogDescription>
							{t('common:chat.createGroupDesc')}
						</DialogDescription>
					</DialogHeader>

					<div className="space-y-4 py-3">
						<div className="space-y-1.5">
							<label
								htmlFor="create-group-name"
								className="text-xs font-medium text-foreground"
							>
								{t('common:chat.groupNameLabel')}
							</label>
							<Input
								id="create-group-name"
								nativeInput
								value={name}
								onChange={(e) => setName(e.target.value)}
								placeholder={t('common:chat.groupNamePlaceholder')}
								maxLength={64}
								autoFocus
							/>
						</div>

						<div className="space-y-1.5">
							<div className="flex items-center justify-between text-xs">
								<span className="font-medium text-foreground">
									{t('common:chat.selectMembersLabel', {
										count: selectedIds.length,
									})}
								</span>
								<span className="text-muted-foreground">
									{t('common:chat.selectMembersHint')}
								</span>
							</div>
							<div className="max-h-56 overflow-y-auto rounded-lg border border-border divide-y divide-border">
								{activeDevices.length === 0 ? (
									<div className="px-3 py-4 text-center text-xs text-muted-foreground">
										{t('common:chat.noDevicesTitle')}
									</div>
								) : (
									activeDevices.map((device) => {
										const key = device.endpoint_id.toLowerCase()
										const checkboxId = `create-group-member-${key}`
										const checked = selectedIds.includes(key)
										const displayName = effectiveDisplayName(device)
										return (
											<label
												key={device.endpoint_id}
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
														onCheckedChange={() => toggleDevice(key)}
													/>
													<DeviceAvatar
														endpointId={device.endpoint_id}
														displayName={displayName}
														size="xs"
														online={device.online}
													/>
													<span className="truncate text-sm">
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
									})
								)}
							</div>
						</div>
					</div>

					<DialogFooter>
						<Button
							type="button"
							variant="outline"
							size="sm"
							onClick={() => onOpenChange(false)}
						>
							{t('common:cancel')}
						</Button>
						<Button type="submit" size="sm" disabled={!canSubmit}>
							{isSubmitting ? (
								<Loader2 className="h-3.5 w-3.5 animate-spin mr-1.5" />
							) : null}
							{t('common:chat.createGroupSubmit')}
						</Button>
					</DialogFooter>
				</form>
			</DialogContent>
		</Dialog>
	)
}

interface ManageGroupDialogProps {
	open: boolean
	onOpenChange: (open: boolean) => void
	group: ChatGroupRecord | null
	selfEndpointId: string
	activeDevices: PairedDevice[]
	isMuted: boolean
	onSetMuted: (muted: boolean) => void
	onRenameGroup: (groupId: string, name: string) => Promise<ChatGroupRecord>
	onAddMembers: (
		groupId: string,
		memberEndpointIds: string[]
	) => Promise<ChatGroupRecord>
	onLeaveGroup: (groupId: string) => Promise<ChatGroupRecord>
	onDeleteGroup: (groupId: string) => Promise<boolean>
	onOpenClearConfirm: () => void
}

export function ManageGroupDialog({
	open,
	onOpenChange,
	group,
	selfEndpointId,
	activeDevices,
	isMuted,
	onSetMuted,
	onRenameGroup,
	onAddMembers,
	onLeaveGroup,
	onDeleteGroup,
	onOpenClearConfirm,
}: ManageGroupDialogProps) {
	const { t } = useTranslation()
	const thisDevice = usePairingDataStore((s) => s.thisDevice)
	const [draftName, setDraftName] = useState('')
	const [selectedAddIds, setSelectedAddIds] = useState<string[]>([])
	const [isRenaming, setIsRenaming] = useState(false)
	const [isAdding, setIsAdding] = useState(false)
	const [confirmDanger, setConfirmDanger] = useState<'leave' | 'delete' | null>(
		null
	)
	const [isDangerBusy, setIsDangerBusy] = useState(false)

	useEffect(() => {
		if (open && group) {
			setDraftName(group.name)
			setSelectedAddIds([])
			setConfirmDanger(null)
			setIsDangerBusy(false)
		}
	}, [open, group])

	const deviceById = useMemo(
		() => new Map(activeDevices.map((d) => [d.endpoint_id.toLowerCase(), d])),
		[activeDevices]
	)

	const addableDevices = useMemo(() => {
		if (!group) return []
		const existing = new Set(
			group.members.map((m) => m.endpointId.toLowerCase())
		)
		return activeDevices.filter(
			(d) => !existing.has(d.endpoint_id.toLowerCase())
		)
	}, [activeDevices, group])

	if (!group) return null

	const canRename =
		!group.left &&
		draftName.trim().length > 0 &&
		draftName.trim() !== group.name &&
		!isRenaming

	const handleRename = async () => {
		if (!canRename) return
		setIsRenaming(true)
		try {
			await onRenameGroup(group.id, draftName.trim())
			toastManager.add({
				title: t('common:chat.renameGroupSuccess'),
				type: 'success',
			})
		} catch (error) {
			toastManager.add({
				title: t('common:chat.renameGroupFailed'),
				description: error instanceof Error ? error.message : undefined,
				type: 'error',
			})
		} finally {
			setIsRenaming(false)
		}
	}

	const toggleAddDevice = (endpointId: string) => {
		const key = endpointId.toLowerCase()
		setSelectedAddIds((prev) =>
			prev.includes(key) ? prev.filter((id) => id !== key) : [...prev, key]
		)
	}

	const handleAddMembers = async () => {
		if (group.left || selectedAddIds.length === 0 || isAdding) return
		setIsAdding(true)
		try {
			await onAddMembers(group.id, selectedAddIds)
			toastManager.add({
				title: t('common:chat.addMembersSuccess', {
					count: selectedAddIds.length,
				}),
				type: 'success',
			})
			setSelectedAddIds([])
		} catch (error) {
			toastManager.add({
				title: t('common:chat.addMembersFailed'),
				description: error instanceof Error ? error.message : undefined,
				type: 'error',
			})
		} finally {
			setIsAdding(false)
		}
	}

	const handleLeave = async () => {
		if (group.left || isDangerBusy) return
		if (confirmDanger !== 'leave') {
			setConfirmDanger('leave')
			return
		}
		setIsDangerBusy(true)
		try {
			await onLeaveGroup(group.id)
			setConfirmDanger(null)
			toastManager.add({
				title: t('common:chat.leaveGroupSuccess'),
				type: 'success',
			})
			onOpenChange(false)
		} catch (error) {
			toastManager.add({
				title: t('common:chat.leaveGroupFailed'),
				description: error instanceof Error ? error.message : undefined,
				type: 'error',
			})
		} finally {
			setIsDangerBusy(false)
		}
	}

	const handleDelete = async () => {
		if (isDangerBusy) return
		if (confirmDanger !== 'delete') {
			setConfirmDanger('delete')
			return
		}
		setIsDangerBusy(true)
		try {
			await onDeleteGroup(group.id)
			setConfirmDanger(null)
			toastManager.add({
				title: t('common:chat.deleteGroupSuccess'),
				type: 'success',
			})
			onOpenChange(false)
		} catch (error) {
			toastManager.add({
				title: t('common:chat.deleteGroupFailed'),
				description: error instanceof Error ? error.message : undefined,
				type: 'error',
			})
		} finally {
			setIsDangerBusy(false)
		}
	}

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogContent className="max-w-lg max-h-[85vh] flex flex-col">
				<DialogHeader>
					<DialogTitle className="flex items-center gap-2">
						<Users className="h-4 w-4 text-primary" />
						{t('common:chat.manageGroupTitle')}
					</DialogTitle>
					<DialogDescription>
						{t('common:chat.manageGroupDesc')}
					</DialogDescription>
				</DialogHeader>

				<div className="space-y-4 py-2 overflow-y-auto pr-1">
					{/* Rename */}
					<div className="space-y-1.5">
						<label
							htmlFor="manage-group-name"
							className="text-xs font-medium text-foreground"
						>
							{t('common:chat.groupNameLabel')}
						</label>
						<div className="flex items-center gap-2">
							<Input
								id="manage-group-name"
								nativeInput
								value={draftName}
								disabled={group.left || isRenaming}
								onChange={(e) => setDraftName(e.target.value)}
								maxLength={64}
								className="flex-1"
							/>
							<Button
								type="button"
								size="sm"
								disabled={!canRename}
								onClick={() => void handleRename()}
							>
								{isRenaming ? (
									<Loader2 className="h-3.5 w-3.5 animate-spin mr-1" />
								) : null}
								{t('common:chat.renameGroupButton')}
							</Button>
						</div>
					</div>

					{/* Do Not Disturb */}
					<div className="flex items-center justify-between gap-3 rounded-lg border border-border/80 bg-muted/25 px-3 py-2.5">
						<div className="flex items-start gap-2.5 min-w-0">
							<BellOff className="h-4 w-4 mt-0.5 shrink-0 text-muted-foreground" />
							<div className="min-w-0">
								<div className="text-xs font-medium text-foreground">
									{t('common:chat.dndLabel')}
								</div>
								<p className="text-[11px] text-muted-foreground leading-snug">
									{t('common:chat.dndDesc')}
								</p>
							</div>
						</div>
						<Switch
							checked={isMuted}
							onCheckedChange={(checked) => onSetMuted(Boolean(checked))}
							aria-label={t('common:chat.dndLabel')}
						/>
					</div>

					{/* Members */}
					<div className="space-y-1.5">
						<div className="text-xs font-medium text-foreground">
							{t('common:chat.groupMembersListLabel', {
								count: group.members.length,
							})}
						</div>
						<div className="max-h-44 overflow-y-auto rounded-lg border border-border divide-y divide-border">
							{group.members.map((member) => {
								const key = member.endpointId.toLowerCase()
								const isSelf = Boolean(selfEndpointId && key === selfEndpointId)
								const paired = deviceById.get(key)
								const name = isSelf
									? thisDevice?.display_name?.trim() || member.displayName
									: paired
										? effectiveDisplayName(paired)
										: member.displayName
								return (
									<div
										key={member.endpointId}
										className="flex items-center justify-between gap-2 px-3 py-2 text-xs"
									>
										<div className="flex items-center gap-2 min-w-0">
											<DeviceAvatar
												endpointId={member.endpointId}
												displayName={name}
												size="xs"
												online={isSelf ? undefined : paired?.online}
											/>
											<span className="truncate font-medium text-sm">
												{name}
											</span>
										</div>
										<div className="flex items-center gap-1.5 shrink-0">
											{isSelf ? (
												<Badge variant="secondary" className="text-[10px]">
													{t('common:chat.groupMemberSelf')}
												</Badge>
											) : paired ? (
												<Badge
													variant={paired.online ? 'default' : 'secondary'}
													className="text-[10px]"
												>
													{paired.online
														? t('common:chat.online')
														: t('common:chat.offline')}
												</Badge>
											) : (
												<Badge variant="outline" className="text-[10px]">
													{t('common:chat.groupMemberUnpaired')}
												</Badge>
											)}
										</div>
									</div>
								)
							})}
						</div>
					</div>

					{/* Add Members */}
					{!group.left && addableDevices.length > 0 ? (
						<div className="space-y-1.5">
							<div className="flex items-center justify-between gap-2">
								<span className="text-xs font-medium text-foreground">
									{t('common:chat.addMembersLabel')}
								</span>
								<Button
									type="button"
									size="sm"
									variant="outline"
									disabled={selectedAddIds.length === 0 || isAdding}
									onClick={() => void handleAddMembers()}
								>
									{isAdding ? (
										<Loader2 className="h-3.5 w-3.5 animate-spin mr-1" />
									) : (
										<UserPlus className="h-3.5 w-3.5 mr-1" />
									)}
									{t('common:chat.addMembersButton', {
										count: selectedAddIds.length,
									})}
								</Button>
							</div>
							<div className="max-h-36 overflow-y-auto rounded-lg border border-border divide-y divide-border">
								{addableDevices.map((device) => {
									const key = device.endpoint_id.toLowerCase()
									const checkboxId = `manage-group-add-${key}`
									const checked = selectedAddIds.includes(key)
									const displayName = effectiveDisplayName(device)
									return (
										<label
											key={device.endpoint_id}
											htmlFor={checkboxId}
											className={cn(
												'flex items-center justify-between gap-2 px-3 py-1.5 cursor-pointer transition-colors',
												checked ? 'bg-accent/60' : 'hover:bg-muted/50'
											)}
										>
											<div className="flex items-center gap-2 min-w-0">
												<Checkbox
													id={checkboxId}
													checked={checked}
													onCheckedChange={() => toggleAddDevice(key)}
												/>
												<DeviceAvatar
													endpointId={device.endpoint_id}
													displayName={displayName}
													size="xs"
													online={device.online}
												/>
												<span className="truncate text-xs">{displayName}</span>
											</div>
											<Badge
												variant={device.online ? 'default' : 'secondary'}
												className="text-[10px]"
											>
												{device.online
													? t('common:chat.online')
													: t('common:chat.offline')}
											</Badge>
										</label>
									)
								})}
							</div>
						</div>
					) : null}
				</div>

				<DialogFooter className="flex-wrap gap-2 justify-between sm:justify-between border-t border-border pt-3">
					<div className="flex flex-wrap items-center gap-2">
						<Button
							type="button"
							variant="outline"
							size="sm"
							onClick={() => {
								onOpenChange(false)
								onOpenClearConfirm()
							}}
						>
							<Trash2 className="h-3.5 w-3.5 mr-1" />
							{t('common:chat.clearButton')}
						</Button>
						{!group.left ? (
							<Button
								type="button"
								variant={confirmDanger === 'leave' ? 'destructive' : 'outline'}
								size="sm"
								disabled={isDangerBusy}
								onClick={() => void handleLeave()}
							>
								<LogOut className="h-3.5 w-3.5 mr-1" />
								{confirmDanger === 'leave'
									? t('common:chat.leaveGroupConfirm')
									: t('common:chat.leaveGroupButton')}
							</Button>
						) : null}
						<Button
							type="button"
							variant={confirmDanger === 'delete' ? 'destructive' : 'ghost'}
							size="sm"
							disabled={isDangerBusy}
							className={
								confirmDanger === 'delete'
									? undefined
									: 'text-destructive hover:text-destructive'
							}
							onClick={() => void handleDelete()}
						>
							<Trash2 className="h-3.5 w-3.5 mr-1" />
							{confirmDanger === 'delete'
								? t('common:chat.deleteGroupConfirm')
								: t('common:chat.deleteGroupButton')}
						</Button>
					</div>
					<Button
						type="button"
						variant="secondary"
						size="sm"
						onClick={() => onOpenChange(false)}
					>
						{t('common:chat.closeButton')}
					</Button>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	)
}
