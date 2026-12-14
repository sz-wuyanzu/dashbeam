import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from '@/i18n'
import {
	formatChatBytes,
	CHAT_MAX_TEXT_BYTES,
	validateChatDraft,
} from '@/lib/chat'
import { stageClipboardImage, type ChatMessageRecord } from '@/lib/chat-api'
import { copyFloatingText } from '@/lib/floating-ball-api'
import {
	canStartFloatingShare,
	nextFloatingAttachment,
} from '@/lib/floating-delivery'
import { isPairedDeviceActive } from '@/lib/pairing-api'
import { invoke } from '@/lib/platform-api'
import { buildReceiveLink } from '@/lib/receive-link'
import { useChatStore } from '@/store/chat-store'
import { useSenderStore } from '@/store/sender-store'
import { useSenderContext } from '../sender/SenderProvider'

type Payload =
	| { kind: 'files'; paths: string[] }
	| { kind: 'image'; path: string }
	| { kind: 'text'; text: string }
	| { kind: 'empty' }
async function readClipboard(oversize: string): Promise<Payload> {
	const payload = await invoke<Payload | { kind: 'fallback' }>(
		'floating_ball_read_clipboard'
	)
	if (payload.kind !== 'fallback') return payload
	if (navigator.clipboard?.read) {
		const items = await navigator.clipboard.read()
		for (const item of items) {
			const mime = item.types.find((type) =>
				['image/png', 'image/webp', 'image/jpeg', 'image/gif'].includes(type)
			)
			if (!mime) continue
			const blob = await item.getType(mime)
			if (blob.size > 20 * 1024 * 1024) throw new Error(oversize)
			return {
				kind: 'image',
				path: await stageClipboardImage(
					new Uint8Array(await blob.arrayBuffer()),
					mime
				),
			}
		}
		const text = items.find((item) => item.types.includes('text/plain'))
		if (text)
			return {
				kind: 'text',
				text: await (await text.getType('text/plain')).text(),
			}
		return { kind: 'empty' }
	}
	return { kind: 'text', text: await navigator.clipboard.readText() }
}

export function useFloatingDelivery() {
	const { t } = useTranslation()
	const sender = useSenderContext()
	const latest = useRef(sender)
	latest.current = sender
	const locked = useRef(false)
	const skipped = useRef(new Set<string>()) // persistent I/O error: never spin on a row
	const [working, setWorking] = useState(false)
	const messages = useChatStore((s) => s.messagesByPeer)
	const available = useSenderStore(canStartFloatingShare)
	const online = useMemo(
		() =>
			new Set(
				sender.pairedDevices
					.filter((d) => d.online && isPairedDeviceActive(d))
					.map((d) => d.endpoint_id.toLowerCase())
			),
		[sender.pairedDevices]
	)
	const next = nextFloatingAttachment(messages, online, skipped.current)

	// Hydrate only the attachment outbox, not every conversation (or its unread
	// state). A conversation loaded or edited while IPC was pending wins.
	useEffect(() => {
		let disposed = false
		void invoke<ChatMessageRecord[]>('chat_list_queued_attachments')
			.then((rows) => {
				if (disposed || !rows.length) return
				useChatStore.setState((s) => {
					const merged = { ...s.messagesByPeer }
					for (const row of rows) {
						const peer = row.peerEndpointId.toLowerCase()
						if (
							s.loadedPeers[peer] ||
							merged[peer]?.some(
								(m) => m.direction === 'send' && m.id === row.id
							)
						)
							continue
						merged[peer] = [...(merged[peer] ?? []), row]
					}
					return { messagesByPeer: merged }
				})
			})
			.catch(() => console.warn('Could not restore queued attachments'))
		return () => {
			disposed = true
		}
	}, [])

	const deviceFor = useCallback(
		(peer: string) => {
			const d = latest.current.pairedDevices.find(
				(d) =>
					isPairedDeviceActive(d) &&
					d.endpoint_id.toLowerCase() === peer.toLowerCase()
			)
			if (!d) throw new Error(t('overview.chatCard.selectDevice'))
			return d
		},
		[t]
	)

	// Only this block can occupy the floating sender. The authoritative main
	// sender store is checked *after* disk I/O, immediately before taking it.
	const share = useCallback(
		async (paths: string[], peer?: string, queued?: ChatMessageRecord) => {
			const busy = new Error(t('floatingBall.feedback.busy'))
			if (locked.current || !canStartFloatingShare(useSenderStore.getState()))
				throw busy
			locked.current = true
			setWorking(true)
			let row: ChatMessageRecord | null = null
			let selected: string[] | undefined
			let ticket: string | null = null
			let published = false
			const chat = useChatStore.getState()
			try {
				if (peer !== undefined) {
					const device = deviceFor(peer)
					if (!device.online) {
						if (!queued)
							await chat.recordAttachmentMessage(peer, paths, 'queued')
						return t('floatingBall.feedback.queued', {
							name: device.display_name,
						})
					}
					row = queued
						? await chat.updateMessageStatus(
								peer,
								queued.id,
								'sending',
								null,
								'send',
								'queued'
							)
						: await chat.recordAttachmentMessage(peer, paths, 'sending')
					if (!row && queued) {
						// Read the current row rather than acting on a stale queued snapshot.
						await chat.loadMessages(peer)
						return ''
					}
					if (!row?.attachment)
						throw new Error(t('chat.attachmentMissingTitle'))
					paths = row.attachment.paths
				}
				if (!paths.length) throw new Error(t('chat.attachmentMissingTitle'))
				const type =
					paths.length === 1
						? await invoke<'file' | 'directory'>('check_path_type', {
								path: paths[0],
							})
						: null
				if (!canStartFloatingShare(useSenderStore.getState())) throw busy
				if (useSenderStore.getState().viewState === 'SUCCESS')
					await latest.current.resetForNewTransfer()
				const state = useSenderStore.getState()
				if (state.viewState !== 'IDLE' || !canStartFloatingShare(state))
					throw busy
				if (peer !== undefined) deviceFor(peer)
				// No awaits between selecting this exact batch and minting its ticket.
				state.setSelectedPaths(paths)
				selected = useSenderStore.getState().selectedPaths
				state.setPathType(type)
				ticket = await latest.current.startSharing()
				if (!ticket || ticket !== useSenderStore.getState().ticket)
					throw new Error(t('errors.sharingFailed'))
				if (peer === undefined) {
					await copyFloatingText(buildReceiveLink(ticket))
					return t('floatingBall.feedback.linkCopied')
				}
				const device = deviceFor(peer)
				if (!device.online || !row?.attachment)
					throw new Error(t('chat.fileSendRequiresOnlineTitle'))
				const a = row.attachment
				published = await latest.current.onInvitePairedDevice(peer, ticket, {
					suppressToast: true,
					chatAttachment: {
						messageId: row.id,
						kind: row.kind === 'image' ? 'image' : 'file',
						name: a.name,
						itemCount: a.itemCount,
						totalBytes: a.totalBytes,
						thumbnailDataUrl: a.thumbnailDataUrl,
					},
				})
				if (!published) throw new Error(t('chat.fileSendFailedDesc'))
				// As in Chat, delivered means the peer received the invite, not the bytes.
				await chat.updateMessageStatus(peer, row.id, 'delivered', null, 'send')
				return t('chat.fileInviteSentDesc', {
					name: device.display_name,
					count: paths.length,
				})
			} catch (e) {
				if (!published) {
					const state = useSenderStore.getState()
					if (
						ticket &&
						state.ticket === ticket &&
						state.viewState === 'SHARING'
					)
						await latest.current.stopSharing()
					else if (
						selected &&
						state.selectedPaths === selected &&
						!state.ticket &&
						state.viewState === 'IDLE'
					)
						latest.current.clearSelectedPath()
					// A vanished queued source must not permanently block other rows.
					if (row) {
						const disconnected = latest.current.pairedDevices.some(
							(d) =>
								d.endpoint_id === peer && isPairedDeviceActive(d) && !d.online
						)
						if (queued && (e === busy || disconnected)) {
							await chat.updateMessageStatus(
								row.peerEndpointId,
								row.id,
								'queued',
								null,
								'send'
							)
							return t('chat.statusQueued')
						}
						await chat.updateMessageStatus(
							row.peerEndpointId,
							row.id,
							'failed',
							e instanceof Error ? e.message : String(e),
							'send'
						)
					}
				}
				throw e
			} finally {
				locked.current = false
				setWorking(false)
			}
		},
		[t, deviceFor]
	)

	useEffect(() => {
		if (!sender.isNodeReady || !next || working || !available || locked.current)
			return
		// Claim synchronously: StrictMode, live presence and chat updates can all
		// schedule another effect before the first IPC resolves.
		void share(next.attachment?.paths ?? [], next.peerEndpointId, next).catch(
			() => {
				skipped.current.add(next.id)
			}
		)
	}, [next, working, available, share, sender.isNodeReady])

	const deliverFiles = useCallback(
		async (raw: string[], peer?: string) => {
			if (
				!Array.isArray(raw) ||
				!raw.length ||
				raw.some((p) => typeof p !== 'string' || !p || p.includes('\0'))
			)
				throw new Error(t('chat.attachmentMissingTitle'))
			const paths = [...new Set(raw)]
			if (peer !== undefined) {
				const device = deviceFor(peer)
				if (!device.online) {
					await useChatStore
						.getState()
						.recordAttachmentMessage(device.endpoint_id, paths, 'queued')
					return t('floatingBall.feedback.queued', {
						name: device.display_name,
					})
				}
				return share(paths, device.endpoint_id)
			}
			return share(paths)
		},
		[deviceFor, share, t]
	)

	const deliverClipboard = useCallback(
		async (peer?: string) => {
			// Resolve recipient before reading clipboard. Never pick an arbitrary peer.
			const candidates = latest.current.pairedDevices.filter(
				(d) => isPairedDeviceActive(d) && d.online
			)
			if (peer === undefined && candidates.length > 1)
				throw new Error(t('overview.chatCard.selectDevice'))
			const target = peer === undefined ? candidates[0] : deviceFor(peer)
			const payload = await readClipboard(t('chat.imageTooLargeDesc'))
			if (payload.kind === 'text') {
				const draft = validateChatDraft(payload.text)
				if (!draft.ok)
					throw new Error(
						draft.reason === 'empty'
							? t('floatingBall.feedback.clipboardEmpty')
							: t('chat.tooLongDesc', {
									limit: formatChatBytes(CHAT_MAX_TEXT_BYTES),
								})
					)
				if (!target) throw new Error(t('floatingBall.feedback.noTarget'))
				deviceFor(target.endpoint_id)
				const record = await useChatStore
					.getState()
					.sendMessage(target.endpoint_id, payload.text)
				if (record.status === 'failed')
					throw new Error(record.error || t('chat.sendFailedDesc'))
				return t(
					record.status === 'queued'
						? 'floatingBall.feedback.queued'
						: 'floatingBall.feedback.textSent',
					{ name: target.display_name }
				)
			}
			if (payload.kind === 'empty')
				throw new Error(t('floatingBall.feedback.clipboardEmpty'))
			return deliverFiles(
				payload.kind === 'image' ? [payload.path] : payload.paths,
				target?.endpoint_id
			)
		},
		[deviceFor, deliverFiles, t]
	)
	return { deliverFiles, deliverClipboard }
}
