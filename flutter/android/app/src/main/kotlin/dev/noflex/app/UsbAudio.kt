// SPDX-License-Identifier: AGPL-3.0-only
package dev.noflex.app

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioMixerAttributes
import android.os.Build
import androidx.annotation.RequiresApi
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel

/**
 * Bit-perfect music to a USB DAC, Android 14's mixer behaviour for it
 * (features/music/engine/usb_bit_perfect.dart). The mixer steps aside for
 * media only while the preferred attributes match the stream's format, so
 * they're set again whenever the track's rate changes.
 */
class UsbAudio(context: Context, messenger: BinaryMessenger) {
    private val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private var preferred: AudioDeviceInfo? = null

    private val media = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_MEDIA)
        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
        .build()

    init {
        MethodChannel(messenger, "dev.noflex.app/usb_audio").setMethodCallHandler { call, result ->
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                result.success(if (call.method == "bitPerfectOutputs") emptyList<Any>() else false)
                return@setMethodCallHandler
            }
            when (call.method) {
                "bitPerfectOutputs" -> result.success(outputs())
                "setBitPerfect" -> result.success(
                    prefer(call.argument<Int>("deviceId") ?: -1, call.argument<Int>("sampleRate") ?: 0),
                )
                "clearBitPerfect" -> result.success(clear())
                else -> result.notImplemented()
            }
        }
    }

    @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
    private fun bitPerfect(device: AudioDeviceInfo): List<AudioMixerAttributes> =
        audio.getSupportedMixerAttributes(device).filter {
            it.mixerBehavior == AudioMixerAttributes.MIXER_BEHAVIOR_BIT_PERFECT
        }

    @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
    private fun usbOutputs(): List<AudioDeviceInfo> =
        audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).filter {
            it.type == AudioDeviceInfo.TYPE_USB_DEVICE || it.type == AudioDeviceInfo.TYPE_USB_HEADSET
        }

    @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
    private fun outputs(): List<Map<String, Any>> = usbOutputs().mapNotNull { device ->
        val modes = bitPerfect(device)
        if (modes.isEmpty()) return@mapNotNull null
        mapOf(
            "id" to device.id,
            "name" to device.productName.toString(),
            "rates" to modes.map { it.format.sampleRate }.distinct().sorted(),
        )
    }

    /** The bit-perfect mode at [rate], float first, then the deepest integer. */
    @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
    private fun prefer(deviceId: Int, rate: Int): Boolean {
        val device = usbOutputs().firstOrNull { it.id == deviceId } ?: return false
        val rank = listOf(
            AudioFormat.ENCODING_PCM_FLOAT,
            AudioFormat.ENCODING_PCM_32BIT,
            AudioFormat.ENCODING_PCM_24BIT_PACKED,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        val mode = bitPerfect(device)
            .filter { it.format.sampleRate == rate && it.format.encoding in rank }
            .minByOrNull { rank.indexOf(it.format.encoding) } ?: return false
        val done = audio.setPreferredMixerAttributes(media, device, mode)
        if (done) preferred = device
        return done
    }

    @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
    private fun clear(): Boolean {
        val device = preferred ?: return true
        preferred = null
        return audio.clearPreferredMixerAttributes(media, device)
    }
}
