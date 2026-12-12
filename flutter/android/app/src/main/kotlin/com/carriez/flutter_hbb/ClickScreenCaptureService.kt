package com.carriez.flutter_hbb

import android.accessibilityservice.AccessibilityService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/**
 * Accessibility service that auto-clicks the screen capture permission dialog.
 *
 * Matches [DefaultScreenCaptureDialogLocaleRegistry]: both dialog keyword and confirm
 * button text must appear in the same window, then click the confirm button only.
 */
class ClickScreenCaptureService : AccessibilityService() {

    companion object {
        private const val TAG = "ClickScreenCapture"
        private const val CLICK_DEBOUNCE_MS = 1000L
        private const val SCAN_DELAY_MS = 200L
        private const val POLL_INTERVAL_MS = 500L
        private const val DEFAULT_POLL_DURATION_MS = 60_000L

        @Volatile
        var isRunning = false
            private set

        @Volatile
        private var instance: ClickScreenCaptureService? = null

        /** Called when RustDesk is about to show the MediaProjection consent UI. */
        fun notifyScreenCaptureDialogExpected(durationMs: Long = DEFAULT_POLL_DURATION_MS) {
            instance?.startPolling(durationMs)
        }

        private data class ScreenCaptureDialogLocale(
            val dialogKeyword: String,
            val confirmButtonText: String,
        )

        // Same as OneKeyLink DefaultScreenCaptureDialogLocaleRegistry built-in locales.
        private val DIALOG_LOCALES = listOf(
            // the system MediaProjection consent dialog
            ScreenCaptureDialogLocale("录制", "立即开始"),
            ScreenCaptureDialogLocale("錄製", "立即開始"),
            // RustDesk's own dialog: "Turning on Screen Capture will automatically start
            // the service..." (android_service_will_start_tip) with the OK/确认 button.
            // Without this the service start still waits for a human tap.
            ScreenCaptureDialogLocale("录屏权限", "确认"),
            ScreenCaptureDialogLocale("畫面錄製", "確定"),
            ScreenCaptureDialogLocale("Turning on", "OK"),
        )
    }

    private val handler = Handler(Looper.getMainLooper())
    private var lastClickTime = 0L
    private var pollStopTime = 0L
    private val scanRunnable = Runnable { tryClickScreenCaptureButton() }
    private val pollRunnable = object : Runnable {
        override fun run() {
            tryClickScreenCaptureButton()
            if (System.currentTimeMillis() < pollStopTime) {
                handler.postDelayed(this, POLL_INTERVAL_MS)
            }
        }
    }

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
        isRunning = true
        Log.d(TAG, "ClickScreenCaptureService connected")
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if (event == null) return
        when (event.eventType) {
            AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED,
            AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED,
            AccessibilityEvent.TYPE_WINDOWS_CHANGED -> {
                handler.removeCallbacks(scanRunnable)
                handler.postDelayed(scanRunnable, SCAN_DELAY_MS)
            }
        }
    }

    override fun onInterrupt() {
        Log.d(TAG, "ClickScreenCaptureService interrupted")
    }

    override fun onDestroy() {
        isRunning = false
        instance = null
        stopPolling()
        handler.removeCallbacks(scanRunnable)
        super.onDestroy()
    }

    fun startPolling(durationMs: Long) {
        pollStopTime = System.currentTimeMillis() + durationMs
        handler.removeCallbacks(pollRunnable)
        handler.post(pollRunnable)
        Log.d(TAG, "Start polling for ${durationMs}ms")
    }

    private fun stopPolling() {
        pollStopTime = 0L
        handler.removeCallbacks(pollRunnable)
    }

    private fun tryClickScreenCaptureButton() {
        val now = System.currentTimeMillis()
        if (now - lastClickTime < CLICK_DEBOUNCE_MS) return

        scanAllWindows { root ->
            if (clickScreenCaptureConfirm(root)) {
                lastClickTime = now
                stopPolling()
                Log.d(TAG, "Clicked screen capture confirm button")
                true
            } else {
                false
            }
        }
    }

    private inline fun scanAllWindows(block: (AccessibilityNodeInfo) -> Boolean): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            val windowList = windows ?: emptyList()
            for (window in windowList) {
                val root = window.root ?: continue
                try {
                    if (block(root)) return true
                } finally {
                    root.recycle()
                }
            }
        }

        val activeRoot = rootInActiveWindow
        if (activeRoot != null) {
            try {
                if (block(activeRoot)) return true
            } finally {
                activeRoot.recycle()
            }
        }
        return false
    }

    private fun clickScreenCaptureConfirm(root: AccessibilityNodeInfo): Boolean {
        val packageName = root.packageName?.toString().orEmpty()
        val texts = mutableListOf<String>()
        collectTexts(root, texts)
        val allText = texts.joinToString(" ")

        val locale = matchScreenCaptureDialog(allText)
        if (locale == null) {
            Log.v(TAG, "Skip window pkg=$packageName text=${allText.take(80)}")
            return false
        }

        Log.d(
            TAG,
            "Matched dialog pkg=$packageName keyword=${locale.dialogKeyword} text=${allText.take(120)}",
        )
        return clickNodeByText(root, locale.confirmButtonText)
    }

    private fun matchScreenCaptureDialog(allText: String): ScreenCaptureDialogLocale? {
        return DIALOG_LOCALES.firstOrNull { locale ->
            allText.contains(locale.dialogKeyword) &&
                allText.contains(locale.confirmButtonText)
        }
    }

    private fun collectTexts(node: AccessibilityNodeInfo, texts: MutableList<String>) {
        node.text?.toString()?.let { if (it.isNotBlank()) texts.add(it) }
        node.contentDescription?.toString()?.let { if (it.isNotBlank()) texts.add(it) }
        for (i in 0 until node.childCount) {
            val child = node.getChild(i) ?: continue
            collectTexts(child, texts)
            child.recycle()
        }
    }

    private fun clickNodeByText(node: AccessibilityNodeInfo, targetText: String): Boolean {
        val nodeTextValue = nodeText(node)
        if (nodeTextValue.isNotEmpty() &&
            (nodeTextValue == targetText || nodeTextValue.contains(targetText))
        ) {
            if (clickNodeOrParent(node)) return true
        }

        for (i in 0 until node.childCount) {
            val child = node.getChild(i) ?: continue
            val clicked = clickNodeByText(child, targetText)
            child.recycle()
            if (clicked) return true
        }
        return false
    }

    private fun nodeText(node: AccessibilityNodeInfo): String {
        return buildString {
            node.text?.toString()?.let { append(it).append(' ') }
            node.contentDescription?.toString()?.let { append(it) }
        }.trim()
    }

    private fun clickNodeOrParent(node: AccessibilityNodeInfo): Boolean {
        var current: AccessibilityNodeInfo? = node
        while (current != null) {
            if (current.isClickable &&
                current.performAction(AccessibilityNodeInfo.ACTION_CLICK)
            ) {
                return true
            }
            current = current.parent
        }
        return false
    }
}
