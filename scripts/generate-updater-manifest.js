#!/usr/bin/env node

import fs from 'node:fs'

const API_VERSION = '2022-11-28'
const USER_AGENT = 'dashbeam-release'

function readEnv(name) {
	const value = process.env[name]?.trim()
	if (!value) {
		throw new Error(`${name} is required`)
	}
	return value
}

async function githubRequest(
	token,
	path,
	{ accept = 'application/vnd.github+json', raw = false } = {}
) {
	const apiBaseUrl = (
		process.env.GITHUB_API_URL || 'https://api.github.com'
	).replace(/\/$/, '')

	const response = await fetch(`${apiBaseUrl}${path}`, {
		headers: {
			Authorization: `Bearer ${token}`,
			Accept: accept,
			'X-GitHub-Api-Version': API_VERSION,
			'User-Agent': USER_AGENT,
		},
	})

	if (!response.ok) {
		const detail = await response.text()
		throw new Error(
			`GitHub API ${response.status} for ${path}: ${detail.slice(0, 300)}`
		)
	}

	if (raw) {
		return Buffer.from(await response.arrayBuffer())
	}

	return response.json()
}

function selectAsset(assets, predicate, description) {
	const matches = assets.filter(predicate)
	if (matches.length !== 1) {
		throw new Error(
			`Expected exactly one ${description} asset, found ${matches.length}`
		)
	}
	return matches[0]
}

async function readSignature(repository, token, asset) {
	const signature = (
		await githubRequest(
			token,
			`/repos/${repository}/releases/assets/${asset.id}`,
			{ accept: 'application/octet-stream', raw: true }
		)
	)
		.toString('utf8')
		.trim()

	if (!signature) {
		throw new Error(`Updater signature asset ${asset.name} is empty`)
	}

	return signature
}

async function main() {
	const repository = readEnv('GITHUB_REPOSITORY')
	const token = readEnv('GITHUB_TOKEN')
	const releaseId = readEnv('RELEASE_ID')
	const version = readEnv('VERSION').replace(/^v/, '')
	const tag = process.env.TAG?.trim() || `v${version}`
	const outputFile = process.env.UPDATER_MANIFEST_FILE || 'latest.json'

	const release = await githubRequest(
		token,
		`/repos/${repository}/releases/${releaseId}`
	)
	const assets = await githubRequest(
		token,
		`/repos/${repository}/releases/${releaseId}/assets?per_page=100`
	)

	if (!Array.isArray(assets)) {
		throw new Error('GitHub release assets response was not an array')
	}

	const windowsInstaller = selectAsset(
		assets,
		(asset) => /^DashBeam_.*_x64-setup\.exe$/.test(asset.name),
		'Windows x64 NSIS installer'
	)
	const windowsSignatureAsset = selectAsset(
		assets,
		(asset) => asset.name === `${windowsInstaller.name}.sig`,
		'Windows installer signature'
	)
	const macArchive = selectAsset(
		assets,
		(asset) => /^DashBeam_.*_aarch64\.app\.tar\.gz$/.test(asset.name),
		'macOS arm64 updater archive'
	)
	const macSignatureAsset = selectAsset(
		assets,
		(asset) => asset.name === `${macArchive.name}.sig`,
		'macOS updater signature'
	)

	const [windowsSignature, macSignature] = await Promise.all([
		readSignature(repository, token, windowsSignatureAsset),
		readSignature(repository, token, macSignatureAsset),
	])

	const windowsUrl = `https://github.com/${repository}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(windowsInstaller.name)}`
	const macUrl = `https://github.com/${repository}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(macArchive.name)}`

	const manifest = {
		version,
		notes: release.body ?? '',
		pub_date: new Date().toISOString(),
		platforms: {
			'windows-x86_64': {
				signature: windowsSignature,
				url: windowsUrl,
			},
			'windows-x86_64-nsis': {
				signature: windowsSignature,
				url: windowsUrl,
			},
			'darwin-aarch64': {
				signature: macSignature,
				url: macUrl,
			},
			'darwin-aarch64-app': {
				signature: macSignature,
				url: macUrl,
			},
		},
	}

	fs.writeFileSync(outputFile, `${JSON.stringify(manifest, null, 2)}\n`)
	console.log(
		`Wrote ${outputFile} for ${tag}: Windows=${windowsInstaller.name}, macOS=${macArchive.name}`
	)
}

main().catch((error) => {
	console.error(`Error: ${error.message}`)
	process.exit(1)
})
