package com.riars.dj

import android.app.Activity
import android.os.Bundle
import android.view.View
import android.view.WindowManager
import android.widget.AdapterView
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.CheckBox
import android.widget.RadioButton
import android.widget.EditText
import android.widget.Spinner
import android.widget.TextView
import org.json.JSONObject

/** Where the DJ goes on air: the details the station gave them. Rust checks them. */
class ConnectionActivity : Activity() {
    /** The usual port and mount of each one, as in the desktop app. */
    private enum class Server(val id: String, val title: String, val port: Int, val mount: String) {
        RIARS("riars", "RIARS Server", 3102, "/dj"),
        RIARSCAST("riarscast", "RIARSCast", 8010, ""),
        AZURACAST("azuracast", "AzuraCast", 8005, "/"),
        ICECAST("icecast", "Icecast", 8000, "/live"),
    }

    private val bitrates = listOf(64, 96, 128, 160, 192, 256, 320)
    private lateinit var server: Spinner
    private lateinit var bitrate: Spinner
    private lateinit var code: EditText
    private lateinit var host: EditText
    private lateinit var port: EditText
    private lateinit var mount: EditText
    private lateinit var username: EditText
    private lateinit var password: EditText
    private lateinit var tls: CheckBox
    /** Reporter, on the low-latency link; DJ otherwise. */
    private lateinit var reporter: RadioButton
    private lateinit var error: TextView
    private var chosen = Server.RIARS

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // The code and the password stay out of screenshots and of the recent apps.
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        Native.prepare(this)
        setContentView(R.layout.connection)
        server = findViewById(R.id.server)
        bitrate = findViewById(R.id.bitrate)
        code = findViewById(R.id.code)
        host = findViewById(R.id.host)
        port = findViewById(R.id.port)
        mount = findViewById(R.id.mount)
        username = findViewById(R.id.username)
        password = findViewById(R.id.password)
        tls = findViewById(R.id.tls)
        reporter = findViewById(R.id.link_reporter)
        error = findViewById(R.id.error)
        server.adapter = choices(Server.entries.map { it.title })
        bitrate.adapter = choices(bitrates.map { it.toString() })
        bitrate.setSelection(bitrates.indexOf(128))
        fillUsual()
        runCatching { Native.connection() }.getOrNull()?.let { fill(JSONObject(it)) }

        server.setSelection(chosen.ordinal)
        server.onItemSelectedListener = object : AdapterView.OnItemSelectedListener {
            override fun onItemSelected(parent: AdapterView<*>?, view: View?, position: Int, id: Long) {
                val next = Server.entries[position]
                if (next != chosen) {
                    chosen = next
                    fillUsual()
                }
                showFields()
            }

            override fun onNothingSelected(parent: AdapterView<*>?) = Unit
        }
        tls.setOnCheckedChangeListener { _, _ -> showFields() }
        findViewById<Button>(R.id.save).setOnClickListener { save() }
        showFields()
    }

    private fun choices(items: List<String>) =
        ArrayAdapter(this, android.R.layout.simple_spinner_item, items).apply {
            setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item)
        }

    private fun fillUsual() {
        port.setText(chosen.port.toString())
        mount.setText(chosen.mount)
        tls.isChecked = chosen == Server.RIARSCAST
    }

    private fun fill(saved: JSONObject) {
        val config = saved.getJSONObject("config")
        chosen = Server.entries.firstOrNull { it.id == saved.getString("server") } ?: return
        bitrate.setSelection(bitrates.indexOf(config.getInt("bitrate")).coerceAtLeast(0))
        if (chosen == Server.RIARS) {
            code.setHint(R.string.keep_saved)
            if (saved.optBoolean("low_latency")) reporter.isChecked = true
            return
        }
        host.setText(config.getString("host"))
        port.setText(config.getInt("port").toString())
        mount.setText(config.getString("mount"))
        username.setText(config.getString("username"))
        password.setHint(R.string.keep_saved)
        tls.isChecked = config.getBoolean("tls")
    }

    private fun showFields() {
        val withCode = chosen == Server.RIARS
        findViewById<View>(R.id.with_code).visibility = if (withCode) View.VISIBLE else View.GONE
        findViewById<View>(R.id.with_account).visibility = if (withCode) View.GONE else View.VISIBLE
        // RIARSCast only takes DJs over TLS.
        tls.isEnabled = chosen != Server.RIARSCAST
        findViewById<View>(R.id.not_encrypted).visibility = if (tls.isChecked) View.GONE else View.VISIBLE
    }

    private fun save() {
        val number = port.text.toString().toIntOrNull()?.takeIf { it in 1..65535 }
        if (number == null) {
            error.setText(R.string.bad_port)
            return
        }
        val form = JSONObject()
            .put("server", chosen.id)
            .put("host", host.text.toString())
            .put("port", number)
            .put("tls", tls.isChecked)
            .put("mount", mount.text.toString())
            .put("username", username.text.toString())
            .put("password", password.text.toString())
            .put("code", code.text.toString())
            .put("bitrate", bitrates[bitrate.selectedItemPosition])
            .put("low_latency", chosen == Server.RIARS && reporter.isChecked)
        try {
            Native.save(form.toString())
            finish()
        } catch (e: IllegalStateException) {
            error.text = e.message
        }
    }
}
