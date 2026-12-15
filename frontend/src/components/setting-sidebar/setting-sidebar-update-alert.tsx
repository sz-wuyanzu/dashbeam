import { useTranslation } from '../../i18n'
import { useUpdaterStore } from '../../store/updater-store'
import { useInstallUpdate } from '../../hooks/use-updater'
import { LazyIcon } from '../icons'
import { IS_FLATPAK } from '../../lib/platform'
import { Alert, AlertDescription, AlertTitle } from '../ui/alert'
import { Button } from '../ui/button'

export function SettingSidebarUpdateAlert() {
	const { t } = useTranslation()
	const version = useUpdaterStore((s) => s.version)
	const sidebarAlertVisible = useUpdaterStore((s) => s.sidebarAlertVisible)
	const downloadUrl = useUpdaterStore((s) => s.downloadUrl)
	const { install } = useInstallUpdate()

	// Only speaks up for an update the user dismissed while automatic checks are
	// on. When auto-check is off, manually discovered updates stay inside the
	// General Settings card.
	if (IS_FLATPAK || !sidebarAlertVisible) {
		return null
	}

	return (
		<div className="px-2 mb-4">
			<Alert variant="success">
				<LazyIcon name="Info" />
				<AlertTitle>{t('updater.newUpdateTitle')}</AlertTitle>
				<AlertDescription>
					{t('updater.newVersionAvailable', { version: version ?? '' })}
				</AlertDescription>
				<div className="col-span-full pt-2 flex-1 flex justify-end">
					<Button size="xs" variant="outline" onClick={() => void install()}>
						{downloadUrl ? t('updater.download') : t('updater.updateNow')}
					</Button>
				</div>
			</Alert>
		</div>
	)
}
