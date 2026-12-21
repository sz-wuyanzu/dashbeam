import { useCallback, useEffect, useRef, useState } from 'react'
import { toastManager } from '@/components/ui/toast'
import { useTranslation } from '@/i18n'
import {
	kvmGetState,
	kvmRespondAuth,
	onKvmAuthRequest,
	onKvmStateChanged,
} from '@/lib/kvm-api'
import type { KvmPendingAuthRequest } from '@/lib/kvm-types'
import { KvmAuthDialog } from './KvmAuthDialog'

export function KvmGlobalAuthHost() {
	const { t } = useTranslation()
	const [pendingAuth, setPendingAuth] = useState<KvmPendingAuthRequest | null>(
		null
	)
	const submittingRef = useRef(false)

	useEffect(() => {
		let disposed = false
		const unlisteners: Array<() => void> = []

		const setup = async () => {
			const [unlistenAuth, unlistenState] = await Promise.all([
				onKvmAuthRequest((request) => {
					if (!disposed) setPendingAuth(request)
				}),
				onKvmStateChanged((snapshot) => {
					if (!disposed) setPendingAuth(snapshot.pendingAuth)
				}),
			])

			if (disposed) {
				unlistenAuth()
				unlistenState()
				return
			}

			unlisteners.push(unlistenAuth, unlistenState)

			const initial = await kvmGetState()
			if (!disposed) {
				setPendingAuth(initial.pendingAuth)
			}
		}

		void setup().catch((err) => {
			console.warn('Failed to initialize KVM global auth host:', err)
		})

		return () => {
			disposed = true
			for (const unlisten of unlisteners) {
				unlisten()
			}
		}
	}, [])

	const handleAllow = useCallback(
		async (request: KvmPendingAuthRequest, remember: boolean) => {
			if (submittingRef.current) return
			submittingRef.current = true
			try {
				const snapshot = await kvmRespondAuth(request.id, true, remember)
				setPendingAuth(snapshot.pendingAuth)
				toastManager.add({
					type: 'success',
					title: t('settings.kvm.toasts.authAllowed', {
						device: request.name,
					}),
					description: remember
						? t('settings.kvm.toasts.authRemembered')
						: t('settings.kvm.toasts.authOnce'),
				})
			} catch (err) {
				toastManager.add({
					type: 'error',
					title: t('settings.kvm.errors.actionFailed', {
						message: err instanceof Error ? err.message : String(err),
					}),
				})
			} finally {
				submittingRef.current = false
			}
		},
		[t]
	)

	const handleDeny = useCallback(async () => {
		if (!pendingAuth || submittingRef.current) return
		const request = pendingAuth
		submittingRef.current = true
		try {
			const snapshot = await kvmRespondAuth(request.id, false, false)
			setPendingAuth(snapshot.pendingAuth)
			toastManager.add({
				type: 'info',
				title: t('settings.kvm.toasts.authDenied', {
					device: request.name,
				}),
			})
		} catch (err) {
			toastManager.add({
				type: 'error',
				title: t('settings.kvm.errors.actionFailed', {
					message: err instanceof Error ? err.message : String(err),
				}),
			})
		} finally {
			submittingRef.current = false
		}
	}, [pendingAuth, t])

	return (
		<KvmAuthDialog
			onAllow={(request, remember) => void handleAllow(request, remember)}
			onDeny={() => void handleDeny()}
			request={pendingAuth}
		/>
	)
}
