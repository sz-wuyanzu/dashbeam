import { Check, Copy } from 'lucide-react'
import { Fragment, memo, type ReactNode, useMemo, useState } from 'react'
import { useTranslation } from '@/i18n'
import { parseChatMessageBlocks, splitTextSegments } from '@/lib/chat'
import { handleExternalLinkClick } from '@/lib/openExternalUrl'
import { cn, copyTextToClipboard } from '@/lib/utils'

export interface ChatMessageBodyProps {
	text: string
	isOutgoing?: boolean
	highlightQuery?: string
	className?: string
}

function renderHighlightedText(
	text: string,
	needle: string,
	isOutgoing: boolean,
	keyPrefix: string
): ReactNode {
	if (!needle || !text) return text
	const lower = text.toLowerCase()
	const lowerNeedle = needle.toLowerCase()
	if (!lower.includes(lowerNeedle)) return text

	const parts: ReactNode[] = []
	let cursor = 0
	let idx = lower.indexOf(lowerNeedle, cursor)
	while (idx !== -1) {
		if (idx > cursor) {
			parts.push(
				<Fragment key={`${keyPrefix}-t-${cursor}`}>
					{text.slice(cursor, idx)}
				</Fragment>
			)
		}
		const matchEnd = idx + needle.length
		parts.push(
			<mark
				key={`${keyPrefix}-m-${idx}`}
				className={cn(
					'rounded-[3px] px-0.5 text-inherit',
					isOutgoing
						? 'bg-yellow-300/85 text-zinc-950'
						: 'bg-yellow-300/75 text-zinc-950 dark:bg-yellow-400/80 dark:text-zinc-950'
				)}
			>
				{text.slice(idx, matchEnd)}
			</mark>
		)
		cursor = matchEnd
		idx = lower.indexOf(lowerNeedle, cursor)
	}
	if (cursor < text.length) {
		parts.push(
			<Fragment key={`${keyPrefix}-t-${cursor}`}>{text.slice(cursor)}</Fragment>
		)
	}
	return parts
}

function renderLinkifiedText(
	text: string,
	needle: string,
	isOutgoing: boolean,
	keyPrefix: string
): ReactNode[] {
	let offset = 0
	return splitTextSegments(text).map((seg) => {
		const key = `${keyPrefix}-${offset}-${seg.type}`
		offset += seg.value.length
		if (seg.type === 'url') {
			return (
				<a
					key={key}
					href={seg.value}
					target="_blank"
					rel="noopener noreferrer"
					onClick={(e) => handleExternalLinkClick(e, seg.value)}
					className="underline underline-offset-2 decoration-current/60 hover:opacity-80 break-all"
				>
					{renderHighlightedText(seg.value, needle, isOutgoing, key)}
				</a>
			)
		}
		return (
			<Fragment key={key}>
				{renderHighlightedText(seg.value, needle, isOutgoing, key)}
			</Fragment>
		)
	})
}

const INLINE_TOKEN_PATTERN =
	/(`[^`\n]+`|\*\*[^*\n]+?\*\*|\*(?!\s)[^*\n]+?(?<!\s)\*)/g

function renderInlineMarkdown(
	text: string,
	needle: string,
	isOutgoing: boolean,
	keyPrefix: string
): ReactNode[] {
	const nodes: ReactNode[] = []
	let lastIndex = 0
	INLINE_TOKEN_PATTERN.lastIndex = 0

	for (const match of text.matchAll(INLINE_TOKEN_PATTERN)) {
		const token = match[0]
		const index = match.index ?? 0
		if (index > lastIndex) {
			nodes.push(
				...renderLinkifiedText(
					text.slice(lastIndex, index),
					needle,
					isOutgoing,
					`${keyPrefix}-p-${lastIndex}`
				)
			)
		}

		const tokenKey = `${keyPrefix}-tok-${index}`
		if (token.startsWith('`') && token.endsWith('`') && token.length >= 2) {
			const code = token.slice(1, -1)
			nodes.push(
				<code
					key={tokenKey}
					className={cn(
						'rounded px-1 py-0.5 font-mono text-[0.85em]',
						isOutgoing
							? 'bg-primary-foreground/15 text-primary-foreground'
							: 'bg-muted text-foreground'
					)}
				>
					{renderHighlightedText(code, needle, isOutgoing, tokenKey)}
				</code>
			)
		} else if (
			token.startsWith('**') &&
			token.endsWith('**') &&
			token.length > 4
		) {
			const inner = token.slice(2, -2)
			nodes.push(
				<strong key={tokenKey} className="font-semibold">
					{renderLinkifiedText(inner, needle, isOutgoing, tokenKey)}
				</strong>
			)
		} else if (
			token.startsWith('*') &&
			token.endsWith('*') &&
			token.length > 2
		) {
			const inner = token.slice(1, -1)
			nodes.push(
				<em key={tokenKey} className="italic">
					{renderLinkifiedText(inner, needle, isOutgoing, tokenKey)}
				</em>
			)
		} else {
			nodes.push(
				...renderLinkifiedText(token, needle, isOutgoing, `${tokenKey}-raw`)
			)
		}

		lastIndex = index + token.length
	}

	if (lastIndex < text.length) {
		nodes.push(
			...renderLinkifiedText(
				text.slice(lastIndex),
				needle,
				isOutgoing,
				`${keyPrefix}-tail-${lastIndex}`
			)
		)
	}

	return nodes
}

const ChatCodeBlock = memo(function ChatCodeBlock({
	language,
	code,
	isOutgoing,
	highlightQuery,
}: {
	language: string | null
	code: string
	isOutgoing: boolean
	highlightQuery: string
}) {
	const { t } = useTranslation()
	const [copied, setCopied] = useState(false)

	const handleCopy = async () => {
		try {
			await copyTextToClipboard(code)
			setCopied(true)
			window.setTimeout(() => setCopied(false), 1500)
		} catch (error) {
			console.error('Failed to copy code block:', error)
		}
	}

	return (
		<div
			className={cn(
				'overflow-hidden rounded-xl border text-xs',
				isOutgoing
					? 'border-primary-foreground/20 bg-black/20'
					: 'border-border/80 bg-muted/60 dark:bg-black/30'
			)}
		>
			<div
				className={cn(
					'flex items-center justify-between gap-2 border-b px-2.5 py-1 text-[10.5px]',
					isOutgoing
						? 'border-primary-foreground/15 bg-black/15 text-primary-foreground/80'
						: 'border-border/70 bg-muted/80 text-muted-foreground'
				)}
			>
				<span className="font-mono uppercase tracking-wide truncate">
					{language || t('common:chat.codeLabel')}
				</span>
				<button
					type="button"
					onClick={() => void handleCopy()}
					className={cn(
						'inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 transition cursor-pointer',
						isOutgoing
							? 'hover:bg-primary-foreground/15 text-primary-foreground/90'
							: 'hover:bg-background/80 text-foreground/80'
					)}
					aria-label={
						copied ? t('common:chat.codeCopied') : t('common:chat.codeCopy')
					}
					title={
						copied ? t('common:chat.codeCopied') : t('common:chat.codeCopy')
					}
				>
					{copied ? (
						<>
							<Check className="h-3 w-3" />
							<span>{t('common:chat.codeCopied')}</span>
						</>
					) : (
						<>
							<Copy className="h-3 w-3" />
							<span>{t('common:chat.codeCopy')}</span>
						</>
					)}
				</button>
			</div>
			<pre className="overflow-x-auto px-3 py-2 font-mono text-[12px] leading-relaxed select-text">
				<code>
					{renderHighlightedText(code, highlightQuery, isOutgoing, 'code')}
				</code>
			</pre>
		</div>
	)
})

export const ChatMessageBody = memo(function ChatMessageBody({
	text,
	isOutgoing = false,
	highlightQuery = '',
	className,
}: ChatMessageBodyProps) {
	const blocks = useMemo(() => parseChatMessageBlocks(text), [text])
	const needle = highlightQuery.trim()

	return (
		<div
			className={cn(
				'space-y-1.5 break-words text-sm leading-relaxed select-text',
				className
			)}
		>
			{blocks.map((block, index) => {
				const blockKey = `blk-${index}-${block.type}`
				if (block.type === 'code') {
					return (
						<ChatCodeBlock
							key={blockKey}
							language={block.language}
							code={block.code}
							isOutgoing={isOutgoing}
							highlightQuery={needle}
						/>
					)
				}
				if (block.type === 'quote') {
					return (
						<blockquote
							key={blockKey}
							className={cn(
								'rounded-r-lg border-l-2 px-2.5 py-1 text-[12.5px] leading-snug whitespace-pre-wrap',
								isOutgoing
									? 'border-primary-foreground/55 bg-primary-foreground/12 text-primary-foreground/90'
									: 'border-primary/60 bg-muted/75 text-muted-foreground'
							)}
						>
							{renderInlineMarkdown(
								block.lines.join('\n'),
								needle,
								isOutgoing,
								blockKey
							)}
						</blockquote>
					)
				}
				return (
					<div key={blockKey} className="whitespace-pre-wrap">
						{renderInlineMarkdown(block.text, needle, isOutgoing, blockKey)}
					</div>
				)
			})}
		</div>
	)
})
