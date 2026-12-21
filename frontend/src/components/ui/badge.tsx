'use client'

import { mergeProps } from '@base-ui/react/merge-props'
import { useRender } from '@base-ui/react/use-render'
import { cva, type VariantProps } from 'class-variance-authority'

import { cn } from '@/lib/utils'

const badgeVariants = cva(
	"relative inline-flex shrink-0 items-center justify-center gap-1 whitespace-nowrap rounded-full border border-transparent font-medium outline-none transition-[background-color,border-color,color,box-shadow] duration-150 focus-visible:ring-2 focus-visible:ring-primary/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-50 [&_svg:not([class*='opacity-'])]:opacity-85 [&_svg:not([class*='size-'])]:size-3.5 sm:[&_svg:not([class*='size-'])]:size-3 [&_svg]:pointer-events-none [&_svg]:shrink-0 [button,a&]:cursor-pointer [button,a&]:pointer-coarse:after:absolute [button,a&]:pointer-coarse:after:size-full [button,a&]:pointer-coarse:after:min-h-11 [button,a&]:pointer-coarse:after:min-w-11",
	{
		defaultVariants: {
			size: 'default',
			variant: 'default',
		},
		variants: {
			size: {
				default:
					'h-5.5 min-w-5.5 px-2 text-xs sm:h-5 sm:min-w-5 sm:text-[11px]',
				lg: 'h-6.5 min-w-6.5 px-2.5 text-sm sm:h-6 sm:min-w-6 sm:text-xs',
				sm: 'h-5 min-w-5 px-1.5 text-[11px] sm:h-4.5 sm:min-w-4.5 sm:text-[10.5px]',
			},
			variant: {
				default:
					'bg-primary text-primary-foreground [button,a&]:hover:bg-primary/90',
				destructive:
					'bg-destructive text-white [button,a&]:hover:bg-destructive/90',
				error:
					'bg-destructive/12 text-destructive-foreground dark:bg-destructive/20',
				info: 'bg-info/12 text-info-foreground dark:bg-info/20',
				outline:
					'border-border/80 bg-card/85 text-foreground dark:bg-white/[0.06] [button,a&]:hover:bg-foreground/[0.05] dark:[button,a&]:hover:bg-white/[0.11]',
				secondary:
					'bg-secondary text-secondary-foreground [button,a&]:hover:bg-foreground/[0.11] dark:[button,a&]:hover:bg-white/[0.14]',
				success: 'bg-success/12 text-success-foreground dark:bg-success/20',
				warning: 'bg-warning/14 text-warning-foreground dark:bg-warning/20',
			},
		},
	}
)

interface BadgeProps extends useRender.ComponentProps<'span'> {
	variant?: VariantProps<typeof badgeVariants>['variant']
	size?: VariantProps<typeof badgeVariants>['size']
}

function Badge({ className, variant, size, render, ...props }: BadgeProps) {
	const defaultProps = {
		className: cn(badgeVariants({ className, size, variant })),
		'data-slot': 'badge',
	}

	return useRender({
		defaultTagName: 'span',
		props: mergeProps<'span'>(defaultProps, props),
		render,
	})
}

export { Badge, badgeVariants }
