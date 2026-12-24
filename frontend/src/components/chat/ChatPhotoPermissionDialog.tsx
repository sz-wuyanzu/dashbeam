import {
	FolderOpen,
	Image as ImageIcon,
	Settings,
	ShieldAlert,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from '@/components/ui/dialog'
import { useTranslation } from '@/i18n'

export type ChatPhotoPermissionDialogMode =
	| 'rationale'
	| 'denied'
	| 'permanently_denied'
	| null

interface ChatPhotoPermissionDialogProps {
	mode: ChatPhotoPermissionDialogMode
	onOpenChange: (open: boolean) => void
	onContinueRequest: () => void
	onOpenSettings: () => void
	onFallbackFilePicker: () => void
}

export function ChatPhotoPermissionDialog({
	mode,
	onOpenChange,
	onContinueRequest,
	onOpenSettings,
	onFallbackFilePicker,
}: ChatPhotoPermissionDialogProps) {
	const { t } = useTranslation()
	const isOpen = mode !== null
	const isDenied = mode === 'denied'
	const isPermanentlyDenied = mode === 'permanently_denied'

	const titleKey = isPermanentlyDenied
		? 'common:chat.photos.permissionBlockedTitle'
		: isDenied
			? 'common:chat.photos.permissionDeniedTitle'
			: 'common:chat.photos.permissionRationaleTitle'

	const descKey = isPermanentlyDenied
		? 'common:chat.photos.permissionBlockedDesc'
		: isDenied
			? 'common:chat.photos.permissionDeniedDesc'
			: 'common:chat.photos.permissionRationaleDesc'

	return (
		<Dialog open={isOpen} onOpenChange={onOpenChange}>
			<DialogContent className="sm:max-w-md">
				<DialogHeader>
					<div className="mb-1 flex h-10 w-10 items-center justify-center rounded-2xl bg-primary/12 text-primary">
						{isDenied || isPermanentlyDenied ? (
							<ShieldAlert className="h-5 w-5" />
						) : (
							<ImageIcon className="h-5 w-5" />
						)}
					</div>
					<DialogTitle>{t(titleKey)}</DialogTitle>
					<DialogDescription>{t(descKey)}</DialogDescription>
				</DialogHeader>

				<DialogFooter className="flex-col-reverse gap-2 sm:flex-row sm:justify-end">
					<Button
						type="button"
						variant="outline"
						onClick={() => {
							onOpenChange(false)
							onFallbackFilePicker()
						}}
						className="gap-1.5"
					>
						<FolderOpen className="h-4 w-4" />
						{t('common:chat.photos.useFilePicker')}
					</Button>
					{isPermanentlyDenied ? (
						<Button
							type="button"
							onClick={() => {
								onOpenChange(false)
								onOpenSettings()
							}}
							className="gap-1.5"
						>
							<Settings className="h-4 w-4" />
							{t('common:chat.photos.openSettings')}
						</Button>
					) : (
						<Button
							type="button"
							onClick={() => {
								onOpenChange(false)
								onContinueRequest()
							}}
						>
							{isDenied
								? t('common:chat.photos.retryPermission')
								: t('common:chat.photos.continueGrant')}
						</Button>
					)}
				</DialogFooter>
			</DialogContent>
		</Dialog>
	)
}
