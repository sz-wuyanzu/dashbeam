import { useTranslation } from '../../../i18n'
import { updateFloatingConfig } from '@/lib/floating-ball-api'
import {
	type FloatingBallMode,
	useAppSettingStore,
} from '../../../store/app-setting'
import { toastManager } from '../../ui/toast'
import { Button } from '../../ui/button'
import {
	Frame,
	FrameDescription,
	FrameHeader,
	FramePanel,
	FrameTitle,
} from '../../ui/frame'
import { Switch } from '../../ui/switch'

/** Desktop floating ball: enable, display style and screen-sharing privacy. */
export function FloatingBallSettings() {
	const { t } = useTranslation()
	const enabled = useAppSettingStore((s) => s.floatingBallEnabled)
	const mode = useAppSettingStore((s) => s.floatingBallMode)
	const privacy = useAppSettingStore((s) => s.floatingBallPrivacy)
	const apply = async (next: {
		enabled?: boolean
		mode?: FloatingBallMode
		privacy?: boolean
	}) => {
		try {
			await updateFloatingConfig(next)
		} catch (error) {
			toastManager.add({
				type: 'error',
				title: t('floatingBall.feedback.failed', { error: String(error) }),
			})
			return
		}
	}

	const modes: FloatingBallMode[] = ['orb', 'strip']

	return (
		<Frame>
			<FrameHeader>
				<FrameTitle>{t('settings.general.floatingBall.title')}</FrameTitle>
			</FrameHeader>
			<FramePanel className="space-y-4">
				<div className="flex items-center justify-between gap-4">
					<div className="flex-1">
						<FrameTitle>
							{t('settings.general.floatingBall.enabled.label')}
						</FrameTitle>
						<FrameDescription>
							{t('settings.general.floatingBall.enabled.description')}
						</FrameDescription>
					</div>
					<Switch
						aria-label={t('settings.general.floatingBall.enabled.label')}
						checked={enabled}
						onCheckedChange={(value) => apply({ enabled: value })}
					/>
				</div>

				{enabled ? (
					<>
						<div className="flex items-center justify-between gap-4">
							<div className="flex-1">
								<FrameTitle>
									{t('settings.general.floatingBall.mode.label')}
								</FrameTitle>
								<FrameDescription>
									{t('settings.general.floatingBall.mode.description')}
								</FrameDescription>
							</div>
							<div className="flex shrink-0 gap-1.5">
								{modes.map((m) => (
									<Button
										key={m}
										aria-pressed={mode === m}
										type="button"
										size="sm"
										variant={mode === m ? 'default' : 'outline'}
										onClick={() => apply({ mode: m })}
									>
										{t(`settings.general.floatingBall.mode.${m}`)}
									</Button>
								))}
							</div>
						</div>

						<div className="flex items-center justify-between gap-4">
							<div className="flex-1">
								<FrameTitle>
									{t('settings.general.floatingBall.privacy.label')}
								</FrameTitle>
								<FrameDescription>
									{t('settings.general.floatingBall.privacy.description')}
								</FrameDescription>
							</div>
							<Switch
								aria-label={t('settings.general.floatingBall.privacy.label')}
								checked={privacy}
								onCheckedChange={(value) => apply({ privacy: value })}
							/>
						</div>
					</>
				) : null}
			</FramePanel>
		</Frame>
	)
}
