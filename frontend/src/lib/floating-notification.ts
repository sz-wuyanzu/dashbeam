import { useAppSettingStore } from '@/store/app-setting'
import { IS_DESKTOP } from './platform'

// Main-window state only. Preserve OS banners if the ball failed to initialize.
let ready = false
export function setFloatingNotificationReady(value: boolean) {
	ready = value
}
export function floatingNotificationsAvailable() {
	return (
		IS_DESKTOP && ready && useAppSettingStore.getState().floatingBallEnabled
	)
}
