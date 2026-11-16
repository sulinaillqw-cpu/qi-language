package dev.qi.inspection

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

class MainActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()
    private val closed = AtomicBoolean(false)
    private val cancelFile = AtomicBoolean(false)
    private val sessionLock = Any()
    @Volatile private var handle = 0L
    private var nextId = 1L
    private var pendingId = 0L
    private var editingId = 0L
    private var exportToken: String? = null
    private var pickerRequest = 0
    private var fileActive = false
    private var resumeExportPending = false
    private var needsInitialQuery = true
    @Volatile private var preserveExportCache = false
    private lateinit var status: TextView
    private lateinit var list: LinearLayout
    private lateinit var titleInput: EditText
    private lateinit var categoryInput: EditText
    private lateinit var notesInput: EditText
    private lateinit var recordStatus: Spinner
    private lateinit var titleQuery: EditText
    private lateinit var categoryQuery: EditText
    private lateinit var statusQuery: Spinner
    private val controls = mutableListOf<View>()
    private val recordButtons = mutableListOf<Button>()

    private companion object {
        const val IMPORT_REQUEST = 10
        const val EXPORT_REQUEST = 11
        const val MAX_FILE_BYTES = 16 * 1024 * 1024
        const val MAX_EXPORT_CANDIDATES = 4
        const val FILE_CHUNK_BYTES = 65_536
        // Preserve candidates owned by other activities while reclaiming process-death orphans.
        val exportCacheLock = Any()
        val activeExportTokens = mutableSetOf<String>()
        val tokenPattern = Regex("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val scroll = ScrollView(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            window.setDecorFitsSystemWindows(false)
            window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING)
            scroll.setOnApplyWindowInsetsListener { view, insets ->
                val appearance = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                    WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
                view.windowInsetsController?.setSystemBarsAppearance(appearance, appearance)
                val safe = insets.getInsets(
                    WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime()
                )
                view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
                insets
            }
        }
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(24, 20, 24, 24)
        }
        scroll.addView(root)
        setContentView(scroll)
        scroll.requestApplyInsets()
        root.addView(TextView(this).apply { text = "巡检记录"; textSize = 26f })
        status = TextView(this).apply { text = "正在打开记录库…"; textSize = 15f }
        root.addView(status)
        val actions = LinearLayout(this)
        root.addView(actions)
        button(actions, "新增") { clearDraft() }
        button(actions, "恢复替换") { openImportPicker() }
        button(actions, "导出") { submit(JSONObject().put("operation", "export")) }
        button(actions, "载入") { submit(JSONObject().put("operation", "reload")) }
        root.addView(Button(this).apply {
            text = "取消当前操作"
            setOnClickListener {
                cancelFile.set(true)
                if (handle != 0L && pendingId != 0L) {
                    try { NativeBridge.cancel(handle, pendingId) }
                    catch (error: Exception) { showError(error) }
                }
            }
        })
        titleQuery = field(root, "标题包含")
        categoryQuery = field(root, "类别筛选，留空为全部")
        statusQuery = choices(root, arrayOf("全部状态", "待处理", "已处理"))
        button(root, "筛选") { query() }
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(list)
        root.addView(TextView(this).apply { text = "新增 / 编辑记录"; textSize = 21f })
        titleInput = field(root, "标题")
        categoryInput = field(root, "类别")
        recordStatus = choices(root, arrayOf("待处理", "已处理"))
        notesInput = field(root, "备注").apply { setSingleLine(false); minLines = 3 }
        val editActions = LinearLayout(this)
        root.addView(editActions)
        button(editActions, "保存记录") { save() }
        button(editActions, "放弃编辑") { clearDraft() }
        if (savedInstanceState != null) {
            editingId = savedInstanceState.getLong("editingId")
            titleInput.setText(savedInstanceState.getString("draftTitle", ""))
            categoryInput.setText(savedInstanceState.getString("draftCategory", ""))
            notesInput.setText(savedInstanceState.getString("draftNotes", ""))
            recordStatus.setSelection(savedInstanceState.getInt("draftStatus"))
            exportToken = savedInstanceState.getString("exportToken")
            pickerRequest = savedInstanceState.getInt("pickerRequest")
            fileActive = exportToken != null && pickerRequest != EXPORT_REQUEST
            resumeExportPending = fileActive
        }
        val restoredToken = exportToken
        if (restoredToken != null && tokenPattern.matches(restoredToken)) {
            synchronized(exportCacheLock) { activeExportTokens.add(restoredToken) }
        }
        enable(false)
        executor.execute {
            try {
                val cacheError = try {
                    cleanExportCache()
                    if (restoredToken != null) checkedExportFile(restoredToken)
                    null
                } catch (error: Exception) { error }
                val created = NativeBridge.create(filesDir.absolutePath.toByteArray(Charsets.UTF_8))
                val retained = synchronized(sessionLock) {
                    if (closed.get()) false else { handle = created; true }
                }
                if (!retained) { NativeBridge.close(created); return@execute }
                onUi {
                    if (cacheError != null && restoredToken != null && exportToken == restoredToken) {
                        discardExportCandidate()
                        pickerRequest = 0
                        fileActive = false
                        resumeExportPending = false
                        showError(IOException("导出缓存不可用，请重新导出。${cacheError.message}", cacheError))
                    } else if (cacheError != null && restoredToken == null) {
                        showError(IOException("私有导出缓存无法清理。${cacheError.message}", cacheError))
                    }
                    enable(true)
                    when {
                        resumeExportPending && exportToken != null -> {
                            resumeExportPending = false
                            offerExportResume()
                        }
                        pickerRequest != 0 -> status.text = "等待选择文件位置…"
                        canInteract() -> { status.text = "记录库已打开"; query() }
                    }
                }
            } catch (error: Exception) { onUi { showError(error) } }
        }
    }

    private fun field(parent: LinearLayout, hintText: String): EditText =
        EditText(this).apply {
            hint = hintText
            setSingleLine(true)
            parent.addView(this)
            controls.add(this)
        }

    private fun choices(parent: LinearLayout, values: Array<String>): Spinner =
        Spinner(this).apply {
            adapter = ArrayAdapter(this@MainActivity, android.R.layout.simple_spinner_dropdown_item, values)
            parent.addView(this)
            controls.add(this)
        }

    private fun button(parent: LinearLayout, textValue: String, action: () -> Unit) {
        val button = Button(this).apply { text = textValue; setOnClickListener { action() } }
        controls.add(button)
        parent.addView(button)
    }

    private fun canInteract(): Boolean =
        handle != 0L && pendingId == 0L && !fileActive && pickerRequest == 0 && !closed.get()

    private fun enable(value: Boolean) {
        val enabled = value && canInteract()
        controls.forEach { it.isEnabled = enabled }
        recordButtons.forEach { it.isEnabled = enabled }
    }
    private fun onUi(action: () -> Unit) { runOnUiThread { if (!closed.get()) action() } }
    private fun showError(error: Throwable) {
        status.text = error.message ?: "操作未完成"
        AlertDialog.Builder(this).setTitle("操作未完成").setMessage(error.message).setPositiveButton("知道了", null).show()
    }

    private fun clearDraft() {
        editingId = 0
        titleInput.setText("")
        categoryInput.setText("")
        notesInput.setText("")
        recordStatus.setSelection(0)
    }

    private fun query() {
        val query = JSONObject().put("title_contains", titleQuery.text.toString())
            .put("category", categoryQuery.text.toString().ifEmpty { null } ?: JSONObject.NULL)
            .put("status", when (statusQuery.selectedItemPosition) { 1 -> "open"; 2 -> "resolved"; else -> JSONObject.NULL })
        submit(JSONObject().put("operation", "query").put("query", query))
    }

    private fun save() {
        val draft = JSONObject().put("title", titleInput.text.toString())
            .put("category", categoryInput.text.toString()).put("notes", notesInput.text.toString())
        val request = JSONObject().put("draft", draft)
        if (editingId == 0L) request.put("operation", "add")
        else {
            draft.put("status", if (recordStatus.selectedItemPosition == 0) "open" else "resolved")
            request.put("operation", "edit").put("id", editingId)
        }
        submit(request)
    }

    private fun submit(request: JSONObject, attachment: ByteArray = ByteArray(0)) {
        if (!canInteract()) return
        if (nextId == Long.MAX_VALUE) {
            status.text = "请求编号已用尽，请重新打开软件"
            return
        }
        val id = nextId++
        pendingId = id
        request.put("protocol_version", 1).put("request_id", id)
        enable(false)
        cancelFile.set(false)
        status.text = "正在处理…"
        executor.execute {
            try {
                NativeBridge.submit(handle, request.toString().toByteArray(Charsets.UTF_8), attachment)
                while (!closed.get()) {
                    val response = JSONObject(NativeBridge.poll(handle, id).toString(Charsets.UTF_8))
                    if (response.getString("outcome") != "pending") {
                        onUi { pendingId = 0; enable(true); receive(response) }
                        break
                    }
                    Thread.sleep(30)
                }
            } catch (error: Exception) {
                onUi { pendingId = 0; enable(true); showError(error) }
            }
        }
    }

    private fun receive(response: JSONObject) {
        when (response.getString("outcome")) {
            "committed" -> { clearDraft(); status.text = "已保存"; query() }
            "reloaded" -> { status.text = "已重新载入"; query() }
            "view" -> render(response.getJSONArray("records"))
            "import_preview" -> {
                val preview = response.getJSONObject("preview")
                AlertDialog.Builder(this).setTitle("从文件恢复并替换")
                    .setMessage("文件包含" + preview.getInt("record_count") + "条记录，确认后将替换本机全部记录。")
                    .setNegativeButton("取消") { _, _ -> loadInitialRecords() }
                    .setOnCancelListener { loadInitialRecords() }
                    .setPositiveButton("确认恢复") { _, _ ->
                        submit(JSONObject().put("operation", "import_replace").put("preview_id", preview.getLong("preview_id")))
                    }.show()
            }
            "export" -> prepareExport(response.getJSONObject("snapshot"))
            "cancelled" -> status.text = "操作已取消"
            "business_rejected" -> status.text = response.getJSONObject("error").getString("message")
            "conflict" -> status.text = "其他窗口已修改记录，请载入后继续"
            else -> {
                status.text = "操作未完成，请载入或查看详情"
                AlertDialog.Builder(this).setTitle("操作详情").setMessage(response.toString(2)).setPositiveButton("知道了", null).show()
            }
        }
    }

    private fun render(records: JSONArray) {
        needsInitialQuery = false
        list.removeAllViews()
        recordButtons.clear()
        list.addView(TextView(this).apply { text = "显示" + records.length() + "条记录" })
        for (index in 0 until records.length()) {
            val record = records.getJSONObject(index)
            val card = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(4, 14, 4, 14)
            }
            card.addView(TextView(this).apply {
                text = "#" + record.getLong("id") + "  " + record.getString("title")
                textSize = 18f
            })
            card.addView(TextView(this).apply {
                text = record.getString("category") + " · " + if (record.getString("status") == "open") "待处理" else "已处理"
            })
            card.addView(TextView(this).apply { text = record.getString("notes") })
            card.addView(Button(this).apply {
                text = "编辑"
                isEnabled = canInteract()
                recordButtons.add(this)
                setOnClickListener {
                    if (canInteract()) {
                        editingId = record.getLong("id")
                        titleInput.setText(record.getString("title"))
                        categoryInput.setText(record.getString("category"))
                        notesInput.setText(record.getString("notes"))
                        recordStatus.setSelection(if (record.getString("status") == "open") 0 else 1)
                    }
                }
            })
            card.addView(Button(this).apply {
                text = "删除"
                isEnabled = canInteract()
                recordButtons.add(this)
                setOnClickListener {
                    if (canInteract()) {
                        AlertDialog.Builder(this@MainActivity)
                            .setTitle("删除记录")
                            .setMessage("确认删除记录 #" + record.getLong("id") + "  " + record.getString("title") + "？")
                            .setNegativeButton("取消", null)
                            .setPositiveButton("确认删除") { _, _ ->
                                submit(JSONObject().put("operation", "delete").put("id", record.getLong("id")))
                            }.show()
                    }
                }
            })
            list.addView(card)
        }
        status.text = "记录已载入"
    }

    private fun openImportPicker() {
        if (!canInteract()) return
        pickerRequest = IMPORT_REQUEST
        enable(false)
        try {
            startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "*/*"
            }, IMPORT_REQUEST)
        } catch (error: Exception) {
            pickerRequest = 0
            enable(true)
            showError(error)
        }
    }

    private fun openExportPicker() {
        fileActive = false
        pickerRequest = EXPORT_REQUEST
        enable(false)
        try {
            startActivityForResult(Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "application/json"
                putExtra(Intent.EXTRA_TITLE, "巡检记录.json")
            }, EXPORT_REQUEST)
        } catch (error: Exception) {
            pickerRequest = 0
            val cleanup = discardExportCandidate()
            enable(true)
            showError(withCleanupError(error, cleanup))
            loadInitialRecords()
        }
    }

    private fun offerExportResume() {
        fileActive = true
        enable(false)
        AlertDialog.Builder(this).setTitle("继续导出")
            .setMessage("上次导出的快照已保留，原目标文件可能不完整，请重新选择导出位置。")
            .setCancelable(false)
            .setPositiveButton("选择位置") { _, _ -> openExportPicker() }
            .setNegativeButton("取消导出") { _, _ ->
                fileActive = false
                val cleanup = discardExportCandidate()
                enable(true)
                if (cleanup != null) showError(cleanup) else status.text = "已取消导出"
                loadInitialRecords()
            }.show()
    }

    private fun prepareExport(snapshot: JSONObject) {
        val bytes = snapshot.toString().toByteArray(Charsets.UTF_8)
        if (bytes.size > MAX_FILE_BYTES) {
            showError(IOException("导出文件超过16 MiB"))
            return
        }
        fileActive = true
        cancelFile.set(false)
        enable(false)
        status.text = "正在准备导出快照…"
        executor.execute {
            try {
                val token = writeExportCandidate(bytes)
                runOnUiThread {
                    if (closed.get()) {
                        deleteExportCandidate(token)
                    } else {
                        exportToken = token
                        openExportPicker()
                    }
                }
            } catch (error: Exception) {
                onUi {
                    fileActive = false
                    enable(true)
                    showError(error)
                }
            }
        }
    }

    private fun exportDirectory(): File = File(filesDir, "pending-exports")

    private fun exportFile(token: String): File {
        require(tokenPattern.matches(token)) { "导出缓存标识无效" }
        return File(exportDirectory(), "$token.json")
    }

    private fun checkedExportFile(token: String): File {
        val file = exportFile(token)
        require(file.isFile && file.length() in 1L..MAX_FILE_BYTES.toLong()) {
            "导出快照已失效，请重新导出"
        }
        return file
    }

    private fun cleanExportCache() = synchronized(exportCacheLock) {
        val directory = exportDirectory()
        if (directory.exists()) {
            val files = directory.listFiles() ?: throw IOException("无法读取私有导出缓存目录")
            for (file in files) {
                val token = file.name.removeSuffix(".json")
                if (token !in activeExportTokens) file.delete()
            }
        }
    }

    private fun writeExportCandidate(bytes: ByteArray): String {
        val token = UUID.randomUUID().toString()
        val file = synchronized(exportCacheLock) {
            cleanExportCache()
            val directory = exportDirectory()
            check(directory.isDirectory || directory.mkdirs()) { "无法创建私有导出缓存目录" }
            val files = directory.listFiles() ?: throw IOException("无法读取私有导出缓存目录")
            check(files.size < MAX_EXPORT_CANDIDATES) { "待导出快照已达4份，请先完成或取消其他导出" }
            val candidate = exportFile(token)
            check(candidate.createNewFile()) { "无法创建导出快照" }
            activeExportTokens.add(token)
            candidate
        }
        try {
            file.outputStream().use { output ->
                var offset = 0
                while (offset < bytes.size) {
                    checkFileCancellation("导出准备已取消")
                    val count = minOf(FILE_CHUNK_BYTES, bytes.size - offset)
                    output.write(bytes, offset, count)
                    offset += count
                }
                checkFileCancellation("导出准备已取消")
                output.fd.sync()
            }
            return token
        } catch (error: Exception) {
            throw withCleanupError(error, deleteExportCandidate(token))
        }
    }

    private fun deleteExportCandidate(token: String): Exception? = synchronized(exportCacheLock) {
        activeExportTokens.remove(token)
        try {
            val file = exportFile(token)
            if (file.exists() && !file.delete()) IOException("导出缓存清理失败，将在下次打开时重试") else null
        } catch (error: Exception) { error }
    }

    private fun discardExportCandidate(): Exception? {
        val token = exportToken ?: return null
        exportToken = null
        return deleteExportCandidate(token)
    }

    private fun withCleanupError(error: Exception, cleanup: Exception?): Exception =
        if (cleanup == null) error else IOException("${error.message}\n${cleanup.message}", error)

    private fun checkFileCancellation(message: String) {
        check(!cancelFile.get() && !closed.get()) { message }
    }

    private fun loadInitialRecords() {
        if (needsInitialQuery && canInteract()) query()
    }

    private fun finishExport(token: String, error: Exception?) {
        runOnUiThread {
            if (closed.get()) {
                if (!preserveExportCache) deleteExportCandidate(token)
                return@runOnUiThread
            }
            exportToken = null
            val cleanup = deleteExportCandidate(token)
            fileActive = false
            enable(true)
            when {
                error != null -> showError(withCleanupError(error, cleanup))
                cleanup != null -> showError(IOException("文件已导出。${cleanup.message}", cleanup))
                else -> status.text = "已导出"
            }
            loadInitialRecords()
        }
    }

    @Deprecated("Android framework activity result bridge")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != IMPORT_REQUEST && requestCode != EXPORT_REQUEST) return
        resumeExportPending = false
        pickerRequest = 0
        val uri = data?.data
        if (resultCode != RESULT_OK || uri == null) {
            val cleanup = if (requestCode == EXPORT_REQUEST) discardExportCandidate() else null
            fileActive = false
            enable(true)
            if (cleanup != null) showError(cleanup) else status.text = "已取消文件选择"
            loadInitialRecords()
            return
        }
        fileActive = true
        enable(false)
        cancelFile.set(false)
        val token = exportToken
        executor.execute {
            try {
                if (requestCode == IMPORT_REQUEST) {
                    val output = ByteArrayOutputStream()
                    contentResolver.openInputStream(uri).use { input ->
                        requireNotNull(input) { "文件无法打开" }
                        val buffer = ByteArray(FILE_CHUNK_BYTES)
                        while (true) {
                            checkFileCancellation("读取已取消")
                            val count = input.read(buffer)
                            if (count < 0) break
                            require(output.size() + count <= MAX_FILE_BYTES) { "文件超过16 MiB" }
                            output.write(buffer, 0, count)
                        }
                    }
                    checkFileCancellation("读取已取消")
                    onUi {
                        fileActive = false
                        enable(true)
                        submit(JSONObject().put("operation", "preview_import"), output.toByteArray())
                    }
                } else {
                    val candidateToken = token ?: error("导出快照已失效，请重新导出")
                    val candidate = checkedExportFile(candidateToken)
                    candidate.inputStream().use { input ->
                        contentResolver.openOutputStream(uri, "wt").use { output ->
                            requireNotNull(output) { "导出位置无法打开" }
                            val buffer = ByteArray(FILE_CHUNK_BYTES)
                            var total = 0
                            while (true) {
                                checkFileCancellation("导出已取消")
                                val count = input.read(buffer)
                                if (count < 0) break
                                total += count
                                require(total <= MAX_FILE_BYTES) { "导出文件超过16 MiB" }
                                checkFileCancellation("导出已取消")
                                output.write(buffer, 0, count)
                            }
                            checkFileCancellation("导出已取消")
                            output.flush()
                        }
                    }
                    finishExport(candidateToken, null)
                }
            } catch (error: Exception) {
                if (requestCode == EXPORT_REQUEST && token != null) {
                    finishExport(token, IOException("导出未完成，目标可能保留不完整文件。\n$uri\n${error.message}", error))
                } else {
                    onUi {
                        fileActive = false
                        enable(true)
                        showError(error)
                        loadInitialRecords()
                    }
                }
            }
        }
    }

    override fun onSaveInstanceState(state: Bundle) {
        state.putLong("editingId", editingId)
        state.putString("draftTitle", titleInput.text.toString())
        state.putString("draftCategory", categoryInput.text.toString())
        state.putString("draftNotes", notesInput.text.toString())
        state.putInt("draftStatus", recordStatus.selectedItemPosition)
        // The bounded document remains in private storage across rotation and process recreation.
        state.putString("exportToken", exportToken)
        state.putInt("pickerRequest", pickerRequest)
        super.onSaveInstanceState(state)
    }

    override fun onDestroy() {
        preserveExportCache = !isFinishing
        cancelFile.set(true)
        val previous = synchronized(sessionLock) {
            closed.set(true)
            val owned = handle
            handle = 0
            owned
        }
        if (previous != 0L) try { NativeBridge.close(previous) } catch (_: Exception) { }
        if (!preserveExportCache) discardExportCandidate()
        executor.shutdown()
        super.onDestroy()
    }
}
