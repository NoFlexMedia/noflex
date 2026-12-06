// SPDX-License-Identifier: AGPL-3.0-only
package dev.noflex.app

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.drawable.Icon
import android.os.Build
import androidx.annotation.RequiresApi
import io.flutter.FlutterInjector
import kotlin.math.roundToInt

/**
 * Picture-in-picture's skip buttons, saying how far they go: the player's
 * SkipGlyph (lib/widgets/skip_glyph.dart), drawn from the same fonts in the
 * app's Flutter assets and in the same proportions.
 */
@RequiresApi(Build.VERSION_CODES.O)
class SkipIcons(private val context: Context) {
    private val drawn = HashMap<Pair<Int, Boolean>, Icon>()

    // Release builds subset the icon font to the glyphs Dart uses, which keeps
    // these two only while SkipGlyph draws them.
    private val arrows by lazy {
        Typeface.createFromAsset(context.assets, asset("lib/fonts/Phosphor.ttf", "phosphor_icons"))
    }
    private val figures by lazy {
        Typeface.Builder(context.assets, asset("assets/fonts/Inter-Variable.ttf"))
            .setFontVariationSettings("'wght' 700")
            .build()
    }

    fun get(seconds: Int, forward: Boolean): Icon =
        drawn.getOrPut(seconds to forward) { draw(seconds, forward) }

    private fun draw(seconds: Int, forward: Boolean): Icon {
        // Android shows a window button's icon at 24dp.
        val size = 24 * context.resources.displayMetrics.density
        val pixels = size.roundToInt()
        val bitmap = Bitmap.createBitmap(pixels, pixels, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = 0xFFFFFFFF.toInt() }

        // As Flutter's Icon lays a glyph out: a line as tall as the icon, the
        // font's body centred in it, the glyph's advance centred across.
        paint.typeface = arrows
        paint.textSize = size
        val arrow = String(Character.toChars(if (forward) ARROW_CLOCKWISE else ARROW_COUNTER_CLOCKWISE))
        val metrics = paint.fontMetrics
        canvas.drawText(
            arrow,
            (size - paint.measureText(arrow)) / 2,
            (size - metrics.ascent - metrics.descent) / 2,
            paint,
        )

        // SkipGlyph's figures: 30% of the icon, their middle 52% down.
        val figuresSize = size * 0.30f
        paint.typeface = figures
        paint.textSize = figuresSize
        paint.fontFeatureSettings = "'tnum'"
        val text = seconds.toString()
        canvas.drawText(
            text,
            (size - paint.measureText(text)) / 2,
            size * 0.52f + figuresSize * FIGURE_HEIGHT / 2,
            paint,
        )
        return Icon.createWithBitmap(bitmap)
    }

    private fun asset(path: String, packageName: String? = null): String {
        val loader = FlutterInjector.instance().flutterLoader()
        return if (packageName == null) {
            loader.getLookupKeyForAsset(path)
        } else {
            loader.getLookupKeyForAsset(path, packageName)
        }
    }

    private companion object {
        // PhosphorIconsRegular.arrowClockwise and arrowCounterClockwise.
        const val ARROW_CLOCKWISE = 0xe036
        const val ARROW_COUNTER_CLOCKWISE = 0xe038

        /** Inter's figures stand 0.727 em tall. */
        const val FIGURE_HEIGHT = 0.727f
    }
}
