export type UnlistenFn = () => void

export type ListenFn = <T>(
	event: string,
	handler: (event: { payload: T }) => void
) => Promise<UnlistenFn>

export interface ListenerRegistry {
	register: <T>(
		eventName: string,
		handler: (event: { payload: T }) => void
	) => Promise<void>
	dispose: () => void
	isDisposed: () => boolean
}

/**
 * Cancellation-safe async event listener registry for React effects.
 * Any listener whose subscription resolves after `dispose()` is immediately
 * unlistened, and no handler executes once disposed.
 */
export function createListenerRegistry(listenFn: ListenFn): ListenerRegistry {
	let disposed = false
	const unlistenFns: UnlistenFn[] = []

	return {
		async register<T>(
			eventName: string,
			handler: (event: { payload: T }) => void
		) {
			if (disposed) return
			const unlisten = await listenFn<T>(eventName, (event) => {
				if (disposed) return
				handler(event)
			})
			if (disposed) {
				unlisten()
				return
			}
			unlistenFns.push(unlisten)
		},
		dispose() {
			if (disposed) return
			disposed = true
			for (const unlisten of unlistenFns) {
				unlisten()
			}
			unlistenFns.length = 0
		},
		isDisposed() {
			return disposed
		},
	}
}

export type TimeoutHandle = ReturnType<typeof setTimeout>

/**
 * Schedules a timeout tracked in `handles`, automatically removing its handle
 * once fired so bulk cancellation on unmount/reset leaves zero dangling timers.
 */
export function scheduleTrackedTimeout(
	handles: Set<TimeoutHandle>,
	fn: () => void,
	ms: number
): TimeoutHandle {
	const handle = setTimeout(() => {
		handles.delete(handle)
		fn()
	}, ms)
	handles.add(handle)
	return handle
}

export function clearTrackedTimeouts(handles: Set<TimeoutHandle>): void {
	for (const handle of handles) {
		clearTimeout(handle)
	}
	handles.clear()
}

export interface RafScheduler {
	requestFrame: (cb: () => void) => number
	cancelFrame: (id: number) => void
}

export interface RafThrottler {
	schedule: () => void
	cancel: () => void
	flushNow: () => void
	isScheduled: () => boolean
}

function getDefaultRafScheduler(): RafScheduler | null {
	if (typeof requestAnimationFrame === 'function') {
		return {
			requestFrame: (cb) => requestAnimationFrame(cb),
			cancelFrame: (id) => {
				if (typeof cancelAnimationFrame === 'function') {
					cancelAnimationFrame(id)
				}
			},
		}
	}
	return null
}

/**
 * Coalesces rapid updates into at most one callback per animation frame,
 * falling back to synchronous execution in non-DOM environments.
 */
export function createRafThrottler(
	onFlush: () => void,
	scheduler?: RafScheduler | null
): RafThrottler {
	let rafId: number | null = null

	const resolveScheduler = () =>
		scheduler !== undefined ? scheduler : getDefaultRafScheduler()

	const cancel = () => {
		if (rafId !== null) {
			const activeScheduler = resolveScheduler()
			activeScheduler?.cancelFrame(rafId)
			rafId = null
		}
	}

	return {
		schedule() {
			const activeScheduler = resolveScheduler()
			if (!activeScheduler) {
				onFlush()
				return
			}
			if (rafId !== null) {
				return
			}
			rafId = activeScheduler.requestFrame(() => {
				rafId = null
				onFlush()
			})
		},
		cancel,
		flushNow() {
			cancel()
			onFlush()
		},
		isScheduled() {
			return rafId !== null
		},
	}
}
