'use client'

import { Select as SelectPrimitive } from '@base-ui/react/select'
import {
	CheckIcon,
	ChevronDownIcon,
	ChevronsUpDownIcon,
	ChevronUpIcon,
} from 'lucide-react'

import { cn } from '@/lib/utils'

const Select = SelectPrimitive.Root

function SelectTrigger({
	className,
	size = 'default',
	children,
	...props
}: SelectPrimitive.Trigger.Props & {
	size?: 'sm' | 'default' | 'lg'
}) {
	return (
		<SelectPrimitive.Trigger
			className={cn(
				"relative inline-flex min-h-9 w-full min-w-36 select-none items-center justify-center gap-2 rounded-[10px] border border-border/90 bg-card/95 bg-clip-padding px-3 text-left text-base text-foreground shadow-[0_0.5px_1.5px_rgba(0,0,0,0.05)] outline-none ring-primary/22 transition-[border-color,box-shadow,background-color] duration-150 pointer-coarse:after:absolute pointer-coarse:after:size-full pointer-coarse:after:min-h-11 focus-visible:border-primary/70 focus-visible:ring-[3px] aria-invalid:border-destructive/45 focus-visible:aria-invalid:border-destructive/75 focus-visible:aria-invalid:ring-destructive/20 data-disabled:pointer-events-none data-disabled:opacity-55 sm:min-h-8 sm:text-[13px] dark:bg-white/[0.06] dark:shadow-[inset_0_0.5px_0_rgba(255,255,255,0.08)] [&_svg:not([class*='opacity-'])]:opacity-75 [&_svg:not([class*='size-'])]:size-4.5 sm:[&_svg:not([class*='size-'])]:size-4 [&_svg]:pointer-events-none [&_svg]:shrink-0",
				size === 'sm' && 'min-h-8 gap-1.5 rounded-[9px] px-2.5 sm:min-h-7',
				size === 'lg' && 'min-h-10 sm:min-h-9',
				className
			)}
			data-slot="select-trigger"
			{...props}
		>
			{children}
			<SelectPrimitive.Icon data-slot="select-icon">
				<ChevronsUpDownIcon className="-me-1 size-4.5 opacity-70 sm:size-3.5" />
			</SelectPrimitive.Icon>
		</SelectPrimitive.Trigger>
	)
}

function SelectValue({ className, ...props }: SelectPrimitive.Value.Props) {
	return (
		<SelectPrimitive.Value
			className={cn(
				'flex-1 truncate data-placeholder:text-muted-foreground',
				className
			)}
			data-slot="select-value"
			{...props}
		/>
	)
}

function SelectPopup({
	className,
	positionerClassName,
	children,
	sideOffset = 4,
	alignItemWithTrigger = true,
	...props
}: SelectPrimitive.Popup.Props & {
	sideOffset?: SelectPrimitive.Positioner.Props['sideOffset']
	alignItemWithTrigger?: SelectPrimitive.Positioner.Props['alignItemWithTrigger']
	positionerClassName?: string
}) {
	return (
		<SelectPrimitive.Portal>
			<SelectPrimitive.Positioner
				alignItemWithTrigger={alignItemWithTrigger}
				className={cn('z-50 select-none', positionerClassName)}
				data-slot="select-positioner"
				sideOffset={sideOffset}
			>
				<SelectPrimitive.Popup
					className="origin-(--transform-origin) text-foreground"
					data-slot="select-popup"
					{...props}
				>
					<SelectPrimitive.ScrollUpArrow
						className="top-0 z-50 flex h-6 w-full cursor-default items-center justify-center before:pointer-events-none before:absolute before:inset-x-px before:top-px before:h-[200%] before:rounded-t-[calc(var(--radius-lg)-1px)] before:bg-linear-to-b before:from-50% before:from-popover"
						data-slot="select-scroll-up-arrow"
					>
						<ChevronUpIcon className="relative size-4.5 sm:size-4" />
					</SelectPrimitive.ScrollUpArrow>
					<div className="relative h-full rounded-[14px] border border-[var(--glass-border)] bg-[var(--glass-overlay-bg)] bg-clip-padding backdrop-blur-2xl backdrop-saturate-[185%] apple-surface-elevated">
						<SelectPrimitive.List
							className={cn(
								'max-h-(--available-height) min-w-(--anchor-width) overflow-y-auto p-1',
								className
							)}
							data-slot="select-list"
						>
							{children}
						</SelectPrimitive.List>
					</div>
					<SelectPrimitive.ScrollDownArrow
						className="bottom-0 z-50 flex h-6 w-full cursor-default items-center justify-center before:pointer-events-none before:absolute before:inset-x-px before:bottom-px before:h-[200%] before:rounded-b-[calc(var(--radius-lg)-1px)] before:bg-linear-to-t before:from-50% before:from-popover"
						data-slot="select-scroll-down-arrow"
					>
						<ChevronDownIcon className="relative size-4.5 sm:size-4" />
					</SelectPrimitive.ScrollDownArrow>
				</SelectPrimitive.Popup>
			</SelectPrimitive.Positioner>
		</SelectPrimitive.Portal>
	)
}

function SelectItem({
	className,
	children,
	...props
}: SelectPrimitive.Item.Props) {
	return (
		<SelectPrimitive.Item
			className={cn(
				"grid min-h-8 in-data-[side=none]:min-w-[calc(var(--anchor-width)+1.25rem)] cursor-default grid-cols-[1rem_1fr] items-center gap-2 rounded-[8px] py-1 ps-2 pe-4 text-base outline-none transition-colors duration-100 data-disabled:pointer-events-none data-highlighted:bg-primary data-highlighted:text-primary-foreground data-disabled:opacity-50 sm:min-h-7 sm:text-[13px] [&_svg:not([class*='size-'])]:size-4 sm:[&_svg:not([class*='size-'])]:size-3.5 [&_svg]:pointer-events-none [&_svg]:shrink-0",
				className
			)}
			data-slot="select-item"
			{...props}
		>
			<SelectPrimitive.ItemIndicator className="col-start-1">
				<CheckIcon />
			</SelectPrimitive.ItemIndicator>
			<SelectPrimitive.ItemText className="col-start-2 min-w-0">
				{children}
			</SelectPrimitive.ItemText>
		</SelectPrimitive.Item>
	)
}

function SelectSeparator({
	className,
	...props
}: SelectPrimitive.Separator.Props) {
	return (
		<SelectPrimitive.Separator
			className={cn('mx-2 my-1 h-px bg-border', className)}
			data-slot="select-separator"
			{...props}
		/>
	)
}

function SelectGroup(props: SelectPrimitive.Group.Props) {
	return <SelectPrimitive.Group data-slot="select-group" {...props} />
}

function SelectGroupLabel(props: SelectPrimitive.GroupLabel.Props) {
	return (
		<SelectPrimitive.GroupLabel
			className="px-2 py-1.5 font-medium text-muted-foreground text-xs"
			data-slot="select-group-label"
			{...props}
		/>
	)
}

export {
	Select,
	SelectTrigger,
	SelectValue,
	SelectPopup,
	SelectPopup as SelectContent,
	SelectItem,
	SelectSeparator,
	SelectGroup,
	SelectGroupLabel,
}
