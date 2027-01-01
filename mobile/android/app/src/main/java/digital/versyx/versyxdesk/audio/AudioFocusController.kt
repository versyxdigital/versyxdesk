package digital.versyx.versyxdesk.audio

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import androidx.core.content.ContextCompat
import java.io.Closeable

enum class AudioFocusState {
    GAINED,
    DUCKED,
    LOST,
}

/**
 * Manages Android `AudioFocusRequest` (`USAGE_MEDIA`) and `ACTION_AUDIO_BECOMING_NOISY` (headset /
 * Bluetooth disconnect) hygiene so phone calls pause/duck remote desktop audio cleanly and unplugging
 * headphones never blasts audio unexpectedly out of device speakers.
 */
class AudioFocusController(
    private val context: Context,
    private val onFocusChanged: (AudioFocusState) -> Unit,
    private val onBecomingNoisy: () -> Unit,
) : Closeable {

    private val audioManager =
        context.applicationContext.getSystemService(Context.AUDIO_SERVICE) as? AudioManager

    private var focusRequest: AudioFocusRequest? = null
    private var noisyReceiverRegistered = false

    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> onFocusChanged(AudioFocusState.GAINED)
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> onFocusChanged(AudioFocusState.DUCKED)
            AudioManager.AUDIOFOCUS_LOSS,
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> onFocusChanged(AudioFocusState.LOST)
        }
    }

    private val noisyReceiver = object : BroadcastReceiver() {
        override fun onReceive(ctx: Context?, intent: Intent?) {
            if (intent?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                onBecomingNoisy()
            }
        }
    }

    fun requestFocus(): Boolean {
        registerNoisyReceiver()
        val am = audioManager ?: return true
        val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_UNKNOWN)
                    .build(),
            )
            .setAcceptsDelayedFocusGain(false)
            .setOnAudioFocusChangeListener(focusListener)
            .build()
        focusRequest = req
        val granted = am.requestAudioFocus(req) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        if (granted) {
            onFocusChanged(AudioFocusState.GAINED)
        }
        return granted
    }

    fun abandonFocus() {
        unregisterNoisyReceiver()
        val am = audioManager ?: return
        focusRequest?.let { req ->
            runCatching { am.abandonAudioFocusRequest(req) }
        }
        focusRequest = null
    }

    private fun registerNoisyReceiver() {
        if (noisyReceiverRegistered) return
        runCatching {
            ContextCompat.registerReceiver(
                context.applicationContext,
                noisyReceiver,
                IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
                ContextCompat.RECEIVER_NOT_EXPORTED,
            )
            noisyReceiverRegistered = true
        }
    }

    private fun unregisterNoisyReceiver() {
        if (!noisyReceiverRegistered) return
        runCatching { context.applicationContext.unregisterReceiver(noisyReceiver) }
        noisyReceiverRegistered = false
    }

    override fun close() {
        abandonFocus()
    }
}
