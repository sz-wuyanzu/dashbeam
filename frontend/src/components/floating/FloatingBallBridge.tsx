import { emitTo, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { useTranslation } from '@/i18n'
import { formatChatMessagePreview, isChatConversationMuted } from '@/lib/chat'
import {
	emptySnapshot,
	type FloatingAction,
	type Snapshot,
} from '@/lib/floating-ball'
import { setFloatingNotificationReady } from '@/lib/floating-notification'
import {
	kvmGetState,
	kvmReleaseControl,
	kvmSendTextInput,
	kvmSwitchToRemote,
	onKvmSessionChanged,
	onKvmStateChanged,
} from '@/lib/kvm-api'
import type { KvmActiveSessionStatus } from '@/lib/kvm-types'
import { copyOtpWithAutoClear } from '@/lib/otp-clipboard'
import {
	comparePairedDevicesForList,
	isPairedDeviceActive,
	respondPairedInvite,
} from '@/lib/pairing-api'
import { SHOW_KVM_SETTINGS } from '@/lib/platform'
import { invoke } from '@/lib/platform-api'
import { randomUUID } from '@/lib/utils'
import { useAppSettingStore } from '@/store/app-setting'
import { useChatStore } from '@/store/chat-store'
import { useOtpStore } from '@/store/otp-store'
import { usePairedInviteStore } from '@/store/paired-invite-store'
import { useReceiverActionsStore } from '@/store/receiver-actions-store'
import { useReceiverContext } from '../receiver/ReceiverProvider'
import { useSenderContext } from '../sender/SenderProvider'
import { useFloatingDelivery } from './useFloatingDelivery'

const labels = ['float-ball', 'float-panel'] as const
type Label = (typeof labels)[number]
type MenuAction =
	| { action: 'navigate'; route: '/chat' | '/otp' }
	| { action: 'set-enabled'; enabled: boolean }
	| { action: 'set-mode'; mode: 'orb' | 'strip' }
	| { action: 'set-privacy'; privacy: boolean }
	| { action: 'send-clipboard' }
const basename = (path?: string) => path?.split(/[\\/]/).pop() || ''

/** The main webview is the sole owner of transfers, settings and invite decisions. */
export function FloatingBallBridge() {
	const { t } = useTranslation()
	const navigate = useNavigate()
	const sender = useSenderContext()
	const receiver = useReceiverContext()
	const delivery = useFloatingDelivery()
	const enabled = useAppSettingStore((s) => s.floatingBallEnabled)
	const notifications = useAppSettingStore((s) => s.enableNotifications)
	const otpNotices = useAppSettingStore((s) => s.otpShowSystemNotification)
	const mutedChatConversations = useAppSettingStore(
		(s) => s.mutedChatConversations
	)
	const invite = usePairedInviteStore((s) => s.invite)
	const otp = useOtpStore((s) => s.items[0])
	const otpOverlay = useOtpStore((s) => s.overlayItem)
	const summaries = useChatStore((s) => s.summariesByPeer)
	const messages = useChatStore((s) => s.messagesByPeer)
	const groupsById = useChatStore((s) => s.groupsById)
	const [feedback, setFeedback] = useState<Snapshot['feedback']>(null)
	const feedbackTimer = useRef<number>()
	const clients = useRef(new Set<Label>())
	const [kvmSession, setKvmSession] = useState<KvmActiveSessionStatus | null>(
		null
	)
	const [kvmSyncEnabled, setKvmSyncEnabled] = useState(true)
	// Mirror the Cross-Screen KVM session so the ball/panel can show it and offer a one-click release.
	useEffect(() => {
		if (!SHOW_KVM_SETTINGS) return
		let disposed = false
		const stops: UnlistenFn[] = []
		const keep = (stop: UnlistenFn) => {
			if (disposed) stop()
			else stops.push(stop)
		}
		void kvmGetState()
			.then((s) => {
				if (disposed) return
				setKvmSession(s.session)
				setKvmSyncEnabled(s.preferences.syncFloatingBall)
			})
			.catch(() => {})
		void onKvmStateChanged((s) => {
			setKvmSession(s.session)
			setKvmSyncEnabled(s.preferences.syncFloatingBall)
		})
			.then(keep)
			.catch(() => {})
		void onKvmSessionChanged(setKvmSession)
			.then(keep)
			.catch(() => {})
		return () => {
			disposed = true
			for (const stop of stops) stop()
		}
	}, [])
	const kvm = useMemo<Snapshot['kvm']>(() => {
		if (!kvmSyncEnabled || !kvmSession?.peerName) return null
		if (kvmSession.phase !== 'controlling' && kvmSession.phase !== 'controlled')
			return null
		return {
			role: kvmSession.phase,
			peerName: kvmSession.peerName,
			latencyMs: kvmSession.latencyMs,
			transport: kvmSession.transport === 'relay' ? 'relay' : 'direct',
		}
	}, [kvmSession, kvmSyncEnabled])
	const inviteId = useMemo(() => (invite ? randomUUID() : ''), [invite])
	const inviteNotifiedAt = useMemo(
		() => (inviteId ? Date.now() : 0),
		[inviteId]
	)
	const otpActive =
		!!otp && otpOverlay?.id === otp.id && notifications && otpNotices
	const otpNotifiedKey = otpActive && otp ? otp.id : ''
	const otpNotifiedAt = useMemo(
		() => (otpNotifiedKey ? Date.now() : 0),
		[otpNotifiedKey]
	)
	const chatNotifiedRef = useRef<{
		key: string
		count: number
		at: number
	}>({ key: '', count: 0, at: 0 })
	const devices = useMemo(
		() =>
			sender.pairedDevices
				.filter(isPairedDeviceActive)
				.sort(comparePairedDevicesForList)
				.map((d) => ({
					id: d.endpoint_id,
					name: d.display_name || d.endpoint_id.slice(0, 8),
					online: d.online,
					queued: (messages[d.endpoint_id.toLowerCase()] ?? []).filter(
						(m) => m.status === 'queued' && m.direction === 'send'
					).length,
				})),
		[sender.pairedDevices, messages]
	)
	const chat = useMemo<Snapshot['chat']>(() => {
		if (!notifications) return null
		const unreadDirect = Object.values(summaries).filter(
			(s) =>
				s.unreadCount > 0 &&
				!isChatConversationMuted(
					mutedChatConversations,
					'direct',
					s.peerEndpointId
				)
		)
		const unreadGroups = Object.values(groupsById).filter(
			(g) =>
				g.unreadCount > 0 &&
				!isChatConversationMuted(mutedChatConversations, 'group', g.group.id)
		)
		const totalUnreadCount =
			unreadDirect.reduce((n, s) => n + s.unreadCount, 0) +
			unreadGroups.reduce((n, g) => n + g.unreadCount, 0)
		if (totalUnreadCount <= 0) return null

		const latestDirect = [...unreadDirect].sort(
			(a, b) =>
				(b.lastMessage?.createdAt ?? 0) - (a.lastMessage?.createdAt ?? 0)
		)[0]
		const latestGroup = [...unreadGroups].sort(
			(a, b) =>
				(b.lastMessage?.createdAt ?? 0) - (a.lastMessage?.createdAt ?? 0)
		)[0]

		const previewLabels = {
			imageLabel: t('chat.attachmentImageTag'),
			fileLabel: t('chat.attachmentFileTag'),
			multiName: (name: string, count: number) =>
				t('chat.attachmentMultiName', { name, count }),
		}

		const directTs = latestDirect?.lastMessage?.createdAt ?? 0
		const groupTs = latestGroup?.lastMessage?.createdAt ?? 0

		const resolveChatNotifiedAt = (
			convKey: string,
			msgId: string,
			createdAt: number
		) => {
			const key = `${convKey}:${msgId}`
			const prev = chatNotifiedRef.current
			const now = Date.now()
			if (key !== prev.key) {
				const isFreshArrival =
					(prev.key !== '' && totalUnreadCount >= prev.count) ||
					(createdAt > 0 && now - createdAt < 15_000)
				const at = isFreshArrival ? now : createdAt
				chatNotifiedRef.current = { key, count: totalUnreadCount, at }
				return at
			}
			if (totalUnreadCount > prev.count) {
				chatNotifiedRef.current = { key, count: totalUnreadCount, at: now }
				return now
			}
			chatNotifiedRef.current = { ...prev, count: totalUnreadCount }
			return prev.at
		}

		if (latestGroup && groupTs >= directTs) {
			const last = latestGroup.lastMessage
			const senderId = last?.senderEndpointId.toLowerCase() ?? ''
			const senderName =
				devices.find((d) => d.id.toLowerCase() === senderId)?.name ||
				last?.senderName ||
				senderId.slice(0, 8)
			const rawPreview =
				last?.direction === 'receive'
					? `${senderName}: ${formatChatMessagePreview(last, previewLabels)}`
					: t('overview.chatCard.unreadBadge', {
							count: latestGroup.unreadCount,
						})
			return {
				peer: '',
				groupId: latestGroup.group.id,
				sender: latestGroup.group.name,
				count: totalUnreadCount,
				preview: rawPreview.slice(0, 120),
				notifiedAt: resolveChatNotifiedAt(
					`g:${latestGroup.group.id}`,
					last?.id ?? '',
					groupTs
				),
			}
		}

		if (!latestDirect) return null
		const peer = latestDirect.peerEndpointId
		const last = latestDirect.lastMessage
		return {
			peer,
			sender: devices.find((d) => d.id === peer)?.name || peer.slice(0, 8),
			count: totalUnreadCount,
			preview:
				last?.direction === 'receive'
					? formatChatMessagePreview(last, previewLabels).slice(0, 120)
					: t('overview.chatCard.unreadBadge', {
							count: latestDirect.unreadCount,
						}),
			notifiedAt: resolveChatNotifiedAt(`p:${peer}`, last?.id ?? '', directTs),
		}
	}, [devices, groupsById, mutedChatConversations, notifications, summaries, t])
	const direction =
		(receiver.isReceiving || receiver.isTransporting) && !receiver.isCompleted
			? 'receive'
			: sender.isSharing
				? 'send'
				: receiver.isCompleted &&
						(!sender.isCompleted ||
							(receiver.transferMetadata?.endTime ?? 0) >=
								(sender.transferMetadata?.endTime ?? 0))
					? 'receive'
					: sender.isCompleted &&
							!sender.transferMetadata?.wasStopped &&
							!sender.transferMetadata?.wasFailed
						? 'send'
						: null
	const current = direction === 'receive' ? receiver : sender
	const phase =
		direction &&
		`${direction}:${current.isCompleted ? 'done' : 'active'}:${current.ticket}`
	// Progress updates must not restart the two-second introduction.
	// biome-ignore lint/correctness/useExhaustiveDependencies: the phase transition defines the clock origin
	const startedAt = useMemo(() => Date.now(), [phase])
	const progress = current.transferProgress
	const snapshot: Snapshot = !enabled
		? emptySnapshot
		: {
				devices,
				invite: invite && {
					id: inviteId,
					sender: invite.sender_name,
					count: invite.file_count,
					size: invite.total_size,
					notifiedAt: inviteNotifiedAt,
				},
				otp: otp
					? {
							id: otp.id,
							code: otp.code,
							service: otp.service,
							expiresAt: otp.expiresAt,
							notifiedAt: otpNotifiedAt || undefined,
						}
					: null,
				otpActive,
				chat,
				feedback,
				kvm,
				transfer: direction
					? {
							direction,
							done: current.isCompleted,
							startedAt,
							percent: current.isCompleted
								? 100
								: Math.max(0, Math.min(100, progress?.percentage ?? 0)),
							speed: progress?.speedBps ?? 0,
							eta: progress?.etaSeconds ?? null,
							name:
								current.transferMetadata?.fileName ||
								basename(progress?.currentFileName) ||
								(direction === 'receive'
									? receiver.previewMetadata?.fileName
									: basename(sender.selectedPath ?? '')) ||
								t('nav.transfer'),
						}
					: null,
			}
	const live = useRef(snapshot)
	live.current = snapshot
	const announce = useCallback((text: string, actionError = false) => {
		window.clearTimeout(feedbackTimer.current)
		setFeedback({ text, actionError, until: Date.now() + 3500 })
		feedbackTimer.current = window.setTimeout(() => setFeedback(null), 3500)
	}, [])
	const handle = async (a: FloatingAction) => {
		if (!useAppSettingStore.getState().floatingBallEnabled) return
		switch (a.type) {
			case 'files':
				return announce(await delivery.deliverFiles(a.paths, a.peer))
			case 'clipboard':
				return announce(await delivery.deliverClipboard(a.peer))
			case 'invite': {
				const store = usePairedInviteStore.getState()
				if (!invite || store.invite !== invite || a.id !== inviteId) return
				const { acceptPairedInvite, isBusy } =
					useReceiverActionsStore.getState()
				if (a.accept && (isBusy || !acceptPairedInvite))
					return announce(t('floatingBall.feedback.busy'), true)
				store.setInvite(null)
				void respondPairedInvite(invite.remote_endpoint_id, a.accept).catch(
					() => {}
				)
				if (a.accept && acceptPairedInvite) {
					announce(t('floatingBall.feedback.inviteAccepted'))
					await acceptPairedInvite(invite, { background: true })
				}
				return
			}
			case 'copy-otp': {
				const store = useOtpStore.getState()
				const item = store.items.find(
					(i) => i.id === a.id && i.expiresAt > Date.now()
				)
				if (!item) return
				await copyOtpWithAutoClear(
					item.code,
					useAppSettingStore.getState().otpAutoClearClipboardSeconds
				)
				if (useOtpStore.getState().overlayItem?.id === a.id)
					store.dismissOverlay()
				return announce(t('floatingBall.feedback.otpCopied'))
			}
			case 'kvm-type-otp': {
				const store = useOtpStore.getState()
				const item = store.items.find(
					(i) => i.id === a.id && i.expiresAt > Date.now()
				)
				if (!item) return
				await kvmSendTextInput(item.code)
				if (useOtpStore.getState().overlayItem?.id === a.id)
					store.dismissOverlay()
				return announce(
					t('floatingBall.feedback.otpTyped', {
						defaultValue: 'Code typed to remote screen',
					})
				)
			}
			case 'cancel':
				if (a.direction !== direction || current.isCompleted) return
				if (a.direction === 'send') await sender.stopSharing()
				else await receiver.resetForNewTransfer()
				return announce(t('floatingBall.feedback.cancelled'))
			case 'kvm-switch':
				await kvmSwitchToRemote(a.peer)
				return announce(
					t('floatingBall.feedback.kvmSwitched', {
						defaultValue: 'Switched KVM screen',
					})
				)
			case 'kvm-release':
				await kvmReleaseControl()
				return announce(t('floatingBall.feedback.kvmReleased'))
			case 'open-location':
				if (receiver.isCompleted && !receiver.isExportPending)
					await receiver.handleOpenFolder()
				return
			case 'navigate':
				if (
					![
						'/',
						'/chat',
						'/otp',
						'/settings',
						'/transfer',
						'/kvm',
						'/hosts',
					].includes(a.route)
				)
					return
				await invoke('floating_ball_hide_panel')
				await invoke('focus_main_window')
				if (a.route === '/chat') {
					if (a.groupId) await useChatStore.getState().selectGroup(a.groupId)
					else if (a.peer) await useChatStore.getState().selectPeer(a.peer)
				}
				navigate(a.route)
		}
	}
	const dispatch = useRef(handle)
	dispatch.current = handle
	useEffect(() => {
		let disposed = false
		const stops: UnlistenFn[] = []
		const attach = async <T,>(key: string, fn: (payload: T) => void) => {
			const stop = await listen<T>(
				key,
				({ payload }) => {
					if (!disposed) fn(payload)
				},
				{ target: 'main' }
			)
			if (disposed) stop()
			else stops.push(stop)
		}
		const action = (a: FloatingAction) =>
			void dispatch.current(a).catch((err: unknown) =>
				announce(
					t('floatingBall.feedback.failed', {
						error: err instanceof Error ? err.message : String(err),
					}),
					true
				)
			)
		const setup = async () => {
			await Promise.all([
				attach<FloatingAction>('floating-ball-action', action),
				attach<Label>('floating-ball-request-sync', (label) => {
					if (!labels.includes(label)) return
					clients.current.add(label)
					void emitTo(label, 'floating-ball-sync', live.current)
						.then(() => {
							if (!disposed && label === 'float-ball')
								setFloatingNotificationReady(true)
						})
						.catch(console.warn)
				}),
				attach<MenuAction>('floating-ball-menu-action', (m) => {
					const store = useAppSettingStore.getState()
					switch (m.action) {
						case 'set-enabled':
							return store.setFloatingBallEnabled(m.enabled)
						case 'set-mode':
							return store.setFloatingBallMode(m.mode)
						case 'set-privacy':
							return store.setFloatingBallPrivacy(m.privacy)
						case 'navigate':
							return action({ type: 'navigate', route: m.route })
						case 'send-clipboard':
							return action({ type: 'clipboard' })
					}
				}),
			])
			if (!disposed)
				for (const label of labels)
					void emitTo(label, 'floating-host-ready').catch(console.warn)
		}
		void setup().catch(console.warn)
		return () => {
			disposed = true
			for (const stop of stops) stop()
			clients.current.clear()
			setFloatingNotificationReady(false)
			window.clearTimeout(feedbackTimer.current)
		}
	}, [t, announce])
	// Coalesce progress bursts without postponing updates indefinitely.
	const scheduled = useRef<number>()
	useEffect(() => {
		if (scheduled.current !== undefined) return
		scheduled.current = window.setTimeout(() => {
			scheduled.current = undefined
			for (const label of clients.current)
				void emitTo(label, 'floating-ball-sync', live.current).catch(
					console.warn
				)
		}, 70)
	})
	useEffect(
		() => () => {
			window.clearTimeout(scheduled.current)
			scheduled.current = undefined
		},
		[]
	)
	return null
}
