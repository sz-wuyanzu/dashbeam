import { create } from 'zustand'
import type {
	MailAccountStatus,
	MailAccountView,
	OtpFilterRules,
} from '@/lib/mail-watcher-api'
import { type OtpItem, pruneExpiredOtps, upsertOtpItem } from '@/lib/otp'

/**
 * Pure in-memory store for extracted OTP codes and live mailbox status.
 * Intentionally never persisted to disk so plaintext codes vanish on restart
 * and automatically expire after 10 minutes.
 */
interface OtpStoreState {
	items: OtpItem[]
	overlayItem: OtpItem | null
	accounts: MailAccountView[]
	statuses: MailAccountStatus[]
	rules: OtpFilterRules
	hasHydrated: boolean
	pushOtp: (item: OtpItem) => void
	removeOtp: (id: string) => void
	clearOtps: () => void
	dismissOverlay: () => void
	pruneExpired: (nowMs?: number) => void
	setAccounts: (accounts: MailAccountView[]) => void
	setStatuses: (statuses: MailAccountStatus[]) => void
	setRules: (rules: OtpFilterRules) => void
	setHasHydrated: (hydrated: boolean) => void
}

export const useOtpStore = create<OtpStoreState>()((set) => ({
	items: [],
	overlayItem: null,
	accounts: [],
	statuses: [],
	rules: {
		senderAllowlist: [],
		customRegexes: [],
		enableBuiltinFallback: true,
	},
	hasHydrated: false,
	pushOtp: (item) =>
		set((state) => {
			const now = Date.now()
			return {
				items: upsertOtpItem(state.items, item, now),
				overlayItem: item.expiresAt > now ? item : state.overlayItem,
			}
		}),
	removeOtp: (id) =>
		set((state) => ({
			items: state.items.filter((item) => item.id !== id),
			overlayItem: state.overlayItem?.id === id ? null : state.overlayItem,
		})),
	clearOtps: () => set({ items: [], overlayItem: null }),
	dismissOverlay: () => set({ overlayItem: null }),
	pruneExpired: (nowMs = Date.now()) =>
		set((state) => {
			const nextItems = pruneExpiredOtps(state.items, nowMs)
			const nextOverlay =
				state.overlayItem && state.overlayItem.expiresAt > nowMs
					? state.overlayItem
					: null
			if (
				nextItems.length === state.items.length &&
				nextOverlay === state.overlayItem
			) {
				return state
			}
			return {
				items: nextItems,
				overlayItem: nextOverlay,
			}
		}),
	setAccounts: (accounts) => set({ accounts }),
	setStatuses: (statuses) => set({ statuses }),
	setRules: (rules) => set({ rules }),
	setHasHydrated: (hasHydrated) => set({ hasHydrated }),
}))
