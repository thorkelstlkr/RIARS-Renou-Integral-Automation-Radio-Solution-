package com.riars.dj

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.net.ConnectivityManager
import android.net.Network
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.Process
import android.os.SystemClock
import android.util.Log

/**
 * The time on air: it records the microphone and keeps the phone awake, also with the
 * screen off. Android never starts it again by itself, so the app never goes on air
 * without the DJ.
 */
class AirService : Service() {
    companion object {
        private const val TAG = "RiarsDj"
        private const val CHANNEL = "air"
        private const val NOTIFICATION = 1
        private const val SAMPLE_RATE = 48_000
        private const val BLOCK = SAMPLE_RATE / 50

        /** When the DJ went on air (`SystemClock.elapsedRealtime`), or 0. */
        @Volatile var since = 0L
            private set

        /** Why it did not go on air. */
        @Volatile var startError: String? = null
            private set

        @Volatile var micFailed = false
            private set

        /** A call, or an app Android prefers, has the microphone: we get silence. */
        @Volatile var micSilenced = false
            private set

        fun start(context: Context) {
            startError = null
            context.startForegroundService(Intent(context, AirService::class.java))
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, AirService::class.java))
        }
    }

    @Volatile private var recording = false
    private var recorder: Thread? = null
    private var wake: PowerManager.WakeLock? = null
    private var wifi: WifiManager.WifiLock? = null
    private var watching = false

    private val networks = object : ConnectivityManager.NetworkCallback() {
        private var last: Network? = null

        override fun onAvailable(network: Network) {
            if (last != null && last != network) {
                runCatching { Native.reconnect() }.onFailure { Log.w(TAG, "Cannot change network", it) }
            }
            last = network
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (recording) return START_NOT_STICKY
        try {
            showNotification()
            Native.prepare(this)
            Native.start()
            since = SystemClock.elapsedRealtime()
            stayAwake()
            getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(networks)
            watching = true
            micFailed = false
            micSilenced = false
            recording = true
            recorder = Thread(::record, "riars-microphone").apply { start() }
        } catch (e: RuntimeException) {
            Log.w(TAG, "Cannot go on air", e)
            startError = e.message ?: e.toString()
            stopSelf()
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        recording = false
        runCatching { Native.stop() }
        if (watching) getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(networks)
        recorder?.join(1000)
        wifi?.release()
        wake?.release()
        since = 0L
        micSilenced = false
        super.onDestroy()
    }

    private fun showNotification() {
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.on_air), NotificationManager.IMPORTANCE_LOW),
        )
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_mic)
            .setContentTitle(getString(R.string.on_air))
            .setContentText(getString(R.string.on_air_notification))
            .setContentIntent(open)
            .setOngoing(true)
            .setUsesChronometer(true)
            .build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
        } else {
            startForeground(NOTIFICATION, notification)
        }
    }

    // For as long as the programme lasts: released in onDestroy.
    @SuppressLint("WakelockTimeout")
    @Suppress("DEPRECATION")
    private fun stayAwake() {
        wake = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "riars:air")
            .apply { setReferenceCounted(false); acquire() }
        wifi = (applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager)
            .createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "riars:air")
            .apply { setReferenceCounted(false); acquire() }
    }

    /** Until the DJ leaves the air. A microphone that fails is opened again a few times. */
    private fun record() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        var failures = 0
        while (recording) {
            val started = SystemClock.elapsedRealtime()
            try {
                readMicrophone()
            } catch (e: RuntimeException) {
                Log.w(TAG, "The microphone failed", e)
                // One that worked for a while starts counting again.
                failures = if (SystemClock.elapsedRealtime() - started > 10_000) 1 else failures + 1
                if (failures >= 5) {
                    micFailed = true
                    return
                }
                SystemClock.sleep(500)
            }
        }
    }

    // The activity asks for the permission before starting the service; without it this
    // throws and the DJ sees that the microphone does not work.
    @SuppressLint("MissingPermission")
    private fun readMicrophone() {
        val mono = AudioFormat.CHANNEL_IN_MONO
        val encoding = AudioFormat.ENCODING_PCM_16BIT
        // At least half a second, so a busy phone loses nothing.
        val buffer = maxOf(AudioRecord.getMinBufferSize(SAMPLE_RATE, mono, encoding), SAMPLE_RATE)
        val microphone = AudioRecord(MediaRecorder.AudioSource.MIC, SAMPLE_RATE, mono, encoding, buffer)
        try {
            microphone.startRecording()
            check(microphone.recordingState == AudioRecord.RECORDSTATE_RECORDING) { "Cannot open the microphone" }
            val block = ShortArray(BLOCK)
            var turn = 0
            while (recording) {
                val count = microphone.read(block, 0, BLOCK)
                check(count >= 0) { "Microphone error $count" }
                Native.push(block, count)
                // Asking goes to another process: twice a second is enough.
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && turn++ % 25 == 0) {
                    micSilenced = microphone.activeRecordingConfiguration?.isClientSilenced == true
                }
            }
        } finally {
            microphone.release()
        }
    }
}
