package io.github.nvpr.firespeaker

import android.app.Activity
import android.os.Bundle
import android.widget.TextView

/** D-pad-friendly status screen. */
class MainActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        findViewById<TextView>(R.id.status).text = getString(R.string.status_idle)
        findViewById<TextView>(R.id.version).text =
            getString(R.string.version_fmt, packageManager.getPackageInfo(packageName, 0).versionName)
    }
}
