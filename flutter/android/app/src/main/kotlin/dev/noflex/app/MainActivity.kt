// SPDX-License-Identifier: AGPL-3.0-only
package dev.noflex.app

import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.res.Configuration
import android.graphics.Rect
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Rational
import android.view.WindowManager
import androidx.annotation.RequiresApi
import androidx.lifecycle.Lifecycle
import com.ryanheise.audioservice.AudioServiceActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executors
import kotlin.math.roundToInt

/**
 * Picture-in-picture, which Flutter has no API for. See services/pip_service.dart.
 * An AudioServiceActivity, so the playing notification and the activity share
 * one engine (services/media_session.dart).
 */
class MainActivity : AudioServiceActivity() {
    private var channel: MethodChannel? = null
    private var turn: DeviceTurn? = null
    private var playing = false
    private var canPause = false
    private var canSeek = false
    private var step = 10
    private var aspect = Rational(16, 9)

    /** "Upload to NoFlex" from other apps: files copied in, for Photos. */
    private var shareChannel: MethodChannel? = null
    private var shared = mutableListOf<String>()
    private val copying = Executors.newSingleThreadExecutor()

    /** The box the picture is drawn in, centred at its own shape. */
    private var box: Rect? = null

    private var skipIcons: SkipIcons? = null

    /** The window's buttons come back here, from the system. */
    private val buttons = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            channel?.invokeMethod("action", intent.getStringExtra(EXTRA_ACTION))
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val filter = IntentFilter(ACTION_BUTTON)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            registerReceiver(buttons, filter, Context.RECEIVER_NOT_EXPORTED)
        } else {
            registerReceiver(buttons, filter)
        }
        receiveShare(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        receiveShare(intent)
    }

    /**
     * What another app shares is only lent for as long as the intent lives,
     * so it's copied into the cache, off the main thread, and handed to Dart.
     */
    private fun receiveShare(intent: Intent?) {
        val uris: List<Uri> = when (intent?.action) {
            Intent.ACTION_SEND -> listOfNotNull(streamOf(intent))
            Intent.ACTION_SEND_MULTIPLE -> streamsOf(intent)
            else -> return
        }
        if (uris.isEmpty()) return
        // Handled once, not again when the activity is recreated.
        intent?.action = null
        copying.execute {
            val folder = File(cacheDir, "shared").apply { mkdirs() }
            val paths = uris.mapNotNull { uri ->
                runCatching {
                    val name = displayName(uri) ?: uri.lastPathSegment ?: "shared"
                    val target = File(folder, "${System.nanoTime()}-${name.replace('/', '_')}")
                    contentResolver.openInputStream(uri)?.use { input ->
                        target.outputStream().use { input.copyTo(it) }
                    } ?: return@runCatching null
                    target.path
                }.getOrNull()
            }
            runOnUiThread {
                shared.addAll(paths)
                shareChannel?.invokeMethod("shared", null)
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun streamOf(intent: Intent): Uri? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            intent.getParcelableExtra(Intent.EXTRA_STREAM)
        }

    @Suppress("DEPRECATION")
    private fun streamsOf(intent: Intent): List<Uri> =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
        } ?: emptyList()

    private fun displayName(uri: Uri): String? =
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) cursor.getString(0) else null
        }

    override fun onDestroy() {
        turn?.dispose()
        copying.shutdown()
        unregisterReceiver(buttons)
        super.onDestroy()
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        turn = DeviceTurn(this, flutterEngine.dartExecutor.binaryMessenger)
        UsbAudio(this, flutterEngine.dartExecutor.binaryMessenger)
        shareChannel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "dev.noflex.app/share").also {
            it.setMethodCallHandler { call, result ->
                if (call.method == "take") {
                    result.success(shared.toList())
                    shared.clear()
                } else {
                    result.notImplemented()
                }
            }
        }
        // Whether backup may run when it's set to wait for charging.
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "dev.noflex.app/power").setMethodCallHandler { call, result ->
            if (call.method == "isCharging") {
                result.success((getSystemService(Context.BATTERY_SERVICE) as BatteryManager).isCharging)
            } else {
                result.notImplemented()
            }
        }
        // The Locked Folder keeps itself out of screenshots, recordings and
        // the recent-apps preview while it's open.
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "dev.noflex.app/secure").setMethodCallHandler { call, result ->
            if (call.method == "setSecure") {
                if (call.arguments == true) {
                    window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                } else {
                    window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                }
                result.success(null)
            } else {
                result.notImplemented()
            }
        }
        channel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "dev.noflex.app/pip").also {
            it.setMethodCallHandler { call, result ->
                when (call.method) {
                    "update" -> {
                        playing = call.argument<Boolean>("playing") ?: false
                        canPause = call.argument<Boolean>("canPause") ?: false
                        canSeek = call.argument<Boolean>("canSeek") ?: false
                        step = call.argument<Int>("step") ?: 10
                        aspect = clampAspect(call.argument<Int>("width") ?: 16, call.argument<Int>("height") ?: 9)
                        // In the window the app is laid out small, so where the
                        // picture is there says nothing about where it'll be.
                        if (!isInPictureInPictureMode) {
                            box = call.argument<List<Int>>("box")?.let { r -> Rect(r[0], r[1], r[2], r[3]) }
                        }
                        apply()
                        result.success(null)
                    }
                    "enter" -> {
                        enter()
                        result.success(null)
                    }
                    else -> result.notImplemented()
                }
            }
        }
    }

    // Android refuses ratios outside 1:2.39 to 2.39:1.
    private fun clampAspect(width: Int, height: Int): Rational {
        if (width <= 0 || height <= 0) return Rational(16, 9)
        val ratio = width.toDouble() / height
        return when {
            ratio > 2.39 -> Rational(239, 100)
            ratio < 1 / 2.39 -> Rational(100, 239)
            else -> Rational(width, height)
        }
    }

    @RequiresApi(Build.VERSION_CODES.O)
    private fun params(): PictureInPictureParams {
        val builder = PictureInPictureParams.Builder()
            .setAspectRatio(aspect)
            .setActions(actions())
        hint()?.let { builder.setSourceRectHint(it) }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setAutoEnterEnabled(playing)
            builder.setSeamlessResizeEnabled(false)
        }
        return builder.build()
    }

    /**
     * Where the window grows out of: the picture, at exactly the window's
     * shape. Android only animates from a picture bigger than the window it
     * opens, and shrinks the whole app otherwise, so a small one (the mini
     * player's) takes in a little of what's around it.
     */
    private fun hint(): Rect? {
        val box = box?.takeIf { !it.isEmpty } ?: return null
        val ratio = aspect.toFloat()
        var width = box.width().toFloat()
        var height = width / ratio
        if (height > box.height()) {
            height = box.height().toFloat()
            width = height * ratio
        }
        // The window's short side: the larger of 108dp and 23% of the
        // screen's, as Android sizes it, with some room for a device that
        // sizes it a little bigger.
        val metrics = resources.displayMetrics
        val short = maxOf(108 * metrics.density, 0.23f * minOf(metrics.widthPixels, metrics.heightPixels)) * 1.08f
        val least = if (ratio >= 1) short / height else short / width
        val scale = maxOf(1f, least)
        width *= scale
        height *= scale
        val screenWidth = metrics.widthPixels.toFloat()
        val screenHeight = metrics.heightPixels.toFloat()
        if (width > screenWidth || height > screenHeight) return null
        val left = (box.exactCenterX() - width / 2).coerceIn(0f, screenWidth - width)
        val top = (box.exactCenterY() - height / 2).coerceIn(0f, screenHeight - height)
        return Rect(left.roundToInt(), top.roundToInt(), (left + width).roundToInt(), (top + height).roundToInt())
    }

    /** Back a step, play or pause, forward a step: what the title allows. */
    @RequiresApi(Build.VERSION_CODES.O)
    private fun actions(): List<RemoteAction> = buildList {
        val skips = skipIcons ?: SkipIcons(this@MainActivity).also { skipIcons = it }
        if (canSeek) add(button("back", skips.get(step, forward = false), "Back $step seconds", 1))
        if (canPause) {
            val (icon, title) = if (playing) R.drawable.pip_pause to "Pause" else R.drawable.pip_play to "Play"
            add(button("toggle", Icon.createWithResource(this@MainActivity, icon), title, 2))
        }
        if (canSeek) add(button("forward", skips.get(step, forward = true), "Forward $step seconds", 3))
    }

    @RequiresApi(Build.VERSION_CODES.O)
    private fun button(name: String, icon: Icon, title: String, code: Int): RemoteAction {
        val intent = Intent(ACTION_BUTTON).setPackage(packageName).putExtra(EXTRA_ACTION, name)
        val pending = PendingIntent.getBroadcast(
            this,
            code,
            intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return RemoteAction(icon, title, title, pending)
    }

    // Kept current on every change: Android 12+ enters by itself from them, and
    // the buttons change while the window is up.
    private fun apply() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) setPictureInPictureParams(params())
    }

    private fun enter() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) enterPictureInPictureMode(params())
    }

    // Android 12+ enters by itself from setAutoEnterEnabled.
    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (playing && Build.VERSION.SDK_INT < Build.VERSION_CODES.S) enter()
    }

    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        // Closing the window stops the activity before it leaves the mode;
        // opening it back up resumes it.
        if (!isInPictureInPictureMode && lifecycle.currentState == Lifecycle.State.CREATED) {
            channel?.invokeMethod("dismissed", null)
        }
        channel?.invokeMethod("changed", isInPictureInPictureMode)
    }

    private companion object {
        const val ACTION_BUTTON = "dev.noflex.app.PIP_BUTTON"
        const val EXTRA_ACTION = "action"
    }
}
