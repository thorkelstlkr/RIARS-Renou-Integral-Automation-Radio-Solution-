package com.riars.dj

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.view.GestureDetector
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.widget.Button
import android.widget.FrameLayout
import android.widget.GridLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TableLayout
import android.widget.TableRow
import android.widget.TextView
import kotlin.math.abs

/**
 * What to do and what not to, before anything else: five pages, read one after another.
 * Until the last one is reached the app does not go on, and it comes back when its text
 * changes.
 */
class WelcomeActivity : Activity() {
    companion object {
        /** Raise it when the pages change, so everybody reads them again. */
        private const val VERSION = 1
        private const val PREFS = "riars_dj"
        private const val READ = "tips_read"

        fun needed(context: Context) =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getInt(READ, 0) < VERSION

        fun show(context: Context) = context.startActivity(Intent(context, WelcomeActivity::class.java))
    }

    private lateinit var page: FrameLayout
    private lateinit var dots: TextView
    private lateinit var back: Button
    private lateinit var next: Button
    private lateinit var gestures: GestureDetector
    private val pages = listOf(::headphones, ::connections, ::conditions, ::comparison, ::buttons)
    private var shown = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.welcome)
        page = findViewById(R.id.page)
        dots = findViewById(R.id.dots)
        back = findViewById(R.id.back)
        next = findViewById(R.id.next)
        shown = savedInstanceState?.getInt("page")?.coerceIn(pages.indices) ?: 0
        back.setOnClickListener { turn(-1) }
        next.setOnClickListener { if (shown == pages.lastIndex) done() else turn(1) }
        gestures = GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onFling(e1: MotionEvent?, e2: MotionEvent, vx: Float, vy: Float): Boolean {
                if (abs(vx) < 800 || abs(vx) < abs(vy) * 2) return false
                val ahead = if (page.layoutDirection == View.LAYOUT_DIRECTION_RTL) vx > 0 else vx < 0
                turn(if (ahead) 1 else -1)
                return true
            }
        })
        show()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt("page", shown)
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        gestures.onTouchEvent(event)
        return super.dispatchTouchEvent(event)
    }

    @Deprecated("Back still turns the pages on every Android version we support")
    override fun onBackPressed() {
        when {
            shown > 0 -> turn(-1)
            // Not read yet: leaving the pages leaves the app.
            needed(this) -> finishAffinity()
            else -> finish()
        }
    }

    private fun done() {
        getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putInt(READ, VERSION).apply()
        finish()
    }

    private fun turn(by: Int) {
        val to = (shown + by).coerceIn(pages.indices)
        if (to == shown) return
        shown = to
        show()
    }

    private fun show() {
        page.removeAllViews()
        page.addView(pages[shown]())
        dots.text = pages.indices.joinToString(" ") { if (it == shown) "●" else "○" }
        dots.contentDescription = getString(R.string.page_of, shown + 1, pages.size)
        back.visibility = if (shown == 0) View.INVISIBLE else View.VISIBLE
        next.setText(if (shown == pages.lastIndex) R.string.got_it else R.string.next)
        (page.parent as View).scrollTo(0, 0)
        page.getChildAt(0).sendAccessibilityEvent(android.view.accessibility.AccessibilityEvent.TYPE_VIEW_FOCUSED)
    }

    private fun headphones() = column(
        row(icon(R.drawable.ic_headphones, 80), icon(R.drawable.ic_mic, 64), icon(R.drawable.ic_check, 48)),
        row(icon(R.drawable.ic_speaker_off, 64), icon(R.drawable.ic_cross, 48)),
        title(R.string.tip1_title),
        text(R.string.tip1_body),
    )

    private fun connections() = column(
        title(R.string.tip2_title),
        LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            addView(way(R.drawable.ic_broadcast, R.string.link_dj, R.string.tip2_dj), weighted(end = 6))
            addView(way(R.drawable.ic_conversation, R.string.link_reporter, R.string.tip2_reporter), weighted(start = 6))
        },
    )

    private fun way(drawing: Int, name: Int, about: Int) = column(
        icon(drawing, 48),
        TextView(this).apply {
            setText(name)
            textSize = 18f
            setTextColor(getColor(R.color.text))
            gravity = Gravity.CENTER
            setPadding(0, dp(8), 0, dp(8))
        },
        TextView(this).apply {
            setText(about)
            textSize = 14f
            setTextColor(getColor(R.color.text_secondary))
            setLineSpacing(0f, 1.15f)
        },
    ).apply {
        background = panel()
        setPadding(dp(14), dp(16), dp(14), dp(16))
    }

    private fun conditions() = column(
        title(R.string.tip3_title),
        item(R.drawable.ic_signal, R.string.tip3_signal),
        item(R.drawable.ic_plug, R.string.tip3_battery),
        item(R.drawable.ic_moon, R.string.tip3_calls),
    )

    private fun item(drawing: Int, about: Int) = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, dp(12), 0, dp(12))
        addView(icon(drawing, 40))
        addView(text(about).apply { setPadding(dp(16), 0, 0, 0) }, LinearLayout.LayoutParams(0, -2, 1f))
    }

    private fun comparison() = column(
        title(R.string.tip4_title),
        text(R.string.tip4_body),
        TableLayout(this).apply {
            setColumnStretchable(0, true)
            setColumnShrinkable(0, true)
            setPadding(0, dp(16), 0, 0)
            addView(TableRow(this@WelcomeActivity).apply {
                // A plain View would take all the height left; an empty text takes none.
                addView(TextView(context))
                addView(icon(R.drawable.ic_phone, 32).apply { contentDescription = getString(R.string.phone) }, cell())
                addView(icon(R.drawable.ic_laptop, 32).apply { contentDescription = getString(R.string.desktop) }, cell())
            })
            for (line in resources.getStringArray(R.array.tip4_rows)) {
                val (marks, what) = line.split('|', limit = 2)
                addView(TableRow(this@WelcomeActivity).apply {
                    gravity = Gravity.CENTER_VERTICAL
                    addView(text(0).apply { this.text = what; setPadding(0, dp(10), dp(8), dp(10)) })
                    for (mark in marks) addView(answer(mark == '1'), cell())
                })
            }
        },
    )

    private fun answer(yes: Boolean) = icon(if (yes) R.drawable.ic_check else R.drawable.ic_cross, 28).apply {
        contentDescription = getString(if (yes) R.string.yes else R.string.no)
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_YES
    }

    private fun cell() = TableRow.LayoutParams(dp(64), -2)

    private fun buttons() = column(
        GridLayout(this).apply {
            columnCount = 3
            val colors = resources.getStringArray(R.array.colors).map { android.graphics.Color.parseColor(it.substringBefore('|')) }
            for (n in 0 until 12) {
                addView(View(context).apply {
                    // Four sounding at once, as many as can.
                    background = panel(if (n in listOf(0, 4, 6, 10)) colors[n % colors.size] else null)
                }, GridLayout.LayoutParams().apply { width = dp(56); height = dp(36); setMargins(dp(4), dp(4), dp(4), dp(4)) })
            }
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            layoutParams = LinearLayout.LayoutParams(-2, -2)
        },
        title(R.string.tip5_title),
        text(R.string.tip5_body).apply { gravity = Gravity.START },
    )

    private fun column(vararg views: View) = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        gravity = Gravity.CENTER_HORIZONTAL
        for (view in views) {
            // A size of its own (a drawing) is kept; the rest take the whole width.
            val params = view.layoutParams as? LinearLayout.LayoutParams ?: LinearLayout.LayoutParams(-1, -2)
            addView(view, params.apply { gravity = Gravity.CENTER_HORIZONTAL })
        }
    }

    private fun row(vararg views: View) = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER
        setPadding(0, dp(8), 0, dp(8))
        for (view in views) addView(view)
    }

    private fun icon(drawing: Int, size: Int) = ImageView(this).apply {
        setImageResource(drawing)
        layoutParams = LinearLayout.LayoutParams(dp(size), dp(size)).apply { setMargins(dp(8), 0, dp(8), 0) }
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    private fun title(words: Int) = TextView(this).apply {
        setText(words)
        textSize = 24f
        setTextColor(getColor(R.color.text))
        gravity = Gravity.CENTER
        setPadding(0, dp(24), 0, dp(16))
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) isAccessibilityHeading = true
    }

    private fun text(words: Int) = TextView(this).apply {
        if (words != 0) setText(words)
        textSize = 16f
        setTextColor(getColor(R.color.text_secondary))
        setLineSpacing(0f, 1.2f)
    }

    private fun weighted(start: Int = 0, end: Int = 0) =
        LinearLayout.LayoutParams(0, -2, 1f).apply { marginStart = dp(start); marginEnd = dp(end) }

    private fun panel(color: Int? = null) = GradientDrawable().apply {
        cornerRadius = dp(12).toFloat()
        setColor(color ?: getColor(R.color.panel))
    }

    private fun dp(value: Int) = (value * resources.displayMetrics.density).toInt()
}
