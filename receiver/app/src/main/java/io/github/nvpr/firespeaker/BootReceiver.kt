package io.github.nvpr.firespeaker

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import io.github.nvpr.firespeaker.platform.Foreground

/** Starts the speaker service after boot and after the app is updated. */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action !in ACTIONS) return
        Log.i("FireSpeakerBoot", "starting speaker service after ${intent.action}")
        Foreground.start(context, Intent(context, SpeakerService::class.java))
    }

    private companion object {
        val ACTIONS = setOf(Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED)
    }
}
