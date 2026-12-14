import { floatingNotificationsAvailable } from '@/lib/floating-notification'
import { useEffect } from 'react'
import { useTranslation } from '@/i18n'
import { formatChatMessagePreview } from '@/lib/chat'
import type { ChatReceivedEventPayload } from '@/lib/chat-api'
import { IS_DESKTOP, IS_PAIRING_CAPABLE } from '@/lib/platform'
import { listen } from '@/lib/platform-api'
import { sendSystemNotification } from '@/lib/systemNotification'
import { useChatStore } from '@/store/chat-store'
import { useNodeCapabilityStore } from '@/store/node-capability-store'
import { usePairingDataStore } from '@/store/pairing-data-store'

const MAX_NOTIFICATION_PREVIEW_CHARS = 120

function buildPreview(text: string): string {
	const singleLine = text.replace(/\s+/g, ' ').trim()
	if (singleLine.length <= MAX_NOTIFICATION_PREVIEW_CHARS) return singleLine
	return `${singleLine.slice(0, MAX_NOTIFICATION_PREVIEW_CHARS - 1)}…`
}

/**
 * Keeps per-device chat summaries hydrated and receives real-time incoming
 * `chat-message-received` events across all native desktop/mobile routes.
 */
export function ChatGlobalSync() {
	const { t } = useTranslation()
	const nodeStatus = useNodeCapabilityStore((s) => s.nodeStatus.status)

	useEffect(() => {
		if (!IS_PAIRING_CAPABLE) return
		void useChatStore.getState().hydrateSummaries()
	}, [])

	useEffect(() => {
		if (!IS_PAIRING_CAPABLE || nodeStatus !== 'ready') return
		void useChatStore.getState().hydrateSummaries()
	}, [nodeStatus])

	useEffect(() => {
		if (!IS_PAIRING_CAPABLE) return

		let disposed = false
		let unlisten: (() => void) | undefined

		void listen<string>('chat-message-received', (event) => {
			if (disposed) return
			let payload: ChatReceivedEventPayload
			try {
				payload = JSON.parse(String(event.payload)) as ChatReceivedEventPayload
			} catch {
				return
			}
			if (!payload?.message) return

			const peerKey = payload.message.peerEndpointId.trim().toLowerCase()
			const isIncoming = payload.message.direction === 'receive'
			const { activeViewPeerId, receiveIncoming } = useChatStore.getState()
			const isVisibleInForeground =
				typeof document !== 'undefined' &&
				document.visibilityState === 'visible' &&
				(!IS_DESKTOP || document.hasFocus())
			const isViewingConversation =
				activeViewPeerId === peerKey && isVisibleInForeground

			receiveIncoming(
				payload.message,
				isIncoming && isViewingConversation,
				Boolean(payload.is_update)
			)

			// Outgoing outbox status updates (queued -> sending -> delivered/failed)
			// must not trigger OS notifications.
			if (!isIncoming || floatingNotificationsAvailable()) {
				return
			}

			const isAttachment =
				payload.message.kind === 'image' || payload.message.kind === 'file'
			if (isAttachment && payload.message.status !== 'delivered') {
				return
			}

			const devices = usePairingDataStore.getState().devices
			const matchedPeer = devices.find(
				(d) => d.endpoint_id.toLowerCase() === peerKey
			)
			const senderName =
				matchedPeer?.display_name ||
				payload.sender_name?.trim() ||
				t('common:sender.pairedDevices.unknownPeer')

			const bodyPreview = formatChatMessagePreview(payload.message, {
				imageLabel: t('common:chat.attachmentImageTag'),
				fileLabel: t('common:chat.attachmentFileTag'),
				multiName: (name, count) =>
					t('common:chat.attachmentMultiName', { name, count }),
			})

			// Never overwrites clipboard; OS notification itself checks foreground focus.
			void sendSystemNotification({
				title: t('common:chat.notificationTitle', { sender: senderName }),
				body: buildPreview(bodyPreview),
			})
		}).then((stop) => {
			if (disposed) stop()
			else unlisten = stop
		})

		return () => {
			disposed = true
			unlisten?.()
		}
	}, [t])

	return null
}
