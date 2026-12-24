package com.riars.dj

import android.app.Activity
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.OpenableColumns
import android.text.InputFilter
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.GridLayout
import android.widget.LinearLayout
import android.widget.RadioButton
import android.widget.RadioGroup
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.TextView
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors

/** Slow work on the buttons (reading, copying, decoding), one at a time, off the screen. */
private object Studio {
    val worker = Executors.newSingleThreadExecutor()
    /** The saved buttons were read once in this process. */
    var loaded = false
    /** A job is waiting or running: no second edit meanwhile. */
    @Volatile var busy = false
    /** Raised after every job, so a screen made meanwhile also shows the result. */
    @Volatile var done = 0
}

/**
 * The twelve buttons, the microphone switch and the meter on air, on the main screen. A
 * touch plays a button; holding it changes it. Rust keeps the buttons and checks them.
 */
class ConsolePanel(private val activity: Activity, root: View) {
    companion object {
        const val PICK = 7
        private const val SLOTS = 12
        private const val MAX_NAME = 40
        private const val MIN_GAIN = -20
        private const val MAX_GAIN = 6
        private const val MARGIN_BYTES = 200L * 1024 * 1024
        private const val MAX_COPY_BYTES = 100L * 1024 * 1024
        private val MODES = listOf("Once", "Loop", "Bed")
    }

    private val main = Handler(Looper.getMainLooper())
    private val grid: GridLayout = root.findViewById(R.id.grid)
    private val mic: Button = root.findViewById(R.id.mic)
    private val stopAll: Button = root.findViewById(R.id.stop_all)
    private val airLevel: LevelView = root.findViewById(R.id.air_level)
    private val note: TextView = root.findViewById(R.id.console_note)
    private val colors = activity.resources.getStringArray(R.array.colors).map { it.split('|', limit = 2) }
    private val tiles = List(SLOTS) { slot -> tile(slot) }
    private var buttons = arrayOfNulls<JSONObject>(SLOTS)
    private var playing = 0L
    private var refused = -1L
    private var micOpen = true
    private var seen = -1
    private var message = ""
    private var messageUntil = 0L
    private var headphones = true
    private var turn = 0

    /** What the open edit window has chosen. */
    private var picked: Uri? = null
    private var pickedName = ""
    private var pickedLabel: TextView? = null
    private var pickedFill: ((String) -> Unit)? = null
    /** The slot of the open edit window and what it says now. */
    private var editing: (() -> JSONObject)? = null
    /** An edit window to open again, once the buttons are here. */
    private var unfinished: JSONObject? = null

    init {
        mic.setOnClickListener { runCatching { Native.setMic(!micOpen) }.onFailure { say(it.message) } }
        stopAll.setOnClickListener { runCatching { Native.stopAll() }.onFailure { say(it.message) } }
        if (!Studio.loaded) {
            Studio.loaded = true
            work({ Native.loadButtons() }) { warnings ->
                val list = JSONArray(warnings)
                if (list.length() > 0) {
                    say(activity.getString(R.string.console_warnings, List(list.length()) { list.getString(it) }.joinToString(" ")), 10_000)
                }
            }
        }
    }

    private fun tile(slot: Int) = Button(activity).apply {
        isAllCaps = false
        textSize = 15f
        maxLines = 2
        setOnClickListener { touch(slot) }
        setOnLongClickListener { edit(slot); true }
        grid.addView(this, GridLayout.LayoutParams(GridLayout.spec(slot / 3), GridLayout.spec(slot % 3, 1f)).apply {
            width = 0
            height = dp(64)
            setMargins(dp(4), dp(4), dp(4), dp(4))
        })
    }

    /** Every 100 ms, with what `Native.status` says. */
    fun update(status: JSONObject, onAir: Boolean) {
        if (seen != Studio.done && !Studio.busy) {
            seen = Studio.done
            showButtons()
        }
        val again = unfinished
        if (again != null && seen >= 0 && !Studio.busy) {
            unfinished = null
            edit(again.getInt("slot"), again)
        }
        val console = status.getJSONObject("console")
        val nowPlaying = console.getLong("playing")
        if (nowPlaying != playing) {
            playing = nowPlaying
            tiles.indices.forEach(::paint)
        }
        val nowRefused = console.getLong("refused")
        if (refused >= 0 && nowRefused > refused) say(activity.getString(R.string.console_full))
        refused = nowRefused
        micOpen = console.getBoolean("mic_open")
        change(mic, activity.getString(if (micOpen) R.string.mic_open else R.string.mic_closed))
        mic.backgroundTintList = ColorStateList.valueOf(activity.getColor(if (micOpen) R.color.accent else R.color.panel))
        airLevel.show(if (onAir) console.getDouble("air_peak").toFloat() else 0f)
        stopAll.isEnabled = onAir
        stopAll.alpha = if (onAir) 1f else 0.4f
        // Asking goes to another process: once a second is enough.
        if (turn++ % 10 == 0) headphones = headphonesIn()
        change(
            note,
            when {
                Studio.busy -> activity.getString(R.string.console_loading)
                SystemClock.elapsedRealtime() < messageUntil -> message
                onAir && !headphones -> activity.getString(R.string.console_no_headphones)
                else -> ""
            },
        )
    }

    private fun touch(slot: Int) {
        when {
            buttons[slot] == null -> edit(slot)
            AirService.since == 0L -> say(activity.getString(R.string.console_off_air))
            else -> runCatching { Native.press(slot) }.onFailure { say(it.message) }
        }
    }

    private fun showButtons() {
        val list = JSONArray(Native.buttons())
        buttons = arrayOfNulls(SLOTS)
        for (n in 0 until list.length()) {
            val button = list.getJSONObject(n)
            val slot = button.getInt("slot")
            if (slot in 0 until SLOTS) buttons[slot] = button
        }
        tiles.indices.forEach(::paint)
    }

    private fun paint(slot: Int) {
        val tile = tiles[slot]
        val button = buttons[slot]
        val color = button?.let { runCatching { Color.parseColor(it.getString("color")) }.getOrNull() }
            ?: activity.getColor(R.color.panel)
        tile.background = GradientDrawable().apply {
            cornerRadius = dp(12).toFloat()
            setColor(color)
            if (playing and (1L shl slot) != 0L) setStroke(dp(4), activity.getColor(R.color.text))
        }
        // Dark letters on light colours, light ones on dark.
        val light = Color.luminance(color) > 0.35f
        tile.setTextColor(if (button != null && light) Color.BLACK else activity.getColor(R.color.text))
        if (button == null) {
            tile.text = "+"
            tile.contentDescription = activity.getString(R.string.button_empty, slot + 1)
            return
        }
        val name = button.getString("name")
        val mode = when (button.getString("mode")) {
            "Loop" -> activity.getString(R.string.mode_loop_short)
            "Bed" -> activity.getString(R.string.mode_bed_short)
            else -> null
        }
        tile.text = if (mode == null) name else "$name\n$mode"
        tile.contentDescription = null
    }

    /** The open edit window, or the one still waiting to open again, as text to keep. */
    fun draft(): String? = (editing?.invoke() ?: unfinished)?.toString()

    fun restore(draft: String) {
        unfinished = runCatching { JSONObject(draft) }.getOrNull()?.takeIf { it.optInt("slot", -1) in 0 until SLOTS }
    }

    /** The window to change a button; [draft] is what was in it before Android closed it. */
    private fun edit(slot: Int, draft: JSONObject? = null) {
        if (Studio.busy) {
            say(activity.getString(R.string.console_busy))
            return
        }
        val current = buttons[slot]
        val look = draft ?: current
        picked = draft?.optString("uri")?.takeIf { it.isNotEmpty() }?.let(Uri::parse)
        pickedName = draft?.optString("sound") ?: ""
        val form = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(24), dp(8), dp(24), 0)
        }
        val name = EditText(activity).apply {
            setText(look?.getString("name") ?: "")
            hint = activity.getString(R.string.button_name)
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            filters = arrayOf(InputFilter.LengthFilter(MAX_NAME))
            isSingleLine = true
            minHeight = dp(48)
            importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
        }
        form.addView(label(R.string.button_name))
        form.addView(name)

        var color = look?.getString("color") ?: colors[slot % colors.size][0]
        val swatches = LinearLayout(activity).apply { orientation = LinearLayout.HORIZONTAL }
        fun paintSwatches() {
            for (n in 0 until swatches.childCount) {
                val view = swatches.getChildAt(n)
                val hex = colors[n][0]
                view.background = GradientDrawable().apply {
                    shape = GradientDrawable.OVAL
                    setColor(Color.parseColor(hex))
                    if (hex.equals(color, ignoreCase = true)) setStroke(dp(3), activity.getColor(R.color.text))
                }
                view.isSelected = hex.equals(color, ignoreCase = true)
            }
        }
        for ((hex, title) in colors) {
            swatches.addView(View(activity).apply {
                contentDescription = title
                setOnClickListener { color = hex; paintSwatches() }
            }, LinearLayout.LayoutParams(dp(36), dp(36)).apply { marginEnd = dp(6) })
        }
        paintSwatches()
        form.addView(label(R.string.button_color))
        form.addView(swatches)

        val volume = label(0)
        val gain = SeekBar(activity).apply {
            max = MAX_GAIN - MIN_GAIN
            progress = (look?.getDouble("gain_db")?.toInt() ?: 0).coerceIn(MIN_GAIN, MAX_GAIN) - MIN_GAIN
            minimumHeight = dp(48)
        }
        fun showVolume() {
            volume.text = activity.getString(R.string.button_volume, gain.progress + MIN_GAIN)
            gain.contentDescription = volume.text
        }
        gain.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(bar: SeekBar?, value: Int, user: Boolean) = showVolume()
            override fun onStartTrackingTouch(bar: SeekBar?) = Unit
            override fun onStopTrackingTouch(bar: SeekBar?) = Unit
        })
        showVolume()
        form.addView(volume)
        form.addView(gain)

        val modes = RadioGroup(activity)
        val ids = listOf(R.string.mode_once, R.string.mode_loop, R.string.mode_bed).map { words ->
            View.generateViewId().also { id ->
                modes.addView(RadioButton(activity).apply {
                    this.id = id
                    setText(words)
                    minHeight = dp(48)
                })
            }
        }
        modes.check(ids[MODES.indexOf(look?.getString("mode") ?: "Once").coerceAtLeast(0)])
        form.addView(label(R.string.button_mode))
        form.addView(modes)

        val sound = label(if (current == null) R.string.button_no_sound else R.string.button_keeps)
        if (picked != null) sound.text = activity.getString(R.string.button_new_sound, pickedName)
        pickedLabel = sound
        pickedFill = { chosen -> if (name.text.isBlank()) name.setText(chosen.substringBeforeLast('.').trim().take(MAX_NAME)) }
        form.addView(sound)
        form.addView(Button(activity).apply {
            setText(R.string.button_pick)
            isAllCaps = false
            setOnClickListener { pick() }
        }, LinearLayout.LayoutParams(-2, dp(48)).apply { topMargin = dp(4); bottomMargin = dp(8) })

        fun chosen() = JSONObject()
            .put("name", name.text.toString().trim())
            .put("color", color)
            .put("gain_db", (gain.progress + MIN_GAIN).toDouble())
            .put("mode", MODES[ids.indexOf(modes.checkedRadioButtonId).coerceAtLeast(0)])
        editing = { chosen().put("slot", slot).put("uri", picked?.toString() ?: "").put("sound", pickedName) }

        val dialog = AlertDialog.Builder(activity)
            .setTitle(activity.getString(R.string.button_title, slot + 1))
            .setView(ScrollView(activity).apply { addView(form) })
            .setPositiveButton(R.string.save, null)
            .setNegativeButton(R.string.cancel, null)
            .apply { if (current != null) setNeutralButton(R.string.button_clear) { _, _ -> clear(slot) } }
            .create()
        dialog.setOnDismissListener {
            pickedLabel = null
            pickedFill = null
            editing = null
        }
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                if (name.text.isBlank()) {
                    name.error = activity.getString(R.string.button_need_name)
                    return@setOnClickListener
                }
                val saved = chosen().toString()
                val file = picked
                when {
                    file != null -> {
                        import(slot, file, pickedName, saved)
                        dialog.dismiss()
                    }
                    current != null -> {
                        work({ Native.editButton(slot, saved) }) {}
                        dialog.dismiss()
                    }
                    else -> say(activity.getString(R.string.button_need_sound))
                }
            }
        }
        dialog.show()
    }

    private fun pick() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("audio/*")
        try {
            activity.startActivityForResult(intent, PICK)
        } catch (e: ActivityNotFoundException) {
            say(activity.getString(R.string.console_cannot_open))
        }
    }

    /** From the activity, with what the DJ picked. */
    fun onPicked(uri: Uri?) {
        uri ?: return
        picked = uri
        pickedName = runCatching { describe(uri).first }.getOrNull() ?: "sound"
        // The window is not back yet: it opens with this sound.
        unfinished?.apply {
            put("uri", uri.toString()).put("sound", pickedName)
            if (getString("name").isBlank()) put("name", pickedName.substringBeforeLast('.').trim().take(MAX_NAME))
        }
        pickedLabel?.text = activity.getString(R.string.button_new_sound, pickedName)
        pickedFill?.invoke(pickedName)
    }

    /** The name and the size, when Android knows them. */
    private fun describe(uri: Uri): Pair<String?, Long?> {
        activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)
            ?.use { rows ->
                if (rows.moveToFirst()) {
                    val name = rows.getColumnIndex(OpenableColumns.DISPLAY_NAME).takeIf { it >= 0 && !rows.isNull(it) }?.let(rows::getString)
                    val size = rows.getColumnIndex(OpenableColumns.SIZE).takeIf { it >= 0 && !rows.isNull(it) }?.let(rows::getLong)
                    return name to size
                }
            }
        return null to null
    }

    /**
     * Copy and load the picked sound, all on the worker: a file in the cloud can take a
     * while just to open.
     */
    private fun import(slot: Int, uri: Uri, name: String, look: String) = work({
        val size = runCatching { describe(uri).second }.getOrNull()
        // The copy stops at 100 MB whatever Android says, and leaves room for the phone.
        val needed = (size?.coerceAtMost(MAX_COPY_BYTES) ?: MAX_COPY_BYTES) + MARGIN_BYTES
        check(activity.filesDir.usableSpace >= needed) { activity.getString(R.string.console_no_space) }
        val fd = runCatching { activity.contentResolver.openFileDescriptor(uri, "r")?.detachFd() }.getOrNull()
            ?: error(activity.getString(R.string.console_cannot_open))
        // Rust owns the descriptor from here and closes it.
        Native.importSound(slot, fd, name, look)
    }) {}

    private fun clear(slot: Int) = work({ Native.clearButton(slot) }) {}

    /**
     * [job] on the worker; then [done] here if it worked, or its reason on screen. The
     * buttons are shown again by [update] either way.
     */
    private fun <T> work(job: () -> T, done: (T) -> Unit) {
        Studio.busy = true
        Studio.worker.execute {
            val result = runCatching(job)
            Studio.done++
            Studio.busy = false
            main.post {
                if (activity.isDestroyed) return@post
                result.onSuccess(done).onFailure { say(it.message) }
            }
        }
    }

    private fun say(text: String?, millis: Long = 4_000) {
        message = text ?: return
        messageUntil = SystemClock.elapsedRealtime() + millis
        change(note, message)
    }

    private fun headphonesIn(): Boolean {
        val kinds = mutableSetOf(
            AudioDeviceInfo.TYPE_WIRED_HEADSET,
            AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
            AudioDeviceInfo.TYPE_USB_HEADSET,
            // An adapter with only an output is not a headset for Android.
            AudioDeviceInfo.TYPE_USB_DEVICE,
            AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
            AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) kinds += AudioDeviceInfo.TYPE_BLE_HEADSET
        return activity.getSystemService(AudioManager::class.java)
            .getDevices(AudioManager.GET_DEVICES_OUTPUTS).any { it.type in kinds }
    }

    private fun label(words: Int) = TextView(activity).apply {
        if (words != 0) setText(words)
        textSize = 14f
        setTextColor(activity.getColor(R.color.text_secondary))
        setPadding(0, dp(12), 0, dp(4))
        gravity = Gravity.START
    }

    /** Only when it is different, so a screen reader does not repeat it. */
    private fun change(view: TextView, text: String) {
        if (view.text.toString() != text) view.text = text
    }

    private fun dp(value: Int) = (value * activity.resources.displayMetrics.density).toInt()
}
