package com.riars.dj

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.util.AttributeSet
import android.view.View
import kotlin.math.log10
import kotlin.math.max

/** The level of the microphone, from -48 to 0 dB. */
class LevelView(context: Context, attrs: AttributeSet?) : View(context, attrs) {
    private val paint = Paint()
    /** Where each colour starts: amber at -12 dB, red at -6 dB. */
    private val zones = listOf(
        0f to context.getColor(R.color.green),
        0.75f to context.getColor(R.color.amber),
        0.875f to context.getColor(R.color.accent),
    )
    private val empty = context.getColor(R.color.panel)
    private var shown = 0f

    fun show(peak: Float) {
        val level = if (peak > 0f) ((20 * log10(peak) + 48) / 48).coerceIn(0f, 1f) else 0f
        // Up at once, down slowly, as meters do.
        shown = max(level, shown - 0.06f)
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        paint.color = empty
        canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), paint)
        for ((from, color) in zones) {
            if (shown <= from) break
            // The next zone is drawn over this one.
            paint.color = color
            canvas.drawRect(from * width, 0f, shown * width, height.toFloat(), paint)
        }
    }
}
