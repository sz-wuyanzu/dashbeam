import { Camera } from 'lucide-react'
import { useState } from 'react'
import {
	getAvatarGradient,
	getAvatarMonogram,
	normalizeEndpointId,
} from '@/lib/avatar-utils'
import { cn } from '@/lib/utils'
import { usePairingDataStore } from '@/store/pairing-data-store'

export type DeviceAvatarSize = 'xs' | 'sm' | 'md' | 'lg' | 'xl'

const SIZE_CLASSES: Record<
	DeviceAvatarSize,
	{ container: string; text: string; dot: string; camera: string }
> = {
	xs: {
		container: 'size-6',
		text: 'text-[10px]',
		dot: 'size-2 ring-[1.5px]',
		camera: 'size-3',
	},
	sm: {
		container: 'size-8',
		text: 'text-xs',
		dot: 'size-2.5 ring-2',
		camera: 'size-3.5',
	},
	md: {
		container: 'size-10',
		text: 'text-sm',
		dot: 'size-2.5 ring-2',
		camera: 'size-4',
	},
	lg: {
		container: 'size-12',
		text: 'text-base',
		dot: 'size-3 ring-2',
		camera: 'size-4',
	},
	xl: {
		container: 'size-16',
		text: 'text-xl',
		dot: 'size-3.5 ring-2',
		camera: 'size-5',
	},
}

export interface DeviceAvatarProps {
	endpointId?: string | null
	displayName?: string | null
	/** Optional explicit image data URL override; defaults to store cache by `endpointId`. */
	src?: string | null
	size?: DeviceAvatarSize
	/** When defined, renders an online/offline indicator dot at bottom-right. */
	online?: boolean
	/** Show only when online (default: false — shows muted dot when offline if `online` is boolean). */
	onlineDotOnlyWhenOnline?: boolean
	/** Shows a subtle hover camera overlay indicating the avatar can be edited. */
	editable?: boolean
	onClick?: () => void
	ariaLabel?: string
	title?: string
	className?: string
}

export function DeviceAvatar({
	endpointId,
	displayName,
	src,
	size = 'md',
	online,
	onlineDotOnlyWhenOnline = false,
	editable = false,
	onClick,
	ariaLabel,
	title,
	className,
}: DeviceAvatarProps) {
	const normalizedId = normalizeEndpointId(endpointId)
	const cachedSrc = usePairingDataStore((s) =>
		normalizedId ? s.avatars[normalizedId] : undefined
	)
	const resolvedSrc = src !== undefined ? src : cachedSrc
	const [failedSrc, setFailedSrc] = useState<string | null>(null)

	const sizeStyle = SIZE_CLASSES[size]
	const gradient = getAvatarGradient(normalizedId || displayName)
	const monogram = getAvatarMonogram(displayName)
	const showImage = Boolean(resolvedSrc && failedSrc !== resolvedSrc)
	const showDot =
		typeof online === 'boolean' && (!onlineDotOnlyWhenOnline || online)

	const content = (
		<>
			<div
				className={cn(
					'relative flex size-full items-center justify-center overflow-hidden rounded-full select-none ring-1 ring-black/8 dark:ring-white/12',
					!showImage && 'font-semibold tracking-tight',
					sizeStyle.text
				)}
				style={
					showImage
						? undefined
						: {
								backgroundImage: `linear-gradient(135deg, ${gradient.from}, ${gradient.to})`,
								color: gradient.textColor,
							}
				}
			>
				{showImage ? (
					<img
						src={resolvedSrc ?? undefined}
						alt={displayName?.trim() || 'Avatar'}
						className="size-full object-cover"
						draggable={false}
						onError={() => setFailedSrc(resolvedSrc ?? null)}
					/>
				) : (
					<span aria-hidden="true">{monogram}</span>
				)}
				{editable ? (
					<span className="pointer-events-none absolute inset-0 flex items-center justify-center rounded-full bg-black/0 text-white opacity-0 transition-all duration-150 group-hover/avatar:bg-black/45 group-hover/avatar:opacity-100 group-focus-visible/avatar:bg-black/45 group-focus-visible/avatar:opacity-100">
						<Camera className={sizeStyle.camera} />
					</span>
				) : null}
			</div>
			{showDot ? (
				<span
					aria-hidden="true"
					className={cn(
						'pointer-events-none absolute right-0 bottom-0 rounded-full ring-background',
						sizeStyle.dot,
						online ? 'bg-emerald-500' : 'bg-muted-foreground/45'
					)}
				/>
			) : null}
		</>
	)

	if (onClick) {
		return (
			<button
				type="button"
				onClick={onClick}
				aria-label={ariaLabel ?? displayName ?? undefined}
				title={title ?? displayName ?? undefined}
				className={cn(
					'group/avatar relative inline-flex shrink-0 cursor-pointer rounded-full transition-transform duration-150 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background',
					sizeStyle.container,
					className
				)}
			>
				{content}
			</button>
		)
	}

	return (
		<div
			role="img"
			aria-label={ariaLabel ?? displayName ?? undefined}
			title={title ?? displayName ?? undefined}
			className={cn(
				'group/avatar relative inline-flex shrink-0 rounded-full',
				sizeStyle.container,
				className
			)}
		>
			{content}
		</div>
	)
}
