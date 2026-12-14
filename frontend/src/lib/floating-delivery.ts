import type { ChatMessageRecord } from './chat-api.js'
import type { SenderStore } from '../store/sender-store.js'

/** SUCCESS retains the previous transfer's paths. IDLE with paths is a draft. */
export function canStartFloatingShare(
	s: Pick<
		SenderStore,
		'viewState' | 'isLoading' | 'ticket' | 'selectedPaths' | 'isBroadcastMode'
	>
) {
	return (
		!s.isLoading &&
		!s.isBroadcastMode &&
		(s.viewState === 'SUCCESS' ||
			(s.viewState === 'IDLE' && !s.ticket && !s.selectedPaths.length))
	)
}

export function nextFloatingAttachment(
	messages: Record<string, ChatMessageRecord[]>,
	online: ReadonlySet<string>,
	skipped: ReadonlySet<string>
) {
	let next: ChatMessageRecord | undefined
	for (const peer of online)
		for (const m of messages[peer] ?? []) {
			if (
				m.status !== 'queued' ||
				m.direction !== 'send' ||
				(m.kind !== 'file' && m.kind !== 'image') ||
				skipped.has(m.id)
			)
				continue
			if (!next || m.createdAt < next.createdAt) next = m
		}
	return next
}
