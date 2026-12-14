import { useState, type ChangeEvent } from 'react'
import { AlertTriangle, CheckCircle2, Loader2, ShieldAlert } from 'lucide-react'
import { invoke } from '@/lib/platform-api'
import { useTranslation } from '../../../i18n'
import { IS_PAIRING_CAPABLE, IS_WEB } from '../../../lib/platform'
import { getDiscoveryConfigArg } from '../../../lib/discovery'
import { getRelayConfigArg } from '../../../lib/relay'
import { reconfigureNodeRelay } from '../../../lib/pairing-api'
import {
	buildProxyConfigArg,
	isSocksProxyUrl,
	isValidProxyUrl,
	type NetworkDiagnosticsResponse,
	type ProxyMode,
} from '../../../lib/proxy'
import { useNodeCapability } from '../../../hooks/useNodeCapability'
import { useAppSettingStore } from '../../../store/app-setting'
import { Button } from '../../ui/button'
import { Frame, FrameDescription, FramePanel, FrameTitle } from '../../ui/frame'
import { Input } from '../../ui/input'
import { Label } from '../../ui/label'
import { RadioGroup, RadioGroupItem } from '../../ui/radio-group'
import { toastManager } from '../../ui/toast'

const MAX_PROXY_URL_LENGTH = 2048

function sanitizeProxyUrlInput(value: string): string {
	const sanitized: string[] = []
	for (const char of value) {
		const code = char.charCodeAt(0)
		if (code <= 0x1f || (code >= 0x7f && code <= 0x9f) || /\s/u.test(char)) {
			continue
		}
		sanitized.push(char)
		if (sanitized.length >= MAX_PROXY_URL_LENGTH) break
	}
	return sanitized.join('')
}

export function ProxySettings() {
	const { t } = useTranslation()
	const proxyMode = useAppSettingStore((s) => s.proxyMode)
	const proxyUrl = useAppSettingStore((s) => s.proxyUrl)
	const setProxyMode = useAppSettingStore((s) => s.setProxyMode)
	const setProxyUrl = useAppSettingStore((s) => s.setProxyUrl)
	const { isNodeReady } = useNodeCapability()

	const [isDiagnosing, setIsDiagnosing] = useState(false)
	const [diagnostics, setDiagnostics] =
		useState<NetworkDiagnosticsResponse | null>(null)

	if (IS_WEB) return null

	const trimmedUrl = proxyUrl.trim()
	const isSocksInput = isSocksProxyUrl(trimmedUrl)
	const isCustomValid = trimmedUrl.length > 0 && isValidProxyUrl(trimmedUrl)
	const isCustomInvalid =
		proxyMode === 'custom' && trimmedUrl.length > 0 && !isCustomValid

	const handleModeChange = (value: string) => {
		setProxyMode(value as ProxyMode)
		setDiagnostics(null)
	}

	const handleUrlChange = (e: ChangeEvent<HTMLInputElement>) => {
		setProxyUrl(sanitizeProxyUrlInput(e.target.value))
		setDiagnostics(null)
	}

	const handleDiagnose = async () => {
		if (proxyMode === 'custom' && !isCustomValid) {
			toastManager.add({
				title: t('settings.network.proxy.diagnoseFailed'),
				description: isSocksInput
					? t('settings.network.proxy.socksInputHint')
					: t('settings.network.proxy.urlInvalidHint'),
				type: 'error',
			})
			return
		}

		setIsDiagnosing(true)
		try {
			const proxyArg = buildProxyConfigArg({ proxyMode, proxyUrl })
			const relayArg = getRelayConfigArg()
			const discoveryArg = getDiscoveryConfigArg()

			if (IS_PAIRING_CAPABLE && isNodeReady) {
				await reconfigureNodeRelay(relayArg, discoveryArg, proxyArg).catch(
					(err) => {
						console.warn('Failed to apply proxy settings before diagnose:', err)
					}
				)
			}

			const result = await invoke<NetworkDiagnosticsResponse>(
				'diagnose_network',
				{
					relay: relayArg,
					discovery: discoveryArg,
					proxy: proxyArg,
				}
			)
			setDiagnostics(result)

			if (result.warnings.length === 0 && result.relayConnected) {
				toastManager.add({
					title: t('settings.network.proxy.diagnoseOkTitle'),
					description: result.effectiveProxyUrl
						? t('settings.network.proxy.diagnoseOkProxyDesc', {
								proxy: result.effectiveProxyUrl,
								latency: result.relayLatencyMs ?? 0,
							})
						: t('settings.network.proxy.diagnoseOkDirectDesc', {
								latency: result.relayLatencyMs ?? 0,
							}),
					type: 'success',
				})
			}
		} catch (error) {
			toastManager.add({
				title: t('settings.network.proxy.diagnoseFailed'),
				description: String(error),
				type: 'error',
			})
		} finally {
			setIsDiagnosing(false)
		}
	}

	return (
		<Frame>
			<FramePanel className="flex flex-col gap-6">
				<div className="space-y-2">
					<FrameTitle>{t('settings.network.proxy.title')}</FrameTitle>
					<FrameDescription>
						{t('settings.network.proxy.description')}
					</FrameDescription>
				</div>

				<RadioGroup
					value={proxyMode}
					onValueChange={handleModeChange}
					className="gap-3"
				>
					<button
						type="button"
						onClick={() => handleModeChange('system')}
						className="flex cursor-pointer items-start gap-3 rounded-lg border border-border p-3 text-left transition-colors hover:bg-muted/40"
					>
						<RadioGroupItem value="system" className="mt-0.5" />
						<div className="space-y-1">
							<div className="text-sm font-medium leading-none">
								{t('settings.network.proxy.modeSystem')}
							</div>
							<p className="text-xs text-muted-foreground">
								{t('settings.network.proxy.modeSystemDesc')}
							</p>
						</div>
					</button>

					<button
						type="button"
						onClick={() => handleModeChange('direct')}
						className="flex cursor-pointer items-start gap-3 rounded-lg border border-border p-3 text-left transition-colors hover:bg-muted/40"
					>
						<RadioGroupItem value="direct" className="mt-0.5" />
						<div className="space-y-1">
							<div className="text-sm font-medium leading-none">
								{t('settings.network.proxy.modeDirect')}
							</div>
							<p className="text-xs text-muted-foreground">
								{t('settings.network.proxy.modeDirectDesc')}
							</p>
						</div>
					</button>

					<button
						type="button"
						onClick={() => handleModeChange('custom')}
						className="flex cursor-pointer items-start gap-3 rounded-lg border border-border p-3 text-left transition-colors hover:bg-muted/40"
					>
						<RadioGroupItem value="custom" className="mt-0.5" />
						<div className="space-y-1">
							<div className="text-sm font-medium leading-none">
								{t('settings.network.proxy.modeCustom')}
							</div>
							<p className="text-xs text-muted-foreground">
								{t('settings.network.proxy.modeCustomDesc')}
							</p>
						</div>
					</button>
				</RadioGroup>

				{proxyMode === 'custom' && (
					<div className="space-y-2">
						<Label htmlFor="custom-proxy-url">
							{t('settings.network.proxy.urlLabel')}
						</Label>
						<Input
							id="custom-proxy-url"
							value={proxyUrl}
							onChange={handleUrlChange}
							placeholder="http://127.0.0.1:7890"
							aria-invalid={isCustomInvalid}
						/>
						<p className="text-xs text-muted-foreground">
							{t('settings.network.proxy.urlDescription')}
						</p>
						{isCustomInvalid && (
							<p className="text-xs text-destructive">
								{isSocksInput
									? t('settings.network.proxy.socksInputHint')
									: t('settings.network.proxy.urlInvalidHint')}
							</p>
						)}
					</div>
				)}

				<div className="flex flex-wrap items-center gap-3">
					<Button
						type="button"
						variant="outline"
						size="sm"
						disabled={isDiagnosing}
						onClick={() => void handleDiagnose()}
					>
						{isDiagnosing ? (
							<>
								<Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />
								{t('settings.network.proxy.diagnosing')}
							</>
						) : (
							t('settings.network.proxy.diagnoseButton')
						)}
					</Button>
					<span className="text-xs text-muted-foreground">
						{t('settings.network.proxy.diagnoseHint')}
					</span>
				</div>

				{diagnostics && (
					<div className="space-y-2.5 rounded-lg border border-border bg-muted/30 p-3.5 text-xs">
						<div className="flex flex-wrap items-center justify-between gap-2">
							<span className="font-medium text-foreground">
								{t('settings.network.proxy.effectivePathLabel')}
							</span>
							<span className="font-mono text-muted-foreground">
								{diagnostics.effectiveProxyUrl
									? `${diagnostics.effectiveProxyUrl} (${diagnostics.proxySource ?? 'system'})`
									: t('settings.network.proxy.effectiveDirect')}
							</span>
						</div>

						<div className="flex flex-wrap items-center justify-between gap-2">
							<span className="font-medium text-foreground">
								{t('settings.network.proxy.relayCheckLabel')}
							</span>
							<span className="inline-flex items-center gap-1.5 font-mono">
								{diagnostics.relayConnected ? (
									<>
										<CheckCircle2 className="h-3.5 w-3.5 text-emerald-500" />
										<span>
											{diagnostics.relayUrl ?? diagnostics.relayKind}
											{diagnostics.relayLatencyMs != null
												? ` (${diagnostics.relayLatencyMs} ms)`
												: ''}
										</span>
									</>
								) : (
									<>
										<AlertTriangle className="h-3.5 w-3.5 text-amber-500" />
										<span className="text-amber-600 dark:text-amber-400">
											{t('settings.network.proxy.relayUnreachableShort')}
										</span>
									</>
								)}
							</span>
						</div>

						{diagnostics.warnings.includes('socks_proxy_unsupported') && (
							<div className="flex items-start gap-2 rounded-md border border-amber-500/30 bg-amber-500/10 p-2.5 text-amber-700 dark:text-amber-300">
								<AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
								<span>
									{t('settings.network.proxy.warningSocksOnly', {
										proxy: diagnostics.socksOnlyProxy ?? '',
									})}
								</span>
							</div>
						)}

						{diagnostics.warnings.includes('fake_ip_detected') && (
							<div className="flex items-start gap-2 rounded-md border border-amber-500/30 bg-amber-500/10 p-2.5 text-amber-700 dark:text-amber-300">
								<ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" />
								<span>
									{t('settings.network.proxy.warningFakeIp', {
										hosts: diagnostics.fakeIpHosts.join(', '),
									})}
								</span>
							</div>
						)}

						{diagnostics.warnings.includes('relay_unreachable') && (
							<div className="flex items-start gap-2 rounded-md border border-destructive/30 bg-destructive/10 p-2.5 text-destructive">
								<AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
								<span>
									{t('settings.network.proxy.warningRelayUnreachable')}
								</span>
							</div>
						)}
					</div>
				)}
			</FramePanel>
		</Frame>
	)
}
