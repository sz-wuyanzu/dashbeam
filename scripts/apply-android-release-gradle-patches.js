#!/usr/bin/env node

import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const rootDir = path.resolve(__dirname, '..')
const buildGradle = path.join(
	rootDir,
	'src-tauri/gen/android/app/build.gradle.kts'
)
const keystoreProps = path.join(
	rootDir,
	'src-tauri/gen/android/keystore.properties'
)
const patchDir = path.join(__dirname, 'patches')

function gitApply(patchFile) {
	const rel = path.relative(rootDir, patchFile)
	const r = spawnSync('git', ['apply', rel], {
		cwd: rootDir,
		stdio: 'inherit',
	})
	return r.status === 0
}

function applyDependenciesInfoFallback(content) {
	const marker = '    buildFeatures {\n        buildConfig = true\n    }'
	if (!content.includes(marker)) {
		return null
	}
	return content.replace(
		marker,
		`${marker}\n\n    dependenciesInfo {\n        includeInApk = false\n        includeInBundle = false\n    }`
	)
}

function applySigningFallback(content) {
	let updated = content
	if (!updated.includes('import java.io.FileInputStream')) {
		updated = updated.replace(
			'import java.util.Properties\n',
			'import java.util.Properties\nimport java.io.FileInputStream\n'
		)
	}

	const signingBlock = `    signingConfigs {
        create("release") {
            val keystorePropertiesFile = rootProject.file("keystore.properties")
            val keystoreProperties = Properties()
            if (keystorePropertiesFile.exists()) {
                keystoreProperties.load(FileInputStream(keystorePropertiesFile))
            }

            fun requiredProp(name: String): String {
                return keystoreProperties.getProperty(name)
                    ?: throw GradleException(
                        "Missing '$name' in \${keystorePropertiesFile.absolutePath}. " +
                            "Expected keys: keyAlias, keyPassword, storeFile, storePassword"
                    )
            }

            keyAlias = requiredProp("keyAlias")
            keyPassword = requiredProp("keyPassword")
            storeFile = file(requiredProp("storeFile"))
            storePassword = requiredProp("storePassword")
        }
    }\n`

	if (!updated.includes('    buildTypes {\n')) {
		return null
	}
	updated = updated.replace(
		'    buildTypes {\n',
		`${signingBlock}    buildTypes {\n`
	)

	const releaseMarker = '        getByName("release") {\n'
	if (!updated.includes(releaseMarker)) {
		return null
	}
	updated = updated.replace(
		releaseMarker,
		`${releaseMarker}            signingConfig = signingConfigs.getByName("release")\n`
	)

	return updated
}

if (!fs.existsSync(buildGradle)) {
	console.error('apply-android-release-gradle-patches: missing', buildGradle)
	console.error('Run `npx tauri android build --apk` (or android init) first.')
	process.exit(1)
}

let content = fs.readFileSync(buildGradle, 'utf8')

if (!content.includes('dependenciesInfo')) {
	const p = path.join(patchDir, '01-fdroid-gradle.patch')
	if (gitApply(p)) {
		console.log(
			'apply-android-release-gradle-patches: applied',
			path.basename(p)
		)
	} else {
		const patched = applyDependenciesInfoFallback(content)
		if (!patched) {
			console.error(
				'apply-android-release-gradle-patches: failed to apply dependenciesInfo patch to',
				buildGradle
			)
			process.exit(1)
		}
		fs.writeFileSync(buildGradle, patched)
		console.log(
			'apply-android-release-gradle-patches: applied dependenciesInfo via template fallback'
		)
	}
} else {
	console.log(
		'apply-android-release-gradle-patches: skip 01 (dependenciesInfo already present)'
	)
}

content = fs.readFileSync(buildGradle, 'utf8')
const needsSigningPatch =
	fs.existsSync(keystoreProps) &&
	!(content.includes('signingConfigs') && content.includes('create("release")'))

if (needsSigningPatch) {
	const p = path.join(patchDir, '02-signing-gradle.patch')
	if (gitApply(p)) {
		console.log(
			'apply-android-release-gradle-patches: applied',
			path.basename(p)
		)
	} else {
		const patched = applySigningFallback(content)
		if (!patched) {
			console.error(
				'apply-android-release-gradle-patches: failed to apply signingConfig patch to',
				buildGradle
			)
			process.exit(1)
		}
		fs.writeFileSync(buildGradle, patched)
		console.log(
			'apply-android-release-gradle-patches: applied signingConfig via template fallback'
		)
	}
} else if (fs.existsSync(keystoreProps)) {
	console.log(
		'apply-android-release-gradle-patches: skip 02 (release signing already present)'
	)
}
