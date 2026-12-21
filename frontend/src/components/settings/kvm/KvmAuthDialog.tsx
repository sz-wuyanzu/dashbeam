import { Globe, ShieldCheck, Wifi, WifiOff } from 'lucide-react'
import { useEffect, useId, useState } from 'react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
	Dialog,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogPanel,
	DialogPopup,
	DialogTitle,
} from '@/components/ui/dialog'
import { Kbd, KbdGroup } from '@/components/ui/kbd'
import { useTranslation } from '@/i18n'
import type { KvmPendingAuthRequest } from '@/lib/kvm-types'
import { KvmOsIcon } from './KvmOsIcon'

interface KvmAuthDialogProps {
	request: KvmPendingAuthRequest | null
	onDeny: () => void
	onAllow: (request: KvmPendingAuthRequest, remember: boolean) => void
}

export function KvmAuthDialog({
	request,
	onDeny,
	onAllow,
}: KvmAuthDialogProps) {
	const { t } = useTranslation()
	const rememberId = useId()
	const [remember, setRemember] = useState(true)

	useEffect(() => {
		if (request) {
			setRemember(true)
		}
	}, [request])

	return (
		<Dialog
			onOpenChange={(open) => {
				if (!open) onDeny()
			}}
			open={Boolean(request)}
		>
			<DialogPopup centered className="max-w-md" showCloseButton={false}>
				<DialogHeader>
					<div className="flex items-center gap-2.5">
						<div className="flex size-9 shrink-0 items-center justify-center rounded-xl border border-sky-500/20 bg-sky-500/10 text-sky-600 dark:text-sky-400">
							<ShieldCheck className="size-4.5" />
						</div>
						<div className="min-w-0">
							<DialogTitle className="text-base">
								{t('settings.kvm.authDialog.title')}
							</DialogTitle>
							<DialogDescription className="mt-0.5 text-xs">
								{t('settings.kvm.authDialog.subtitle')}
							</DialogDescription>
						</div>
					</div>
				</DialogHeader>

				{request && (
					<DialogPanel className="space-y-4">
						{/* Incoming device identity card */}
						<div className="rounded-xl border bg-muted/45 p-3.5">
							<div className="flex items-start justify-between gap-3">
								<div className="flex min-w-0 items-center gap-2.5">
									<div className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-background text-foreground shadow-xs/5">
										<KvmOsIcon className="size-4" os={request.os} />
									</div>
									<div className="min-w-0">
										<div className="truncate font-semibold text-sm">
											{request.name}
										</div>
										<div className="mt-0.5 font-mono text-[11px] text-muted-foreground">
											{request.os === 'macos'
												? 'macOS'
												: request.os === 'android'
													? 'Android'
													: 'Windows'}{' '}
											· {request.fingerprint}
										</div>
									</div>
								</div>

								<Badge
									size="sm"
									variant={
										request.transport === 'direct'
											? 'success'
											: request.transport === 'relay'
												? 'warning'
												: 'secondary'
									}
								>
									{request.transport === 'direct' ? (
										<Wifi className="size-3" />
									) : request.transport === 'relay' ? (
										<Globe className="size-3" />
									) : (
										<WifiOff className="size-3" />
									)}
									{request.transport === 'direct'
										? t('settings.kvm.transport.directWithLatency', {
												ms: Math.round(request.latencyMs * 10) / 10,
											})
										: request.transport === 'relay'
											? t('settings.kvm.transport.relayWithLatency', {
													ms: Math.round(request.latencyMs * 10) / 10,
												})
											: t('settings.kvm.transport.offline')}
								</Badge>
							</div>

							<p className="mt-3 border-t border-border/60 pt-2.5 text-muted-foreground text-xs leading-relaxed">
								{t('settings.kvm.authDialog.scopeNotice')}
							</p>
						</div>

						{/* Remember permanent trust (checked by default) */}
						<label
							className="flex cursor-pointer items-start gap-2.5 rounded-xl border bg-background px-3.5 py-3 transition-colors hover:bg-muted/35"
							htmlFor={rememberId}
						>
							<Checkbox
								checked={remember}
								className="mt-0.5"
								id={rememberId}
								onCheckedChange={(checked) => setRemember(Boolean(checked))}
							/>
							<span className="flex flex-col gap-0.5">
								<span className="font-medium text-sm leading-tight">
									{t('settings.kvm.authDialog.rememberLabel')}
								</span>
								<span className="text-muted-foreground text-xs">
									{t('settings.kvm.authDialog.rememberDescription')}
								</span>
							</span>
						</label>

						{/* Panic escape reminder */}
						<div className="flex items-center justify-between rounded-lg bg-muted/40 px-3 py-2 text-muted-foreground text-xs">
							<span>{t('settings.kvm.authDialog.escapeHint')}</span>
							<KbdGroup>
								<Kbd>Ctrl</Kbd>
								<Kbd>Alt</Kbd>
								<Kbd>Shift</Kbd>
								<Kbd>Esc</Kbd>
							</KbdGroup>
						</div>
					</DialogPanel>
				)}

				<DialogFooter>
					<Button onClick={onDeny} variant="outline">
						{t('settings.kvm.authDialog.deny')}
					</Button>
					<Button
						onClick={() => {
							if (request) {
								onAllow(request, remember)
							}
						}}
					>
						{t('settings.kvm.authDialog.allow')}
					</Button>
				</DialogFooter>
			</DialogPopup>
		</Dialog>
	)
}
