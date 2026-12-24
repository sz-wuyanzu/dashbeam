import {
	CheckCircle2,
	Eye,
	EyeOff,
	Loader2,
	Mail,
	Plus,
	ShieldCheck,
	Trash2,
	XCircle,
} from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { MailProxyBadge } from '@/components/otp/MailProxyBadge'
import { Button } from '@/components/ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '@/components/ui/frame'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
	Select,
	SelectItem,
	SelectPopup,
	SelectTrigger,
	SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { toastManager } from '@/components/ui/toast'
import { useTranslation } from '@/i18n'
import {
	deleteMailAccount,
	getMailRules,
	listMailAccounts,
	listMailStatuses,
	type MailAccountInput,
	type MailAccountView,
	type MailProxyInput,
	type MailProxyType,
	type OtpFilterRules,
	type SandboxTestResult,
	saveMailRules,
	setMailAccountEnabled,
	testMailAccount,
	testMailSandbox,
	upsertMailAccount,
} from '@/lib/mail-watcher-api'
import {
	applyMailProviderPreset,
	detectMailProviderPreset,
	MAIL_PROVIDER_PRESETS,
	OTP_AUTO_CLEAR_OPTIONS,
} from '@/lib/otp'
import { IS_MACOS } from '@/lib/platform'
import { useAppSettingStore } from '@/store/app-setting'
import { useOtpStore } from '@/store/otp-store'

const emptyProxyForm = (): MailProxyInput => ({
	proxyType: 'none',
	host: '',
	port: 7890,
	username: '',
	password: '',
	clearPassword: false,
})

const emptyAccountForm = (): MailAccountInput => ({
	label: '',
	imapHost: '',
	imapPort: 993,
	username: '',
	password: '',
	useTls: true,
	enabled: true,
	proxy: emptyProxyForm(),
})

function SecretInput({
	value,
	onChange,
	placeholder,
	revealed,
	onToggleReveal,
	showLabel,
	hideLabel,
}: {
	value: string
	onChange: (value: string) => void
	placeholder: string
	revealed: boolean
	onToggleReveal: () => void
	showLabel: string
	hideLabel: string
}) {
	return (
		<div className="relative flex items-center">
			<Input
				className="pr-8"
				type={revealed ? 'text' : 'password'}
				value={value}
				onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
					onChange(e.target.value)
				}
				placeholder={placeholder}
			/>
			<button
				type="button"
				onClick={onToggleReveal}
				aria-label={revealed ? hideLabel : showLabel}
				className="absolute right-2 text-muted-foreground hover:text-foreground transition-colors cursor-pointer"
			>
				{revealed ? (
					<EyeOff className="h-4 w-4" />
				) : (
					<Eye className="h-4 w-4" />
				)}
			</button>
		</div>
	)
}

function statusBadgeText(
	state: string | undefined,
	mode: string | null | undefined,
	t: (k: string, opts?: Record<string, unknown>) => string
): string {
	switch (state) {
		case 'listening':
		case 'polling':
			return t('common:otp.status.active', { mode: mode ?? 'IDLE' })
		case 'connecting':
			return t('common:otp.status.connecting')
		case 'error':
			return t('common:otp.status.error')
		default:
			return t('common:otp.status.stopped')
	}
}

export function OtpPage() {
	const { t } = useTranslation()
	const accounts = useOtpStore((s) => s.accounts)
	const statuses = useOtpStore((s) => s.statuses)
	const storeRules = useOtpStore((s) => s.rules)
	const setAccounts = useOtpStore((s) => s.setAccounts)
	const setStatuses = useOtpStore((s) => s.setStatuses)
	const setStoreRules = useOtpStore((s) => s.setRules)
	const otpAutoClearClipboardSeconds = useAppSettingStore(
		(s) => s.otpAutoClearClipboardSeconds
	)
	const setOtpAutoClearClipboardSeconds = useAppSettingStore(
		(s) => s.setOtpAutoClearClipboardSeconds
	)

	const [showForm, setShowForm] = useState(false)
	const [form, setForm] = useState<MailAccountInput>(emptyAccountForm)
	const [showPassword, setShowPassword] = useState(false)
	const [showProxyPassword, setShowProxyPassword] = useState(false)
	const [isSavingAccount, setIsSavingAccount] = useState(false)
	const [testingId, setTestingId] = useState<string | null>(null)
	const [testBanner, setTestBanner] = useState<{
		ok: boolean
		text: string
	} | null>(null)

	const [rulesDraft, setRulesDraft] = useState<OtpFilterRules>(storeRules)
	const isRulesDirtyRef = useRef(false)
	const [newAllowlist, setNewAllowlist] = useState('')
	const [newRegex, setNewRegex] = useState('')
	const [isSavingRules, setIsSavingRules] = useState(false)

	const [sandboxSender, setSandboxSender] = useState('noreply@github.com')
	const [sandboxBody, setSandboxBody] = useState(
		'[GitHub] Please verify your device. Verification code: 482910'
	)
	const [sandboxResult, setSandboxResult] = useState<SandboxTestResult | null>(
		null
	)

	const updateRulesDraft = useCallback(
		(updater: (prev: OtpFilterRules) => OtpFilterRules) => {
			isRulesDirtyRef.current = true
			setRulesDraft(updater)
		},
		[]
	)

	const refreshAccounts = useCallback(async () => {
		const [nextAccounts, nextStatuses] = await Promise.all([
			listMailAccounts(),
			listMailStatuses(),
		])
		setAccounts(nextAccounts)
		setStatuses(nextStatuses)
	}, [setAccounts, setStatuses])

	const refreshAll = useCallback(async () => {
		const [nextAccounts, nextStatuses, nextRules] = await Promise.all([
			listMailAccounts(),
			listMailStatuses(),
			getMailRules(),
		])
		setAccounts(nextAccounts)
		setStatuses(nextStatuses)
		setStoreRules(nextRules)
		if (!isRulesDirtyRef.current) {
			setRulesDraft(nextRules)
		}
	}, [setAccounts, setStatuses, setStoreRules])

	useEffect(() => {
		void refreshAll().catch((error) => {
			console.error('Failed to load mail watcher settings:', error)
		})
	}, [refreshAll])

	useEffect(() => {
		let cancelled = false
		const timer = window.setTimeout(() => {
			void testMailSandbox(sandboxSender, sandboxBody, rulesDraft)
				.then((res) => {
					if (!cancelled) setSandboxResult(res)
				})
				.catch(() => {
					if (!cancelled) setSandboxResult(null)
				})
		}, 180)
		return () => {
			cancelled = true
			window.clearTimeout(timer)
		}
	}, [sandboxSender, sandboxBody, rulesDraft])

	const statusMap = new Map(statuses.map((s) => [s.accountId, s]))
	const editingAccount = form.id
		? accounts.find((a) => a.id === form.id)
		: undefined
	const proxyType: MailProxyType = form.proxy?.proxyType ?? 'none'
	const activePreset = detectMailProviderPreset(form.imapHost)
	const isMac =
		IS_MACOS ||
		(typeof navigator !== 'undefined' && /mac/i.test(navigator.userAgent))
	const copyShortcutLabel = isMac ? '⌘⇧O' : 'Ctrl+Shift+O'

	const handleProxyTypeChange = (nextType: MailProxyType) => {
		setForm((p) => {
			const prev = p.proxy ?? emptyProxyForm()
			if (nextType === 'none') {
				return {
					...p,
					proxy: {
						...prev,
						proxyType: 'none',
						password: '',
						clearPassword: false,
					},
				}
			}
			const existingProxy = accounts.find(
				(a) => a.proxy.proxyType !== 'none'
			)?.proxy
			const nextHost = prev.host?.trim()
				? prev.host
				: existingProxy?.host || '127.0.0.1'
			const nextPort =
				prev.port && prev.port > 0
					? prev.port
					: (existingProxy?.port ?? (nextType === 'socks5' ? 1080 : 7890))
			return {
				...p,
				proxy: {
					...prev,
					proxyType: nextType,
					host: nextHost,
					port: nextPort,
				},
			}
		})
	}

	const handleEditAccount = (acc: MailAccountView) => {
		setForm({
			id: acc.id,
			label: acc.label,
			imapHost: acc.imapHost,
			imapPort: acc.imapPort,
			username: acc.username,
			password: '',
			useTls: acc.useTls,
			enabled: acc.enabled,
			proxy: {
				proxyType: acc.proxy.proxyType,
				host: acc.proxy.host,
				port:
					acc.proxy.port ?? (acc.proxy.proxyType === 'socks5' ? 1080 : 7890),
				username: acc.proxy.username,
				password: '',
				clearPassword: false,
			},
		})
		setShowPassword(false)
		setShowProxyPassword(false)
		setShowForm(true)
	}

	const handleSaveAccount = async () => {
		setIsSavingAccount(true)
		setTestBanner(null)
		try {
			await upsertMailAccount(form)
			await refreshAccounts()
			setForm(emptyAccountForm())
			setShowPassword(false)
			setShowProxyPassword(false)
			setShowForm(false)
			toastManager.add({
				title: t('common:otp.toast.accountSaved'),
				type: 'success',
			})
		} catch (error) {
			toastManager.add({
				title: t('common:otp.toast.accountSaveFailed'),
				description: String(error),
				type: 'error',
			})
		} finally {
			setIsSavingAccount(false)
		}
	}

	const handleTestForm = async () => {
		setTestingId('form')
		setTestBanner(null)
		try {
			const res = await testMailAccount(form)
			setTestBanner({
				ok: res.ok,
				text: `${res.message}${res.uidNext != null ? ` (UIDNEXT=${res.uidNext})` : ''}`,
			})
		} catch (error) {
			setTestBanner({ ok: false, text: String(error) })
		} finally {
			setTestingId(null)
		}
	}

	const handleTestExisting = async (acc: MailAccountView) => {
		setTestingId(acc.id)
		setTestBanner(null)
		try {
			const res = await testMailAccount({
				id: acc.id,
				label: acc.label,
				imapHost: acc.imapHost,
				imapPort: acc.imapPort,
				username: acc.username,
				useTls: acc.useTls,
				proxy: {
					proxyType: acc.proxy.proxyType,
					host: acc.proxy.host,
					port: acc.proxy.port ?? undefined,
					username: acc.proxy.username,
				},
			})
			if (res.proxyOk !== undefined && res.proxyOk !== null) {
				const nextProxyState = res.proxyOk ? 'ok' : 'error'
				const prevStatuses = useOtpStore.getState().statuses
				const exists = prevStatuses.some((s) => s.accountId === acc.id)
				const nextStatuses = exists
					? prevStatuses.map((s) =>
							s.accountId === acc.id
								? {
										...s,
										proxyState: nextProxyState as 'ok' | 'error',
										proxyError: res.proxyOk
											? null
											: (res.proxyError ?? res.message),
									}
								: s
						)
					: [
							...prevStatuses,
							{
								accountId: acc.id,
								state: 'stopped' as const,
								mode: null,
								lastError: null,
								proxyState: nextProxyState as 'ok' | 'error',
								proxyError: res.proxyOk
									? null
									: (res.proxyError ?? res.message),
								updatedAt: Date.now(),
							},
						]
				setStatuses(nextStatuses)
			}
			setTestBanner({
				ok: res.ok,
				text: `[${acc.label}] ${res.message}${res.uidNext != null ? ` (UIDNEXT=${res.uidNext})` : ''}`,
			})
		} catch (error) {
			setTestBanner({ ok: false, text: `[${acc.label}] ${String(error)}` })
		} finally {
			setTestingId(null)
		}
	}

	const handleToggleAccount = async (acc: MailAccountView) => {
		try {
			await setMailAccountEnabled(acc.id, !acc.enabled)
			await refreshAccounts()
		} catch (error) {
			toastManager.add({
				title: t('common:otp.toast.toggleFailed'),
				description: String(error),
				type: 'error',
			})
		}
	}

	const handleDeleteAccount = async (acc: MailAccountView) => {
		try {
			await deleteMailAccount(acc.id)
			await refreshAccounts()
		} catch (error) {
			toastManager.add({
				title: t('common:otp.toast.deleteFailed'),
				description: String(error),
				type: 'error',
			})
		}
	}

	const handleAddAllowlist = () => {
		const trimmed = newAllowlist.trim()
		if (!trimmed) return
		if (!rulesDraft.senderAllowlist.includes(trimmed)) {
			updateRulesDraft((prev) => ({
				...prev,
				senderAllowlist: [...prev.senderAllowlist, trimmed],
			}))
		}
		setNewAllowlist('')
	}

	const handleAddRegex = () => {
		const trimmed = newRegex.trim()
		if (!trimmed) return
		if (!rulesDraft.customRegexes.includes(trimmed)) {
			updateRulesDraft((prev) => ({
				...prev,
				customRegexes: [...prev.customRegexes, trimmed],
			}))
		}
		setNewRegex('')
	}

	const handleSaveRules = async () => {
		setIsSavingRules(true)
		try {
			const saved = await saveMailRules(rulesDraft)
			isRulesDirtyRef.current = false
			setStoreRules(saved)
			setRulesDraft(saved)
			toastManager.add({
				title: t('common:otp.toast.rulesSaved'),
				type: 'success',
			})
		} catch (error) {
			toastManager.add({
				title: t('common:otp.toast.rulesSaveFailed'),
				description: String(error),
				type: 'error',
			})
		} finally {
			setIsSavingRules(false)
		}
	}

	return (
		<div className="mx-auto w-full max-w-5xl flex-1 overflow-y-auto pb-5 pt-[calc(1.25rem+var(--safe-area-top))] pl-[calc(1rem+var(--safe-area-left))] pr-[calc(1rem+var(--safe-area-right))] sm:pl-[calc(1.5rem+var(--safe-area-left))] sm:pr-[calc(1.5rem+var(--safe-area-right))] space-y-4">
			<div className="flex flex-wrap items-center justify-between gap-3">
				<div className="space-y-0.5">
					<h1 className="font-heading text-[22px] font-semibold tracking-[-0.02em] leading-tight">
						{t('common:otp.page.title')}
					</h1>
					<p className="text-[13px] text-muted-foreground">
						{t('common:otp.page.subtitle')}
					</p>
				</div>
				<Button
					type="button"
					size="sm"
					onClick={() => {
						setForm(emptyAccountForm())
						setShowPassword(false)
						setShowProxyPassword(false)
						setShowForm((v) => !v)
					}}
				>
					<Plus className="h-4 w-4 mr-1" />
					{t('common:otp.accounts.addButton')}
				</Button>
			</div>

			{testBanner ? (
				<div
					className={`flex items-center gap-2 rounded-[14px] border px-3.5 py-2.5 text-xs ${
						testBanner.ok
							? 'border-[#34c759]/35 bg-[#34c759]/10 dark:border-[#30d158]/35 dark:bg-[#30d158]/12 text-foreground'
							: 'border-destructive/35 bg-destructive/10 text-foreground'
					}`}
				>
					{testBanner.ok ? (
						<CheckCircle2 className="h-4 w-4 text-[#34c759] dark:text-[#30d158] shrink-0" />
					) : (
						<XCircle className="h-4 w-4 text-destructive shrink-0" />
					)}
					<span className="truncate">{testBanner.text}</span>
				</div>
			) : null}

			{showForm ? (
				<Frame>
					<FrameHeader>
						<FrameTitle>
							{form.id
								? t('common:otp.accounts.editTitle')
								: t('common:otp.accounts.createTitle')}
						</FrameTitle>
						<FrameDescription>
							{t('common:otp.accounts.keychainHint')}
						</FrameDescription>
					</FrameHeader>
					<FramePanel className="space-y-3 text-xs">
						<div className="space-y-1.5">
							<div className="flex flex-wrap items-center gap-1.5">
								<span className="text-[11px] font-medium text-muted-foreground mr-1">
									{t('common:otp.presets.title')}
								</span>
								{MAIL_PROVIDER_PRESETS.map((preset) => {
									const isActive = activePreset?.id === preset.id
									return (
										<button
											key={preset.id}
											type="button"
											onClick={() =>
												setForm((p) => applyMailProviderPreset(p, preset))
											}
											className={`rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors cursor-pointer ${
												isActive
													? 'border-primary bg-primary/12 text-primary'
													: 'border-border/80 bg-muted/35 text-muted-foreground hover:bg-muted/60 hover:text-foreground'
											}`}
										>
											{t(`common:otp.presets.provider.${preset.id}`)}
										</button>
									)
								})}
							</div>
							{activePreset ? (
								<p className="text-[11px] text-muted-foreground">
									{t(`common:otp.presets.hint.${activePreset.id}`)}
								</p>
							) : null}
						</div>

						<div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
							<div className="space-y-1">
								<Label>{t('common:otp.accounts.labelField')}</Label>
								<Input
									value={form.label}
									onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
										setForm((p) => ({ ...p, label: e.target.value }))
									}
									placeholder={t('common:otp.accounts.labelPlaceholder')}
								/>
							</div>
							<div className="space-y-1">
								<Label>{t('common:otp.accounts.hostField')}</Label>
								<Input
									value={form.imapHost}
									onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
										setForm((p) => ({ ...p, imapHost: e.target.value }))
									}
									placeholder="imap.qq.com"
								/>
							</div>
							<div className="space-y-1">
								<Label>{t('common:otp.accounts.portField')}</Label>
								<Input
									type="number"
									value={String(form.imapPort ?? 993)}
									onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
										setForm((p) => ({
											...p,
											imapPort: Number.parseInt(e.target.value || '993', 10),
										}))
									}
								/>
							</div>
						</div>

						<div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
							<div className="space-y-1">
								<Label>{t('common:otp.accounts.usernameField')}</Label>
								<Input
									value={form.username}
									onChange={(e: React.ChangeEvent<HTMLInputElement>) => {
										const nextUsername = e.target.value
										setForm((p) => {
											const next = { ...p, username: nextUsername }
											if (!p.imapHost.trim()) {
												const matched = detectMailProviderPreset(nextUsername)
												if (matched) {
													return applyMailProviderPreset(next, matched)
												}
											}
											return next
										})
									}}
									placeholder="user@example.com"
								/>
							</div>
							<div className="space-y-1">
								<Label>{t('common:otp.accounts.passwordField')}</Label>
								<SecretInput
									value={form.password ?? ''}
									onChange={(val) => setForm((p) => ({ ...p, password: val }))}
									placeholder={
										form.id
											? t('common:otp.accounts.passwordKeepHint')
											: t('common:otp.accounts.passwordPlaceholder')
									}
									revealed={showPassword}
									onToggleReveal={() => setShowPassword((v) => !v)}
									showLabel={t('common:otp.accounts.showPassword')}
									hideLabel={t('common:otp.accounts.hidePassword')}
								/>
							</div>
						</div>

						<div className="rounded-lg border border-border/70 bg-muted/20 p-3 space-y-3">
							<div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
								<div className="space-y-1">
									<Label>{t('common:otp.accounts.proxyTypeField')}</Label>
									<Select
										value={proxyType}
										onValueChange={(value) => {
											if (value) {
												handleProxyTypeChange(value as MailProxyType)
											}
										}}
									>
										<SelectTrigger size="sm" className="w-full">
											<SelectValue>
												{(value: string | null) =>
													value === 'http'
														? t('common:otp.accounts.proxyTypeHttp')
														: value === 'socks5'
															? t('common:otp.accounts.proxyTypeSocks5')
															: t('common:otp.accounts.proxyTypeNone')
												}
											</SelectValue>
										</SelectTrigger>
										<SelectPopup>
											<SelectItem value="none">
												{t('common:otp.accounts.proxyTypeNone')}
											</SelectItem>
											<SelectItem value="http">
												{t('common:otp.accounts.proxyTypeHttp')}
											</SelectItem>
											<SelectItem value="socks5">
												{t('common:otp.accounts.proxyTypeSocks5')}
											</SelectItem>
										</SelectPopup>
									</Select>
								</div>

								{proxyType !== 'none' ? (
									<>
										<div className="space-y-1">
											<Label>{t('common:otp.accounts.proxyHostField')}</Label>
											<Input
												value={form.proxy?.host ?? ''}
												onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
													setForm((p) => ({
														...p,
														proxy: {
															...(p.proxy ?? emptyProxyForm()),
															host: e.target.value,
														},
													}))
												}
												placeholder="127.0.0.1"
											/>
										</div>
										<div className="space-y-1">
											<Label>{t('common:otp.accounts.proxyPortField')}</Label>
											<Input
												type="number"
												value={String(form.proxy?.port ?? 7890)}
												onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
													setForm((p) => ({
														...p,
														proxy: {
															...(p.proxy ?? emptyProxyForm()),
															port: Number.parseInt(
																e.target.value || '7890',
																10
															),
														},
													}))
												}
											/>
										</div>
									</>
								) : null}
							</div>

							{proxyType !== 'none' ? (
								<div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
									<div className="space-y-1">
										<Label>{t('common:otp.accounts.proxyUserField')}</Label>
										<Input
											value={form.proxy?.username ?? ''}
											onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
												setForm((p) => ({
													...p,
													proxy: {
														...(p.proxy ?? emptyProxyForm()),
														username: e.target.value,
													},
												}))
											}
											placeholder="username"
										/>
									</div>
									<div className="space-y-1">
										<div className="flex items-center justify-between gap-2">
											<Label>{t('common:otp.accounts.proxyPassField')}</Label>
											{editingAccount?.proxy.hasPassword &&
											!form.proxy?.password ? (
												<button
													type="button"
													onClick={() =>
														setForm((p) => ({
															...p,
															proxy: {
																...(p.proxy ?? emptyProxyForm()),
																clearPassword: !(
																	p.proxy?.clearPassword ?? false
																),
															},
														}))
													}
													className={`text-[11px] hover:underline cursor-pointer ${
														form.proxy?.clearPassword
															? 'text-destructive'
															: 'text-muted-foreground hover:text-foreground'
													}`}
												>
													{form.proxy?.clearPassword
														? t('common:otp.accounts.proxyPassWillClear')
														: t('common:otp.accounts.proxyPassClear')}
												</button>
											) : null}
										</div>
										<SecretInput
											value={form.proxy?.password ?? ''}
											onChange={(val) =>
												setForm((p) => ({
													...p,
													proxy: {
														...(p.proxy ?? emptyProxyForm()),
														password: val,
														clearPassword: false,
													},
												}))
											}
											placeholder={
												editingAccount?.proxy.hasPassword &&
												!form.proxy?.clearPassword
													? t('common:otp.accounts.proxyPassKeepHint')
													: t('common:otp.accounts.proxyPassPlaceholder')
											}
											revealed={showProxyPassword}
											onToggleReveal={() => setShowProxyPassword((v) => !v)}
											showLabel={t('common:otp.accounts.showPassword')}
											hideLabel={t('common:otp.accounts.hidePassword')}
										/>
									</div>
								</div>
							) : null}
						</div>

						<div className="flex flex-wrap items-center justify-between gap-3 pt-1">
							<div className="flex items-center gap-4">
								<div className="flex items-center gap-2">
									<Switch
										id="otp-use-tls"
										checked={form.useTls ?? true}
										onCheckedChange={(checked: boolean) =>
											setForm((p) => ({ ...p, useTls: checked }))
										}
									/>
									<Label htmlFor="otp-use-tls" className="cursor-pointer">
										{t('common:otp.accounts.useTls')}
									</Label>
								</div>
								<div className="flex items-center gap-2">
									<Switch
										id="otp-enable-immediately"
										checked={form.enabled ?? true}
										onCheckedChange={(checked: boolean) =>
											setForm((p) => ({ ...p, enabled: checked }))
										}
									/>
									<Label
										htmlFor="otp-enable-immediately"
										className="cursor-pointer"
									>
										{t('common:otp.accounts.enableImmediately')}
									</Label>
								</div>
							</div>
							<div className="flex items-center gap-2">
								<Button
									type="button"
									size="sm"
									variant="outline"
									disabled={testingId === 'form'}
									onClick={() => void handleTestForm()}
								>
									{testingId === 'form' ? (
										<Loader2 className="h-3.5 w-3.5 animate-spin mr-1" />
									) : null}
									{t('common:otp.accounts.testButton')}
								</Button>
								<Button
									type="button"
									size="sm"
									variant="ghost"
									onClick={() => {
										setShowPassword(false)
										setShowProxyPassword(false)
										setShowForm(false)
									}}
								>
									{t('common:cancel')}
								</Button>
								<Button
									type="button"
									size="sm"
									disabled={isSavingAccount}
									onClick={() => void handleSaveAccount()}
								>
									{isSavingAccount ? (
										<Loader2 className="h-3.5 w-3.5 animate-spin mr-1" />
									) : null}
									{t('common:otp.accounts.saveButton')}
								</Button>
							</div>
						</div>
					</FramePanel>
				</Frame>
			) : null}

			<Frame>
				<FrameHeader>
					<FrameTitle>{t('common:otp.accounts.listTitle')}</FrameTitle>
					<FrameDescription>
						{t('common:otp.accounts.listDesc')}
					</FrameDescription>
				</FrameHeader>
				<FramePanel className="space-y-2.5">
					{accounts.length === 0 ? (
						<div className="flex flex-col items-center justify-center rounded-[14px] border border-dashed border-border/80 bg-muted/20 py-7 text-xs text-muted-foreground gap-1.5">
							<Mail className="h-5 w-5 opacity-60" />
							<span>{t('common:otp.accounts.empty')}</span>
						</div>
					) : (
						accounts.map((acc) => {
							const st = statusMap.get(acc.id)
							return (
								<div
									key={acc.id}
									className="flex flex-wrap items-center justify-between gap-3 rounded-[14px] border border-border/70 bg-muted/25 px-3.5 py-3 text-xs transition-colors hover:bg-muted/45"
								>
									<div className="min-w-0 space-y-0.5">
										<div className="flex items-center gap-2">
											<span
												className={`h-2 w-2 rounded-full shrink-0 ${
													st?.state === 'listening' || st?.state === 'polling'
														? 'bg-[#34c759] dark:bg-[#30d158]'
														: st?.state === 'connecting'
															? 'bg-[#ff9500] dark:bg-[#ff9f0a] animate-pulse'
															: st?.state === 'error'
																? 'bg-[#ff3b30] dark:bg-[#ff453a]'
																: 'bg-muted-foreground/40'
												}`}
											/>
											<span className="font-medium truncate">{acc.label}</span>
											<span className="text-muted-foreground truncate">
												{acc.username}
											</span>
											{acc.hasPassword ? (
												<span className="inline-flex items-center gap-1 text-[#248a3d] dark:text-[#30d158]">
													<ShieldCheck className="h-3 w-3" />
													{t('common:otp.accounts.keychainSaved')}
												</span>
											) : null}
											<MailProxyBadge proxy={acc.proxy} status={st} />
										</div>
										<div className="text-muted-foreground">
											{acc.imapHost}:{acc.imapPort} ·{' '}
											{statusBadgeText(st?.state, st?.mode, t)}
											{st?.lastError ? ` — ${st.lastError}` : ''}
										</div>
									</div>

									<div className="flex items-center gap-1.5 shrink-0">
										<Button
											type="button"
											size="sm"
											variant="outline"
											disabled={testingId === acc.id}
											onClick={() => void handleTestExisting(acc)}
										>
											{testingId === acc.id ? (
												<Loader2 className="h-3.5 w-3.5 animate-spin mr-1" />
											) : null}
											{t('common:otp.accounts.testButton')}
										</Button>
										<Button
											type="button"
											size="sm"
											variant="outline"
											onClick={() => handleEditAccount(acc)}
										>
											{t('common:otp.accounts.editButton')}
										</Button>
										<Button
											type="button"
											size="sm"
											variant="outline"
											onClick={() => void handleToggleAccount(acc)}
										>
											{acc.enabled
												? t('common:otp.accounts.disableButton')
												: t('common:otp.accounts.enableButton')}
										</Button>
										<Button
											type="button"
											size="sm"
											variant="ghost"
											onClick={() => void handleDeleteAccount(acc)}
											aria-label={t('common:otp.accounts.deleteButton')}
										>
											<Trash2 className="h-3.5 w-3.5" />
										</Button>
									</div>
								</div>
							)
						})
					)}
				</FramePanel>
			</Frame>

			<Frame>
				<FrameHeader>
					<FrameTitle>{t('common:otp.clipboard.title')}</FrameTitle>
					<FrameDescription>{t('common:otp.clipboard.desc')}</FrameDescription>
				</FrameHeader>
				<FramePanel className="space-y-3 text-xs">
					<div className="flex flex-wrap items-center justify-between gap-3 rounded-[12px] border border-border/70 bg-muted/25 px-3.5 py-2.5">
						<div className="space-y-0.5 min-w-0">
							<div className="font-medium text-foreground">
								{t('common:otp.clipboard.autoClearLabel')}
							</div>
							<div className="text-[11px] text-muted-foreground">
								{t('common:otp.clipboard.autoClearHint')}
							</div>
						</div>
						<Select
							value={String(otpAutoClearClipboardSeconds)}
							onValueChange={(value) => {
								if (value != null) {
									setOtpAutoClearClipboardSeconds(Number.parseInt(value, 10))
								}
							}}
						>
							<SelectTrigger size="sm" className="w-36 shrink-0">
								<SelectValue>
									{(value: string | null) => {
										const seconds = Number.parseInt(value ?? '0', 10)
										return seconds === 0
											? t('common:otp.clipboard.optionDisabled')
											: t('common:otp.clipboard.optionSeconds', { seconds })
									}}
								</SelectValue>
							</SelectTrigger>
							<SelectPopup>
								{OTP_AUTO_CLEAR_OPTIONS.map((seconds) => (
									<SelectItem key={seconds} value={String(seconds)}>
										{seconds === 0
											? t('common:otp.clipboard.optionDisabled')
											: t('common:otp.clipboard.optionSeconds', { seconds })}
									</SelectItem>
								))}
							</SelectPopup>
						</Select>
					</div>

					<div className="flex flex-wrap items-center justify-between gap-3 rounded-[12px] border border-border/70 bg-muted/25 px-3.5 py-2.5">
						<div className="space-y-0.5 min-w-0">
							<div className="font-medium text-foreground">
								{t('common:otp.clipboard.shortcutLabel')}
							</div>
							<div className="text-[11px] text-muted-foreground">
								{t('common:otp.clipboard.shortcutHint')}
							</div>
						</div>
						<kbd className="inline-flex shrink-0 items-center rounded-md border border-border bg-background px-2 py-1 font-mono text-[11px] font-medium text-foreground shadow-xs">
							{copyShortcutLabel}
						</kbd>
					</div>
				</FramePanel>
			</Frame>

			<Frame>
				<FrameHeader className="flex-row items-center justify-between gap-2">
					<div>
						<FrameTitle>{t('common:otp.rules.title')}</FrameTitle>
						<FrameDescription>{t('common:otp.rules.desc')}</FrameDescription>
					</div>
					<Button
						type="button"
						size="sm"
						disabled={isSavingRules}
						onClick={() => void handleSaveRules()}
					>
						{isSavingRules ? (
							<Loader2 className="h-3.5 w-3.5 animate-spin mr-1" />
						) : null}
						{t('common:otp.rules.saveButton')}
					</Button>
				</FrameHeader>
				<FramePanel className="space-y-4 text-xs">
					<div className="flex items-center justify-between rounded-[12px] border border-border/70 bg-muted/25 px-3.5 py-2.5">
						<span>{t('common:otp.rules.builtinFallback')}</span>
						<Switch
							checked={rulesDraft.enableBuiltinFallback}
							onCheckedChange={(checked: boolean) =>
								updateRulesDraft((p) => ({
									...p,
									enableBuiltinFallback: checked,
								}))
							}
						/>
					</div>

					<div className="grid grid-cols-1 md:grid-cols-2 gap-4">
						<div className="space-y-2">
							<Label>{t('common:otp.rules.allowlistLabel')}</Label>
							<div className="flex flex-wrap gap-1.5 min-h-6">
								{rulesDraft.senderAllowlist.map((item) => (
									<span
										key={item}
										className="inline-flex items-center gap-1 rounded-full border border-border/75 bg-muted/45 px-2.5 py-0.5"
									>
										{item}
										<button
											type="button"
											onClick={() =>
												updateRulesDraft((p) => ({
													...p,
													senderAllowlist: p.senderAllowlist.filter(
														(x) => x !== item
													),
												}))
											}
											className="text-muted-foreground hover:text-foreground cursor-pointer"
										>
											×
										</button>
									</span>
								))}
							</div>
							<div className="flex gap-2">
								<Input
									value={newAllowlist}
									onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
										setNewAllowlist(e.target.value)
									}
									placeholder="noreply@github.com"
								/>
								<Button
									type="button"
									size="sm"
									variant="outline"
									onClick={handleAddAllowlist}
								>
									{t('common:otp.rules.addItem')}
								</Button>
							</div>
						</div>

						<div className="space-y-2">
							<Label>{t('common:otp.rules.regexLabel')}</Label>
							<div className="flex flex-wrap gap-1.5 min-h-6">
								{rulesDraft.customRegexes.map((pattern) => (
									<span
										key={pattern}
										className="inline-flex items-center gap-1 rounded-md border border-border bg-muted/50 px-2 py-0.5 font-mono"
									>
										{pattern}
										<button
											type="button"
											onClick={() =>
												updateRulesDraft((p) => ({
													...p,
													customRegexes: p.customRegexes.filter(
														(x) => x !== pattern
													),
												}))
											}
											className="text-muted-foreground hover:text-foreground cursor-pointer"
										>
											×
										</button>
									</span>
								))}
							</div>
							<div className="flex gap-2">
								<Input
									value={newRegex}
									onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
										setNewRegex(e.target.value)
									}
									placeholder="验证码[：:]\s*(\d{4,8})"
									className="font-mono"
								/>
								<Button
									type="button"
									size="sm"
									variant="outline"
									onClick={handleAddRegex}
								>
									{t('common:otp.rules.addItem')}
								</Button>
							</div>
						</div>
					</div>

					<div className="border-t border-border pt-3 space-y-2">
						<div className="flex items-center justify-between gap-2">
							<span className="font-medium">
								{t('common:otp.sandbox.title')}
							</span>
							<span
								className={`rounded-md border border-border px-2 py-0.5 font-mono ${
									sandboxResult?.matched
										? 'text-emerald-600 dark:text-emerald-400'
										: 'text-muted-foreground'
								}`}
							>
								{sandboxResult?.matched
									? `${sandboxResult.matchedBy}: ${sandboxResult.code}`
									: t('common:otp.sandbox.noMatch')}
							</span>
						</div>
						<div className="grid grid-cols-1 md:grid-cols-3 gap-2">
							<Input
								value={sandboxSender}
								onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
									setSandboxSender(e.target.value)
								}
								placeholder={t('common:otp.sandbox.senderPlaceholder')}
							/>
							<Input
								className="md:col-span-2"
								value={sandboxBody}
								onChange={(e: React.ChangeEvent<HTMLInputElement>) =>
									setSandboxBody(e.target.value)
								}
								placeholder={t('common:otp.sandbox.bodyPlaceholder')}
							/>
						</div>
					</div>
				</FramePanel>
			</Frame>
		</div>
	)
}
