package com.s1dashu.quietmd

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ApplicationInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.inputmethod.EditorInfo
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import com.google.zxing.integration.android.IntentIntegrator
import org.holool.gpui.GpuiActivity
import java.io.File

/**
 * Quiet's Activity: GPUI draws the whole app (vendor/gpui_android's GpuiActivity hosts it); this
 * adds the device name, debug launch variables, and QingYu QR scanning for the Rust side.
 */
class QuietActivity : GpuiActivity() {
    override fun nativeLibraryName() = "quiet_md"

    private val debuggable get() = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0

    fun scanQingYu(prompt: String) {
        runOnUiThread {
            IntentIntegrator(this).setCaptureActivity(QingYuScanActivity::class.java)
                .setDesiredBarcodeFormats(IntentIntegrator.QR_CODE)
                .setBeepEnabled(false).setOrientationLocked(true).setPrompt(prompt).initiateScan()
        }
    }

    @Deprecated("The GPUI Activity uses activity results; ZXing shares that host.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        val scan = IntentIntegrator.parseActivityResult(requestCode, resultCode, data)
        if (scan == null) {
            super.onActivityResult(requestCode, resultCode, data)
            return
        }
        val uri = scan.contents?.let(Uri::parse) ?: return
        if ((uri.scheme != "qingyumd" && uri.scheme != "quietmd") || uri.authority != "open" || uri.getQueryParameter("view") != "qingyu-link") {
            android.widget.Toast.makeText(this, R.string.invalid_qingyu_qr, android.widget.Toast.LENGTH_SHORT).show()
            return
        }
        // 先记下是 App 内扫到的，Rust 收到同一个链接时直接登录，不再询问
        QuietNative.scanned(uri.toString())
        onNewIntent(Intent(Intent.ACTION_VIEW, uri))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (debuggable) registerReceiver(testIme, IntentFilter(TEST_IME), Context.RECEIVER_EXPORTED)
        getSystemService(ConnectivityManager::class.java)?.registerDefaultNetworkCallback(network)
    }

    /** Back online (or onto another network): sync at once rather than at the next retry, which may be minutes away. */
    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(n: Network) { QuietNative.online(); wake() }
    }

    override fun onDestroy() {
        runCatching { getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(network) }
        if (debuggable) runCatching { unregisterReceiver(testIme) }
        super.onDestroy()
    }

    /**
     * A debug build's stand-in input method for automated tests (docs/testing/android-e2e.md):
     * `adb shell am broadcast -a com.s1dashu.quietmd.TEST_IME --es op compose --es text 你好` calls
     * the focused view's InputConnection as a keyboard would (compose, commit, finish, delete,
     * action), where an emulator has no Chinese input method that works.
     */
    private val testIme = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val ic = window.decorView.findFocus()?.onCreateInputConnection(EditorInfo()) ?: return
            val text = intent.getStringExtra("text") ?: ""
            when (intent.getStringExtra("op")) {
                "compose" -> ic.setComposingText(text, 1)
                "commit" -> ic.commitText(text, 1)
                "finish" -> ic.finishComposingText()
                "delete" -> ic.deleteSurroundingText(text.toIntOrNull() ?: 1, 0)
                "action" -> ic.performEditorAction(EditorInfo.IME_ACTION_UNSPECIFIED)
            }
        }
    }

    /** "Pixel 9", "Xiaomi 14": what other devices' conflict copies and the device list call this one. */
    fun deviceName(): String {
        val maker = Build.MANUFACTURER.replaceFirstChar { it.uppercase() }
        val model = Build.MODEL
        return if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model"
    }

    /** A debug build's `--es env "KEY=value\n…"` (automated runs: staging and its test sign-in); never a release's. */
    fun launchEnv(): String? = if (debuggable) intent?.getStringExtra("env") else null

    /** 拼写检查 (Spelling.kt): whether the system's spell checker is on, and a paragraph's misspellings. */
    fun spellAvailable(): Boolean = Spelling.available(applicationContext)
    fun spellCheck(text: String): Array<String> = Spelling.check(applicationContext, text)

    /** 分享…: a document (or an export) to the system's share sheet, as iOS's share sheet. */
    override fun openWithSystem(path: String) {
        runOnUiThread {
            runCatching {
                val file = File(path)
                val uri = FileProvider.getUriForFile(this, "$packageName.files", file)
                val type = when (file.extension.lowercase()) {
                    "xml" -> "application/xml"; "md" -> "text/markdown"
                    else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: "application/octet-stream"
                }
                val send = Intent(Intent.ACTION_SEND).setType(type).putExtra(Intent.EXTRA_STREAM, uri)
                    .putExtra(Intent.EXTRA_TITLE, file.name).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                startActivity(Intent.createChooser(send, null))
            }.onFailure { android.util.Log.w("Quiet", "share failed: $it") }
        }
    }

}

private const val TEST_IME = "com.s1dashu.quietmd.TEST_IME"

object QuietNative {
    @JvmStatic external fun online()
    @JvmStatic external fun scanned(link: String)
}
