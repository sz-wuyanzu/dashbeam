import { createBrowserRouter, Navigate } from 'react-router-dom'
import { RootLayout } from '@/components/layouts/RootLayout'
import { IS_DESKTOP, IS_TAURI } from '@/lib/platform'
import { getRouterBasename } from '@/lib/router-basename'
import { SettingLayout } from '../components/layouts/SettingLayout'
import { IndexPage } from '.'
import { ChatPage } from './chat'
import { FloatBallPage } from './float-ball'
import { FloatPanelPage } from './float-panel'
import { HistoryPage } from './history'
import { NotFoundPage } from './notfound'
import { OtpPage } from './otp'
import { OverviewPage } from './overview'
import { SettingsPage } from './settings'
import { SettingDevicesPage } from './settings.devices'
import { SettingGeneralPage } from './settings.general'
import { SettingNetworkPage } from './settings.network'

export interface RouteConfig {
	path: string
	element: JSX.Element
}

export const routers = createBrowserRouter(
	[
		{
			path: '/',
			Component: RootLayout,
			children: [
				{
					index: true,
					Component: IS_TAURI ? OverviewPage : IndexPage,
				},
				{
					path: '/transfer',
					Component: IndexPage,
				},
				{
					path: '/receive',
					Component: IndexPage,
				},
				...(IS_TAURI
					? [
							{
								path: '/chat',
								Component: ChatPage,
							},
						]
					: []),
				...(IS_DESKTOP
					? [
							{
								path: '/otp',
								Component: OtpPage,
							},
						]
					: []),
				{
					path: '/history',
					Component: HistoryPage,
				},
				{
					path: '/settings',
					Component: SettingLayout,
					children: [
						{
							index: true,
							Component: SettingGeneralPage,
						},
						{
							path: 'appearance',
							Component: SettingsPage,
						},
						{
							path: 'general',
							element: <Navigate to="/settings" replace />,
						},
						{
							path: 'network',
							Component: SettingNetworkPage,
						},
						{
							path: 'devices',
							Component: SettingDevicesPage,
						},
					],
				},
			],
		},
		// Desktop floating ball windows render outside RootLayout so they never
		// mount the transfer providers or global sync listeners a second time.
		...(IS_DESKTOP
			? [
					{ path: '/float', Component: FloatBallPage },
					{ path: '/float-panel', Component: FloatPanelPage },
				]
			: []),
		{
			path: '*',
			Component: NotFoundPage,
		},
	],
	{ basename: getRouterBasename() }
)
