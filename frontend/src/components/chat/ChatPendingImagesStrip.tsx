import {
	Check,
	Image as ImageIcon,
	Loader2,
	Plus,
	Send,
	Trash2,
	X,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import { useTranslation } from '@/i18n'
import { formatBatchTotalBytes } from '@/lib/chat-images'

export interface PendingChatImageItem {
	id: string
	path: string
	originalPath: string
	name: string
	sizeBytes: number
	convertedFromHeic: boolean
	thumbnailDataUrl: string | null
}

export interface ChatImageBatchProgress {
	current: number
	total: number
}

interface ChatPendingImagesStripProps {
	items: PendingChatImageItem[]
	maxCount: number
	isPreparing: boolean
	isLimitedAccess: boolean
	isBusy: boolean
	canSend: boolean
	sendProgress: ChatImageBatchProgress | null
	onRemove: (id: string) => void
	onAddMore: () => void
	onClear: () => void
	onSendAll: () => void
	onCancelSend: () => void
	onManageLimitedPhotos: () => void
}

export function ChatPendingImagesStrip({
	items,
	maxCount,
	isPreparing,
	isLimitedAccess,
	isBusy,
	canSend,
	sendProgress,
	onRemove,
	onAddMore,
	onClear,
	onSendAll,
	onCancelSend,
	onManageLimitedPhotos,
}: ChatPendingImagesStripProps) {
	const { t } = useTranslation()

	if (items.length === 0 && !isPreparing && !isLimitedAccess) return null

	const totalBytes = items.reduce((sum, item) => sum + item.sizeBytes, 0)
	const hasConvertedHeic = items.some((item) => item.convertedFromHeic)
	const isSendingBatch = sendProgress !== null
	const canAddMore = items.length < maxCount && !isSendingBatch && !isPreparing

	return (
		<div className="rounded-2xl border border-border/70 bg-background/70 px-2.5 py-2 shadow-sm backdrop-blur-xl">
			{isLimitedAccess ? (
				<div className="mb-1.5 flex items-center justify-between gap-2 rounded-xl bg-amber-500/10 px-2.5 py-1 text-[11px] text-amber-800 dark:text-amber-200">
					<span className="truncate">
						{t('common:chat.photos.limitedAccessNotice')}
					</span>
					<button
						type="button"
						onClick={onManageLimitedPhotos}
						disabled={isSendingBatch}
						className="shrink-0 font-medium underline underline-offset-2 hover:opacity-80 disabled:opacity-50 cursor-pointer"
					>
						{t('common:chat.photos.manageLimited')}
					</button>
				</div>
			) : null}

			{items.length > 0 || isPreparing ? (
				<>
					<div className="mb-1.5 flex items-center justify-between gap-2">
						<div className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
							<ImageIcon className="h-3.5 w-3.5 shrink-0 text-primary" />
							<span className="font-medium text-foreground tabular-nums">
								{t('common:chat.photos.countLabel', {
									count: items.length,
									max: maxCount,
								})}
							</span>
							{totalBytes > 0 ? (
								<span className="tabular-nums">
									· {formatBatchTotalBytes(totalBytes)}
								</span>
							) : null}
							{hasConvertedHeic ? (
								<span className="hidden rounded-full bg-primary/12 px-1.5 py-0.5 text-[10px] font-medium text-primary sm:inline-flex">
									{t('common:chat.photos.heicConvertedBadge')}
								</span>
							) : null}
							{isPreparing ? (
								<span className="inline-flex items-center gap-1 text-primary">
									<Loader2 className="h-3 w-3 animate-spin" />
									{t('common:chat.photos.preparing')}
								</span>
							) : null}
						</div>

						<div className="flex shrink-0 items-center gap-1.5">
							{isSendingBatch ? (
								<>
									<span className="text-[11px] font-medium text-primary tabular-nums">
										{t('common:chat.photos.sendingProgress', {
											current: sendProgress.current,
											total: sendProgress.total,
										})}
									</span>
									<Button
										type="button"
										variant="ghost"
										size="sm"
										onClick={onCancelSend}
										className="h-7 px-2 text-xs"
									>
										{t('common:chat.photos.cancelSend')}
									</Button>
								</>
							) : (
								<>
									<Button
										type="button"
										variant="ghost"
										size="sm"
										onClick={onClear}
										disabled={isPreparing}
										className="h-7 px-2 text-xs text-muted-foreground hover:text-destructive"
									>
										<Trash2 className="mr-1 h-3 w-3" />
										{t('common:chat.photos.clear')}
									</Button>
									<Button
										type="button"
										size="sm"
										onClick={onSendAll}
										disabled={
											!canSend || isBusy || isPreparing || items.length === 0
										}
										className="h-7 gap-1 px-2.5 text-xs"
									>
										<Send className="h-3 w-3" />
										{t('common:chat.photos.sendCount', {
											count: items.length,
										})}
									</Button>
								</>
							)}
						</div>
					</div>

					<div className="flex items-center gap-2 overflow-x-auto pb-0.5 pt-1">
						{items.map((item, idx) => {
							const isItemSent =
								isSendingBatch && idx < sendProgress.current - 1
							const isItemSending =
								isSendingBatch && idx === sendProgress.current - 1
							return (
								<div
									key={item.id}
									title={item.name}
									className="group relative h-16 w-16 shrink-0 overflow-hidden rounded-xl border border-border/60 bg-muted/60"
								>
									{item.thumbnailDataUrl ? (
										<img
											src={item.thumbnailDataUrl}
											alt={item.name}
											className="h-full w-full object-cover"
										/>
									) : (
										<div className="flex h-full w-full flex-col items-center justify-center gap-0.5 p-1 text-muted-foreground">
											<ImageIcon className="h-5 w-5" />
											<span className="max-w-full truncate text-[9px]">
												{item.name}
											</span>
										</div>
									)}

									{item.convertedFromHeic ? (
										<span className="absolute bottom-1 left-1 rounded bg-black/65 px-1 text-[9px] font-medium text-white">
											JPG
										</span>
									) : null}

									{isItemSending ? (
										<div className="absolute inset-0 flex items-center justify-center bg-black/45">
											<Loader2 className="h-5 w-5 animate-spin text-white" />
										</div>
									) : isItemSent ? (
										<div className="absolute inset-0 flex items-center justify-center bg-black/35">
											<Check className="h-5 w-5 text-emerald-300" />
										</div>
									) : (
										<button
											type="button"
											onClick={() => onRemove(item.id)}
											disabled={isSendingBatch}
											aria-label={t('common:chat.photos.removeImage', {
												name: item.name,
											})}
											className="absolute right-1 top-1 flex h-5 w-5 items-center justify-center rounded-full bg-black/65 text-white transition-colors hover:bg-black/85 disabled:opacity-40 cursor-pointer"
										>
											<X className="h-3 w-3" />
										</button>
									)}
								</div>
							)
						})}

						{canAddMore ? (
							<button
								type="button"
								onClick={onAddMore}
								aria-label={t('common:chat.photos.addMore')}
								title={t('common:chat.photos.addMore')}
								className="flex h-16 w-16 shrink-0 flex-col items-center justify-center gap-0.5 rounded-xl border border-dashed border-border/80 bg-muted/35 text-muted-foreground transition-colors hover:border-primary/50 hover:bg-primary/5 hover:text-primary cursor-pointer"
							>
								<Plus className="h-5 w-5" />
								<span className="text-[10px] font-medium">
									{items.length}/{maxCount}
								</span>
							</button>
						) : null}
					</div>
				</>
			) : null}
		</div>
	)
}
