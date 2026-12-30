import assert from 'node:assert/strict'
import { beforeEach, describe, it } from 'node:test'
import { processWebDataTransfer } from './web-drag-drop.js'
import {
	clearWebFiles,
	getWebFile,
	isWebDirectory,
	listWebFileEntriesUnderPath,
} from './web-file-store.js'

function makeFile(name: string, content = 'data'): File {
	return new File([content], name, { type: 'text/plain' })
}

function makeFileEntry(file: File): FileSystemFileEntry {
	return {
		isFile: true,
		isDirectory: false,
		name: file.name,
		fullPath: `/${file.name}`,
		file(successCallback: (f: File) => void) {
			// Yield asynchronously like real browsers do.
			queueMicrotask(() => successCallback(file))
		},
	} as unknown as FileSystemFileEntry
}

function makeDirectoryEntry(
	name: string,
	children: FileSystemEntry[]
): FileSystemDirectoryEntry {
	return {
		isFile: false,
		isDirectory: true,
		name,
		fullPath: `/${name}`,
		createReader() {
			let consumed = false
			return {
				readEntries(successCallback: (entries: FileSystemEntry[]) => void) {
					queueMicrotask(() => {
						if (consumed) {
							successCallback([])
							return
						}
						consumed = true
						successCallback(children)
					})
				},
			}
		},
	} as unknown as FileSystemDirectoryEntry
}

/**
 * Simulates browser DataTransfer semantics: once the drop event's synchronous
 * turn finishes (first microtask), the DataTransferItemList is cleared so
 * subsequent webkitGetAsEntry()/getAsFile() calls return null.
 */
function makeEphemeralDataTransfer(
	entries: Array<{
		kind?: string
		entry?: FileSystemEntry | null
		file?: File | null
	}>,
	fallbackFiles: File[] = []
): DataTransfer {
	let cleared = false
	queueMicrotask(() => {
		cleared = true
	})

	const items = entries.map((spec) => ({
		get kind() {
			return cleared ? '' : (spec.kind ?? 'file')
		},
		webkitGetAsEntry() {
			return cleared ? null : (spec.entry ?? null)
		},
		getAsFile() {
			return cleared ? null : (spec.file ?? null)
		},
	}))

	return {
		get items() {
			return (cleared ? [] : items) as unknown as DataTransferItemList
		},
		get files() {
			return (cleared ? [] : fallbackFiles) as unknown as FileList
		},
	} as unknown as DataTransfer
}

describe('processWebDataTransfer', () => {
	beforeEach(() => {
		clearWebFiles()
	})

	it('preserves all files when multiple files are dropped and DataTransfer clears after yield', async () => {
		const f1 = makeFile('alpha.txt', '1')
		const f2 = makeFile('beta.txt', '2')
		const f3 = makeFile('gamma.txt', '3')

		const dt = makeEphemeralDataTransfer([
			{ entry: makeFileEntry(f1), file: f1 },
			{ entry: makeFileEntry(f2), file: f2 },
			{ entry: makeFileEntry(f3), file: f3 },
		])

		const result = await processWebDataTransfer(dt)
		assert.deepEqual(result.paths, ['alpha.txt', 'beta.txt', 'gamma.txt'])
		assert.equal(result.pathType, undefined)
		assert.equal(getWebFile('alpha.txt'), f1)
		assert.equal(getWebFile('beta.txt'), f2)
		assert.equal(getWebFile('gamma.txt'), f3)
	})

	it('preserves nested files across multiple dropped folders and mixed files', async () => {
		const nestedA = makeFile('a.txt', 'a')
		const nestedB = makeFile('b.txt', 'b')
		const loose = makeFile('loose.txt', 'c')

		const folderOne = makeDirectoryEntry('folder-one', [makeFileEntry(nestedA)])
		const folderTwo = makeDirectoryEntry('folder-two', [
			makeDirectoryEntry('sub', [makeFileEntry(nestedB)]),
		])

		const dt = makeEphemeralDataTransfer([
			{ entry: folderOne },
			{ entry: folderTwo },
			{ entry: makeFileEntry(loose), file: loose },
		])

		const result = await processWebDataTransfer(dt)
		assert.deepEqual(result.paths, ['folder-one', 'folder-two', 'loose.txt'])
		assert.equal(result.pathType, undefined)
		assert.equal(isWebDirectory('folder-one'), true)
		assert.equal(isWebDirectory('folder-two'), true)
		assert.deepEqual(
			listWebFileEntriesUnderPath('folder-one').map((e) => e.path),
			['folder-one/a.txt']
		)
		assert.deepEqual(
			listWebFileEntriesUnderPath('folder-two').map((e) => e.path),
			['folder-two/sub/b.txt']
		)
		assert.equal(getWebFile('loose.txt'), loose)
	})

	it('returns directory pathType for a single dropped folder', async () => {
		const child = makeFile('readme.md', '# hi')
		const folder = makeDirectoryEntry('docs', [makeFileEntry(child)])

		const dt = makeEphemeralDataTransfer([{ entry: folder }])
		const result = await processWebDataTransfer(dt)

		assert.deepEqual(result.paths, ['docs'])
		assert.equal(result.pathType, 'directory')
		assert.equal(isWebDirectory('docs'), true)
		assert.equal(getWebFile('docs/readme.md'), child)
	})

	it('falls back to dataTransfer.files when items list is empty', async () => {
		const f = makeFile('plain.txt', 'plain')
		const dt = makeEphemeralDataTransfer([], [f])

		const result = await processWebDataTransfer(dt)
		assert.deepEqual(result.paths, ['plain.txt'])
		assert.equal(result.pathType, 'file')
		assert.equal(getWebFile('plain.txt'), f)
	})
})
