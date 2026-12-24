import { RotateCcw } from 'lucide-react'
import { type ReactNode, useCallback, useEffect, useState } from 'react'
import { Button } from '@/components/ui/button'
import { Kbd, KbdGroup } from '@/components/ui/kbd'
import { useTranslation } from '@/i18n'
import {
	formatHotkeyChordFromEvent,
	type HotkeyErrorCode,
	normalizeHotkeyKeyName,
	splitHotkeyTokens,
	validateHotkeyChord,
} from '@/lib/kvm-hotkeys'
import { cn } from '@/lib/utils'

interface KvmHotkeyEditorProps {
	label: string
	description: string
	value: string
	defaultValue: string
	otherHotkey: string
	tone?: 'default' | 'danger'
	icon?: ReactNode
	onSave: (canonicalChord: string) => void
	onRecordingChange?: (recording: boolean) => void
}

interface InlineError {
	code: HotkeyErrorCode
	token?: string
}

const STANDALONE_MODIFIER_KEYS = new Set([
	'Control',
	'Shift',
	'Alt',
	'Meta',
	'OS',
])

export function KvmHotkeyEditor({
	label,
	description,
	value,
	defaultValue,
	otherHotkey,
	tone = 'default',
	icon,
	onSave,
	onRecordingChange,
}: KvmHotkeyEditorProps) {
	const { t } = useTranslation()
	const [isRecording, setIsRecording] = useState(false)
	const [error, setError] = useState<InlineError | null>(null)

	const setRecordingState = useCallback(
		(next: boolean) => {
			setIsRecording(next)
			onRecordingChange?.(next)
		},
		[onRecordingChange]
	)

	useEffect(() => {
		if (!isRecording) return

		const onKeyDown = (event: KeyboardEvent) => {
			event.preventDefault()
			event.stopPropagation()

			const hasModifier =
				event.ctrlKey || event.altKey || event.shiftKey || event.metaKey

			// Plain Escape cancels recording cleanly. Modified Escape (e.g.
			// Ctrl+Alt+Shift+Esc for Panic) falls through to capture normally.
			if (event.key === 'Escape' && !hasModifier) {
				setError(null)
				setRecordingState(false)
				return
			}

			// Ignore lone modifier keydowns while the user holds modifiers.
			if (STANDALONE_MODIFIER_KEYS.has(event.key)) {
				return
			}

			const triggerKey = normalizeHotkeyKeyName(event)
			if (!triggerKey) {
				const token = event.key?.trim() || event.code?.trim() || '?'
				setError({ code: 'unsupported_key', token })
				return
			}

			const candidate = formatHotkeyChordFromEvent(event)
			if (!candidate) {
				setError({ code: 'missing_key' })
				return
			}

			const result = validateHotkeyChord(candidate, otherHotkey)
			if (!result.valid) {
				setError({ code: result.error, token: result.token })
				return
			}

			setError(null)
			setRecordingState(false)
			onSave(result.canonical)
		}

		window.addEventListener('keydown', onKeyDown, true)
		return () => {
			window.removeEventListener('keydown', onKeyDown, true)
		}
	}, [isRecording, onSave, otherHotkey, setRecordingState])

	useEffect(() => {
		return () => {
			onRecordingChange?.(false)
		}
	}, [onRecordingChange])

	const handleToggleRecord = () => {
		setError(null)
		setRecordingState(!isRecording)
	}

	const handleReset = () => {
		const result = validateHotkeyChord(defaultValue, otherHotkey)
		if (!result.valid) {
			setError({ code: result.error, token: result.token })
			return
		}
		setError(null)
		setRecordingState(false)
		onSave(result.canonical)
	}

	const renderErrorMessage = (inlineError: InlineError) => {
		switch (inlineError.code) {
			case 'empty':
				return t('settings.kvm.hotkeyEditor.errorEmpty')
			case 'missing_modifier':
				return t('settings.kvm.hotkeyEditor.errorMissingModifier')
			case 'missing_key':
				return t('settings.kvm.hotkeyEditor.errorMissingKey')
			case 'unsupported_key':
				return t('settings.kvm.hotkeyEditor.errorUnsupportedKey', {
					token: inlineError.token ?? '?',
				})
			case 'conflict':
				return t('settings.kvm.hotkeyEditor.errorConflict')
		}
	}

	const tokens = splitHotkeyTokens(value)
	const isDefault =
		validateHotkeyChord(value).valid &&
		validateHotkeyChord(defaultValue).valid &&
		splitHotkeyTokens(value).join('+') ===
			splitHotkeyTokens(defaultValue).join('+')

	return (
		<div
			className={cn(
				'flex flex-col gap-2.5 rounded-xl border px-3.5 py-2.5 backdrop-blur-md transition-colors',
				tone === 'danger'
					? 'border-rose-500/25 bg-rose-500/5'
					: 'border-border/80 bg-background/70',
				isRecording &&
					(tone === 'danger'
						? 'ring-2 ring-rose-500/35'
						: 'ring-2 ring-primary/35')
			)}
		>
			<div className="flex flex-wrap items-center justify-between gap-2.5">
				<div className="min-w-0 flex-1">
					<div className="flex items-center gap-1.5 font-medium text-sm">
						{icon}
						<span className="truncate">{label}</span>
					</div>
					<div className="text-muted-foreground text-xs">{description}</div>
				</div>

				<div className="flex shrink-0 items-center gap-1.5">
					{isRecording ? (
						<span className="rounded-md border border-dashed bg-muted/40 px-2 py-1 text-[11px] text-muted-foreground">
							{t('settings.kvm.hotkeyEditor.recordingHint')}
						</span>
					) : (
						<KbdGroup>
							{tokens.map((token) => (
								<Kbd key={token}>{token}</Kbd>
							))}
						</KbdGroup>
					)}

					<Button
						onClick={handleToggleRecord}
						size="xs"
						variant={isRecording ? 'secondary' : 'outline'}
					>
						{isRecording
							? t('settings.kvm.hotkeyEditor.cancel')
							: t('settings.kvm.hotkeyEditor.record')}
					</Button>

					{!isDefault && (
						<Button
							aria-label={t('settings.kvm.hotkeyEditor.reset')}
							onClick={handleReset}
							size="xs"
							title={t('settings.kvm.hotkeyEditor.reset')}
							variant="ghost"
						>
							<RotateCcw className="size-3.5" />
						</Button>
					)}
				</div>
			</div>

			{error && (
				<div className="text-destructive text-xs">
					{renderErrorMessage(error)}
				</div>
			)}
		</div>
	)
}
