package org.moyue.moyue_app

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

/**
 * Hosts the Flutter UI and the native QR pairing bridge.
 *
 * The Android app deliberately ships no barcode library: pairing first tries
 * the de-facto ZXing scan intent, which common system, ZXing and vendor
 * scanners implement. When no scanner is installed the channel returns
 * `SCANNER_UNAVAILABLE` so the Flutter panel asks the reader to type the
 * eight-character code instead.
 */
class MainActivity : FlutterActivity() {
    private var pendingScan: MethodChannel.Result? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, QR_SCANNER_CHANNEL)
            .setMethodCallHandler { call, result -> handleQrCall(call, result) }
    }

    private fun handleQrCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "scan" -> startQrScan(result)
            else -> result.notImplemented()
        }
    }

    @Suppress("DEPRECATION")
    private fun startQrScan(result: MethodChannel.Result) {
        if (pendingScan != null) {
            result.error("SCANNER_BUSY", "扫码器正在打开，请稍候", null)
            return
        }
        val intent = Intent(ZXING_SCAN_ACTION).apply {
            addCategory(Intent.CATEGORY_DEFAULT)
            putExtra("SCAN_MODE", "QR_CODE_MODE")
            putExtra("PROMPT_MESSAGE", "对准 Kindle 上的配对二维码")
        }
        val scanner = intent.resolveActivity(packageManager)
        if (scanner == null) {
            result.error(
                "SCANNER_UNAVAILABLE",
                "当前系统没有可用的扫码器，请手动输入 Kindle 上的 8 位配对码",
                null,
            )
            return
        }
        pendingScan = result
        try {
            startActivityForResult(intent, SCAN_REQUEST_CODE)
        } catch (error: ActivityNotFoundException) {
            pendingScan = null
            result.error(
                "SCANNER_UNAVAILABLE",
                "当前系统没有可用的扫码器，请手动输入 Kindle 上的 8 位配对码",
                error.message,
            )
        } catch (error: SecurityException) {
            pendingScan = null
            result.error(
                "SCANNER_UNAVAILABLE",
                "无权调用扫码器，请手动输入 Kindle 上的 8 位配对码",
                error.message,
            )
        }
    }

    @Suppress("DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode != SCAN_REQUEST_CODE) {
            super.onActivityResult(requestCode, resultCode, data)
            return
        }
        val result = pendingScan
        pendingScan = null
        if (result == null) return
        if (resultCode != Activity.RESULT_OK) {
            result.error("SCAN_CANCELLED", "已取消扫码，可手动输入 8 位配对码", null)
            return
        }
        val payload = data?.getStringExtra("SCAN_RESULT")?.trim()
        if (payload.isNullOrEmpty()) {
            result.error("SCAN_EMPTY", "扫码结果为空，请重试或手动输入 8 位配对码", null)
            return
        }
        result.success(payload)
    }

    override fun onDestroy() {
        val result = pendingScan
        pendingScan = null
        if (result != null) {
            try {
                result.error("SCANNER_CLOSED", "扫码已中断，请重试", null)
            } catch (_: IllegalStateException) {
                // The Flutter engine is already detached; nothing left to answer.
            }
        }
        super.onDestroy()
    }

    private companion object {
        const val QR_SCANNER_CHANNEL = "moyue/qr_scanner"
        const val ZXING_SCAN_ACTION = "com.google.zxing.client.android.SCAN"
        const val SCAN_REQUEST_CODE = 0x4D59
    }
}
