import { createOtpClipboardAutoClearController } from './otp'
import { IS_DESKTOP } from './platform'
import { invoke } from './platform-api'
import { copyTextToClipboard } from './utils'

type NativeClipboardPayload =
	| { kind: 'text'; text: string }
	| { kind: 'files'; paths: string[] }
	| { kind: 'image'; path: string }
	| { kind: 'empty' }
	| { kind: 'fallback' }

async function writeOtpClipboardText(text: string): Promise<void> {
	if (IS_DESKTOP) {
		try {
			const handled = await invoke<boolean>('floating_ball_copy_text', { text })
			if (handled) return
		} catch {
			// Fall back to Web Clipboard / execCommand below.
		}
	}
	await copyTextToClipboard(text)
}

async function readOtpClipboardText(): Promise<string> {
	if (IS_DESKTOP) {
		try {
			const payload = await invoke<NativeClipboardPayload>(
				'floating_ball_read_clipboard',
				{ plainTextOnly: true }
			)
			if (payload.kind === 'text') return payload.text
			if (payload.kind === 'empty') return ''
		} catch {
			// Fall back to Web Clipboard API below.
		}
	}
	const clipboard = globalThis.navigator?.clipboard
	if (!clipboard || typeof clipboard.readText !== 'function') {
		throw new Error('Clipboard read API unavailable')
	}
	return clipboard.readText()
}

const otpClipboardAutoClear = createOtpClipboardAutoClearController({
	readText: readOtpClipboardText,
	writeText: writeOtpClipboardText,
	setTimer: (cb, ms) => globalThis.setTimeout(cb, ms),
	clearTimer: (handle) =>
		globalThis.clearTimeout(handle as ReturnType<typeof setTimeout>),
})

/**
 * Copy an OTP code to the clipboard and schedule a safe auto-clear timer.
 * If the clipboard contents change or cannot be read when the timer fires,
 * the clipboard is left untouched to avoid wiping unrelated user data.
 */
export async function copyOtpWithAutoClear(
	code: string,
	delaySeconds: number
): Promise<void> {
	await writeOtpClipboardText(code)
	otpClipboardAutoClear.schedule(code, delaySeconds)
}
