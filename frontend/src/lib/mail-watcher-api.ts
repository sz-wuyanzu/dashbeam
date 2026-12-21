import { IS_MAIL_WATCHER_SUPPORTED } from './platform'
import { invoke } from './platform-api'

export type MailProxyType = 'none' | 'http' | 'socks5'

export interface MailProxyView {
	proxyType: MailProxyType
	host: string
	port?: number | null
	username: string
	hasPassword: boolean
}

export interface MailProxyInput {
	proxyType?: MailProxyType
	host?: string
	port?: number
	username?: string
	password?: string
	clearPassword?: boolean
}

export interface MailAccountView {
	id: string
	label: string
	imapHost: string
	imapPort: number
	username: string
	useTls: boolean
	enabled: boolean
	hasPassword: boolean
	proxy: MailProxyView
}

export interface MailAccountInput {
	id?: string
	label: string
	imapHost: string
	imapPort?: number
	username: string
	password?: string
	useTls?: boolean
	enabled?: boolean
	proxy?: MailProxyInput
}

export interface OtpFilterRules {
	senderAllowlist: string[]
	customRegexes: string[]
	enableBuiltinFallback: boolean
}

export interface MailAccountStatus {
	accountId: string
	state: 'stopped' | 'connecting' | 'listening' | 'polling' | 'error'
	mode?: 'IDLE' | 'POLL' | null
	lastError?: string | null
	proxyState?: 'unknown' | 'ok' | 'error' | null
	proxyError?: string | null
	updatedAt: number
}

export interface TestConnectionResult {
	ok: boolean
	supportsIdle: boolean
	uidNext?: number | null
	message: string
	proxyOk?: boolean | null
	proxyError?: string | null
}

export interface SandboxTestResult {
	matched: boolean
	code?: string | null
	matchedBy: string
	service: string
}

export async function listMailAccounts(): Promise<MailAccountView[]> {
	if (!IS_MAIL_WATCHER_SUPPORTED) return []
	return invoke<MailAccountView[]>('mail_watcher_list_accounts')
}

export async function upsertMailAccount(
	input: MailAccountInput
): Promise<MailAccountView> {
	return invoke<MailAccountView>('mail_watcher_upsert_account', { input })
}

export async function deleteMailAccount(accountId: string): Promise<void> {
	await invoke('mail_watcher_delete_account', { accountId })
}

export async function setMailAccountEnabled(
	accountId: string,
	enabled: boolean
): Promise<void> {
	await invoke('mail_watcher_set_enabled', { accountId, enabled })
}

export async function testMailAccount(
	input: MailAccountInput
): Promise<TestConnectionResult> {
	return invoke<TestConnectionResult>('mail_watcher_test_account', { input })
}

export async function getMailRules(): Promise<OtpFilterRules> {
	if (!IS_MAIL_WATCHER_SUPPORTED) {
		return {
			senderAllowlist: [],
			customRegexes: [],
			enableBuiltinFallback: true,
		}
	}
	return invoke<OtpFilterRules>('mail_watcher_get_rules')
}

export async function saveMailRules(
	rules: OtpFilterRules
): Promise<OtpFilterRules> {
	return invoke<OtpFilterRules>('mail_watcher_save_rules', { rules })
}

export async function testMailSandbox(
	sender: string,
	body: string,
	rules?: OtpFilterRules
): Promise<SandboxTestResult> {
	return invoke<SandboxTestResult>('mail_watcher_test_sandbox', {
		sender,
		body,
		rules: rules ?? null,
	})
}

export async function listMailStatuses(): Promise<MailAccountStatus[]> {
	if (!IS_MAIL_WATCHER_SUPPORTED) return []
	return invoke<MailAccountStatus[]>('mail_watcher_list_statuses')
}
