'use client'

import { Input as InputPrimitive } from '@base-ui/react/input'
import type * as React from 'react'

import { cn } from '@/lib/utils'

type InputPrimitiveProps = Omit<InputPrimitive.Props, 'size' | 'className'>
type NativeInputProps = Omit<
	React.ComponentPropsWithoutRef<'input'>,
	'size' | 'className'
>

type SharedInputProps = {
	className?: React.ComponentPropsWithoutRef<'span'>['className']
	size?: 'sm' | 'default' | 'lg' | number
	unstyled?: boolean
}

type BaseUiInputProps = SharedInputProps &
	InputPrimitiveProps & {
		nativeInput?: false
	}

type BaseUiOnlyInputPropNames = Exclude<
	keyof InputPrimitiveProps,
	keyof NativeInputProps
>
type NativeSafeInputProps = NativeInputProps & {
	[Key in BaseUiOnlyInputPropNames]?: never
}

type NativeInputModeProps = SharedInputProps &
	NativeSafeInputProps & {
		nativeInput?: boolean
	}

type InputProps = BaseUiInputProps | NativeInputModeProps

function Input(props: InputProps) {
	const { className, size = 'default', unstyled = false } = props
	const inputClassName = cn(
		'h-8.5 w-full min-w-0 rounded-[inherit] px-[calc(--spacing(3)-1px)] leading-8.5 outline-none placeholder:text-muted-foreground/72 sm:h-7.5 sm:leading-7.5',
		size === 'sm' &&
			'h-7.5 px-[calc(--spacing(2.5)-1px)] leading-7.5 sm:h-6.5 sm:leading-6.5',
		size === 'lg' && 'h-9.5 leading-9.5 sm:h-8.5 sm:leading-8.5',
		props.type === 'search' &&
			'[&::-webkit-search-cancel-button]:appearance-none [&::-webkit-search-decoration]:appearance-none [&::-webkit-search-results-button]:appearance-none [&::-webkit-search-results-decoration]:appearance-none',
		props.type === 'file' &&
			'text-muted-foreground file:me-3 file:bg-transparent file:font-medium file:text-foreground file:text-sm'
	)

	const renderControl = (control: React.ReactNode) => (
		<span
			className={
				cn(
					!unstyled &&
						'relative inline-flex w-full rounded-[10px] border border-border/90 bg-card/95 bg-clip-padding text-base text-foreground shadow-[inset_0_0.5px_1px_rgba(0,0,0,0.04)] ring-primary/22 transition-[border-color,box-shadow,background-color] duration-150 has-focus-visible:has-aria-invalid:border-destructive/75 has-focus-visible:has-aria-invalid:ring-destructive/20 has-aria-invalid:border-destructive/45 has-focus-visible:border-primary/70 has-disabled:opacity-55 has-focus-visible:ring-[3px] sm:text-[13px] dark:bg-white/[0.06] dark:shadow-[inset_0_0.5px_0_rgba(255,255,255,0.06)] dark:has-aria-invalid:ring-destructive/25',
					className
				) || undefined
			}
			data-size={size}
			data-slot="input-control"
		>
			{control}
		</span>
	)

	if (props.nativeInput) {
		const {
			className: _className,
			size: _size,
			unstyled: _unstyled,
			nativeInput: _nativeInput,
			...nativeProps
		} = props

		return renderControl(
			<input
				className={inputClassName}
				data-slot="input"
				size={typeof size === 'number' ? size : undefined}
				{...nativeProps}
			/>
		)
	}

	const {
		className: _className,
		size: _size,
		unstyled: _unstyled,
		nativeInput: _nativeInput,
		...baseUiProps
	} = props

	return renderControl(
		<InputPrimitive
			className={inputClassName}
			data-slot="input"
			size={typeof size === 'number' ? size : undefined}
			{...(baseUiProps as InputPrimitiveProps)}
		/>
	)
}

export { Input, type InputProps }
