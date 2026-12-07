use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    time::Duration,
};

use eframe::egui;
use qi_inspection_core::{
    dto::{CategoryFilter, Draft, Filter, Record, RuleConfig, Status, StatusFilter},
    session::{Operation, Outcome, PollResult, Request, Session, SessionConfig},
};

const MAX_IMPORT_BYTES: u64 = 16 * 1024 * 1024;

enum FileResult {
    Import(Result<Vec<u8>, String>),
    Export(Result<PathBuf, String>),
}

pub struct InspectionApp {
    opening: Receiver<Result<Session, String>>,
    directory: PathBuf,
    opening_failed: bool,
    session: Option<Session>,
    records: Vec<Record>,
    draft: Option<(Option<i64>, Draft)>,
    delete_candidate: Option<(i64, String)>,
    title_filter: String,
    category_filter: String,
    status_filter: u8,
    rules: RuleConfig,
    next_request: i64,
    pending: Option<i64>,
    preview: Option<(i64, usize)>,
    query_after_commit: bool,
    message: String,
    details: String,
    file_tx: Sender<FileResult>,
    file_rx: Receiver<FileResult>,
    file_active: bool,
    file_cancel: Arc<AtomicBool>,
}

impl InspectionApp {
    pub fn new(context: &eframe::CreationContext<'_>, directory: PathBuf) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        for (name, path) in [
            ("cjk", r"C:\Windows\Fonts\msyh.ttc"),
            ("emoji", r"C:\Windows\Fonts\seguiemj.ttf"),
        ] {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
                fonts
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .push(name.into());
            }
        }
        context.egui_ctx.set_fonts(fonts);
        context.egui_ctx.set_visuals(egui::Visuals::light());
        let opening = open_session(directory.clone(), context.egui_ctx.clone());
        let (file_tx, file_rx) = mpsc::channel();
        Self {
            opening,
            directory,
            opening_failed: false,
            session: None,
            records: Vec::new(),
            draft: None,
            delete_candidate: None,
            title_filter: String::new(),
            category_filter: String::new(),
            status_filter: 0,
            rules: RuleConfig::default(),
            next_request: 1,
            pending: None,
            preview: None,
            query_after_commit: false,
            message: "正在打开记录库…".into(),
            details: String::new(),
            file_tx,
            file_rx,
            file_active: false,
            file_cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn submit(&mut self, operation: Operation) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let request_id = self.next_request;
        let Some(next) = request_id.checked_add(1) else {
            self.message = "请求编号已用尽，请重新打开软件".into();
            return;
        };
        match session.submit(Request {
            request_id,
            operation,
        }) {
            Ok(()) => {
                self.next_request = next;
                self.pending = Some(request_id);
                self.details.clear();
            }
            Err(error) => self.show_error("操作未受理，请重试或重新载入", format!("{error:?}")),
        }
    }

    fn query(&mut self) {
        self.submit(Operation::Query(Filter {
            title_contains: self.title_filter.clone(),
            category: if self.category_filter.is_empty() {
                CategoryFilter::Any
            } else {
                CategoryFilter::Exact(self.category_filter.clone())
            },
            status: match self.status_filter {
                1 => StatusFilter::Exact(Status::Open),
                2 => StatusFilter::Exact(Status::Resolved),
                _ => StatusFilter::Any,
            },
        }));
    }

    fn show_error(&mut self, message: &str, details: String) {
        self.message = message.into();
        self.details = details;
    }

    fn poll(&mut self) {
        if self.session.is_none() {
            if let Ok(result) = self.opening.try_recv() {
                match result {
                    Ok(session) => {
                        self.records = session.snapshot().snapshot.records;
                        self.session = Some(session);
                        self.message = "记录库已打开".into();
                    }
                    Err(error) => {
                        self.opening_failed = true;
                        self.show_error("记录库打开失败，请保留数据文件并查看详情", error);
                    }
                }
            }
        }
        while let Ok(event) = self.file_rx.try_recv() {
            self.file_active = false;
            match event {
                FileResult::Import(Ok(bytes)) => self.submit(Operation::PreviewImport(bytes)),
                FileResult::Export(Ok(path)) => {
                    self.message = format!("已导出到 {}", path.display())
                }
                FileResult::Import(Err(error)) | FileResult::Export(Err(error)) => {
                    self.show_error("文件操作未完成", error);
                }
            }
        }
        let Some(id) = self.pending else { return };
        let result = self.session.as_ref().map(|session| session.poll(id));
        if let Some(PollResult::Completed(response)) = result {
            self.pending = None;
            match response.outcome {
                Outcome::Committed(snapshot) => {
                    self.records = snapshot.records;
                    self.draft = None;
                    self.preview = None;
                    let deleted = self.delete_candidate.take().is_some();
                    self.message = if response.late_cancelled {
                        if deleted {
                            "删除已经完成，取消请求到达时数据已提交".into()
                        } else {
                            "保存已经完成，取消请求到达时数据已提交".into()
                        }
                    } else if deleted {
                        "已删除".into()
                    } else {
                        "已保存".into()
                    };
                    self.query_after_commit = true;
                }
                Outcome::Reloaded(snapshot) => {
                    self.records = snapshot.records;
                    self.preview = None;
                    self.delete_candidate = None;
                    self.message = "已重新载入".into();
                    self.query_after_commit = true;
                }
                Outcome::View(records) => self.records = records,
                Outcome::RulesConfigured(rules) => {
                    self.rules = rules;
                    self.preview = None;
                    self.message = if rules.require_resolution_notes {
                        "已启用处理备注要求，本次会话有效".into()
                    } else {
                        "已关闭处理备注要求，本次会话有效".into()
                    };
                }
                Outcome::ImportPreview(preview) => {
                    self.preview = Some((preview.preview_id, preview.record_count));
                    self.message = "文件校验通过，请确认恢复替换".into();
                }
                Outcome::Export(bytes) => self.export_file(bytes),
                Outcome::BusinessRejected(error) => {
                    self.delete_candidate = None;
                    self.show_error(
                        &error.message,
                        format!("{}\n{:?}", error.code, error.target),
                    );
                }
                Outcome::Cancelled => {
                    self.delete_candidate = None;
                    self.message = "操作已取消".into();
                }
                Outcome::Conflict { .. } => {
                    self.delete_candidate = None;
                    self.show_error(
                        "记录已被其他窗口更新，请重新载入后再保存",
                        format!("{:?}", response.outcome),
                    );
                }
                Outcome::StorageFailed(error) if self.delete_candidate.is_some() => {
                    self.show_error("删除未完成，请重试或取消删除", format!("{error:?}"));
                }
                other => {
                    self.delete_candidate = None;
                    self.show_error(
                        "操作未完成，请查看详情后重试或重新载入",
                        format!("{other:?}"),
                    );
                }
            }
        } else if let Some(PollResult::UnknownRequest) = result {
            self.pending = None;
            self.delete_candidate = None;
            self.show_error("请求状态已过期，请重新载入", format!("request_id={id}"));
        }
        if self.pending.is_none() && self.query_after_commit {
            self.query_after_commit = false;
            self.query();
        }
    }

    fn import_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("巡检数据", &["json"])
            .pick_file()
        else {
            return;
        };
        self.file_active = true;
        self.file_cancel = Arc::new(AtomicBool::new(false));
        self.message = "正在读取导入文件…".into();
        let cancel = self.file_cancel.clone();
        let sender = self.file_tx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let file = File::open(path).map_err(|error| error.to_string())?;
                let mut bytes = Vec::new();
                file.take(MAX_IMPORT_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|error| error.to_string())?;
                if cancel.load(Ordering::Acquire) {
                    return Err("读取已取消".into());
                }
                if bytes.len() as u64 > MAX_IMPORT_BYTES {
                    return Err("导入文件超过16 MiB".into());
                }
                Ok(bytes)
            })();
            let _ = sender.send(FileResult::Import(result));
        });
    }

    fn export_file(&mut self, bytes: Vec<u8>) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("巡检数据", &["json"])
            .set_file_name("巡检记录.json")
            .save_file()
        else {
            self.message = "已取消导出".into();
            return;
        };
        self.file_active = true;
        self.file_cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.file_cancel.clone();
        let sender = self.file_tx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(|error| format!("{}，请选择新的导出文件名", error))?;
                let write_result = (|| {
                    for chunk in bytes.chunks(65_536) {
                        if cancel.load(Ordering::Acquire) {
                            return Err("导出已取消".to_owned());
                        }
                        file.write_all(chunk).map_err(|error| error.to_string())?;
                    }
                    file.sync_all().map_err(|error| error.to_string())
                })();
                drop(file);
                if let Err(error) = write_result {
                    let cleanup = std::fs::remove_file(&path);
                    return Err(match cleanup {
                        Ok(()) => error,
                        Err(cleanup) => {
                            format!("{error}。残留文件 {}，清理失败 {cleanup}", path.display())
                        }
                    });
                }
                Ok(path)
            })();
            let _ = sender.send(FileResult::Export(result));
        });
    }

    fn draft_form(&mut self, ui: &mut egui::Ui, enabled: bool) {
        let mut command = None;
        let mut close = false;
        if let Some((id, draft)) = self.draft.as_mut() {
            if !enabled {
                ui.disable();
            }
            ui.heading(if id.is_some() {
                "编辑记录"
            } else {
                "新增记录"
            });
            ui.add_space(12.0);
            let title_label = ui.label("标题");
            let mut title = ui
                .add(egui::TextEdit::singleline(&mut draft.title).desired_width(f32::INFINITY))
                .labelled_by(title_label.id);
            accessible_value(ui, &mut title, &mut draft.title);
            let category_label = ui.label("类别");
            let mut category = ui
                .add(egui::TextEdit::singleline(&mut draft.category).desired_width(f32::INFINITY))
                .labelled_by(category_label.id);
            accessible_value(ui, &mut category, &mut draft.category);
            if id.is_some() {
                egui::ComboBox::from_id_salt("draft-status")
                    .selected_text(status_text(draft.status))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut draft.status, Status::Open, "待处理");
                        ui.selectable_value(&mut draft.status, Status::Resolved, "已处理");
                    });
            }
            let notes_label = ui.label("备注");
            let mut notes = ui
                .add(
                    egui::TextEdit::multiline(&mut draft.notes)
                        .desired_width(f32::INFINITY)
                        .desired_rows(8),
                )
                .labelled_by(notes_label.id);
            accessible_value(ui, &mut notes, &mut draft.notes);
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(enabled, egui::Button::new("保存记录"))
                    .clicked()
                {
                    command = Some(match *id {
                        Some(id) => Operation::Edit {
                            id,
                            draft: draft.clone(),
                        },
                        None => Operation::Add(draft.clone()),
                    });
                }
                if ui
                    .add_enabled(enabled, egui::Button::new("放弃编辑"))
                    .clicked()
                {
                    close = true;
                }
            });
        }
        if close {
            self.draft = None;
        }
        if let Some(command) = command {
            self.submit(command);
        }
    }
}

impl eframe::App for InspectionApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        let busy = self.pending.is_some() || self.file_active;
        let ready = self.session.is_some() && !busy && self.delete_candidate.is_none();
        if busy || (self.session.is_none() && !self.opening_failed) {
            ui.ctx().request_repaint_after(Duration::from_millis(80));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("巡检记录");
                ui.add_space(20.0);
                if ui
                    .add_enabled(ready, egui::Button::new("新增记录"))
                    .clicked()
                {
                    self.draft = Some((
                        None,
                        Draft {
                            title: String::new(),
                            category: String::new(),
                            status: Status::Open,
                            notes: String::new(),
                        },
                    ));
                }
                if ui
                    .add_enabled(ready, egui::Button::new("从文件恢复并替换"))
                    .clicked()
                {
                    self.import_file();
                }
                if ui
                    .add_enabled(ready, egui::Button::new("导出全部"))
                    .clicked()
                {
                    self.submit(Operation::Export);
                }
                if ui
                    .add_enabled(ready, egui::Button::new("重新载入"))
                    .clicked()
                {
                    self.submit(Operation::Reload);
                }
                if busy && ui.button("取消当前操作").clicked() {
                    self.file_cancel.store(true, Ordering::Release);
                    if let (Some(session), Some(id)) = (&self.session, self.pending) {
                        let _ = session.cancel(id);
                    }
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if busy {
                    ui.spinner();
                }
                ui.label(&self.message);
            });
            if !self.details.is_empty() {
                ui.collapsing("查看详情", |ui| {
                    ui.label(&self.details);
                });
            }
            if self.opening_failed && ui.button("重试打开记录库").clicked() {
                self.opening = open_session(self.directory.clone(), ui.ctx().clone());
                self.opening_failed = false;
                self.message = "正在重新打开记录库…".into();
            }
            ui.separator();
            let mut require_resolution_notes = self.rules.require_resolution_notes;
            if ui
                .add_enabled(
                    ready,
                    egui::Checkbox::new(
                        &mut require_resolution_notes,
                        "已处理记录必须填写备注（本次会话）",
                    ),
                )
                .changed()
            {
                self.submit(Operation::ConfigureRules(RuleConfig {
                    require_resolution_notes,
                }));
            }
            if let Some((preview_id, count)) = self.preview {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(format!(
                        "文件包含 {count} 条记录，确认后将替换本机全部记录。"
                    ));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(ready, egui::Button::new("确认恢复并替换"))
                            .clicked()
                        {
                            self.submit(Operation::ImportReplace { preview_id });
                        }
                        if ui
                            .add_enabled(ready, egui::Button::new("取消恢复"))
                            .clicked()
                        {
                            self.preview = None;
                        }
                    });
                });
            }
            if let Some((id, title)) = self.delete_candidate.clone() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(format!("确认删除记录 #{id}  {title}？"));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!busy, egui::Button::new("确认删除"))
                            .clicked()
                        {
                            self.submit(Operation::Delete { id });
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::new("取消删除"))
                            .clicked()
                        {
                            self.delete_candidate = None;
                        }
                    });
                });
            }
            ui.horizontal(|ui| {
                let title_label = ui.label("标题包含");
                let mut title = ui
                    .add(egui::TextEdit::singleline(&mut self.title_filter).desired_width(180.0))
                    .labelled_by(title_label.id);
                accessible_value(ui, &mut title, &mut self.title_filter);
                let category_label = ui.label("类别");
                let mut category = ui
                    .add(egui::TextEdit::singleline(&mut self.category_filter).desired_width(100.0))
                    .labelled_by(category_label.id);
                accessible_value(ui, &mut category, &mut self.category_filter);
                egui::ComboBox::from_id_salt("filter-status")
                    .selected_text(match self.status_filter {
                        1 => "待处理",
                        2 => "已处理",
                        _ => "全部状态",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.status_filter, 0, "全部状态");
                        ui.selectable_value(&mut self.status_filter, 1, "待处理");
                        ui.selectable_value(&mut self.status_filter, 2, "已处理");
                    });
                if ui.add_enabled(ready, egui::Button::new("筛选")).clicked() {
                    self.query();
                }
                if ui
                    .add_enabled(ready, egui::Button::new("清空筛选"))
                    .clicked()
                {
                    self.title_filter.clear();
                    self.category_filter.clear();
                    self.status_filter = 0;
                    self.query();
                }
            });
            ui.add_space(8.0);
            ui.columns(2, |columns| {
                columns[0].label(format!("显示 {} 条记录", self.records.len()));
                egui::ScrollArea::vertical()
                    .id_salt("records")
                    .show(&mut columns[0], |ui| {
                        let mut selected = None;
                        for record in &self.records {
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.strong(format!("#{}  {}", record.id, record.title));
                                    if ui.add_enabled(ready, egui::Button::new("编辑")).clicked()
                                    {
                                        selected = Some(record.clone());
                                    }
                                    if ui.add_enabled(ready, egui::Button::new("删除")).clicked()
                                    {
                                        self.delete_candidate =
                                            Some((record.id, record.title.clone()));
                                    }
                                });
                                ui.label(format!(
                                    "{} · {}",
                                    record.category,
                                    status_text(record.status)
                                ));
                                if !record.notes.is_empty() {
                                    ui.label(&record.notes);
                                }
                            });
                            ui.add_space(6.0);
                        }
                        if let Some(record) = selected {
                            self.draft = Some((
                                Some(record.id),
                                Draft {
                                    title: record.title,
                                    category: record.category,
                                    status: record.status,
                                    notes: record.notes,
                                },
                            ));
                        }
                    });
                if self.draft.is_some() {
                    self.draft_form(&mut columns[1], ready);
                }
            });
        });
    }
}

impl Drop for InspectionApp {
    fn drop(&mut self) {
        self.file_cancel.store(true, Ordering::Release);
        if let Some(session) = &self.session {
            let _ = session.close();
        }
    }
}

fn accessible_value(ui: &egui::Ui, response: &mut egui::Response, value: &mut String) {
    if !response.enabled() {
        return;
    }
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.add_action(egui::accesskit::Action::SetValue);
    });
    ui.input(|input| {
        for request in
            input.accesskit_action_requests(response.id, egui::accesskit::Action::SetValue)
        {
            if let Some(egui::accesskit::ActionData::Value(text)) = &request.data {
                *value = text.to_string();
                response.mark_changed();
            }
        }
    });
}

fn status_text(status: Status) -> &'static str {
    match status {
        Status::Open => "待处理",
        Status::Resolved => "已处理",
    }
}

fn open_session(directory: PathBuf, repaint: egui::Context) -> Receiver<Result<Session, String>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result =
            Session::open(SessionConfig::new(directory)).map_err(|error| format!("{error:?}"));
        let _ = sender.send(result);
        repaint.request_repaint();
    });
    receiver
}
