import assert from 'node:assert/strict'
import test from 'node:test'
import {
	COMPLETION_CAPSULE_MS,
	emptySnapshot,
	floatingConfigWriter,
	type FloatConfig,
	maskOtpCode,
	NOTIFICATION_CAPSULE_MS,
	selectCapsule,
	TRANSFER_INTRO_MS,
	type Snapshot,
} from './floating-ball.js'

const now = 40000
const transfer: NonNullable<Snapshot['transfer']> = {
	direction: 'receive',
	name: 'example',
	done: false,
	percent: 37,
	speed: 4000,
	eta: 12,
	startedAt: now,
}
const all: Snapshot = {
	...emptySnapshot,
	transfer,
	invite: { id: 'i', sender: 'Peer', count: 1, size: 2 },
	otp: { id: 'o', code: '482910', service: 'Mail', expiresAt: now + 400 },
	otpActive: true,
	chat: { peer: 'p', sender: 'Peer', preview: 'Hello', count: 2 },
	feedback: { text: 'Copied', until: now + 3000 },
}
test('a pending invite takes precedence without interrupting transfer progress', () => {
	assert.equal(selectCapsule(all, false, false, now), 'invite')
	assert.equal(all.transfer?.percent, 37)
	const withoutInvite = { ...all, invite: null }
	assert.equal(selectCapsule(withoutInvite, false, false, now), 'otp')
	assert.equal(selectCapsule(withoutInvite, false, false, now + 400), 'chat')
	assert.equal(
		selectCapsule({ ...withoutInvite, otpActive: false }, false, false, now),
		'chat'
	)
})
test('foreground suppresses notifications but keeps explicit action feedback and hover details', () => {
	assert.equal(selectCapsule(all, true, false, now), 'feedback')
	assert.equal(selectCapsule(all, true, false, now + 4000), null)
	assert.equal(selectCapsule(all, true, true, now + 4000), 'transfer')
})
test('transfer introduction expires after two seconds; hovering restores details', () => {
	const s = { ...emptySnapshot, transfer }
	assert.equal(
		selectCapsule(s, false, false, now + TRANSFER_INTRO_MS - 1),
		'transfer'
	)
	assert.equal(selectCapsule(s, false, false, now + TRANSFER_INTRO_MS), null)
	assert.equal(selectCapsule(s, false, true, now + 60000), 'transfer')
})
test('completion allows one-click reveal even after its capsule closes', () => {
	const s = { ...emptySnapshot, transfer: { ...transfer, done: true } }
	assert.equal(selectCapsule(s, false, false, now), 'done')
	assert.equal(
		selectCapsule(s, false, false, now + COMPLETION_CAPSULE_MS),
		null
	)
	assert.equal(
		selectCapsule(s, false, true, now + COMPLETION_CAPSULE_MS),
		'done'
	)
})
test('OTP masking discloses no characters', () => {
	assert.equal(maskOtpCode('482910'), '••• •••')
	assert.equal(maskOtpCode('X7 20'), '••• •')
	assert.equal(maskOtpCode(''), '')
})

test('rejected action is visible, then the unmodified invite returns', () => {
	const s = {
		...all,
		feedback: { text: 'Receiver busy', until: now + 100, actionError: true },
	}
	assert.equal(selectCapsule(s, false, false, now), 'feedback')
	assert.equal(selectCapsule(s, false, false, now + 100), 'invite')
})

const kvmControlling: NonNullable<Snapshot['kvm']> = {
	role: 'controlling',
	peerName: 'Studio Win Desktop',
	latencyMs: 1.8,
	transport: 'direct',
}
const kvmControlled: NonNullable<Snapshot['kvm']> = {
	...kvmControlling,
	role: 'controlled',
	peerName: 'MacBook Pro 14"',
}

test('an active KVM session stays in floating-ball form and expands to capsule only on hover', () => {
	for (const kvm of [kvmControlling, kvmControlled]) {
		const s = { ...emptySnapshot, kvm }
		assert.equal(selectCapsule(s, false, false, now), null)
		assert.equal(selectCapsule(s, true, false, now), null)
		assert.equal(selectCapsule(s, false, true, now), 'kvm')
		assert.equal(selectCapsule(s, true, true, now + 60000), 'kvm')
	}
	assert.equal(selectCapsule(emptySnapshot, false, false, now), null)
	assert.equal(selectCapsule(emptySnapshot, false, true, now), null)
})

test('KVM hover capsule yields to errors, invites, and an active transfer but outlasts finished ones', () => {
	const s = { ...emptySnapshot, kvm: kvmControlling }
	const withError = {
		...s,
		feedback: { text: 'Busy', until: now + 100, actionError: true },
	}
	assert.equal(selectCapsule(withError, false, false, now), 'feedback')
	assert.equal(selectCapsule(withError, false, false, now + 100), null)
	assert.equal(selectCapsule(withError, false, true, now + 100), 'kvm')
	assert.equal(
		selectCapsule(
			{ ...s, invite: { id: 'i', sender: 'Peer', count: 1, size: 2 } },
			false,
			false,
			now
		),
		'invite'
	)
	const withTransfer = { ...s, transfer }
	assert.equal(selectCapsule(withTransfer, false, false, now), 'transfer')
	assert.equal(
		selectCapsule(withTransfer, false, false, now + TRANSFER_INTRO_MS),
		null
	)
	assert.equal(
		selectCapsule(withTransfer, false, true, now + 60000),
		'transfer'
	)
	const done = { ...s, transfer: { ...transfer, done: true } }
	assert.equal(
		selectCapsule(done, false, false, now + COMPLETION_CAPSULE_MS),
		null
	)
	assert.equal(
		selectCapsule(done, false, true, now + COMPLETION_CAPSULE_MS),
		'kvm'
	)
})

test('rapid style/privacy changes merge against acknowledged native state, including after an IPC failure', async () => {
	let native: FloatConfig = { enabled: true, mode: 'orb', privacy: false }
	const writes: FloatConfig[] = []
	const change = floatingConfigWriter(
		() => native,
		async (c) => {
			await Promise.resolve()
			if (!c.enabled) throw new Error('IPC failed')
			writes.push(c)
			native = c
		}
	)
	const style = change({ mode: 'strip' })
	const failed = change({ enabled: false })
	const privacy = change({ privacy: true })
	await Promise.all([style, assert.rejects(failed), privacy])
	assert.deepEqual(writes, [
		{ enabled: true, mode: 'strip', privacy: false },
		{ enabled: true, mode: 'strip', privacy: true },
	])
})

test('invite, OTP, and chat capsules auto-collapse after 5 seconds and re-peek on hover', () => {
	assert.equal(NOTIFICATION_CAPSULE_MS, 5000)
	assert.equal(COMPLETION_CAPSULE_MS, 5000)

	const chatSnap: Snapshot = {
		...emptySnapshot,
		chat: {
			peer: 'p',
			sender: 'Alice',
			preview: 'Hello',
			count: 1,
			notifiedAt: now,
		},
	}
	assert.equal(
		selectCapsule(chatSnap, false, false, now + NOTIFICATION_CAPSULE_MS - 1),
		'chat'
	)
	assert.equal(
		selectCapsule(chatSnap, false, false, now + NOTIFICATION_CAPSULE_MS),
		null
	)
	assert.equal(
		selectCapsule(chatSnap, false, true, now + NOTIFICATION_CAPSULE_MS),
		'chat'
	)

	const inviteSnap: Snapshot = {
		...emptySnapshot,
		invite: { id: 'i', sender: 'Peer', count: 1, size: 2, notifiedAt: now },
	}
	assert.equal(
		selectCapsule(inviteSnap, false, false, now + NOTIFICATION_CAPSULE_MS - 1),
		'invite'
	)
	assert.equal(
		selectCapsule(inviteSnap, false, false, now + NOTIFICATION_CAPSULE_MS),
		null
	)
	assert.equal(
		selectCapsule(inviteSnap, false, true, now + NOTIFICATION_CAPSULE_MS),
		'invite'
	)

	const otpSnap: Snapshot = {
		...emptySnapshot,
		otp: {
			id: 'o',
			code: '482910',
			service: 'Mail',
			expiresAt: now + 60_000,
			notifiedAt: now,
		},
		otpActive: true,
	}
	assert.equal(
		selectCapsule(otpSnap, false, false, now + NOTIFICATION_CAPSULE_MS - 1),
		'otp'
	)
	assert.equal(
		selectCapsule(otpSnap, false, false, now + NOTIFICATION_CAPSULE_MS),
		null
	)
	assert.equal(
		selectCapsule(otpSnap, false, true, now + NOTIFICATION_CAPSULE_MS),
		'otp'
	)

	// Expired chat does not block hovering KVM disconnect control.
	const chatWithKvm: Snapshot = { ...chatSnap, kvm: kvmControlling }
	assert.equal(
		selectCapsule(chatWithKvm, false, true, now + NOTIFICATION_CAPSULE_MS),
		'kvm'
	)
})
