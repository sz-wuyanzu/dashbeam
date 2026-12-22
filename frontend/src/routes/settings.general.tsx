import MobileSettingSidebar from '../components/setting-sidebar/mobile-setting-sidebar'
import { AutoUpdate } from '../components/settings/auto-update'
import { BroadcastSettings } from '../components/settings/broadcast'
import { DataStorage } from '../components/settings/data-storage'
import { DebugMode } from '../components/settings/debug-mode'
import { DefaultSavePath } from '../components/settings/default-save-path'
import { Notifications } from '../components/settings/notifications'
import { RelayStatusSettings } from '../components/settings/relay-status'
import { FloatingBallSettings } from '../components/settings/system-tray/floating-ball-settings'
import { SystemTray } from '../components/settings/system-tray/system-tray'
import { TransferHistorySettings } from '../components/settings/transfer-history'
import { useTranslation } from '../i18n'
import { IS_DESKTOP, IS_TAURI, IS_UPDATER_AVAILABLE } from '@/lib/platform'

export function SettingGeneralPage() {
	const { t } = useTranslation()
	return (
		<>
			<MobileSettingSidebar>
				{t('settings.navItems.general')}
			</MobileSettingSidebar>
			<BroadcastSettings />
			<RelayStatusSettings />
			{IS_TAURI && <Notifications />}
			{IS_DESKTOP && <SystemTray />}
			{IS_DESKTOP && <FloatingBallSettings />}
			{IS_TAURI && <TransferHistorySettings />}
			{/* The folder received files go to. Desktop only; the component
			    renders nothing elsewhere. */}
			{IS_DESKTOP && <DefaultSavePath />}
			{IS_TAURI && <DataStorage />}
			{IS_UPDATER_AVAILABLE && <AutoUpdate />}
			<DebugMode />
		</>
	)
}
