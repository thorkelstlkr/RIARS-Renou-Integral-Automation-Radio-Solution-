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

    /** `{"state", "error", "peak"}`; reading it clears the peak. */
    @JvmStatic external fun status(): String
}
