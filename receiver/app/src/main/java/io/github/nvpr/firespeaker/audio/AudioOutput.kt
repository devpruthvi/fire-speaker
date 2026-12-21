package io.github.nvpr.firespeaker.audio

import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioTimestamp
import android.media.AudioTrack
import android.os.Process
import android.util.Log
import io.github.nvpr.firespeaker.core.audio.Format
import io.github.nvpr.firespeaker.core.audio.FrameSource

/**
 * Plays a [FrameSource] through a low-latency 48 kHz stereo 16-bit AudioTrack.
 *
 * A dedicated urgent-audio thread pulls blocks from the source and writes them
 * with blocking writes, so playback is paced by the device's audio clock. Works
 * the same on any Android TV device; the platform picks the actual output path.
 */
class AudioOutput(
    private val source: FrameSource,
    /** Output to prefer over the platform's routing, e.g. a built-in speaker. */
    preferredDevice: AudioDeviceInfo? = null,
    private val maxBlockFrames: Int = 1024,
) {
    private val track: AudioTrack = buildTrack().also { track ->
        if (preferredDevice != null) {
            val ok = track.setPreferredDevice(preferredDevice)
            Log.i(TAG, "prefer output ${preferredDevice.productName} (type ${preferredDevice.type}): $ok")
        }
    }
    private val timestamp = AudioTimestamp()

    @Volatile private var running = false
    @Volatile private var framesWritten = 0L
    private var thread: Thread? = null

    /** Size of the AudioTrack buffer in milliseconds. */
    val bufferMs: Double get() = Format.framesToMs(track.bufferSizeInFrames.toLong())

    /** Whether the platform granted the low-latency (fast) path. */
    val isLowLatency: Boolean get() = track.performanceMode == AudioTrack.PERFORMANCE_MODE_LOW_LATENCY

    val underruns: Int get() = track.underrunCount

    fun setVolume(gain: Float) {
        track.setVolume(gain.coerceIn(0f, 1f))
    }

    fun start() {
        if (running) return
        running = true
        track.play()
        thread = Thread({ loop() }, "audio-out").also { it.start() }
        Log.i(
            TAG,
            "started: buffer=%.1f ms lowLatency=%s routed=%s".format(
                bufferMs, isLowLatency, track.routedDevice?.let { "${it.productName}/type ${it.type}" },
            ),
        )
    }

    /** Stops playback and releases the AudioTrack; this instance can't be restarted. */
    fun release() {
        running = false
        thread?.join(500)
        thread = null
        val underruns = track.underrunCount
        track.pause()
        track.flush()
        track.release()
        Log.i(TAG, "released after $framesWritten frames, underruns=$underruns")
    }

    /**
     * Audio written but not yet played, in ms: the AudioTrack buffer plus the
     * mixer and HAL. Excludes the delay inside the TV or soundbar.
     */
    fun pipelineLatencyMs(): Double {
        if (!track.getTimestamp(timestamp)) return bufferMs
        val elapsedFrames = (System.nanoTime() - timestamp.nanoTime) * Format.SAMPLE_RATE / 1_000_000_000L
        val played = timestamp.framePosition + elapsedFrames
        return Format.framesToMs((framesWritten - played).coerceAtLeast(0))
    }

    private fun loop() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        val buffer = ShortArray(maxBlockFrames * Format.CHANNELS)
        while (running) {
            val frames = source.read(buffer, maxBlockFrames)
            var offset = 0
            val samples = frames * Format.CHANNELS
            while (offset < samples && running) {
                val n = track.write(buffer, offset, samples - offset, AudioTrack.WRITE_BLOCKING)
                if (n < 0) {
                    Log.e(TAG, "AudioTrack.write failed: $n")
                    running = false
                    break
                }
                offset += n
            }
            framesWritten += frames
        }
    }

    private fun buildTrack(): AudioTrack {
        val minBytes = AudioTrack.getMinBufferSize(
            Format.SAMPLE_RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT,
        )
        return AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build(),
            )
            .setAudioFormat(
                AudioFormat.Builder()
                    .setSampleRate(Format.SAMPLE_RATE)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .build(),
            )
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .setBufferSizeInBytes(minBytes)
            .build()
    }

    private companion object {
        const val TAG = "AudioOutput"
    }
}
