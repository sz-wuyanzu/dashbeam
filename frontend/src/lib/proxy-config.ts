export type ProxyMode = 'system' | 'direct' | 'custom'

export type ProxyConfigArg = {
	mode: ProxyMode
	url?: string | null
}

export type ProxyConfigInput = {
	proxyMode: ProxyMode
	proxyUrl: string
}

const MAX_PROXY_URL_LENGTH = 2048

function hasDisallowedProxyChar(value: string): boolean {
	for (const char of value) {
		const code = char.charCodeAt(0)
		if (code <= 0x1f || (code >= 0x7f && code <= 0x9f) || /\s/u.test(char)) {
			return true
		}
	}
	return false
}

export function isSocksProxyUrl(raw: string): boolean {
	const trimmed = raw.trim()
	if (!trimmed) return false
	try {
		const parsed = new URL(trimmed)
		const proto = parsed.protocol.toLowerCase()
		return (
			proto === 'socks:' ||
			proto === 'socks4:' ||
			proto === 'socks4a:' ||
			proto === 'socks5:' ||
			proto === 'socks5h:'
		)
	} catch {
		return /^socks(4a?|5h?)?:\/\//i.test(trimmed)
	}
}

export function isValidProxyUrl(raw: string): boolean {
	const trimmed = raw.trim()
	if (!trimmed || trimmed.length > MAX_PROXY_URL_LENGTH) return false
	if (hasDisallowedProxyChar(trimmed)) return false
	try {
		const parsed = new URL(trimmed)
		const proto = parsed.protocol.toLowerCase()
		if (proto !== 'http:' && proto !== 'https:') return false
		return Boolean(parsed.hostname)
	} catch {
		return false
	}
}

export function buildProxyConfigArg({
	proxyMode,
	proxyUrl,
}: ProxyConfigInput): ProxyConfigArg {
	const trimmed = proxyUrl.trim()
	if (proxyMode === 'custom') {
		return {
			mode: 'custom',
			url: trimmed || null,
		}
	}
	return {
		mode: proxyMode,
		url: null,
	}
}
