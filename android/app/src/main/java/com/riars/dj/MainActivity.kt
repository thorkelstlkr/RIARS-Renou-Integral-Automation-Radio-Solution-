package com.riars.dj

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.format.DateUtils
import android.widget.Button
import android.widget.TextView
import org.json.JSONObject

/** Go on air, and see that it works. */
class MainActivity : Activity() {
    private val timer = Handler(Looper.getMainLooper())
    private lateinit var station: TextView
    private lateinit var state: TextView
    private lateinit var time: TextView
    private lateinit var problem: TextView
    private lateinit var level: LevelView
    private lateinit var air: Button
    private lateinit var connection: Button
    private lateinit var console: ConsolePanel
    private var ready = false
    private var denied = false

    private val refresh = object : Runnable {
        override fun run() {
            show()
            timer.postDelayed(this, 100)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Native.prepare(this)
        setContentView(R.layout.main)
        station = findViewById(R.id.station)
        state = findViewById(R.id.state)
        time = findViewById(R.id.time)
        problem = findViewById(R.id.problem)
        level = findViewById(R.id.level)
        air = findViewById(R.id.air)
        connection = findViewById(R.id.connection)
        connection.setOnClickListener { startActivity(Intent(this, ConnectionActivity::class.java)) }
        findViewById<Button>(R.id.tips).setOnClickListener { WelcomeActivity.show(this) }
        console = ConsolePanel(this, window.decorView)
        savedInstanceState?.getString("edit")?.let(console::restore)
        air.setOnClickListener { if (AirService.since == 0L) goOnAir() else askToLeave() }
    }

    override fun onStart() {
        super.onStart()
        // The tips come first, and nothing else until they have been read.
        if (WelcomeActivity.needed(this)) WelcomeActivity.show(this)
        val config = runCatching { Native.connection() }.getOrNull()?.let { JSONObject(it).getJSONObject("config") }
        ready = config != null
        station.text = config?.let { "${it.getString("host")}:${it.getInt("port")}" } ?: getString(R.string.no_connection)
        refresh.run()
    }

    /** Android may close this screen while the DJ picks a sound: the edit window comes back. */
    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        console.draft()?.let { outState.putString("edit", it) }
    }

    override fun onStop() {
        timer.removeCallbacks(refresh)
        super.onStop()
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == ConsolePanel.PICK && resultCode == RESULT_OK) console.onPicked(data?.data)
    }

    private fun goOnAir() {
        if (microphoneAllowed()) {
            denied = false
            AirService.start(this)
            return
        }
        val wanted = mutableListOf(Manifest.permission.RECORD_AUDIO)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) wanted += Manifest.permission.POST_NOTIFICATIONS
        requestPermissions(wanted.toTypedArray(), 1)
    }

    /** It does not go on air yet: the DJ presses the button again, knowing it is ready. */
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        denied = !microphoneAllowed()
    }

    private fun microphoneAllowed() =
        checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    private fun askToLeave() {
        AlertDialog.Builder(this)
            .setTitle(R.string.leave_question)
            .setMessage(R.string.leave_detail)
            .setPositiveButton(R.string.leave_air) { _, _ -> AirService.stop(this) }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    private fun show() {
        val since = AirService.since
        val onAir = since != 0L
        val status = JSONObject(Native.status())
        val text = when {
            !onAir -> R.string.off_air
            status.getString("state") == "Connected" -> R.string.on_air
            !status.isNull("error") -> R.string.retrying
            else -> R.string.connecting
        }
        change(state, getString(text))
        state.setTextColor(getColor(if (text == R.string.on_air) R.color.accent else R.color.text))
        change(time, if (onAir) DateUtils.formatElapsedTime((SystemClock.elapsedRealtime() - since) / 1000) else "")
        change(
            problem,
            when {
                !onAir -> if (denied) getString(R.string.mic_denied) else AirService.startError ?: ""
                AirService.micFailed -> getString(R.string.mic_failed)
                AirService.micSilenced -> getString(R.string.mic_silenced)
                text == R.string.retrying -> status.getString("error")
                else -> ""
            },
        )
        level.show(if (onAir) status.getDouble("peak").toFloat() else 0f)
        console.update(status, onAir)
        change(air, getString(if (onAir) R.string.leave_air else R.string.go_on_air))
        air.isEnabled = onAir || ready
        air.alpha = if (air.isEnabled) 1f else 0.4f
        air.backgroundTintList = ColorStateList.valueOf(getColor(if (onAir) R.color.panel else R.color.accent))
        connection.isEnabled = !onAir
    }

    /** Only when it is different, so a screen reader does not repeat it. */
    private fun change(view: TextView, text: String) {
        if (view.text.toString() != text) view.text = text
    }
}
