package com.benzi.manager

import android.app.ActivityOptions
import android.content.Intent
import android.os.Bundle
import android.text.InputType
import android.view.View
import android.widget.*
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.widget.doAfterTextChanged
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions

internal fun qrOptions() = ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE)
    .setPrompt("扫描电脑端的配对二维码").setBeepEnabled(false)

internal fun AppCompatActivity.fadeTo(intent: Intent) {
    val options = ActivityOptions.makeCustomAnimation(this, android.R.anim.fade_in, android.R.anim.fade_out)
    startActivity(intent, options.toBundle())
    finish()
}

internal fun View.safeInsets() {
    ViewCompat.setOnApplyWindowInsetsListener(this) { view, insets ->
        val space = insets.getInsets(WindowInsetsCompat.Type.systemBars() or
            WindowInsetsCompat.Type.displayCutout())
        view.setPadding(space.left, space.top, space.right, space.bottom)
        insets
    }
}

class ServerListActivity : AppCompatActivity() {
    private val store by lazy { ServerStore(this) }
    private lateinit var rows: LinearLayout
    private val scanner = registerForActivityResult(ScanContract()) { result ->
        val raw = result.contents ?: return@registerForActivityResult
        val pairing = PairingParser.parse(raw)
        if (pairing == null) Toast.makeText(this, "二维码中的服务器地址无效", Toast.LENGTH_LONG).show()
        else connect(pairing, pairing.serverName ?: savedName(pairing))
    }

    private fun savedName(pair: Pairing) =
        store.read().entries.find { it.baseUrl == pair.baseUrl }?.name ?: pair.baseUrl

    private fun column() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
    private fun button(label: String, action: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        setOnClickListener { action() }
    }

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        if (state == null && !intent.getBooleanExtra("manage", false)) {
            store.read().active?.let {
                connect(Pairing(it.baseUrl, null, null), it.name)
                return
            }
        }
        val gap = (20 * resources.displayMetrics.density).toInt()
        rows = column()
        val content = column().apply {
            setPadding(gap, gap, gap, gap)
            addView(TextView(context).apply { text = "我的服务器"; textSize = 26f })
            addView(button("扫码配对") { scanner.launch(qrOptions()) })
            addView(button("手动添加服务器") { edit(null) })
            addView(rows)
        }
        setContentView(ScrollView(this).apply { safeInsets(); addView(content) })
    }

    override fun onResume() {
        super.onResume()
        if (!isFinishing) render()
    }

    private fun render() {
        rows.removeAllViews()
        for (server in store.read().entries) {
            val row = LinearLayout(this)
            row.addView(button(server.name + "\n" + server.baseUrl) {
                connect(Pairing(server.baseUrl, null, null), server.name)
            }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(button("管理") {
                AlertDialog.Builder(this).setTitle(server.name)
                    .setItems(arrayOf("编辑", "删除")) { _, index ->
                        if (index == 0) edit(server)
                        else AlertDialog.Builder(this).setMessage("删除此服务器？")
                            .setNegativeButton("取消", null)
                            .setPositiveButton("删除") { _, _ ->
                                store.update { remove(server.id) }
                                render()
                            }.show()
                    }.show()
            })
            rows.addView(row)
        }
    }

    private fun edit(server: Server?) {
        val name = EditText(this).apply { hint = "名称（可选）"; setText(server?.name) }
        val url = EditText(this).apply {
            hint = "服务器地址或配对链接"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            setText(server?.baseUrl)
        }
        val dialog = AlertDialog.Builder(this)
            .setTitle(if (server == null) "添加服务器" else "编辑服务器")
            .setView(column().apply { addView(name); addView(url) })
            .setNegativeButton("取消", null)
            .setPositiveButton(if (server == null) "连接" else "保存") { _, _ ->
                val pair = PairingParser.parse(url.text.toString()) ?: return@setPositiveButton
                val label = name.text.toString().ifBlank { pair.serverName ?: savedName(pair) }
                if (server == null || pair.pairToken != null) connect(pair, label, server?.id)
                else {
                    store.update { save(pair.baseUrl, label, server.id, use = false) }
                    render()
                }
            }.show()
        fun validate() {
            val valid = PairingParser.parse(url.text.toString()) != null
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).isEnabled = valid
            url.error = if (valid || url.text.isEmpty()) null else "请输入有效的 http:// 或 https:// 地址"
        }
        url.doAfterTextChanged { validate() }
        validate()
    }

    private fun connect(pair: Pairing, label: String, editId: String? = null) {
        store.update { save(pair.baseUrl, label, editId) }
        fadeTo(Intent(this, WebViewActivity::class.java)
            .putExtra("base", pair.baseUrl).putExtra("url", pair.mobileUrl()))
    }
}
