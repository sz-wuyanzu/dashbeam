package com.dashbeam.plugin.native_utils

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.net.Uri
import android.os.Build
import androidx.exifinterface.media.ExifInterface
import java.io.File
import java.io.FileOutputStream

private val HEIC_EXTENSIONS = setOf("heic", "heif")
private val HEIC_MIME_TYPES = setOf("image/heic", "image/heif", "image/heic-sequence", "image/heif-sequence")

fun isHeicImage(context: Context, uri: Uri, displayName: String): Boolean {
    val mime = try {
        context.contentResolver.getType(uri)?.lowercase()
    } catch (_: Exception) {
        null
    }
    if (mime != null && mime in HEIC_MIME_TYPES) return true
    val ext = displayName.substringAfterLast('.', "").lowercase()
    return ext in HEIC_EXTENSIONS
}

/**
 * Decodes a HEIC/HEIF image URI (with orientation baked in) and writes it as a
 * JPEG into [destination]. Returns the output JPEG file, or null if decoding
 * is unavailable so the caller can fall back to copying the original bytes.
 */
fun transcodeHeicToJpeg(
    context: Context,
    uri: Uri,
    destination: File,
    displayName: String,
    quality: Int = 90,
): File? {
    val bitmap = try {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            val source = ImageDecoder.createSource(context.contentResolver, uri)
            ImageDecoder.decodeBitmap(source) { decoder, _, _ ->
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                decoder.isMutableRequired = false
            }
        } else {
            val raw = context.contentResolver.openInputStream(uri)?.use { stream ->
                BitmapFactory.decodeStream(stream)
            } ?: return null
            applyLegacyExifOrientation(context, uri, raw)
        }
    } catch (_: Exception) {
        return null
    }

    return try {
        destination.mkdirs()
        val stem = displayName.substringBeforeLast('.').ifBlank { "photo-${System.currentTimeMillis()}" }
        val target = File(destination, "$stem.jpg")
        FileOutputStream(target).use { out ->
            if (!bitmap.compress(Bitmap.CompressFormat.JPEG, quality, out)) {
                target.delete()
                return null
            }
        }
        target
    } finally {
        bitmap.recycle()
    }
}

private fun applyLegacyExifOrientation(context: Context, uri: Uri, bitmap: Bitmap): Bitmap {
    val orientation = try {
        context.contentResolver.openInputStream(uri)?.use { stream ->
            ExifInterface(stream).getAttributeInt(
                ExifInterface.TAG_ORIENTATION,
                ExifInterface.ORIENTATION_NORMAL,
            )
        } ?: ExifInterface.ORIENTATION_NORMAL
    } catch (_: Exception) {
        ExifInterface.ORIENTATION_NORMAL
    }

    val matrix = Matrix()
    when (orientation) {
        ExifInterface.ORIENTATION_ROTATE_90 -> matrix.postRotate(90f)
        ExifInterface.ORIENTATION_ROTATE_180 -> matrix.postRotate(180f)
        ExifInterface.ORIENTATION_ROTATE_270 -> matrix.postRotate(270f)
        ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> matrix.postScale(-1f, 1f)
        ExifInterface.ORIENTATION_FLIP_VERTICAL -> matrix.postScale(1f, -1f)
        ExifInterface.ORIENTATION_TRANSPOSE -> {
            matrix.postRotate(90f)
            matrix.postScale(-1f, 1f)
        }
        ExifInterface.ORIENTATION_TRANSVERSE -> {
            matrix.postRotate(270f)
            matrix.postScale(-1f, 1f)
        }
        else -> return bitmap
    }

    return try {
        val rotated = Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
        if (rotated !== bitmap) bitmap.recycle()
        rotated
    } catch (_: Exception) {
        bitmap
    }
}
