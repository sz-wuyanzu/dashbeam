import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import {
	clearTrackedTimeouts,
	createListenerRegistry,
	createRafThrottler,
	scheduleTrackedTimeout,
	type TimeoutHandle,
	type UnlistenFn,
} from './transfer-lifecycle.js'

describe('createListenerRegistry', () => {
	it('immediately unlistens subscriptions that resolve after dispose', async () => {
		const pendingResolvers: Array<() => void> = []
		let unlistenCount = 0

		const registry = createListenerRegistry(async () => {
			return await new Promise<UnlistenFn>((resolve) => {
				pendingResolvers.push(() => {
					resolve(() => {
						unlistenCount += 1
					})
				})
			})
		})

		const reg1 = registry.register('receive-started', () => {})
		const reg2 = registry.register('receive-progress', () => {})

		// Simulate unmount while both listen() calls are still resolving.
		registry.dispose()
		assert.equal(registry.isDisposed(), true)

		for (const finish of pendingResolvers) {
			finish()
		}
		await Promise.all([reg1, reg2])

		assert.equal(unlistenCount, 2)
	})

	it('skips subscribing if already disposed before register is called', async () => {
		let listenCalls = 0
		const registry = createListenerRegistry(async () => {
			listenCalls += 1
			return () => {}
		})

		registry.dispose()
		await registry.register('receive-completed', () => {})

		assert.equal(listenCalls, 0)
	})

	it('suppresses late events delivered after dispose and cleans up once', async () => {
		const handlers: Array<(event: { payload: string }) => void> = []
		let unlistenCalls = 0
		const received: string[] = []

		const registry = createListenerRegistry(async (_event, handler) => {
			handlers.push(handler as (event: { payload: string }) => void)
			return () => {
				unlistenCalls += 1
			}
		})

		await registry.register<string>('receive-progress', (event) => {
			received.push(event.payload)
		})

		assert.equal(handlers.length, 1)
		handlers[0]({ payload: '10:100:500' })
		assert.deepEqual(received, ['10:100:500'])

		registry.dispose()
		registry.dispose()
		assert.equal(unlistenCalls, 1)

		handlers[0]({ payload: '20:100:500' })
		assert.deepEqual(received, ['10:100:500'])
	})
})

describe('tracked timeouts', () => {
	it('auto-removes handles after firing', async () => {
		const handles = new Set<TimeoutHandle>()
		let fired = false

		scheduleTrackedTimeout(
			handles,
			() => {
				fired = true
			},
			10
		)
		assert.equal(handles.size, 1)

		await new Promise((resolve) => setTimeout(resolve, 35))
		assert.equal(fired, true)
		assert.equal(handles.size, 0)
	})

	it('cancels all pending timeouts on clearTrackedTimeouts', async () => {
		const handles = new Set<TimeoutHandle>()
		let firedCount = 0

		scheduleTrackedTimeout(
			handles,
			() => {
				firedCount += 1
			},
			20
		)
		scheduleTrackedTimeout(
			handles,
			() => {
				firedCount += 1
			},
			25
		)
		assert.equal(handles.size, 2)

		clearTrackedTimeouts(handles)
		assert.equal(handles.size, 0)

		await new Promise((resolve) => setTimeout(resolve, 45))
		assert.equal(firedCount, 0)
	})
})

describe('createRafThrottler', () => {
	it('coalesces multiple schedules into a single frame flush', () => {
		let nextId = 1
		const frames = new Map<number, () => void>()
		let flushes = 0

		const throttler = createRafThrottler(
			() => {
				flushes += 1
			},
			{
				requestFrame: (cb) => {
					const id = nextId++
					frames.set(id, cb)
					return id
				},
				cancelFrame: (id) => {
					frames.delete(id)
				},
			}
		)

		throttler.schedule()
		throttler.schedule()
		throttler.schedule()
		assert.equal(frames.size, 1)
		assert.equal(throttler.isScheduled(), true)
		assert.equal(flushes, 0)

		for (const cb of frames.values()) {
			cb()
		}
		frames.clear()

		assert.equal(flushes, 1)
		assert.equal(throttler.isScheduled(), false)
	})

	it('cancels pending frame on cancel and flushes synchronously on flushNow', () => {
		let nextId = 1
		const frames = new Map<number, () => void>()
		const cancelled: number[] = []
		let flushes = 0

		const throttler = createRafThrottler(
			() => {
				flushes += 1
			},
			{
				requestFrame: (cb) => {
					const id = nextId++
					frames.set(id, cb)
					return id
				},
				cancelFrame: (id) => {
					cancelled.push(id)
					frames.delete(id)
				},
			}
		)

		throttler.schedule()
		throttler.cancel()
		assert.deepEqual(cancelled, [1])
		assert.equal(frames.size, 0)
		assert.equal(flushes, 0)

		throttler.schedule()
		throttler.flushNow()
		assert.deepEqual(cancelled, [1, 2])
		assert.equal(flushes, 1)
		assert.equal(throttler.isScheduled(), false)
	})

	it('flushes immediately when requestAnimationFrame is unavailable', () => {
		let flushes = 0
		const throttler = createRafThrottler(() => {
			flushes += 1
		}, null)

		throttler.schedule()
		throttler.schedule()
		assert.equal(flushes, 2)
		assert.equal(throttler.isScheduled(), false)
	})
})
