import { ChevronDown, ChevronUp, Search, X } from 'lucide-react'
import { memo, useEffect, useRef } from 'react'
import { Button } from '@/components/ui/button'
import { useTranslation } from '@/i18n'
import { cn } from '@/lib/utils'

export interface ChatSearchBarProps {
	open: boolean
	query: string
	matchCount: number
	activeMatchIndex: number
	onQueryChange: (value: string) => void
	onPrev: () => void
	onNext: () => void
	onClose: () => void
	className?: string
}

export const ChatSearchBar = memo(function ChatSearchBar({
	open,
	query,
	matchCount,
	activeMatchIndex,
	onQueryChange,
	onPrev,
	onNext,
	onClose,
	className,
}: ChatSearchBarProps) {
	const { t } = useTranslation()
	const inputRef = useRef<HTMLInputElement | null>(null)

	useEffect(() => {
		if (!open) return
		const frame = window.requestAnimationFrame(() => {
			inputRef.current?.focus({ preventScroll: true })
			inputRef.current?.select()
		})
		return () => window.cancelAnimationFrame(frame)
	}, [open])

	if (!open) return null

	const hasQuery = query.trim().length > 0
	const countLabel = !hasQuery
		? ''
		: matchCount > 0
			? `${activeMatchIndex + 1} / ${matchCount}`
			: t('common:chat.searchNoResults')

	return (
		<search
			className={cn(
				'absolute top-2 right-3 left-3 sm:left-auto sm:w-80 z-20 flex items-center gap-1 rounded-2xl border border-border/80 bg-card/90 px-2.5 py-1.5 shadow-[0_8px_28px_rgba(0,0,0,0.14)] backdrop-blur-xl',
				className
			)}
		>
			<Search className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
			<input
				ref={inputRef}
				type="text"
				value={query}
				onChange={(e) => onQueryChange(e.target.value)}
				onKeyDown={(e) => {
					if (e.key === 'Escape') {
						e.preventDefault()
						onClose()
					} else if (e.key === 'Enter') {
						e.preventDefault()
						if (e.shiftKey) {
							onPrev()
						} else {
							onNext()
						}
					}
				}}
				placeholder={t('common:chat.searchPlaceholder')}
				className="min-w-0 flex-1 bg-transparent px-1 py-0.5 text-xs text-foreground placeholder:text-muted-foreground/75 focus:outline-none"
			/>
			{countLabel ? (
				<span
					className={cn(
						'shrink-0 px-1 text-[11px] font-mono tabular-nums',
						matchCount > 0 ? 'text-muted-foreground' : 'text-destructive'
					)}
				>
					{countLabel}
				</span>
			) : null}
			<Button
				type="button"
				variant="ghost"
				size="icon"
				disabled={matchCount === 0}
				onClick={onPrev}
				className="h-6 w-6 shrink-0"
				aria-label={t('common:chat.searchPrev')}
				title={t('common:chat.searchPrev')}
			>
				<ChevronUp className="h-3.5 w-3.5" />
			</Button>
			<Button
				type="button"
				variant="ghost"
				size="icon"
				disabled={matchCount === 0}
				onClick={onNext}
				className="h-6 w-6 shrink-0"
				aria-label={t('common:chat.searchNext')}
				title={t('common:chat.searchNext')}
			>
				<ChevronDown className="h-3.5 w-3.5" />
			</Button>
			<Button
				type="button"
				variant="ghost"
				size="icon"
				onClick={onClose}
				className="h-6 w-6 shrink-0"
				aria-label={t('common:chat.searchClose')}
				title={t('common:chat.searchClose')}
			>
				<X className="h-3.5 w-3.5" />
			</Button>
		</search>
	)
})
