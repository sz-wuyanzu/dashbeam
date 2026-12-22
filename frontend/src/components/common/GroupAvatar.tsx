import { Users } from 'lucide-react'
import {
	getAvatarGradient,
	getAvatarMonogram,
	normalizeEndpointId,
} from '@/lib/avatar-utils'
import { cn } from '@/lib/utils'
import { usePairingDataStore } from '@/store/pairing-data-store'

export type GroupAvatarSize = 'sm' | 'md' | 'lg'

export interface GroupAvatarMember {
	endpointId: string
	displayName: string
}

const SIZE_CLASSES: Record<
	GroupAvatarSize,
	{ container: string; icon: string; cellText: string }
> = {
	sm: { container: 'size-8', icon: 'size-3.5', cellText: 'text-[8px]' },
	md: { container: 'size-10', icon: 'size-4', cellText: 'text-[9px]' },
	lg: { container: 'size-12', icon: 'size-5', cellText: 'text-[10px]' },
}

export interface GroupAvatarProps {
	members: GroupAvatarMember[]
	groupName?: string
	size?: GroupAvatarSize
	className?: string
}

/**
 * Circular group avatar showing up to 4 members in a 2x2 mosaic,
 * matching WeChat / Feishu / Telegram circular group styling.
 */
export function GroupAvatar({
	members,
	groupName,
	size = 'md',
	className,
}: GroupAvatarProps) {
	const avatars = usePairingDataStore((s) => s.avatars)
	const style = SIZE_CLASSES[size]
	const visible = members.slice(0, 4)

	if (visible.length === 0) {
		return (
			<div
				role="img"
				aria-label={groupName}
				className={cn(
					'relative inline-flex shrink-0 items-center justify-center rounded-full bg-primary/12 text-primary ring-1 ring-black/8 dark:ring-white/12',
					style.container,
					className
				)}
			>
				<Users className={style.icon} />
			</div>
		)
	}

	if (visible.length === 1) {
		const single = visible[0]
		const id = normalizeEndpointId(single.endpointId)
		const src = avatars[id]
		const gradient = getAvatarGradient(id || single.displayName)
		return (
			<div
				role="img"
				aria-label={groupName}
				className={cn(
					'relative inline-flex shrink-0 items-center justify-center overflow-hidden rounded-full ring-1 ring-black/8 dark:ring-white/12 select-none',
					style.container,
					className
				)}
				style={
					src
						? undefined
						: {
								backgroundImage: `linear-gradient(135deg, ${gradient.from}, ${gradient.to})`,
								color: gradient.textColor,
							}
				}
			>
				{src ? (
					<img
						src={src}
						alt={single.displayName}
						className="size-full object-cover"
						draggable={false}
					/>
				) : (
					<span className="text-xs font-semibold">
						{getAvatarMonogram(single.displayName)}
					</span>
				)}
			</div>
		)
	}

	return (
		<div
			role="img"
			aria-label={groupName}
			className={cn(
				'relative grid shrink-0 grid-cols-2 gap-[1.5px] overflow-hidden rounded-full bg-background/90 p-[1.5px] ring-1 ring-black/8 dark:ring-white/12 select-none',
				visible.length === 2 ? 'grid-rows-1' : 'grid-rows-2',
				style.container,
				className
			)}
		>
			{visible.map((member, index) => {
				const id = normalizeEndpointId(member.endpointId)
				const src = avatars[id]
				const gradient = getAvatarGradient(id || member.displayName)
				const spanFullRow = visible.length === 3 && index === 0
				return (
					<div
						key={id || member.displayName}
						className={cn(
							'flex size-full items-center justify-center overflow-hidden font-semibold leading-none',
							spanFullRow && 'col-span-2',
							style.cellText
						)}
						style={
							src
								? undefined
								: {
										backgroundImage: `linear-gradient(135deg, ${gradient.from}, ${gradient.to})`,
										color: gradient.textColor,
									}
						}
					>
						{src ? (
							<img
								src={src}
								alt={member.displayName}
								className="size-full object-cover"
								draggable={false}
							/>
						) : (
							<span aria-hidden="true">
								{getAvatarMonogram(member.displayName)}
							</span>
						)}
					</div>
				)
			})}
		</div>
	)
}
