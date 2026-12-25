package com.benzi.manager

import android.app.ActivityOptions
import android.content.Intent
import android.graphics.Typeface
import android.os.Bundle
import android.text.InputType
import android.view.View
import android.widget.*
import android.app.Dialog
import android.view.Gravity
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
    private var popup: Dialog? = null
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
        render()
        if (state == null && intent.getBooleanExtra("scan", false)) scanner.launch(qrOptions())
        else if (state == null && !intent.getBooleanExtra("manage", false) && store.read().entries.isEmpty()) {
            guide()
        }
    }

    private fun guide() {
        popup = cardDialog("连接电脑端服务器") { dialog ->
            append(label("在电脑端打开「设置 → 跨端访问」，输入显示的地址或扫描配对码。", 15f, R.color.secondary_text), 12)
            append(action("输入地址", true) {
                dialog.dismiss()
                edit(null)
            }, 24)
            append(action("扫码配对") {
                dialog.dismiss()
                scanner.launch(qrOptions())
            }, 10)
            append(action("稍后") { dialog.dismiss() }, 10)
        }
    }

    override fun onDestroy() {
        popup?.dismiss()
        super.onDestroy()
    }

    private fun render() {
        val saved = store.read()
        if (saved.entries.isEmpty()) {
            setContentView(serverPage {
                append(label("我的书架", 28f).apply { setTypeface(typeface, Typeface.BOLD) })
                append(label("书架还未连接", 20f).apply {
                    gravity = Gravity.CENTER
                    setCompoundDrawablesWithIntrinsicBounds(0, R.drawable.ic_server, 0, 0)
                    compoundDrawablePadding = dp(16)
                }, 80)
                append(label("连接电脑后，你的作品会显示在这里。", 15f, R.color.secondary_text)
                    .apply { gravity = Gravity.CENTER }, 10)
                append(action("连接服务器", true) { guide() }, 28)
            })
            return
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
                popup = cardDialog(server.name) { dialog ->
                    append(action("编辑", true) {
                        dialog.dismiss()
                        edit(server)
                    }, 20)
                    append(deleteAction {
                        dialog.dismiss()
                        popup = cardDialog("删除此服务器？") { confirm ->
                            append(label("从此设备移除「${server.name}」，电脑端的作品会保留。", 15f, R.color.secondary_text), 12)
                            append(deleteAction {
                                confirm.dismiss()
                                store.update { remove(server.id) }
                                render()
                            }, 22)
                            append(action("取消") { confirm.dismiss() }, 10)
                        }
                    }, 10)
                    append(action("取消") { dialog.dismiss() }, 10)
                }
            })
            rows.append(row, 12)
        }
    }

    private fun edit(server: Server?) {
        val name = EditText(this).apply {
            hint = "名称（可选）"
            setText(server?.name)
            setTextColor(getColor(R.color.primary_text))
            setHintTextColor(getColor(R.color.secondary_text))
        }
        val url = EditText(this).apply {
            hint = "服务器地址或配对链接"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            setText(server?.baseUrl)
            setTextColor(getColor(R.color.primary_text))
            setHintTextColor(getColor(R.color.secondary_text))
        }
        popup = cardDialog(if (server == null) "添加服务器" else "编辑服务器") { dialog ->
            append(name, 14)
            append(url, 8)
            val error = label("请输入有效的 http:// 或 https:// 地址", 14f, R.color.error_text)
            append(error, 6)
            val submit = action(if (server == null) "连接" else "保存", true) {
                val pair = PairingParser.parse(url.text.toString()) ?: return@action
                val label = name.text.toString().ifBlank { pair.serverName ?: savedName(pair) }
                dialog.dismiss()
                if (server == null || pair.pairToken != null) connect(pair, label, server?.id)
                else {
                    store.update { save(pair.baseUrl, label, server.id, use = false) }
                    render()
                }
            }
            append(submit, 18)
            append(action("取消") { dialog.dismiss() }, 10)
            fun validate() {
                submit.isEnabled = PairingParser.parse(url.text.toString()) != null
                submit.alpha = if (submit.isEnabled) 1f else 0.5f
                error.visibility = if (submit.isEnabled || url.text.isEmpty()) View.GONE else View.VISIBLE
            }
            url.doAfterTextChanged { validate() }
            validate()
        }
    }

    private fun connect(pair: Pairing, label: String, editId: String? = null) {
        store.update { save(pair.baseUrl, label, editId) }
        fadeTo(Intent(this, WebViewActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra("base", pair.baseUrl).putExtra("ticket", WebLaunch.prepare(pair)))
    }
}
