import type { HostsEntry } from './hosts-utils'
import { invoke } from './platform-api'

export {
	type HostsCommandError,
	type HostsCommandErrorCode,
	parseHostsCommandError,
} from './hosts-utils'

export interface HostsBackupInfo {
	name: string
	created_at: number
	entry_count: number
}

export interface HostsSnapshot {
	supported: boolean
	hosts_path: string
	entries: HostsEntry[]
	imported: boolean
	pending_import: HostsEntry[]
	outside_hosts: string[]
	backups: HostsBackupInfo[]
	last_applied_at: number | null
	external_modified: boolean
	file_entries: HostsEntry[]
}

export interface HostsVerifyResult {
	host: string
	expected_ip: string
	resolved_ips: string[]
	matched: boolean
	error: string | null
}

export interface RemoteHostsResponse {
	url: string
	content: string
	bytes: number
	fetchedAt: number
}

export function loadHosts(): Promise<HostsSnapshot> {
	return invoke<HostsSnapshot>('hosts_load')
}

export function saveHosts(entries: HostsEntry[]): Promise<HostsSnapshot> {
	return invoke<HostsSnapshot>('hosts_save', { entries })
}

export function importHosts(): Promise<HostsSnapshot> {
	return invoke<HostsSnapshot>('hosts_import')
}

export function restoreHostsBackup(backup: string): Promise<HostsSnapshot> {
	return invoke<HostsSnapshot>('hosts_restore', { backup })
}

export function acceptHostsFile(): Promise<HostsSnapshot> {
	return invoke<HostsSnapshot>('hosts_accept_file')
}

export function flushHostsDns(): Promise<void> {
	return invoke<void>('hosts_flush_dns')
}

export function verifyHostsEntries(
	entries: HostsEntry[]
): Promise<HostsVerifyResult[]> {
	return invoke<HostsVerifyResult[]>('hosts_verify', { entries })
}

export function openHostsLocation(): Promise<void> {
	return invoke<void>('hosts_open_location')
}

export function fetchRemoteHosts(url: string): Promise<RemoteHostsResponse> {
	return invoke<RemoteHostsResponse>('hosts_fetch_remote', { url })
}
