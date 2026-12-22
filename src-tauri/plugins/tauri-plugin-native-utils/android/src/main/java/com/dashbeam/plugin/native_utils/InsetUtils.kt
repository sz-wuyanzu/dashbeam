package com.dashbeam.plugin.native_utils

import android.app.Activity
import android.view.View
import android.view.WindowManager
import androidx.annotation.Keep
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

@Keep
data class WindowInsetsResponse(
    val top: Double,
    val right: Double,
    val bottom: Double,
    val left: Double,
)

/**
 * Installs edge-to-edge IME inset handling on the host activity's root content view.
 *
 * Edge-to-edge on API 35+ prevents `android:windowSoftInputMode="adjustResize"` from
 * shrinking the WebView automatically. Padding `android.R.id.content` by the IME bottom
 * inset (and consuming IME + bottom nav-bar insets for children while the keyboard is
 * open) keeps the WebView viewport cleanly above the soft keyboard without double-shrinking
 * or leaving a phantom navigation-bar gap.
 */
@Suppress("DEPRECATION")
fun Activity.installImeInsetHandling() {
    window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)

    val contentView = findViewById<View>(android.R.id.content) ?: return
    ViewCompat.setOnApplyWindowInsetsListener(contentView) { view, insets ->
        val imeVisible = insets.isVisible(WindowInsetsCompat.Type.ime())
        val imeBottom = if (imeVisible) {
            insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
        } else {
            0
        }

        if (view.paddingBottom != imeBottom) {
            view.setPadding(0, 0, 0, imeBottom)
        }

        if (imeVisible && imeBottom > 0) {
            val navInsets = insets.getInsets(WindowInsetsCompat.Type.navigationBars())
            WindowInsetsCompat.Builder(insets)
                .setInsets(WindowInsetsCompat.Type.ime(), Insets.NONE)
                .setInsets(
                    WindowInsetsCompat.Type.navigationBars(),
                    Insets.of(navInsets.left, navInsets.top, navInsets.right, 0),
                )
                .build()
        } else {
            insets
        }
    }
    ViewCompat.requestApplyInsets(contentView)
}

/**
 * Reads the system bar and display cutout insets in CSS pixels.
 *
 * Edge-to-edge is mandatory from API 35 onwards, so the WebView is laid out behind the
 * status and navigation bars. Android WebView only forwards these insets to
 * `env(safe-area-inset-*)` on some versions (broken below 136 and again between 138 and
 * 143), so the frontend needs a dependable source of the same numbers.
 */
fun Activity.readWindowInsets(): WindowInsetsResponse {
    val insets = ViewCompat.getRootWindowInsets(window.decorView)
        ?: return WindowInsetsResponse(0.0, 0.0, 0.0, 0.0)

    val safeArea = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
    )
    // When the soft keyboard is visible, installImeInsetHandling() pads the root content
    // view by the full IME height (which already covers the bottom navigation bar). Report
    // bottom=0 so the frontend doesn't add a second safe-area gap right above the keyboard.
    val imeVisible = insets.isVisible(WindowInsetsCompat.Type.ime())
    val bottomInset = if (imeVisible) 0 else safeArea.bottom

    // CSS pixels are density independent pixels, so undo the device scale factor.
    val density = resources.displayMetrics.density.takeIf { it > 0f } ?: 1f
    return WindowInsetsResponse(
        top = safeArea.top / density.toDouble(),
        right = safeArea.right / density.toDouble(),
        bottom = bottomInset / density.toDouble(),
        left = safeArea.left / density.toDouble(),
    )
}
