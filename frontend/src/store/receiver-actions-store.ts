import { create } from 'zustand'
import type { PairedInvitePayload } from '@/lib/pairing-api'

export type AcceptPairedInviteOptions = {
	/**
	 * Folder under the download directory to file this transfer into. Set only
	 * for auto-accepted transfers; manual accepts stay flat.
	 */
	subFolder?: string | null
	/** Floating-ball accept: leave the main view alone and report failures to the caller. */
	background?: boolean
}

type ReceiverActionsState = {
	acceptPairedInvite:
		| ((
				invite: PairedInvitePayload,
				options?: AcceptPairedInviteOptions
		  ) => Promise<void>)
		| null
	browseSaveFolder: (() => Promise<void>) | null
	resolveOutputPath: (() => Promise<string>) | null
	savePath: string
	/**
	 * True while a receive is running. The auto-accept drain waits on this
	 * rather than reaching into `useReceiver`'s local state.
	 */
	isBusy: boolean
	registerAcceptPairedInvite: (
		handler:
			| ((
					invite: PairedInvitePayload,
					options?: AcceptPairedInviteOptions
			  ) => Promise<void>)
			| null
	) => void
	registerBrowseSaveFolder: (handler: (() => Promise<void>) | null) => void
	registerResolveOutputPath: (handler: (() => Promise<string>) | null) => void
	setReceiverSavePath: (path: string) => void
	setReceiverBusy: (value: boolean) => void
}

export const useReceiverActionsStore = create<ReceiverActionsState>((set) => ({
	acceptPairedInvite: null,
	browseSaveFolder: null,
	resolveOutputPath: null,
	savePath: '',
	isBusy: false,
	registerAcceptPairedInvite: (handler) => set({ acceptPairedInvite: handler }),
	registerBrowseSaveFolder: (handler) => set({ browseSaveFolder: handler }),
	registerResolveOutputPath: (handler) => set({ resolveOutputPath: handler }),
	setReceiverSavePath: (path) => set({ savePath: path }),
	setReceiverBusy: (value) => set({ isBusy: value }),
}))
