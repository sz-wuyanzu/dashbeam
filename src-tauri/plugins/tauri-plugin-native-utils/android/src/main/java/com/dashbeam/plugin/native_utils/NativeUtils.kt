package com.dashbeam.plugin.native_utils

import android.Manifest
import android.app.Activity
import android.app.DownloadManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.Settings
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import androidx.annotation.Keep
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue

@InvokeArg
class SelectorArgs {
    lateinit var channel: Channel
}

@InvokeArg
class CancelJobArgs(
    var channelId: Long = 0
)

@InvokeArg
class ExportToTreeArgs {
    var treeUri: String = ""
    var sourceDir: String = ""
}

@InvokeArg
class OpenDownloadFolderArgs {
    var treeUri: String = ""
}

@InvokeArg
class ExportToMediaStoreArgs {
    var sourceDir: String = ""
}

@InvokeArg
class WriteTextToUriArgs {
    var uri: String = ""
    var contents: String = ""
}

@InvokeArg
class WriteClipboardTextArgs {
    var text: String = ""
}

@InvokeArg
class SetKeepScreenOnArgs {
    var enabled: Boolean = false
}

@InvokeArg
class SelectImagesArgs {
    var maxCount: Int = 9
    lateinit var channel: Channel
}

@Keep
data class PhotoPermissionResponse(
    val status: String,
    val canRequest: Boolean,
)

@InvokeArg
class OpenDownloadTargetArgs {
    var uri: String = ""

    /**
     * Destination relative to external storage, e.g. `Download/DashBeam`, for
     * when there's no single file to show. Empty falls back to Downloads.
     */
    var relativePath: String = ""
}

@Keep
data class DownloadFolderSelectionResponse(
    val uri: String,
    val path: String,
)

@TauriPlugin
class NativeUtils(private val activity: Activity) : Plugin(activity) {
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val jobs = ConcurrentHashMap<Long, Pair<Job, String>>()
    private val pendingShareBatches = ConcurrentLinkedQueue<List<Uri>>()

    companion object {
        private const val RW_PERMISSION_FLAGS =
            Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION
        private const val SHARE_RECEIVED_EVENT = "shareReceived"

        /** Sentinel the Rust side matches to fall back to app-private staging. */
        const val MEDIA_STORE_UNSUPPORTED = "MEDIA_STORE_UNSUPPORTED"

        /** Documents provider backing the primary shared-storage volume. */
        private const val EXTERNAL_STORAGE_AUTHORITY =
            "com.android.externalstorage.documents"

        /**
         * GitHub Releases latest endpoint, kept hardcoded here rather than
         * taken as an argument so this cannot become a general-purpose fetch
         * primitive for the webview.
         */
        private const val LATEST_MANIFEST_URL =
            "https://api.github.com/repos/sz-wuyanzu/dashbeam/releases/latest"

        private const val MANIFEST_TIMEOUT_MS = 15_000

        /** Plenty for a manifest; stops a wrong URL from streaming into memory. */
        private const val MANIFEST_MAX_BYTES = 512 * 1024

        private const val PREFS_NAME = "dashbeam_native_utils"
        private const val PREF_PHOTO_PERM_REQUESTED = "photo_perm_requested"
        private const val MAX_CHAT_IMAGES = 9
    }

    private fun requiredPhotoPermissions(): Array<String> {
        return when {
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> arrayOf(
                Manifest.permission.READ_MEDIA_IMAGES,
                Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED,
            )
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU -> arrayOf(
                Manifest.permission.READ_MEDIA_IMAGES,
            )
            else -> arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
        }
    }

    private fun computePhotoPermissionResponse(): PhotoPermissionResponse {
        val prefs = activity.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val hasRequestedBefore = prefs.getBoolean(PREF_PHOTO_PERM_REQUESTED, false)
        val perms = requiredPhotoPermissions()

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val fullGranted = ContextCompat.checkSelfPermission(
                activity,
                Manifest.permission.READ_MEDIA_IMAGES,
            ) == PackageManager.PERMISSION_GRANTED
            if (fullGranted) {
                return PhotoPermissionResponse(status = "granted", canRequest = false)
            }
            val selectedGranted = ContextCompat.checkSelfPermission(
                activity,
                Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED,
            ) == PackageManager.PERMISSION_GRANTED
            if (selectedGranted) {
                return PhotoPermissionResponse(status = "limited", canRequest = false)
            }
        } else {
            val perm = perms.first()
            val granted = ContextCompat.checkSelfPermission(
                activity,
                perm,
            ) == PackageManager.PERMISSION_GRANTED
            if (granted) {
                return PhotoPermissionResponse(status = "granted", canRequest = false)
            }
        }

        if (!hasRequestedBefore) {
            return PhotoPermissionResponse(status = "prompt", canRequest = true)
        }

        val shouldShowRationale = perms.any {
            ActivityCompat.shouldShowRequestPermissionRationale(activity, it)
        }
        return if (shouldShowRationale) {
            PhotoPermissionResponse(status = "denied", canRequest = true)
        } else {
            PhotoPermissionResponse(status = "permanently_denied", canRequest = false)
        }
    }

    @Command
    fun check_photo_permission(invoke: Invoke) {
        activity.runOnUiThread {
            invoke.resolveObject(computePhotoPermissionResponse())
        }
    }

    @Command
    fun request_photo_permission(invoke: Invoke) {
        activity.runOnUiThread {
            val current = computePhotoPermissionResponse()
            if (current.status == "granted") {
                return@runOnUiThread invoke.resolveObject(current)
            }
            val pluginHandle = handle
                ?: return@runOnUiThread invoke.reject("Plugin handle unavailable")
            activity.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(PREF_PHOTO_PERM_REQUESTED, true)
                .apply()
            pluginHandle.requestPermissions(
                invoke,
                requiredPhotoPermissions(),
                this::handlePhotoPermissionResult.name,
            )
        }
    }

    @Command
    fun manage_limited_photos(invoke: Invoke) {
        request_photo_permission(invoke)
    }

    @PermissionCallback
    fun handlePhotoPermissionResult(invoke: Invoke) {
        activity.runOnUiThread {
            invoke.resolveObject(computePhotoPermissionResponse())
        }
    }

    @Command
    fun open_app_settings(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS).apply {
                    data = Uri.fromParts("package", activity.packageName, null)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                activity.startActivity(intent)
                invoke.resolve()
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Failed to open app settings")
            }
        }
    }

    @Command
    fun select_send_images(invoke: Invoke) {
        val args = invoke.parseArgs(SelectImagesArgs::class.java)
        val clampedMax = args.maxCount.coerceIn(1, MAX_CHAT_IMAGES)
        val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val systemLimit = try {
                MediaStore.getPickImagesMaxLimit()
            } catch (_: Exception) {
                MAX_CHAT_IMAGES
            }
            val pickerMax = clampedMax.coerceAtMost(systemLimit.coerceAtLeast(1))
            Intent(MediaStore.ACTION_PICK_IMAGES).apply {
                type = "image/*"
                if (pickerMax > 1) {
                    putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, pickerMax)
                }
            }
        } else {
            Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "image/*"
                putExtra(Intent.EXTRA_ALLOW_MULTIPLE, clampedMax > 1)
            }
        }

        try {
            startActivityForResult(invoke, intent, this::handleImageSelection.name)
        } catch (_: Exception) {
            val fallback = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "image/*"
                putExtra(Intent.EXTRA_ALLOW_MULTIPLE, clampedMax > 1)
            }
            startActivityForResult(invoke, fallback, this::handleImageSelection.name)
        }
    }

    @ActivityCallback
    fun handleImageSelection(invoke: Invoke, result: ActivityResult) {
        val args = invoke.parseArgs(SelectImagesArgs::class.java)
        val clampedMax = args.maxCount.coerceIn(1, MAX_CHAT_IMAGES)
        if (Activity.RESULT_OK != result.resultCode) return invoke.resolveObject(false)

        val uris = mutableListOf<Uri>()
        val data = result.data
        val clip = data?.clipData
        if (clip != null) {
            for (i in 0 until clip.itemCount) {
                clip.getItemAt(i)?.uri?.let(uris::add)
            }
        } else {
            data?.data?.let(uris::add)
        }

        val limited = uris.distinct().take(clampedMax)
        if (limited.isEmpty()) return invoke.resolveObject(false)

        startImageUriCopy(limited, args.channel)
        invoke.resolveObject(true)
    }

    private fun startImageUriCopy(uris: List<Uri>, channel: Channel) {
        val path = listOf(
            activity.cacheDir.absolutePath,
            "file_cache",
            System.currentTimeMillis().toString(),
        ).joinToString(File.separator)

        val tempFolder = File(path)
        val job = scope.launch(start = CoroutineStart.LAZY) {
            try {
                tempFolder.mkdirs()
                channel.send(
                    JSObject().apply {
                        put("copiedBytes", "0")
                        put("totalBytes", "0")
                        put("cachedPath", tempFolder.absolutePath)
                        put("completed", false)
                        put("progress", 0.0)
                    }
                )

                val cachedPaths = mutableListOf<String>()
                var totalCopied = 0L
                val totalCount = uris.size.coerceAtLeast(1)

                uris.forEachIndexed { index, uri ->
                    currentCoroutineContext().ensureActive()
                    val itemDir = tempFolder.resolve(index.toString())
                    itemDir.mkdirs()
                    val displayName = resolveDisplayName(activity, uri)
                    val transcoded = if (isHeicImage(activity, uri, displayName)) {
                        transcodeHeicToJpeg(activity, uri, itemDir, displayName, quality = 90)
                    } else {
                        null
                    }

                    val stagedPath = if (transcoded != null && transcoded.isFile) {
                        totalCopied += transcoded.length()
                        transcoded.absolutePath
                    } else {
                        var resolvedPath: String? = null
                        var fileBytes = 0L
                        copyUri(activity, uri, itemDir).collect { progress ->
                            fileBytes = progress.copiedBytes
                            progress.cachedPath?.takeIf { progress.completed }?.let {
                                resolvedPath = it
                            }
                        }
                        totalCopied += fileBytes
                        resolvedPath
                    }

                    if (!stagedPath.isNullOrBlank()) {
                        cachedPaths.add(stagedPath)
                    }

                    val fraction = ((index + 1).toDouble() / totalCount.toDouble()).coerceAtMost(0.99)
                    channel.send(
                        JSObject().apply {
                            put("copiedBytes", totalCopied.toString())
                            put("totalBytes", totalCopied.toString())
                            put("completed", false)
                            put("progress", fraction)
                        }
                    )
                }

                channel.send(
                    CopyProgress(
                        totalCopied,
                        totalCopied,
                        null,
                        cachedPaths,
                        completed = true,
                    ).toJSObject()
                )
            } catch (e: CancellationException) {
                tempFolder.deleteRecursively()
                throw e
            } catch (e: Exception) {
                tempFolder.deleteRecursively()
                channel.send(
                    JSObject().apply {
                        put("error", e.message ?: "Failed to prepare selected photos")
                        put("progress", -1.0)
                        put("copiedBytes", "0")
                        put("totalBytes", "0")
                    }
                )
            } finally {
                jobs.remove(channel.id)
            }
        }

        jobs[channel.id] = job to tempFolder.absolutePath
        job.start()
    }

    @Command
    fun select_download_folder(invoke: Invoke) = startActivityForResult(
        invoke,
        Intent(Intent.ACTION_OPEN_DOCUMENT_TREE),
        this::handleDownloadFolderSelection.name
    )

    @Command
    fun select_send_document(invoke: Invoke) = startActivityForResult(
        invoke,
        Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            type = "*/*"
        },
        this::handleSendSelection.name
    )

    @Command
    fun select_send_folder(invoke: Invoke) = startActivityForResult(
        invoke,
        Intent(Intent.ACTION_OPEN_DOCUMENT_TREE),
        this::handleSendSelection.name
    )

    @Command
    fun consume_share_intent(invoke: Invoke) {
        val args = invoke.parseArgs(SelectorArgs::class.java)
        val uris = takePendingOrIntentShare()
            ?: return invoke.resolveObject(false)

        startUriCopy(uris, args.channel)
        invoke.resolveObject(true)
    }

    @Command
    fun cancel_job(invoke: Invoke) {
        val args = invoke.parseArgs(CancelJobArgs::class.java)
        val channelId = args.channelId
        val (job, tempFolder) = jobs.remove(channelId)
            ?: return invoke.reject("Trying to cancel a non existing job")
        scope.launch {
            try {
                job.cancelAndJoin()
                File(tempFolder).deleteRecursively()
                invoke.resolve()
            } catch (e: Exception) {
                invoke.reject(e.message)
            }
        }
    }

    @Command
    fun export_to_tree(invoke: Invoke) {
        val args = invoke.parseArgs(ExportToTreeArgs::class.java)
        scope.launch {
            try {
                val treeUri = Uri.parse(args.treeUri)
                val sourceDir = File(args.sourceDir)
                val result = exportDirectoryToTree(activity, treeUri, sourceDir)
                invoke.resolveObject(result)
            } catch (e: SecurityException) {
                invoke.reject(e.message ?: "SAF permission denied")
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Failed to export to selected folder")
            }
        }
    }

    /**
     * Presence lifetime is decided in Rust, which knows the paired-device count
     * and the discoverability setting; these two just relay the decision.
     */
    @Command
    fun start_presence_service(invoke: Invoke) {
        PresenceService.start(activity.applicationContext)
        invoke.resolve()
    }

    @Command
    fun stop_presence_service(invoke: Invoke) {
        PresenceService.stop(activity.applicationContext)
        invoke.resolve()
    }

    @Command
    fun get_window_insets(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                invoke.resolveObject(activity.readWindowInsets())
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Failed to read window insets")
            }
        }
    }

    @Command
    fun open_download_folder(invoke: Invoke) {
        val args = invoke.parseArgs(OpenDownloadFolderArgs::class.java)
        val treeUriString = args.treeUri.trim()
        if (treeUriString.isEmpty()) {
            return invoke.reject("No download folder URI available")
        }

        try {
            val treeUri = Uri.parse(treeUriString)
            if (!DocumentsContract.isTreeUri(treeUri)) {
                return invoke.reject("Invalid download folder URI")
            }

            val docId = DocumentsContract.getTreeDocumentId(treeUri)
            val documentUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(documentUri, DocumentsContract.Document.MIME_TYPE_DIR)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }

            try {
                activity.startActivity(intent)
            } catch (_: android.content.ActivityNotFoundException) {
                activity.startActivity(Intent.createChooser(intent, null))
            }
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Failed to open download folder")
        }
    }

    @Command
    fun export_to_media_store(invoke: Invoke) {
        val args = invoke.parseArgs(ExportToMediaStoreArgs::class.java)
        scope.launch {
            try {
                val result = exportDirectoryToMediaStore(activity, File(args.sourceDir))
                invoke.resolveObject(result)
            } catch (_: MediaStoreUnsupportedException) {
                invoke.reject(MEDIA_STORE_UNSUPPORTED)
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Failed to export to the Downloads folder")
            }
        }
    }

    /**
     * Show a received file, the folder it landed in, or the system Downloads
     * list. There's no tree URI for the SAF path and `ACTION_VIEW_DOWNLOADS`
     * only ever opens the Downloads root, so a document URI built from
     * `relativePath` is tried first — OEM file managers vary, hence the chain.
     */
    @Command
    fun open_download_target(invoke: Invoke) {
        val args = invoke.parseArgs(OpenDownloadTargetArgs::class.java)
        val uriString = args.uri.trim()
        val relativePath = args.relativePath.trim().trim('/')

        try {
            val candidates = mutableListOf<Intent>()

            if (uriString.isNotEmpty()) {
                val uri = Uri.parse(uriString)
                val mime = activity.contentResolver.getType(uri) ?: "*/*"
                candidates += Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, mime)
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
            }

            candidates += folderIntents(relativePath)
            candidates += Intent(DownloadManager.ACTION_VIEW_DOWNLOADS)

            if (!startFirstResolvable(candidates)) {
                invoke.reject("No app available to open the downloaded files")
                return
            }
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Failed to open the downloaded file")
        }
    }

    /**
     * Write UTF-8 text to a SAF document URI. `ACTION_CREATE_DOCUMENT` (what
     * the dialog plugin's `save()` runs) creates the file and returns a
     * `content://` URI, which is not a path — `std::fs::write` on it fails and
     * leaves the freshly created 0-byte document behind.
     */
    @Command
    fun write_text_to_uri(invoke: Invoke) {
        val args = invoke.parseArgs(WriteTextToUriArgs::class.java)
        val uriString = args.uri.trim()
        if (uriString.isEmpty()) {
            return invoke.reject("No destination URI provided")
        }

        scope.launch {
            try {
                val stream = openForOverwrite(Uri.parse(uriString))
                    ?: return@launch invoke.reject("Could not open $uriString for writing")
                stream.use { it.write(args.contents.toByteArray(Charsets.UTF_8)) }
                invoke.resolve()
            } catch (e: SecurityException) {
                invoke.reject(e.message ?: "No permission to write to the selected file")
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Failed to write to the selected file")
            }
        }
    }

    /**
     * Fetch the release manifest over Android's own TLS stack. Rust cannot do
     * this here: reqwest verifies through `rustls-platform-verifier`, which
     * needs a JVM handshake this app never performs. Rust parses the body.
     */
    @Command
    fun fetch_update_manifest(invoke: Invoke) {
        scope.launch {
            var connection: HttpURLConnection? = null
            try {
                connection = (URL(LATEST_MANIFEST_URL).openConnection() as HttpURLConnection).apply {
                    requestMethod = "GET"
                    connectTimeout = MANIFEST_TIMEOUT_MS
                    readTimeout = MANIFEST_TIMEOUT_MS
                    // github.com 302s release assets to another host; both
                    // legs are https, so the built-in follower handles it.
                    instanceFollowRedirects = true
                    setRequestProperty("Accept", "application/vnd.github+json")
                    setRequestProperty("User-Agent", "DashBeam-Android")
                }

                val status = connection.responseCode
                if (status !in 200..299) {
                    return@launch invoke.reject("Update manifest request failed ($status)")
                }

                val body = connection.inputStream.use { readBounded(it, MANIFEST_MAX_BYTES) }

                invoke.resolveObject(body)
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Could not reach the update server")
            } finally {
                connection?.disconnect()
            }
        }
    }

    @Command
    fun read_clipboard_text(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                val cm = activity.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                val clip = cm?.primaryClip
                val text = if (clip != null && clip.itemCount > 0) {
                    clip.getItemAt(0)?.coerceToText(activity)?.toString()
                } else {
                    null
                }
                val res = JSObject()
                if (!text.isNullOrEmpty()) {
                    res.put("text", text)
                }
                invoke.resolve(res)
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Failed to read clipboard")
            }
        }
    }

    @Command
    fun write_clipboard_text(invoke: Invoke) {
        val args = invoke.parseArgs(WriteClipboardTextArgs::class.java)
        activity.runOnUiThread {
            try {
                val cm = activity.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                    ?: return@runOnUiThread invoke.reject("Clipboard service unavailable")
                cm.setPrimaryClip(ClipData.newPlainText("DashBeam", args.text))
                invoke.resolve()
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Failed to write clipboard")
            }
        }
    }

    @Command
    fun set_keep_screen_on(invoke: Invoke) {
        val args = invoke.parseArgs(SetKeepScreenOnArgs::class.java)
        activity.runOnUiThread {
            try {
                val window = activity.window
                if (window != null) {
                    if (args.enabled) {
                        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                    } else {
                        window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                    }
                }
                invoke.resolve()
            } catch (e: Exception) {
                invoke.reject(e.message ?: "Failed to update keep-screen-on flag")
            }
        }
    }

    /**
     * "wt" truncates, which matters when the user picks an existing file to
     * overwrite — plain "w" would leave the tail of anything longer behind.
     * Not every documents provider implements the mode, so "w" is the fallback.
     */
    private fun openForOverwrite(uri: Uri): OutputStream? {
        val resolver = activity.contentResolver
        return try {
            resolver.openOutputStream(uri, "wt")
        } catch (_: IllegalArgumentException) {
            resolver.openOutputStream(uri, "w")
        } catch (_: UnsupportedOperationException) {
            resolver.openOutputStream(uri, "w")
        }
    }

    /** Read UTF-8 up to `limit` bytes, failing rather than truncating silently. */
    private fun readBounded(input: InputStream, limit: Int): String {
        val buffer = ByteArrayOutputStream()
        val chunk = ByteArray(8 * 1024)
        while (true) {
            val read = input.read(chunk)
            if (read == -1) break
            if (buffer.size() + read > limit) {
                throw IOException("Update manifest larger than $limit bytes")
            }
            buffer.write(chunk, 0, read)
        }
        return buffer.toString(Charsets.UTF_8.name())
    }

    /**
     * `ACTION_VIEW` intents pointing at a storage folder, most specific first.
     * Two document-URI shapes, because file managers disagree on which they
     * accept — a bare document URI or one built against a tree.
     */
    private fun folderIntents(relativePath: String): List<Intent> {
        if (relativePath.isEmpty()) return emptyList()

        val documentId = "primary:$relativePath"
        val authority = EXTERNAL_STORAGE_AUTHORITY
        val treeUri = DocumentsContract.buildTreeDocumentUri(authority, documentId)

        return listOf(
            DocumentsContract.buildDocumentUriUsingTree(treeUri, documentId),
            DocumentsContract.buildDocumentUri(authority, documentId),
        ).map { uri ->
            Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, DocumentsContract.Document.MIME_TYPE_DIR)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
        }
    }

    /**
     * Fire the first intent something can handle, reporting whether any did.
     * `resolveActivity` is unreliable under API 30 package visibility, so each
     * is simply attempted in turn.
     */
    private fun startFirstResolvable(intents: List<Intent>): Boolean {
        for (intent in intents) {
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            try {
                activity.startActivity(intent)
                return true
            } catch (_: android.content.ActivityNotFoundException) {
                // Try the next, less specific, target.
            }
        }
        return false
    }

    @ActivityCallback
    fun handleDownloadFolderSelection(invoke: Invoke, result: ActivityResult) {
        if (Activity.RESULT_OK != result.resultCode) return invoke.resolve(null)

        val uri = result.data?.data ?: return invoke.resolve(null)

        try {
            activity.contentResolver.takePersistableUriPermission(uri, RW_PERMISSION_FLAGS)

            invoke.resolveObject(
                DownloadFolderSelectionResponse(
                    uri.toString(),
                    uri.extractFolderOsPath(),
                )
            )

            activity.contentResolver.persistedUriPermissions.stream()
                .filter { it.uri != uri }
                .forEach {
                    activity.contentResolver.releasePersistableUriPermission(
                        it.uri,
                        RW_PERMISSION_FLAGS
                    )
                }
        } catch (e: Exception) {
            invoke.reject(e.message)
        }
    }

    @ActivityCallback
    fun handleSendSelection(invoke: Invoke, result: ActivityResult) {
        val args = invoke.parseArgs(SelectorArgs::class.java)
        val channel = args.channel

        if (Activity.RESULT_OK != result.resultCode) return invoke.resolveObject(false)

        val uri = result.data?.data ?: return invoke.resolveObject(false)

        startUriCopy(listOf(uri), channel)
        invoke.resolveObject(true)
    }

    override fun load(webView: WebView) {
        super.load(webView)
        activity.runOnUiThread {
            activity.installImeInsetHandling()
        }
        // Cold start: capture share URI before / as the frontend mounts.
        // Skip wiping file_cache when a share is pending so cleanup cannot race the copy.
        val shareUris = takeShareUris(activity.intent)
        if (shareUris != null) {
            pendingShareBatches.add(shareUris)
            // Notify after the WebView can register plugin listeners (cold-start race).
            webView.post {
                trigger(SHARE_RECEIVED_EVENT, JSObject())
            }
        } else {
            scope.launch {
                activity.cacheDir.resolve("file_cache").deleteRecursively()
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Without this, activity.intent stays the old MAIN launcher intent under singleTask.
        activity.intent = intent

        val uris = takeShareUris(intent) ?: return
        pendingShareBatches.add(uris)
        trigger(SHARE_RECEIVED_EVENT, JSObject())
    }

    override fun onResume() {
        super.onResume()
        // Safety net: if the frontend missed the first event (listener not ready yet),
        // re-advertise any still-unconsumed share when we come to the foreground.
        val uris = takeShareUris(activity.intent) ?: return
        pendingShareBatches.add(uris)
        trigger(SHARE_RECEIVED_EVENT, JSObject())
    }

    override fun onDestroy() {
        jobs.forEach { _, (job, tempFolder) ->
            try {
                job.cancel()
                File(tempFolder).deleteRecursively()
            } catch (_: Exception) {
            }
        }

        scope.cancel()
        super.onDestroy()
    }

    private fun startUriCopy(uris: List<Uri>, channel: Channel) {
        val path = listOf(
            activity.cacheDir.absolutePath,
            "file_cache",
            System.currentTimeMillis().toString(),
        ).joinToString(File.separator)

        val tempFolder = File(path)
        val job = scope.launch(start = CoroutineStart.LAZY) {
            try {
                tempFolder.parentFile?.mkdirs()
                    ?: throw IOException("Unable to create parent folders for ${tempFolder.absolutePath}")

                if (uris.size == 1) {
                    copyUri(activity, uris.single(), tempFolder).collect {
                        channel.send(it.toJSObject())
                    }
                } else {
                    val totalBytes = uris.sumOf { resolveContentLength(activity, it) }
                    channel.send(CopyProgress(0, totalBytes, tempFolder.absolutePath).toJSObject())

                    var copiedBytes = 0L
                    val cachedPaths = mutableListOf<String>()
                    uris.forEachIndexed { index, uri ->
                        var fileBytes = 0L
                        copyUri(activity, uri, tempFolder.resolve(index.toString())).collect { progress ->
                            fileBytes = progress.copiedBytes
                            progress.cachedPath?.takeIf { progress.completed }?.let(cachedPaths::add)
                            channel.send(
                                CopyProgress(
                                    copiedBytes + progress.copiedBytes,
                                    totalBytes,
                                    null,
                                ).toJSObject()
                            )
                        }
                        copiedBytes += fileBytes
                    }

                    channel.send(
                        CopyProgress(
                            copiedBytes,
                            if (totalBytes > 0) totalBytes else copiedBytes,
                            null,
                            cachedPaths,
                            completed = true,
                        ).toJSObject()
                    )
                }
            } catch (e: Exception) {
                tempFolder.deleteRecursively()
                channel.send(
                    JSObject().apply {
                        put("error", e.message ?: "Failed to copy shared file")
                        put("progress", -1.0)
                        put("copiedBytes", "0")
                        put("totalBytes", "0")
                    }
                )
            } finally {
                jobs.remove(channel.id)
            }
        }

        jobs[channel.id] = job to tempFolder.absolutePath
        job.start()
    }

    @Synchronized
    private fun takePendingOrIntentShare(): List<Uri>? {
        return pendingShareBatches.poll() ?: takeShareUris(activity.intent)
    }

    private fun peekShareUris(intent: Intent?): List<Uri>? {
        if (intent == null ||
            (intent.action != Intent.ACTION_SEND && intent.action != Intent.ACTION_SEND_MULTIPLE)
        ) {
            return null
        }
        return extractShareUris(intent).takeIf { it.isNotEmpty() }
    }

    private fun takeShareUris(intent: Intent?): List<Uri>? {
        val uris = peekShareUris(intent) ?: return null
        intent?.action = null
        return uris
    }

    private fun extractShareUris(intent: Intent): List<Uri> {
        val uris = mutableListOf<Uri>()
        parcelableStreamExtras(intent)?.let(uris::addAll)

        when (val stream = intent.extras?.get(Intent.EXTRA_STREAM)) {
            is Uri -> uris.add(stream)
            is String -> if (stream.isNotBlank()) uris.add(Uri.parse(stream))
            is List<*> -> uris.addAll(stream.filterIsInstance<Uri>())
        }

        val clip = intent.clipData
        if (clip != null) {
            repeat(clip.itemCount) { index ->
                clip.getItemAt(index)?.uri?.let(uris::add)
            }
        }

        intent.data?.let(uris::add)

        return uris.distinct().filter { it.scheme == ContentResolver.SCHEME_CONTENT }
    }

    @Suppress("DEPRECATION")
    private fun parcelableStreamExtras(intent: Intent): List<Uri>? {
        return if (intent.action == Intent.ACTION_SEND_MULTIPLE) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
            } else {
                intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
            }
        } else {
            val uri = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
            } else {
                intent.getParcelableExtra(Intent.EXTRA_STREAM) as? Uri
            }
            uri?.let(::listOf)
        }
    }
}

fun Uri.extractFolderOsPath(): String {
    require(DocumentsContract.isTreeUri(this))

    val path = this.path
        ?: throw IOException("Unable to get path from selected download folder uri: $this")
    val baseExternalPath = Environment.getExternalStorageDirectory().path
    return try {
        val docId = DocumentsContract.getTreeDocumentId(this)
        val segments = docId.split(":")
        when {
            "primary" == segments[0] && segments.size > 1 -> "${baseExternalPath}/${segments[1]}"
            "primary" == segments[0] -> baseExternalPath
            segments.size > 1 -> "/storage/${segments[0]}/${segments[1]}"
            else -> "/storage/${segments[0]}/"
        }
    } catch (_: Exception) {
        path
    }
}
