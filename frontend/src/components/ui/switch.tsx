'use client'

import { Switch as SwitchPrimitive } from '@base-ui/react/switch'

import { cn } from '@/lib/utils'

function Switch({ className, ...props }: SwitchPrimitive.Root.Props) {
	return (
		<SwitchPrimitive.Root
			className={cn(
				'inline-flex h-[calc(var(--thumb-size)+4px)] w-[calc(var(--thumb-size)*2-2px)] shrink-0 cursor-pointer items-center rounded-full p-[2px] outline-none transition-[background-color,box-shadow] duration-200 [--thumb-size:--spacing(5)] focus-visible:ring-2 focus-visible:ring-primary/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background data-checked:bg-[#34c759] dark:data-checked:bg-[#30d158] data-unchecked:bg-foreground/[0.16] dark:data-unchecked:bg-white/[0.20] data-disabled:cursor-not-allowed data-disabled:opacity-50 sm:[--thumb-size:--spacing(4.5)]',
				className
			)}
			data-slot="switch"
			{...props}
		>
			<SwitchPrimitive.Thumb
				className={cn(
					'pointer-events-none block aspect-square h-full origin-left in-[[role=switch]:active,[data-slot=label]:active]:not-data-disabled:scale-x-108 rounded-full bg-white shadow-[0_1px_3px_rgba(0,0,0,0.22),0_0.5px_1px_rgba(0,0,0,0.12)] will-change-transform [transition:translate_.18s_cubic-bezier(.22,1,.36,1),scale_.12s] data-checked:origin-[var(--thumb-size)_50%] data-checked:translate-x-[calc(var(--thumb-size)-6px)]'
				)}
				data-slot="switch-thumb"
			/>
		</SwitchPrimitive.Root>
	)
}

export { Switch }
