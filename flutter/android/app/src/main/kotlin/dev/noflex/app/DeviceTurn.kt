// SPDX-License-Identifier: AGPL-3.0-only
package dev.noflex.app

import android.content.Context
import android.provider.Settings
import android.view.OrientationEventListener
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel

/**
 * Which way the phone is physically held, whatever the app is laid out in, for
 * the player's fullscreen buttons. See features/player/device_turn.dart.
 */
class DeviceTurn(private val context: Context, messenger: BinaryMessenger) {
    private val channel = MethodChannel(messenger, "dev.noflex.app/orientation")
    private var reported: String? = null

    private val listener = object : OrientationEventListener(context) {
        override fun onOrientationChanged(degrees: Int) {
            if (degrees == ORIENTATION_UNKNOWN) return
            // Only well inside a quarter counts, so a phone held at a slant
            // doesn't flicker between the two.
            val held = when (degrees) {
                in 0..30, in 150..210, in 330..359 -> "portrait"
                in 60..120, in 240..300 -> "landscape"
                else -> return
            }
            if (held == reported) return
            reported = held
            channel.invokeMethod("turned", mapOf("orientation" to held, "autoRotate" to autoRotate()))
        }
    }

    init {
        channel.setMethodCallHandler { call, result ->
            when (call.method) {
                "watch" -> {
                    reported = null
                    if (listener.canDetectOrientation()) listener.enable()
                    result.success(listener.canDetectOrientation())
                }
                "unwatch" -> {
                    listener.disable()
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }
    }

    private fun autoRotate() =
        Settings.System.getInt(context.contentResolver, Settings.System.ACCELEROMETER_ROTATION, 0) == 1

    fun dispose() {
        listener.disable()
        channel.setMethodCallHandler(null)
    }
}
