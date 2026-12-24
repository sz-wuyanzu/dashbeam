'use client'

import { Tabs as TabsPrimitive } from '@base-ui/react/tabs'
import {
	AnimatePresence,
	type HTMLMotionProps,
	motion,
	type Transition,
} from 'motion/react'
import type * as React from 'react'
import {
	AutoHeight,
	type AutoHeightProps,
} from '@/components/animate-ui/primitives/effects/auto-height'
import {
	Highlight,
	HighlightItem,
	type HighlightItemProps,
	type HighlightProps,
} from '@/components/animate-ui/primitives/effects/highlight'
import { useControlledState } from '@/hooks/use-controlled-state'
import { getStrictContext } from '@/lib/get-strict-context'

type TabsContextType = {
	value: string | undefined
	setValue: TabsProps['onValueChange']
}

const [TabsProvider, useTabs] = getStrictContext<TabsContextType>('TabsContext')

type TabsProps = Omit<
	TabsPrimitive.Root.Props,
	'value' | 'defaultValue' | 'onValueChange'
> & {
	value?: string
	defaultValue?: string
	onValueChange?: (value: string) => void
}

function Tabs({
	value: valueProp,
	defaultValue,
	onValueChange,
	...props
}: TabsProps) {
	const [value, setValue] = useControlledState({
		value: valueProp,
		defaultValue,
		onChange: onValueChange,
	})

	const handleValueChange: NonNullable<
		TabsPrimitive.Root.Props['onValueChange']
	> = (nextValue) => {
		if (nextValue != null) {
			setValue(String(nextValue))
		}
	}

	return (
		<TabsProvider value={{ value, setValue }}>
			<TabsPrimitive.Root
				data-slot="tabs"
				{...props}
				value={value}
				defaultValue={defaultValue}
				onValueChange={handleValueChange}
			/>
		</TabsProvider>
	)
}

type TabsHighlightProps = Omit<HighlightProps, 'controlledItems' | 'value'>

function TabsHighlight({
	transition = { type: 'spring', stiffness: 200, damping: 25 },
	...props
}: TabsHighlightProps) {
	const { value } = useTabs()

	return (
		<Highlight
			data-slot="tabs-highlight"
			controlledItems
			value={value}
			transition={transition}
			click={false}
			{...props}
		/>
	)
}

type TabsListProps = TabsPrimitive.List.Props

function TabsList(props: TabsListProps) {
	return <TabsPrimitive.List data-slot="tabs-list" {...props} />
}

type TabsHighlightItemProps = HighlightItemProps & {
	value: string
}

function TabsHighlightItem(props: TabsHighlightItemProps) {
	return <HighlightItem data-slot="tabs-highlight-item" {...props} />
}

type TabsTriggerProps = Omit<TabsPrimitive.Tab.Props, 'value'> & {
	value: string
}

function TabsTrigger(props: TabsTriggerProps) {
	const { value: activeValue } = useTabs()

	return (
		<TabsPrimitive.Tab
			data-slot="tabs-trigger"
			data-state={activeValue === props.value ? 'active' : 'inactive'}
			{...props}
		/>
	)
}

type TabsContentProps = Omit<
	TabsPrimitive.Panel.Props,
	keyof HTMLMotionProps<'div'> | 'render' | 'className' | 'style' | 'value'
> &
	Omit<HTMLMotionProps<'div'>, 'children'> & {
		value: string
		children?: React.ReactNode
		forceMount?: boolean
		transition?: Transition
	}

function TabsContent({
	value,
	forceMount,
	keepMounted,
	transition = { duration: 0.5, ease: 'easeInOut' },
	className,
	children,
	...props
}: TabsContentProps) {
	const { value: activeValue } = useTabs()
	const isActive = activeValue === value

	return (
		<AnimatePresence mode="wait">
			<TabsPrimitive.Panel
				value={value}
				keepMounted={keepMounted ?? Boolean(forceMount)}
				className={className}
				render={
					<motion.div
						data-slot="tabs-content"
						data-state={isActive ? 'active' : 'inactive'}
						layout
						layoutDependency={value}
						initial={{ opacity: 0, filter: 'blur(4px)' }}
						animate={{ opacity: 1, filter: 'blur(0px)' }}
						exit={{ opacity: 0, filter: 'blur(4px)' }}
						transition={transition}
						{...props}
					/>
				}
			>
				{children}
			</TabsPrimitive.Panel>
		</AnimatePresence>
	)
}

type TabsContentsAutoProps = AutoHeightProps & {
	mode?: 'auto-height'
	children: React.ReactNode
	transition?: Transition
}

type TabsContentsLayoutProps = Omit<HTMLMotionProps<'div'>, 'transition'> & {
	mode: 'layout'
	children: React.ReactNode
	transition?: Transition
}

type TabsContentsProps = TabsContentsAutoProps | TabsContentsLayoutProps

const defaultTransition: Transition = {
	type: 'spring',
	stiffness: 200,
	damping: 30,
}

function isAutoMode(props: TabsContentsProps): props is TabsContentsAutoProps {
	return !('mode' in props) || props.mode === 'auto-height'
}

function TabsContents(props: TabsContentsProps) {
	const { value } = useTabs()

	if (isAutoMode(props)) {
		const { transition = defaultTransition, ...autoProps } = props

		return (
			<AutoHeight
				data-slot="tabs-contents"
				deps={[value]}
				transition={transition}
				{...autoProps}
			/>
		)
	}

	const { transition = defaultTransition, style, ...layoutProps } = props

	return (
		<motion.div
			data-slot="tabs-contents"
			layout="size"
			layoutDependency={value}
			style={{ overflow: 'hidden', ...style }}
			transition={{ layout: transition }}
			{...layoutProps}
		/>
	)
}

export {
	Tabs,
	TabsContent,
	type TabsContentProps,
	TabsContents,
	type TabsContentsProps,
	TabsHighlight,
	TabsHighlightItem,
	type TabsHighlightItemProps,
	type TabsHighlightProps,
	TabsList,
	type TabsListProps,
	type TabsProps,
	TabsTrigger,
	type TabsTriggerProps,
}
