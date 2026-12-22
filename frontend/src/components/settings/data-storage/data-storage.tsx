import { useEffect, useState } from 'react'
import { FolderOpen, Loader2 } from 'lucide-react'
import { useTranslation } from '../../../i18n'
import { IS_DESKTOP, IS_TAURI } from '../../../lib/platform'
import { invoke } from '../../../lib/platform-api'
import type { AppDataDirInfo } from '../../../lib/setting-store-tauri'
import { Badge } from '../../ui/badge'
import { Button } from '../../ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '../../ui/frame'
import { toastManager } from '../../ui/toast'

export function DataStorage() {
	const { t } = useTranslation()
	const [info, setInfo] = useState<AppDataDirInfo | null>(null)
	const [isOpening, setIsOpening] = useState(false)

	useEffect(() => {
		if (!IS_TAURI) return
		let cancelled = false
		invoke<AppDataDirInfo>('get_app_data_dir_info')
			.then((res) => {
				if (!cancelled) setInfo(res)
			})
			.catch((error) => {
				console.warn('Failed to query app data dir info:', error)
			})
		return () => {
			cancelled = true
		}
	}, [])

	const handleOpenFolder = async () => {
		if (isOpening) return
		setIsOpening(true)
		try {
			await invoke<void>('open_app_data_dir')
		} catch (error) {
			console.error('Failed to open app data folder:', error)
			toastManager.add({
				title: t('settings.general.dataStorage.openFailed'),
				description: String(error),
				type: 'error',
			})
		} finally {
			setIsOpening(false)
		}
	}

	if (!IS_TAURI || !info) return null

	const modeBadge =
		info.mode === 'install_data'
			? t('settings.general.dataStorage.modeInstallData')
			: info.mode === 'fallback_from_read_only_install'
				? t('settings.general.dataStorage.modeFallback')
				: t('settings.general.dataStorage.modeSystemStandard')

	return (
		<Frame>
			<FrameHeader>
				<div className="flex flex-wrap items-center gap-2">
					<FrameTitle>{t('settings.general.dataStorage.label')}</FrameTitle>
					<Badge variant="outline" className="text-[11px] font-medium">
						{modeBadge}
					</Badge>
				</div>
				<FrameDescription>
					{t('settings.general.dataStorage.description')}
				</FrameDescription>
			</FrameHeader>
			<FramePanel className="flex flex-wrap items-center justify-between gap-3">
				<div className="min-w-0 flex-1 space-y-1">
					<FrameTitle>{t('settings.general.dataStorage.current')}</FrameTitle>
					<FrameDescription className="break-all font-mono text-xs">
						{info.dataDir}
					</FrameDescription>
					{info.mode === 'fallback_from_read_only_install' && (
						<p className="text-xs text-muted-foreground">
							{t('settings.general.dataStorage.fallbackNote')}
						</p>
					)}
					{info.migratedFrom && (
						<p className="text-xs text-muted-foreground break-all">
							{t('settings.general.dataStorage.migratedNote', {
								path: info.migratedFrom,
							})}
						</p>
					)}
				</div>
				{IS_DESKTOP && (
					<Button
						variant="outline"
						size="sm"
						onClick={() => void handleOpenFolder()}
						disabled={isOpening}
					>
						{isOpening ? (
							<Loader2 className="mr-2 h-4 w-4 animate-spin" />
						) : (
							<FolderOpen className="mr-2 h-4 w-4" />
						)}
						{t('settings.general.dataStorage.openFolder')}
					</Button>
				)}
			</FramePanel>
		</Frame>
	)
}
