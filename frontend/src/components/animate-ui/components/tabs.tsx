import {
	TabsContent as TabsContentPrimitive,
	type TabsContentProps as TabsContentPrimitiveProps,
	TabsContents as TabsContentsPrimitive,
	type TabsContentsProps as TabsContentsPrimitiveProps,
	TabsHighlightItem as TabsHighlightItemPrimitive,
	TabsHighlight as TabsHighlightPrimitive,
	TabsList as TabsListPrimitive,
	type TabsListProps as TabsListPrimitiveProps,
	Tabs as TabsPrimitive,
	type TabsProps as TabsPrimitiveProps,
	TabsTrigger as TabsTriggerPrimitive,
	type TabsTriggerProps as TabsTriggerPrimitiveProps,
} from '@/components/animate-ui/primitives/radix/tabs'
import { cn } from '@/lib/utils'

type TabsProps = TabsPrimitiveProps

function Tabs({ className, ...props }: TabsProps) {
	return (
		<TabsPrimitive
			className={cn('flex flex-col gap-2', className)}
			{...props}
		/>
	)
}

type TabsListProps = TabsListPrimitiveProps

function TabsList({ className, ...props }: TabsListProps) {
	return (
		<TabsHighlightPrimitive className="absolute z-0 inset-0 rounded-[9px] border border-black/[0.04] bg-card shadow-[0_1px_3px_rgba(0,0,0,0.09),0_0.5px_1px_rgba(0,0,0,0.05)] dark:border-white/[0.08] dark:bg-white/[0.15] dark:shadow-[0_1px_3px_rgba(0,0,0,0.32)]">
			<TabsListPrimitive
				className={cn(
					'bg-foreground/[0.06] dark:bg-white/[0.07] text-muted-foreground inline-flex h-9 w-fit items-center justify-center rounded-[12px] p-[3px]',
					className
				)}
				{...props}
			/>
		</TabsHighlightPrimitive>
	)
}

type TabsTriggerProps = TabsTriggerPrimitiveProps

function TabsTrigger({ className, ...props }: TabsTriggerProps) {
	return (
		<TabsHighlightItemPrimitive value={props.value} className="flex-1">
			<TabsTriggerPrimitive
				className={cn(
					"data-[state=active]:text-foreground focus-visible:ring-primary/40 text-muted-foreground hover:text-foreground/85 inline-flex h-[calc(100%-1px)] flex-1 items-center justify-center gap-1.5 rounded-[9px] w-full px-3 py-1 text-[13px] font-medium whitespace-nowrap transition-colors duration-200 focus-visible:ring-2 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
					className
				)}
				{...props}
			/>
		</TabsHighlightItemPrimitive>
	)
}

type TabsContentsProps = TabsContentsPrimitiveProps

function TabsContents(props: TabsContentsProps) {
	return <TabsContentsPrimitive {...props} />
}

type TabsContentProps = TabsContentPrimitiveProps

function TabsContent({ className, ...props }: TabsContentProps) {
	return (
		<TabsContentPrimitive
			className={cn('flex-1 outline-none', className)}
			{...props}
		/>
	)
}

export {
	Tabs,
	TabsList,
	TabsTrigger,
	TabsContents,
	TabsContent,
	type TabsProps,
	type TabsListProps,
	type TabsTriggerProps,
	type TabsContentsProps,
	type TabsContentProps,
}
