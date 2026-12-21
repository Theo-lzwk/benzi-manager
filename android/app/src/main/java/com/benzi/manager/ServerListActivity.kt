package com.benzi.manager

import android.app.ActivityOptions
import android.content.Intent
import android.graphics.Typeface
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

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        if (state == null && !intent.getBooleanExtra("manage", false)) {
            store.read().active?.let {
                connect(Pairing(it.baseUrl, null, null), it.name)
                return
            }
        }
        rows = column()
        setContentView(serverPage {
            append(label("我的服务器", 28f).apply { setTypeface(typeface, Typeface.BOLD) })
            append(rows, 24)
            append(LinearLayout(this@ServerListActivity).apply {
                fun addOption(button: Button, gap: Int = 0) {
                    addView(button, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply {
                        marginStart = dp(gap)
                    })
                }
                addOption(action("手动输入地址") { edit(null) })
                addOption(action("扫码配对") { scanner.launch(qrOptions()) }, 12)
            }, 20)
        })
    }

    override fun onResume() {
        super.onResume()
        if (!isFinishing) render()
    }

    private fun render() {
        rows.removeAllViews()
        val saved = store.read()
        if (saved.entries.isEmpty()) {
            rows.append(column().apply {
                background = rounded(getColor(R.color.card_surface), 16)
                setPadding(dp(20), dp(20), dp(20), dp(20))
                append(label("快速连接", 20f).apply { setTypeface(typeface, Typeface.BOLD) })
                append(label("在电脑端打开「设置 → 跨端访问」，输入显示的地址或扫描配对码。连接后，服务器会保存在这里。", 15f, R.color.secondary_text), 8)
            })
            return
        }
        rows.append(label("已保存的服务器", 16f, R.color.secondary_text))
        val recent = saved.active
        for (server in saved.entries) {
            val row = LinearLayout(this).apply {
                gravity = android.view.Gravity.CENTER_VERTICAL
                background = rounded(getColor(R.color.card_surface), 16)
                setPadding(dp(16), dp(8), dp(12), dp(8))
            }
            row.addView(column().apply {
                setPadding(0, dp(8), dp(12), dp(8))
                append(label(if (server == recent) "上次使用" else "已保存", 13f,
                    if (server == recent) R.color.app_accent else R.color.secondary_text).apply {
                    val icon = if (server == recent) R.drawable.ic_recent else R.drawable.ic_server
                    setCompoundDrawablesWithIntrinsicBounds(icon, 0, 0, 0)
                    compoundDrawablePadding = dp(6)
                    gravity = android.view.Gravity.CENTER_VERTICAL
                })
                append(label(server.name, 18f).apply { setTypeface(typeface, Typeface.BOLD) }, 6)
                if (server.name != server.baseUrl) append(label(server.baseUrl, 14f, R.color.secondary_text), 4)
                contentDescription = "连接 ${server.name}，${server.baseUrl}"
                setOnClickListener { connect(Pairing(server.baseUrl, null, null), server.name) }
            }, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(action("管理") {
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
            rows.append(row, 12)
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
            .setView(column().apply {
                setPadding(dp(20), dp(8), dp(20), 0)
                append(name)
                append(url, 8)
            })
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
