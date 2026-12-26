package com.riars.dj

import android.content.Context

/**
 * The connection with the station, in Rust (crates/riars-android). Everything that fails
 * throws IllegalStateException with the reason.
 */
object Native {
    init {
        System.loadLibrary("riars_dj")
    }

    /** Call it before anything else; more than once does nothing. */
    fun prepare(context: Context) = init(context.filesDir.path)

    @JvmStatic private external fun init(dir: String)

    /** The saved connection as JSON, without its password, or null. */
    @JvmStatic external fun connection(): String?

    @JvmStatic external fun save(form: String)

    @JvmStatic external fun start()

    /** The network changed. Does nothing off air. */
    @JvmStatic external fun reconnect()

    @JvmStatic external fun stop()

    /** The first [count] samples: mono, 48 kHz. */
    @JvmStatic external fun push(samples: ShortArray, count: Int)

    /** On air through the low-latency link, which brings the return. */
    @JvmStatic external fun lowLatency(): Boolean

    /** The return into [samples] (mono, 48 kHz): how many were written, 0 when none. */
    @JvmStatic external fun pull(samples: ShortArray): Int

    /** `{"state", "error", "peak", "console"}`; reading it clears the peaks. */
    @JvmStatic external fun status(): String

    /** Load the saved buttons; takes seconds. The warnings, as a JSON list. */
    @JvmStatic external fun loadButtons(): String

    /** The buttons as a JSON list: slot, name, color, gain_db, mode, file. */
    @JvmStatic external fun buttons(): String

    /**
     * A new sound on [button] from [fd], detached from what the DJ picked; it is closed
     * there. [look] is `{"name", "color", "gain_db", "mode"}`. Takes seconds. The button.
     */
    @JvmStatic external fun importSound(button: Int, fd: Int, display: String, look: String): String

    @JvmStatic external fun editButton(button: Int, look: String): String

    @JvmStatic external fun clearButton(button: Int)

    /** Starts the button's sound, or stops it if it is playing. */
    @JvmStatic external fun press(button: Int)

    @JvmStatic external fun setMic(open: Boolean)

    @JvmStatic external fun stopAll()
}
