import { useCallback, useEffect, useRef, useState } from 'react'
import {
	ImagePlus,
	Loader2,
	RotateCcw,
	Trash2,
	ZoomIn,
	ZoomOut,
} from 'lucide-react'
import { useTranslation } from '@/i18n'
import {
	AVATAR_ACCEPTED_MIME_TYPES,
	clampAvatarCropOffset,
	cropAndCompressAvatar,
} from '@/lib/avatar-utils'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import {
	Dialog,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogPopup,
	DialogTitle,
} from '@/components/ui/dialog'
import { toastManager } from '@/components/ui/toast'
import { DeviceAvatar } from './DeviceAvatar'

const CROP_VIEWPORT_SIZE = 240
const MIN_SCALE = 1
const MAX_SCALE = 3
const MAX_SOURCE_FILE_BYTES = 12 * 1024 * 1024 // 12 MiB raw upload guard

export interface AvatarCropDialogProps {
	open: boolean
	endpointId: string
	displayName: string
	hasCustomAvatar: boolean
	onClose: () => void
	onSave: (imageBase64: string, previewDataUrl: string) => Promise<void>
	onReset: () => Promise<void>
}

export function AvatarCropDialog({
	open,
	endpointId,
	displayName,
	hasCustomAvatar,
	onClose,
	onSave,
	onReset,
}: AvatarCropDialogProps) {
	const { t } = useTranslation()
	const fileInputRef = useRef<HTMLInputElement | null>(null)
	const imageRef = useRef<HTMLImageElement | null>(null)
	const dragRef = useRef<{
		pointerId: number
		startX: number
		startY: number
		originOffsetX: number
		originOffsetY: number
	} | null>(null)

	const [sourceUrl, setSourceUrl] = useState<string | null>(null)
	const [naturalSize, setNaturalSize] = useState<{
		width: number
		height: number
	} | null>(null)
	const [scale, setScale] = useState(1)
	const [offset, setOffset] = useState({ x: 0, y: 0 })
	const [isDragging, setIsDragging] = useState(false)
	const [saving, setSaving] = useState(false)
	const [resetting, setResetting] = useState(false)

	const clearSelection = useCallback(() => {
		setSourceUrl((prev) => {
			if (prev) URL.revokeObjectURL(prev)
			return null
		})
		setNaturalSize(null)
		setScale(1)
		setOffset({ x: 0, y: 0 })
		imageRef.current = null
		if (fileInputRef.current) {
			fileInputRef.current.value = ''
		}
	}, [])

	useEffect(() => {
		if (!open) {
			clearSelection()
		}
	}, [open, clearSelection])

	useEffect(() => {
		return () => {
			if (sourceUrl) URL.revokeObjectURL(sourceUrl)
		}
	}, [sourceUrl])

	const applyClampedTransform = useCallback(
		(nextScale: number, nextX: number, nextY: number) => {
			const clampedScale = Math.min(MAX_SCALE, Math.max(MIN_SCALE, nextScale))
			setScale(clampedScale)
			if (!naturalSize) {
				setOffset({ x: 0, y: 0 })
				return
			}
			const clamped = clampAvatarCropOffset(
				naturalSize.width,
				naturalSize.height,
				CROP_VIEWPORT_SIZE,
				clampedScale,
				nextX,
				nextY
			)
			setOffset({ x: clamped.offsetX, y: clamped.offsetY })
		},
		[naturalSize]
	)

	const handleFileChange = (event: React.ChangeEvent<HTMLInputElement>) => {
		const file = event.target.files?.[0]
		if (!file) return

		if (
			file.type &&
			!(AVATAR_ACCEPTED_MIME_TYPES as readonly string[]).includes(file.type)
		) {
			toastManager.add({
				title: t('common:settings.devices.avatarInvalidType'),
				type: 'error',
			})
			event.target.value = ''
			return
		}

		if (file.size > MAX_SOURCE_FILE_BYTES) {
			toastManager.add({
				title: t('common:settings.devices.avatarFileTooLarge'),
				type: 'error',
			})
			event.target.value = ''
			return
		}

		const objectUrl = URL.createObjectURL(file)
		setSourceUrl((prev) => {
			if (prev) URL.revokeObjectURL(prev)
			return objectUrl
		})
		setNaturalSize(null)
		setScale(1)
		setOffset({ x: 0, y: 0 })
	}

	const handleImageLoad = (event: React.SyntheticEvent<HTMLImageElement>) => {
		const img = event.currentTarget
		imageRef.current = img
		setNaturalSize({
			width: img.naturalWidth,
			height: img.naturalHeight,
		})
		setScale(1)
		setOffset({ x: 0, y: 0 })
	}

	const handleImageError = () => {
		clearSelection()
		toastManager.add({
			title: t('common:settings.devices.avatarLoadFailed'),
			type: 'error',
		})
	}

	const handlePointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
		if (!naturalSize) return
		event.currentTarget.setPointerCapture(event.pointerId)
		dragRef.current = {
			pointerId: event.pointerId,
			startX: event.clientX,
			startY: event.clientY,
			originOffsetX: offset.x,
			originOffsetY: offset.y,
		}
		setIsDragging(true)
	}

	const handlePointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
		const drag = dragRef.current
		if (!drag || drag.pointerId !== event.pointerId) return
		const dx = event.clientX - drag.startX
		const dy = event.clientY - drag.startY
		applyClampedTransform(
			scale,
			drag.originOffsetX + dx,
			drag.originOffsetY + dy
		)
	}

	const handlePointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
		if (dragRef.current?.pointerId === event.pointerId) {
			dragRef.current = null
			setIsDragging(false)
		}
	}

	const handleWheel = (event: React.WheelEvent<HTMLDivElement>) => {
		if (!naturalSize) return
		event.preventDefault()
		const step = event.deltaY < 0 ? 0.12 : -0.12
		applyClampedTransform(scale + step, offset.x, offset.y)
	}

	const handleSave = async () => {
		const img = imageRef.current
		if (!img || !naturalSize) return
		setSaving(true)
		try {
			const cropped = cropAndCompressAvatar(img, {
				viewportSize: CROP_VIEWPORT_SIZE,
				scale,
				offsetX: offset.x,
				offsetY: offset.y,
			})
			await onSave(cropped.base64, cropped.dataUrl)
			toastManager.add({
				title: t('common:settings.devices.avatarSaved'),
				type: 'success',
			})
			onClose()
		} catch (error) {
			console.error('Failed to save avatar:', error)
			toastManager.add({
				title: t('common:settings.devices.avatarSaveFailed'),
				type: 'error',
			})
		} finally {
			setSaving(false)
		}
	}

	const handleReset = async () => {
		setResetting(true)
		try {
			await onReset()
			clearSelection()
			toastManager.add({
				title: t('common:settings.devices.avatarResetSuccess'),
				type: 'success',
			})
			onClose()
		} catch (error) {
			console.error('Failed to reset avatar:', error)
			toastManager.add({
				title: t('common:settings.devices.avatarSaveFailed'),
				type: 'error',
			})
		} finally {
			setResetting(false)
		}
	}

	const clampedLayout = naturalSize
		? clampAvatarCropOffset(
				naturalSize.width,
				naturalSize.height,
				CROP_VIEWPORT_SIZE,
				scale,
				offset.x,
				offset.y
			)
		: null

	return (
		<Dialog
			open={open}
			onOpenChange={(next) => {
				if (!next && !saving && !resetting) onClose()
			}}
		>
			<DialogPopup centered className="max-w-md">
				<DialogHeader>
					<DialogTitle>
						{t('common:settings.devices.avatarDialogTitle')}
					</DialogTitle>
					<DialogDescription>
						{t('common:settings.devices.avatarDialogDesc')}
					</DialogDescription>
				</DialogHeader>

				<div className="flex flex-col items-center gap-4 px-6 pb-5">
					<input
						ref={fileInputRef}
						type="file"
						accept={AVATAR_ACCEPTED_MIME_TYPES.join(',')}
						className="hidden"
						onChange={handleFileChange}
					/>

					{sourceUrl ? (
						<>
							<div
								role="application"
								aria-label={t('common:settings.devices.avatarCropArea')}
								onPointerDown={handlePointerDown}
								onPointerMove={handlePointerMove}
								onPointerUp={handlePointerUp}
								onPointerCancel={handlePointerUp}
								onWheel={handleWheel}
								className={cn(
									'relative overflow-hidden rounded-2xl bg-black/90 touch-none select-none ring-1 ring-border',
									isDragging ? 'cursor-grabbing' : 'cursor-grab'
								)}
								style={{
									width: CROP_VIEWPORT_SIZE,
									height: CROP_VIEWPORT_SIZE,
								}}
							>
								<img
									src={sourceUrl}
									alt={displayName}
									draggable={false}
									onLoad={handleImageLoad}
									onError={handleImageError}
									className="pointer-events-none absolute max-w-none select-none"
									style={
										clampedLayout
											? {
													width: clampedLayout.displayWidth,
													height: clampedLayout.displayHeight,
													left:
														(CROP_VIEWPORT_SIZE - clampedLayout.displayWidth) /
															2 +
														clampedLayout.offsetX,
													top:
														(CROP_VIEWPORT_SIZE - clampedLayout.displayHeight) /
															2 +
														clampedLayout.offsetY,
												}
											: {
													opacity: 0,
												}
									}
								/>
								{/* Circular preview cutout mask */}
								<div
									aria-hidden="true"
									className="pointer-events-none absolute inset-0 rounded-full ring-[2px] ring-white/85"
									style={{
										boxShadow: '0 0 0 9999px rgba(0, 0, 0, 0.55)',
									}}
								/>
							</div>

							<div className="flex w-full max-w-[260px] items-center gap-2.5">
								<Button
									type="button"
									size="icon-xs"
									variant="ghost"
									aria-label={t('common:settings.devices.avatarZoomOut')}
									disabled={scale <= MIN_SCALE}
									onClick={() =>
										applyClampedTransform(scale - 0.2, offset.x, offset.y)
									}
								>
									<ZoomOut className="size-3.5" />
								</Button>
								<input
									type="range"
									min={MIN_SCALE}
									max={MAX_SCALE}
									step={0.02}
									value={scale}
									aria-label={t('common:settings.devices.avatarZoom')}
									onChange={(event) =>
										applyClampedTransform(
											Number(event.target.value),
											offset.x,
											offset.y
										)
									}
									className="h-1.5 flex-1 cursor-pointer accent-primary"
								/>
								<Button
									type="button"
									size="icon-xs"
									variant="ghost"
									aria-label={t('common:settings.devices.avatarZoomIn')}
									disabled={scale >= MAX_SCALE}
									onClick={() =>
										applyClampedTransform(scale + 0.2, offset.x, offset.y)
									}
								>
									<ZoomIn className="size-3.5" />
								</Button>
								<Button
									type="button"
									size="icon-xs"
									variant="ghost"
									aria-label={t('common:settings.devices.avatarRecenter')}
									onClick={() => applyClampedTransform(1, 0, 0)}
								>
									<RotateCcw className="size-3.5" />
								</Button>
							</div>

							<p className="text-center text-xs text-muted-foreground">
								{t('common:settings.devices.avatarCropHint')}
							</p>
						</>
					) : (
						<div className="flex flex-col items-center gap-4 py-3">
							<DeviceAvatar
								endpointId={endpointId}
								displayName={displayName}
								size="xl"
							/>
							<p className="text-center text-xs text-muted-foreground">
								{t('common:settings.devices.avatarFormatHint')}
							</p>
						</div>
					)}

					<div className="flex flex-wrap items-center justify-center gap-2">
						<Button
							type="button"
							variant="outline"
							size="sm"
							disabled={saving || resetting}
							onClick={() => fileInputRef.current?.click()}
						>
							<ImagePlus className="mr-1.5 size-4" />
							{sourceUrl
								? t('common:settings.devices.avatarChooseAnother')
								: t('common:settings.devices.avatarUpload')}
						</Button>
						{hasCustomAvatar ? (
							<Button
								type="button"
								variant="ghost"
								size="sm"
								className="text-destructive hover:text-destructive"
								disabled={saving || resetting}
								onClick={handleReset}
							>
								{resetting ? (
									<Loader2 className="mr-1.5 size-4 animate-spin" />
								) : (
									<Trash2 className="mr-1.5 size-4" />
								)}
								{t('common:settings.devices.avatarReset')}
							</Button>
						) : null}
					</div>
				</div>

				<DialogFooter>
					<Button
						type="button"
						variant="outline"
						disabled={saving || resetting}
						onClick={onClose}
					>
						{t('common:cancel')}
					</Button>
					<Button
						type="button"
						disabled={!sourceUrl || !naturalSize || saving || resetting}
						onClick={handleSave}
					>
						{saving ? <Loader2 className="mr-1.5 size-4 animate-spin" /> : null}
						{t('common:settings.devices.avatarSave')}
					</Button>
				</DialogFooter>
			</DialogPopup>
		</Dialog>
	)
}
