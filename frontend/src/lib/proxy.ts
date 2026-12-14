import { useAppSettingStore } from '../store/app-setting'
import { buildProxyConfigArg, type ProxyConfigArg } from './proxy-config'

export type {
	ProxyConfigArg,
	ProxyConfigInput,
	ProxyMode,
} from './proxy-config'
export {
	buildProxyConfigArg,
	isSocksProxyUrl,
	isValidProxyUrl,
} from './proxy-config'

export type NetworkDiagnosticsResponse = {
	configuredProxyMode: string
	effectiveProxyUrl: string | null
	proxySource: string | null
	socksOnlyProxy: string | null
	fakeIpHosts: string[]
	relayConnected: boolean
	relayKind: string
	relayUrl: string | null
	relayLatencyMs: number | null
	warnings: string[]
}

export function getProxyConfigArg(): ProxyConfigArg {
	const { proxyMode, proxyUrl } = useAppSettingStore.getState()
	return buildProxyConfigArg({ proxyMode, proxyUrl })
}
