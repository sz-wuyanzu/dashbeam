'use client'

import { Slider as SliderPrimitive } from '@base-ui/react/slider'
import * as React from 'react'

import { cn } from '@/lib/utils'

function Slider({
	className,
	children,
	defaultValue,
	value,
	min = 0,
	max = 100,
	...props
}: SliderPrimitive.Root.Props) {
	const _values = React.useMemo(() => {
		if (value !== undefined) {
			return Array.isArray(value) ? value : [value]
		}
		if (defaultValue !== undefined) {
			return Array.isArray(defaultValue) ? defaultValue : [defaultValue]
		}
		return [min]
	}, [value, defaultValue, min])

	return (
		<SliderPrimitive.Root
			className="data-[orientation=horizontal]:w-full"
			defaultValue={defaultValue}
			max={max}
			min={min}
			thumbAlignment="edge"
			value={value}
			{...props}
		>
			{children}
			<SliderPrimitive.Control
				className={cn(
					'flex touch-none select-none data-disabled:pointer-events-none data-[orientation=vertical]:h-full data-[orientation=vertical]:min-h-44 data-[orientation=horizontal]:w-full data-[orientation=horizontal]:min-w-44 data-[orientation=vertical]:flex-col data-disabled:opacity-64',
					className
				)}
				data-slot="slider-control"
			>
				<SliderPrimitive.Track
					className="relative grow select-none before:absolute before:rounded-full before:bg-foreground/[0.12] dark:before:bg-white/[0.16] data-[orientation=horizontal]:h-1.5 data-[orientation=vertical]:h-full data-[orientation=horizontal]:w-full data-[orientation=vertical]:w-1.5 data-[orientation=horizontal]:before:inset-x-0.5 data-[orientation=vertical]:before:inset-x-0 data-[orientation=horizontal]:before:inset-y-0 data-[orientation=vertical]:before:inset-y-0.5"
					data-slot="slider-track"
				>
					<SliderPrimitive.Indicator
						className="select-none rounded-full bg-primary data-[orientation=horizontal]:ms-0.5 data-[orientation=vertical]:mb-0.5"
						data-slot="slider-indicator"
					/>
					{Array.from({ length: _values.length }, (_, index) => (
						<SliderPrimitive.Thumb
							className="block size-5 shrink-0 select-none rounded-full border border-black/[0.08] bg-white shadow-[0_1px_4px_rgba(0,0,0,0.22),0_0.5px_1px_rgba(0,0,0,0.12)] outline-none transition-[box-shadow,scale] focus-visible:ring-[3px] focus-visible:ring-primary/30 has-focus-visible:ring-[3px] has-focus-visible:ring-primary/30 data-dragging:scale-115 data-dragging:ring-[3px] data-dragging:ring-primary/30 sm:size-4.5 dark:border-white/15"
							data-slot="slider-thumb"
							key={String(index)}
						/>
					))}
				</SliderPrimitive.Track>
			</SliderPrimitive.Control>
		</SliderPrimitive.Root>
	)
}

function SliderValue({ className, ...props }: SliderPrimitive.Value.Props) {
	return (
		<SliderPrimitive.Value
			className={cn('flex justify-end text-sm', className)}
			data-slot="slider-value"
			{...props}
		/>
	)
}

export { Slider, SliderValue }
