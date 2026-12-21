import type * as React from 'react'

import { cn } from '@/lib/utils'

function Frame({ className, ...props }: React.ComponentProps<'div'>) {
	return (
		<div
			className={cn('relative flex flex-col gap-2', className)}
			data-slot="frame"
			{...props}
		/>
	)
}

function FramePanel({ className, ...props }: React.ComponentProps<'div'>) {
	return (
		<div
			className={cn(
				'relative rounded-[18px] border border-border/80 bg-card bg-clip-padding p-4 sm:p-5 apple-card',
				className
			)}
			data-slot="frame-panel"
			{...props}
		/>
	)
}

function FrameHeader({ className, ...props }: React.ComponentProps<'header'>) {
	return (
		<header
			className={cn('flex flex-col gap-0.5 px-1.5 pt-1 pb-0.5', className)}
			data-slot="frame-panel-header"
			{...props}
		/>
	)
}

function FrameTitle({ className, ...props }: React.ComponentProps<'div'>) {
	return (
		<div
			className={cn(
				'font-heading font-semibold text-[15px] tracking-[-0.015em] text-foreground',
				className
			)}
			data-slot="frame-panel-title"
			{...props}
		/>
	)
}

function FrameDescription({
	className,
	...props
}: React.ComponentProps<'div'>) {
	return (
		<div
			className={cn('text-muted-foreground text-xs leading-relaxed', className)}
			data-slot="frame-panel-description"
			{...props}
		/>
	)
}

function FrameFooter({ className, ...props }: React.ComponentProps<'footer'>) {
	return (
		<footer
			className={cn('flex flex-col gap-1 px-1.5 pt-1 pb-0.5', className)}
			data-slot="frame-panel-footer"
			{...props}
		/>
	)
}

export {
	Frame,
	FramePanel,
	FrameHeader,
	FrameTitle,
	FrameDescription,
	FrameFooter,
}
