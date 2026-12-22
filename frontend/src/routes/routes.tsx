import { createBrowserRouter, Navigate } from 'react-router-dom'
import { RootLayout } from '@/components/layouts/RootLayout'
import {
	IS_DESKTOP,
	IS_MAIL_WATCHER_SUPPORTED,
	IS_TAURI,
	SHOW_KVM_SETTINGS,
	SHOW_KVM_TOUCHPAD,
} from '@/lib/platform'
import { getRouterBasename } from '@/lib/router-basename'
import { SettingLayout } from '../components/layouts/SettingLayout'
import { IndexPage } from '.'
import { ChatPage } from './chat'
import { FloatBallPage } from './float-ball'
import { FloatPanelPage } from './float-panel'
import { HistoryPage } from './history'
import { HostsPage } from './hosts'
import { KvmPage } from './kvm'
import { KvmEdgeGlowPage } from './kvm-edge-glow'
import { NotFoundPage } from './notfound'
import { OtpPage } from './otp'
import { OverviewPage } from './overview'
import { SettingsPage } from './settings'
import { SettingDevicesPage } from './settings.devices'
import { SettingGeneralPage } from './settings.general'
import { SettingNetworkPage } from './settings.network'
import { TouchpadPage } from './touchpad'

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
				...(IS_MAIL_WATCHER_SUPPORTED
					? [
							{
								path: '/otp',
								Component: OtpPage,
							},
						]
					: []),
				...(SHOW_KVM_SETTINGS
					? [
							{
								path: '/kvm',
								Component: KvmPage,
							},
						]
					: [
							{
								path: '/kvm',
								element: <Navigate to="/" replace />,
							},
						]),
				...(SHOW_KVM_TOUCHPAD
					? [
							{
								path: '/touchpad',
								Component: TouchpadPage,
							},
						]
					: [
							{
								path: '/touchpad',
								element: <Navigate to="/" replace />,
							},
						]),
				...(IS_DESKTOP
					? [
							{
								path: '/hosts',
								Component: HostsPage,
							},
						]
					: [
							{
								path: '/hosts',
								element: <Navigate to="/" replace />,
							},
						]),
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
						...(SHOW_KVM_SETTINGS
							? [
									{
										path: 'kvm',
										element: <Navigate to="/kvm" replace />,
									},
								]
							: []),
						...(IS_DESKTOP
							? [
									{
										path: 'hosts',
										element: <Navigate to="/hosts" replace />,
									},
								]
							: []),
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
					{ path: '/kvm-edge-glow', Component: KvmEdgeGlowPage },
				]
			: []),
		{
			path: '*',
			Component: NotFoundPage,
		},
	],
	{ basename: getRouterBasename() }
)
