package com.s1dashu.quietmd

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.os.Bundle
import android.util.AttributeSet
import android.view.View
import android.widget.FrameLayout
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import com.journeyapps.barcodescanner.BarcodeView
import com.journeyapps.barcodescanner.CameraPreview
import com.journeyapps.barcodescanner.CaptureActivity
import com.journeyapps.barcodescanner.DecoratedBarcodeView
import com.journeyapps.barcodescanner.ViewfinderView

/** 扫电脑上「添加设备」二维码的全屏页：相机铺满屏幕，取景框偏上，提示在框下，左上角关闭回到登录页。 */
class QingYuScanActivity : CaptureActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        super.onCreate(savedInstanceState)
    }

    override fun initializeContent(): DecoratedBarcodeView {
        setContentView(R.layout.qingyu_scan)
        val bar = findViewById<View>(R.id.qingyu_scan_bar)
        ViewCompat.setOnApplyWindowInsetsListener(findViewById(R.id.qingyu_scan_root)) { _, insets ->
            val safe = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            bar.setPadding(safe.left, safe.top, safe.right, 0)
            insets
        }
        findViewById<View>(R.id.qingyu_scan_close).setOnClickListener { finish() }
        val scanner = findViewById<DecoratedBarcodeView>(R.id.zxing_barcode_scanner)
        // 提示跟着取景框走：框算出来以后放到框下 24dp
        scanner.barcodeView.addStateListener(object : CameraPreview.StateListener {
            override fun previewSized() {
                val frame = scanner.barcodeView.framingRect ?: return
                val status = scanner.statusView
                (status.layoutParams as FrameLayout.LayoutParams).topMargin = frame.bottom + dp(24f)
                status.requestLayout()
            }
            override fun previewStarted() {}
            override fun previewStopped() {}
            override fun cameraError(error: Exception) {}
            override fun cameraClosed() {}
        })
        return scanner
    }

    private fun dp(v: Float) = (v * resources.displayMetrics.density).toInt()
}

/** 取景框：正方形，边长取短边的 68%，中心在屏幕高度 40% 处（默认居中，拇指拿手机时偏低）。 */
class QingYuBarcodeView(context: Context, attrs: AttributeSet?) : BarcodeView(context, attrs) {
    override fun calculateFramingRect(container: Rect, surface: Rect): Rect {
        val side = (minOf(container.width(), container.height()) * 0.68f).toInt()
        val left = container.centerX() - side / 2
        val top = maxOf(container.top + (container.height() * 0.4f).toInt() - side / 2, container.top)
        val frame = Rect(left, top, left + side, top + side)
        frame.intersect(surface)
        return frame
    }
}

/** 框外压暗，框角四段白色圆头短线，不画扫描线。 */
class QingYuViewfinderView(context: Context, attrs: AttributeSet?) : ViewfinderView(context, attrs) {
    private val density = resources.displayMetrics.density
    private val corner = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = 0xFFFFFFFF.toInt(); style = Paint.Style.STROKE; strokeWidth = 4f * density; strokeCap = Paint.Cap.ROUND
    }

    override fun onDraw(canvas: Canvas) {
        refreshSizes()
        val f = framingRect ?: return
        val (w, h) = width.toFloat() to height.toFloat()
        paint.color = maskColor
        canvas.drawRect(0f, 0f, w, f.top.toFloat(), paint)
        canvas.drawRect(0f, f.top.toFloat(), f.left.toFloat(), f.bottom.toFloat(), paint)
        canvas.drawRect(f.right.toFloat(), f.top.toFloat(), w, f.bottom.toFloat(), paint)
        canvas.drawRect(0f, f.bottom.toFloat(), w, h, paint)
        val len = 24f * density
        val (l, t, r, b) = listOf(f.left, f.top, f.right, f.bottom).map(Int::toFloat)
        canvas.drawLine(l, t, l + len, t, corner); canvas.drawLine(l, t, l, t + len, corner)
        canvas.drawLine(r, t, r - len, t, corner); canvas.drawLine(r, t, r, t + len, corner)
        canvas.drawLine(l, b, l + len, b, corner); canvas.drawLine(l, b, l, b - len, corner)
        canvas.drawLine(r, b, r - len, b, corner); canvas.drawLine(r, b, r, b - len, corner)
    }
}
