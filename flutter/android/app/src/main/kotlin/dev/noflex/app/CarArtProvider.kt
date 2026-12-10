// SPDX-License-Identifier: AGPL-3.0-only
package dev.noflex.app

import android.content.ContentProvider
import android.content.ContentValues
import android.content.pm.ApplicationInfo
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.util.Base64
import java.io.File
import java.io.FileNotFoundException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/**
 * Pictures for Android Auto's lists. The car reads artwork only from
 * `content://` URIs, so features/music/car/ hands it
 * `content://dev.noflex.app.artwork/<the image's URL, base64url>`, and this
 * fetches the image (with its media token) into the cache and opens it.
 *
 * Only the car's hosts may read: an open provider would fetch any URL for
 * any app on the phone.
 */
class CarArtProvider : ContentProvider() {
    override fun onCreate() = true

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw SecurityException("read only")
        val context = context ?: throw FileNotFoundException()
        val caller = callingPackage
        val debuggable = context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        if (caller !in readers && caller != context.packageName && !(debuggable && caller == "com.android.shell")) {
            throw SecurityException("$caller may not read NoFlex's artwork")
        }
        val url = uri.lastPathSegment?.let { segment ->
            runCatching { String(Base64.decode(segment, Base64.URL_SAFE or Base64.NO_WRAP)) }.getOrNull()
        }
        if (url == null || !(url.startsWith("http://") || url.startsWith("https://"))) {
            throw FileNotFoundException("not an image's URL")
        }
        val folder = File(context.cacheDir, "car-art").apply { mkdirs() }
        val file = File(folder, keyOf(url))
        if (!file.exists() || System.currentTimeMillis() - file.lastModified() > MAX_AGE_MS) {
            fetch(url, folder, file)
            trim(folder)
        }
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    /** The URL without its media token, which changes hourly while the picture doesn't. */
    private fun keyOf(url: String): String {
        val parsed = Uri.parse(url)
        val stable = parsed.buildUpon().clearQuery().apply {
            for (name in parsed.queryParameterNames.sorted()) {
                if (name == "token") continue
                for (value in parsed.getQueryParameters(name)) appendQueryParameter(name, value)
            }
        }.build().toString()
        return MessageDigest.getInstance("SHA-256").digest(stable.toByteArray())
            .joinToString("") { "%02x".format(it) }
    }

    private fun fetch(url: String, folder: File, file: File) {
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.connectTimeout = 8_000
            connection.readTimeout = 15_000
            if (connection.responseCode != HttpURLConnection.HTTP_OK ||
                connection.contentType?.startsWith("image/") != true
            ) {
                if (file.exists()) return
                throw FileNotFoundException("the server has no picture there")
            }
            // Written aside and moved into place, so a reader never sees half a picture.
            val partial = File.createTempFile("art", ".part", folder)
            try {
                connection.inputStream.use { input ->
                    partial.outputStream().use { output ->
                        val buffer = ByteArray(16 * 1024)
                        var total = 0
                        while (true) {
                            val read = input.read(buffer)
                            if (read < 0) break
                            total += read
                            if (total > MAX_BYTES) throw FileNotFoundException("too large")
                            output.write(buffer, 0, read)
                        }
                    }
                }
                if (!partial.renameTo(file)) throw FileNotFoundException("couldn't keep it")
            } finally {
                partial.delete()
            }
        } catch (unreachable: java.io.IOException) {
            // The server away: a picture fetched before still shows.
            if (!file.exists()) throw FileNotFoundException(unreachable.message)
        } finally {
            connection.disconnect()
        }
    }

    private fun trim(folder: File) {
        val files = folder.listFiles()?.filter { it.isFile } ?: return
        if (files.size <= MAX_FILES) return
        files.sortedBy { it.lastModified() }.take(files.size - MAX_FILES).forEach { it.delete() }
    }

    override fun getType(uri: Uri) = "image/*"
    override fun query(uri: Uri, projection: Array<String>?, selection: String?, selectionArgs: Array<String>?, sortOrder: String?): Cursor? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<String>?) = 0

    private companion object {
        /** Android Auto on the phone, and Android Automotive's media app. */
        val readers = setOf("com.google.android.projection.gearhead", "com.android.car.media")
        const val MAX_AGE_MS = 7L * 24 * 60 * 60 * 1000
        const val MAX_BYTES = 8 * 1024 * 1024
        const val MAX_FILES = 400
    }
}
