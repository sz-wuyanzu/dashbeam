'use client'

import { Field as FieldPrimitive } from '@base-ui/react/field'
import { mergeProps } from '@base-ui/react/merge-props'
import type * as React from 'react'

import { cn } from '@/lib/utils'

type TextareaProps = React.ComponentProps<'textarea'> & {
	size?: 'sm' | 'default' | 'lg' | number
	unstyled?: boolean
}

function Textarea({
	className,
	size = 'default',
	unstyled = false,
	...props
}: TextareaProps) {
	return (
		<span
			className={
				cn(
					!unstyled &&
						'relative inline-flex w-full rounded-[12px] border border-border/90 bg-card/95 bg-clip-padding text-base text-foreground shadow-[inset_0_0.5px_1px_rgba(0,0,0,0.04)] ring-primary/22 transition-[border-color,box-shadow,background-color] duration-150 has-focus-visible:has-aria-invalid:border-destructive/75 has-focus-visible:has-aria-invalid:ring-destructive/20 has-aria-invalid:border-destructive/45 has-focus-visible:border-primary/70 has-disabled:opacity-55 has-focus-visible:ring-[3px] sm:text-[13px] dark:bg-white/[0.06] dark:shadow-[inset_0_0.5px_0_rgba(255,255,255,0.06)] dark:has-aria-invalid:ring-destructive/25',
					className
				) || undefined
			}
			data-size={size}
			data-slot="textarea-control"
		>
			<FieldPrimitive.Control
				render={(defaultProps) => (
					<textarea
						className={cn(
							'field-sizing-content min-h-17.5 w-full rounded-[inherit] px-[calc(--spacing(3)-1px)] py-[calc(--spacing(1.5)-1px)] outline-none max-sm:min-h-20.5',
							size === 'sm' &&
								'min-h-16.5 px-[calc(--spacing(2.5)-1px)] py-[calc(--spacing(1)-1px)] max-sm:min-h-19.5',
							size === 'lg' &&
								'min-h-18.5 py-[calc(--spacing(2)-1px)] max-sm:min-h-21.5'
						)}
						data-slot="textarea"
						{...mergeProps(defaultProps, props)}
					/>
				)}
			/>
		</span>
	)
}

export { Textarea, type TextareaProps }
