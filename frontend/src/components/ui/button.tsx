'use client'

import { mergeProps } from '@base-ui/react/merge-props'
import { useRender } from '@base-ui/react/use-render'
import { cva, type VariantProps } from 'class-variance-authority'
import * as React from 'react'

import { cn } from '@/lib/utils'

const buttonVariants = cva(
	"[&_svg]:-mx-0.5 relative inline-flex shrink-0 cursor-pointer items-center justify-center gap-2 whitespace-nowrap rounded-[10px] border font-medium text-base outline-none transition-[background-color,border-color,color,box-shadow,transform] duration-150 active:scale-[0.985] pointer-coarse:after:absolute pointer-coarse:after:size-full pointer-coarse:after:min-h-11 pointer-coarse:after:min-w-11 focus-visible:ring-2 focus-visible:ring-primary/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-50 sm:text-[13px] [&_svg:not([class*='opacity-'])]:opacity-85 [&_svg:not([class*='size-'])]:size-4.5 sm:[&_svg:not([class*='size-'])]:size-4 [&_svg]:pointer-events-none [&_svg]:shrink-0",
	{
		defaultVariants: {
			size: 'default',
			variant: 'default',
		},
		variants: {
			size: {
				default: 'h-9 px-3.5 sm:h-8',
				icon: 'size-9 sm:size-8',
				'icon-lg': 'size-10 sm:size-9',
				'icon-sm': 'size-8 sm:size-7 rounded-[9px]',
				'icon-xl':
					"size-11 sm:size-10 [&_svg:not([class*='size-'])]:size-5 sm:[&_svg:not([class*='size-'])]:size-4.5",
				'icon-xs':
					"size-7 rounded-[8px] sm:size-6 not-in-data-[slot=input-group]:[&_svg:not([class*='size-'])]:size-4 sm:not-in-data-[slot=input-group]:[&_svg:not([class*='size-'])]:size-3.5",
				lg: 'h-10 px-4 sm:h-9',
				sm: 'h-8 gap-1.5 rounded-[9px] px-2.5 sm:h-7',
				xl: "h-11 px-5 text-base sm:h-10 sm:text-sm [&_svg:not([class*='size-'])]:size-5 sm:[&_svg:not([class*='size-'])]:size-4.5",
				xs: "h-7 gap-1 rounded-[8px] px-2 text-xs sm:h-6 [&_svg:not([class*='size-'])]:size-3.5 sm:[&_svg:not([class*='size-'])]:size-3.5",
			},
			variant: {
				default:
					'border-primary/90 bg-primary text-primary-foreground shadow-[inset_0_0.5px_0_rgba(255,255,255,0.28),0_1px_2px_var(--glass-primary-shadow)] [:hover,[data-pressed]]:bg-primary/90 [:active,[data-pressed]]:shadow-none',
				destructive:
					'border-destructive/90 bg-destructive text-white shadow-[inset_0_0.5px_0_rgba(255,255,255,0.24),0_1px_2px_var(--glass-destructive-shadow)] [:hover,[data-pressed]]:bg-destructive/90 [:active,[data-pressed]]:shadow-none',
				'destructive-outline':
					'border-destructive/25 bg-card text-destructive-foreground shadow-[0_0.5px_1px_rgba(0,0,0,0.04)] dark:bg-white/[0.04] [:hover,[data-pressed]]:border-destructive/40 [:hover,[data-pressed]]:bg-destructive/10',
				ghost:
					'border-transparent bg-transparent text-foreground data-pressed:bg-foreground/[0.07] [:hover,[data-pressed]]:bg-foreground/[0.06] dark:[:hover,[data-pressed]]:bg-white/[0.08]',
				link: 'border-transparent text-primary underline-offset-4 [:hover,[data-pressed]]:underline',
				outline:
					'border-border/90 bg-card text-foreground shadow-[0_0.5px_1.5px_rgba(0,0,0,0.05)] dark:bg-white/[0.06] dark:shadow-[inset_0_0.5px_0_rgba(255,255,255,0.08)] [:hover,[data-pressed]]:bg-foreground/[0.04] dark:[:hover,[data-pressed]]:bg-white/[0.11] [:disabled,:active,[data-pressed]]:shadow-none',
				secondary:
					'border-transparent bg-secondary text-secondary-foreground [:hover,[data-pressed]]:bg-foreground/[0.11] dark:[:hover,[data-pressed]]:bg-white/[0.13]',
			},
		},
	}
)

interface ButtonProps extends useRender.ComponentProps<'button'> {
	variant?: VariantProps<typeof buttonVariants>['variant']
	size?: VariantProps<typeof buttonVariants>['size']
}

const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
	({ className, variant, size, render, ...props }, ref) => {
		const typeValue: React.ButtonHTMLAttributes<HTMLButtonElement>['type'] =
			render ? undefined : 'button'

		const defaultProps = {
			className: cn(buttonVariants({ className, size, variant })),
			'data-slot': 'button',
			ref,
			type: typeValue,
		}

		return useRender({
			defaultTagName: 'button',
			props: mergeProps<'button'>(defaultProps, props),
			render,
		})
	}
)
Button.displayName = 'Button'

export { Button, buttonVariants }
