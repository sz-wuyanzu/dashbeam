import { useState } from 'react'
import { FolderOpen, Loader2 } from 'lucide-react'
import { useTranslation } from '../../../i18n'
import { IS_DESKTOP } from '../../../lib/platform'
import { invoke, openDialog } from '../../../lib/platform-api'
import { useAppSettingStore } from '../../../store/app-setting'
import { Button } from '../../ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '../../ui/frame'
import { toastManager } from '../../ui/toast'

/**
 * The folder received files are written to when the receive page has no folder
 * of its own. Empty means the system Downloads folder.
 *
 * Desktop only: Android picks a folder with its own picker and keeps it in a
 * different setting, and the web asks where to save on each download.
 */
export function DefaultSavePath() {
	const { t } = useTranslation()
	const defaultSavePath = useAppSettingStore((state) => state.defaultSavePath)
	const setDefaultSavePath = useAppSettingStore(
		(state) => state.setDefaultSavePath
	)
	const [isChoosing, setIsChoosing] = useState(false)

	const handleChoose = async () => {
		if (isChoosing) return
		setIsChoosing(true)
		try {
			const selection = await openDialog({ multiple: false, directory: true })
			const selected = Array.isArray(selection)
				? (selection[0] ?? null)
				: selection
			// Closing the dialog without choosing keeps the current folder.
			if (selected) {
				await invoke<string>('validate_receive_dir', {
					outputPath: selected,
					subFolder: null,
				})
				setDefaultSavePath(selected)
			}
		} catch (error) {
			console.error('Failed to open folder dialog:', error)
			toastManager.add({
				title: t('common:errors.folderDialogFailed'),
				description: `${t('common:errors.folderDialogFailedDesc')}: ${error}`,
				type: 'error',
			})
		} finally {
			setIsChoosing(false)
		}
	}

	if (!IS_DESKTOP) return null

	return (
		<Frame>
			<FrameHeader>
				<FrameTitle>{t('settings.general.defaultSavePath.label')}</FrameTitle>
				<FrameDescription>
					{t('settings.general.defaultSavePath.description')}
				</FrameDescription>
			</FrameHeader>
			<FramePanel className="flex flex-wrap items-center justify-between gap-3">
				<div className="min-w-0 flex-1">
					<FrameTitle>
						{t('settings.general.defaultSavePath.current')}
					</FrameTitle>
					<FrameDescription className="break-all">
						{defaultSavePath || t('settings.general.defaultSavePath.downloads')}
					</FrameDescription>
				</div>
				<div className="flex items-center gap-2">
					{defaultSavePath && (
						<Button
							variant="ghost"
							size="sm"
							onClick={() => setDefaultSavePath('')}
						>
							{t('settings.general.defaultSavePath.reset')}
						</Button>
					)}
					<Button
						variant="outline"
						size="sm"
						onClick={() => void handleChoose()}
						disabled={isChoosing}
					>
						{isChoosing ? (
							<Loader2 className="mr-2 h-4 w-4 animate-spin" />
						) : (
							<FolderOpen className="mr-2 h-4 w-4" />
						)}
						{t('settings.general.defaultSavePath.choose')}
					</Button>
				</div>
			</FramePanel>
		</Frame>
	)
}
