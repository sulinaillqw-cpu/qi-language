//! One worker per session, immutable import previews and short cancellation locks.
use std::{
    path::PathBuf,
    sync::{mpsc, Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;

pub use crate::store::CommittedSnapshot;
use crate::{
    codec::{self, CodecError},
    dto::{BusinessError, Command, Draft, Filter, Record, RuleConfig, Snapshot},
    engine::{ApplyOutcome, Engine, EngineState, HostError},
    limits::{checkpoint, OperationLimits},
    store::{CommitPoint, CommitResult, Store, StoreError},
    CancellationToken,
};

pub struct SessionConfig {
    pub data_dir: PathBuf,
    pub database_name: String,
    pub operation_timeout: Duration,
    pub profile: OperationLimits,
    pub rules: RuleConfig,
    pub commit_observer: Option<Arc<dyn Fn(CommitPoint) + Send + Sync>>,
}
impl SessionConfig {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            database_name: "inspection.sqlite3".into(),
            operation_timeout: Duration::from_secs(60),
            profile: crate::limits::product_profile(),
            rules: RuleConfig::default(),
            commit_observer: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionError {
    pub code: String,
    pub message: String,
    pub path: Option<PathBuf>,
}
impl SessionError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            path: None,
        }
    }
}
impl std::fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} {}", self.code, self.message)
    }
}
impl std::error::Error for SessionError {}

#[derive(Debug)]
pub struct Request {
    pub request_id: i64,
    pub operation: Operation,
}
#[derive(Debug)]
pub enum Operation {
    Add(Draft),
    Edit { id: i64, draft: Draft },
    Delete { id: i64 },
    Query(Filter),
    PreviewImport(Vec<u8>),
    ImportReplace { preview_id: i64 },
    Export,
    Reload,
    ConfigureRules(RuleConfig),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportPreview {
    pub preview_id: i64,
    pub record_count: usize,
    pub next_id: i64,
    pub based_on_revision: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct FailureInfo {
    pub stage: String,
    pub kind: String,
    pub source_name: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Outcome {
    Committed(Snapshot),
    Reloaded(Snapshot),
    RulesConfigured(RuleConfig),
    View(Vec<Record>),
    ImportPreview(ImportPreview),
    Export(Vec<u8>),
    BusinessRejected(BusinessError),
    InvalidInput(CodecError),
    Cancelled,
    LimitExceeded(String),
    SourceFailure(FailureInfo),
    StorageFailed(StoreError),
    Conflict { actual_revision: i64 },
    StorageUnknown(StoreError),
}
#[derive(Debug, Clone, Serialize)]
pub struct Response {
    pub request_id: i64,
    pub revision: i64,
    pub outcome: Outcome,
    pub late_cancelled: bool,
}
#[derive(Debug)]
pub enum PollResult {
    Pending,
    Completed(Response),
    UnknownRequest,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelAck {
    Requested,
    Committing,
    Completed,
    UnknownRequest,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAck {
    Closed,
    Closing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Working,
    Committing,
}
struct Active {
    request_id: i64,
    token: CancellationToken,
    phase: Phase,
}
struct Control {
    closed: bool,
    last_request_id: i64,
    active: Option<Active>,
    completed: Option<Response>,
    recovery_required: bool,
}
struct Shared {
    control: Mutex<Control>,
    committed: Mutex<CommittedSnapshot>,
}
enum Message {
    Run(Request, OperationLimits),
    Close,
}

pub struct Session {
    shared: Arc<Shared>,
    sender: mpsc::Sender<Message>,
    settings: (OperationLimits, Duration),
}

impl Session {
    pub fn open(config: SessionConfig) -> Result<Self, SessionError> {
        if Instant::now()
            .checked_add(config.operation_timeout)
            .is_none()
        {
            return Err(SessionError::new(
                "InvalidConfig",
                "操作期限超出系统时钟范围",
            ));
        }
        let mut components = std::path::Path::new(&config.database_name).components();
        if !matches!(components.next(), Some(std::path::Component::Normal(_)))
            || components.next().is_some()
        {
            return Err(SessionError::new("InvalidConfig", "数据库名称必须是文件名"));
        }
        std::fs::create_dir_all(&config.data_dir).map_err(|error| SessionError {
            code: "CreateDirectoryFailed".into(),
            message: error.to_string(),
            path: Some(config.data_dir.clone()),
        })?;
        let mut engine =
            Engine::new().map_err(|error| SessionError::new("SourceFailure", error.to_string()))?;
        let limits = request_limits(&config);
        if config.rules != RuleConfig::default() {
            engine
                .configure_rules(config.rules, &limits)
                .map_err(|error| SessionError::new("SourceFailure", error.to_string()))?;
        }
        let initial = engine
            .init(&limits)
            .map_err(|error| SessionError::new("SourceFailure", error.to_string()))?
            .value;
        let store = Store::open(
            config.data_dir.join(&config.database_name),
            initial.snapshot(),
            &limits,
        )
        .map_err(session_store_error)?;
        let committed = store.load(&limits).map_err(session_store_error)?;
        let state = restored(&engine, &committed.snapshot, &limits).map_err(|mut error| {
            error.path = Some(store.path().to_owned());
            error
        })?;
        let shared = Arc::new(Shared {
            control: Mutex::new(Control {
                closed: false,
                last_request_id: 0,
                active: None,
                completed: None,
                recovery_required: false,
            }),
            committed: Mutex::new(committed.clone()),
        });
        let (sender, receiver) = mpsc::channel();
        let settings = (config.profile.clone(), config.operation_timeout);
        let worker_shared = shared.clone();
        thread::Builder::new()
            .name("qi-inspection-session".into())
            .spawn(move || {
                let mut worker = Worker {
                    engine,
                    state,
                    revision: committed.revision,
                    store,
                    preview: None,
                    next_preview: 1,
                    shared: worker_shared,
                    config,
                };
                for message in receiver {
                    match message {
                        Message::Close => break,
                        Message::Run(request, limits) => {
                            let request_id = request.request_id;
                            let outcome =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    worker.perform(request.operation, &limits)
                                }))
                                .unwrap_or_else(|_| {
                                    Outcome::StorageUnknown(StoreError {
                                        code: "WorkerPanicked".into(),
                                        message: "工作线程异常，需要重新载入数据库".into(),
                                        path: worker.store.path().to_owned(),
                                    })
                                });
                            let mut control = lock(&worker.shared.control);
                            let late_cancelled = control.active.as_ref().is_some_and(|active| {
                                active.phase == Phase::Committing && active.token.is_cancelled()
                            });
                            if matches!(outcome, Outcome::StorageUnknown(_)) {
                                control.recovery_required = true;
                            }
                            control.active = None;
                            if !control.closed {
                                control.completed = Some(Response {
                                    request_id,
                                    revision: worker.revision,
                                    outcome,
                                    late_cancelled,
                                });
                            }
                        }
                    }
                }
            })
            .map_err(|error| SessionError::new("WorkerStartFailed", error.to_string()))?;
        Ok(Self {
            shared,
            sender,
            settings,
        })
    }

    /// Request ownership transfers on success. One active request or unclaimed result is retained.
    pub fn submit(&self, request: Request) -> Result<(), SessionError> {
        let mut control = lock(&self.shared.control);
        if control.closed {
            return Err(SessionError::new("Closed", "会话已关闭"));
        }
        if control.active.is_some() || control.completed.is_some() {
            return Err(SessionError::new("Busy", "请先领取上一请求结果"));
        }
        if control.last_request_id == i64::MAX {
            return Err(SessionError::new(
                "RequestIdExhausted",
                "请求编号已耗尽，请新建会话",
            ));
        }
        if request.request_id <= control.last_request_id || request.request_id <= 0 {
            return Err(SessionError::new(
                "InvalidRequestId",
                "请求编号必须严格递增且为正i64",
            ));
        }
        if control.recovery_required && !matches!(request.operation, Operation::Reload) {
            return Err(SessionError::new(
                "RecoveryRequired",
                "请重新载入数据库后继续",
            ));
        }
        if request_size(&request.operation) > codec::MAX_RESPONSE_BYTES {
            return Err(SessionError::new("LimitExceeded", "请求超过20 MiB"));
        }
        if let Operation::PreviewImport(bytes) = &request.operation {
            if bytes.len() > codec::MAX_IMPORT_BYTES {
                return Err(SessionError::new("LimitExceeded", "导入文件超过16 MiB"));
            }
        }
        // The worker receives a fresh request profile through a short config message.
        let limits = self.fresh_limits();
        control.last_request_id = request.request_id;
        control.active = Some(Active {
            request_id: request.request_id,
            token: limits.execution.execution.cancellation.clone(),
            phase: Phase::Working,
        });
        if self.sender.send(Message::Run(request, limits)).is_err() {
            control.active = None;
            control.closed = true;
            return Err(SessionError::new("WorkerClosed", "工作线程已结束"));
        }
        Ok(())
    }

    fn fresh_limits(&self) -> OperationLimits {
        // The shared per-session settings are immutable after construction.
        let settings = &self.settings;
        let mut limits = settings.0.clone();
        limits.execution.execution.cancellation = CancellationToken::default();
        limits.execution.execution.deadline = Instant::now().checked_add(settings.1);
        limits
    }

    pub fn poll(&self, request_id: i64) -> PollResult {
        let mut control = lock(&self.shared.control);
        if control.closed {
            return PollResult::UnknownRequest;
        }
        if control
            .completed
            .as_ref()
            .is_some_and(|response| response.request_id == request_id)
        {
            return PollResult::Completed(control.completed.take().expect("matched result"));
        }
        if control
            .active
            .as_ref()
            .is_some_and(|active| active.request_id == request_id)
        {
            PollResult::Pending
        } else {
            PollResult::UnknownRequest
        }
    }

    pub fn cancel(&self, request_id: i64) -> CancelAck {
        let control = lock(&self.shared.control);
        if control.closed {
            return CancelAck::UnknownRequest;
        }
        if let Some(active) = &control.active {
            if active.request_id == request_id {
                active.token.cancel();
                return if active.phase == Phase::Committing {
                    CancelAck::Committing
                } else {
                    CancelAck::Requested
                };
            }
        }
        if control
            .completed
            .as_ref()
            .is_some_and(|response| response.request_id == request_id)
        {
            CancelAck::Completed
        } else {
            CancelAck::UnknownRequest
        }
    }

    pub fn snapshot(&self) -> CommittedSnapshot {
        lock(&self.shared.committed).clone()
    }

    pub fn close(&self) -> CloseAck {
        let mut control = lock(&self.shared.control);
        control.closed = true;
        control.completed = None;
        if let Some(active) = &control.active {
            active.token.cancel();
        }
        let _ = self.sender.send(Message::Close);
        if control.active.is_some() {
            CloseAck::Closing
        } else {
            CloseAck::Closed
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

struct Preview {
    id: i64,
    state: EngineState,
    revision: i64,
}
struct Worker {
    engine: Engine,
    state: EngineState,
    revision: i64,
    store: Store,
    preview: Option<Preview>,
    next_preview: i64,
    shared: Arc<Shared>,
    config: SessionConfig,
}

impl Worker {
    fn perform(&mut self, operation: Operation, limits: &OperationLimits) -> Outcome {
        if let Err(error) = checkpoint(limits) {
            return if error == lyi_vm::ValueError::Cancelled {
                Outcome::Cancelled
            } else {
                Outcome::LimitExceeded(error.to_string())
            };
        }
        match operation {
            Operation::Add(draft) => self.apply(Command::Add(draft), limits),
            Operation::Edit { id, draft } => self.apply(Command::Edit(id, draft), limits),
            Operation::Delete { id } => self.apply(Command::Delete(id), limits),
            Operation::Query(query) => match self.engine.filter(&self.state, &query, limits) {
                Ok(result) => Outcome::View(result.value),
                Err(error) => host_outcome(error),
            },
            Operation::Export => match codec::encode_snapshot(self.state.snapshot(), limits) {
                Ok(bytes) => Outcome::Export(bytes),
                Err(error) => codec_outcome(error),
            },
            Operation::PreviewImport(bytes) => self.preview(bytes, limits),
            Operation::ImportReplace { preview_id } => match self.preview.take() {
                Some(preview) if preview.id == preview_id && preview.revision == self.revision => {
                    self.commit(preview.state, limits)
                }
                Some(preview) => {
                    self.preview = Some(preview);
                    Outcome::InvalidInput(CodecError::new("PreviewExpired", "导入预览已失效"))
                }
                None => Outcome::InvalidInput(CodecError::new("PreviewExpired", "导入预览已失效")),
            },
            Operation::Reload => self.reload(limits),
            Operation::ConfigureRules(rules) => match self.engine.configure_rules(rules, limits) {
                Ok(result) => {
                    self.preview = None;
                    self.config.rules = result.value;
                    Outcome::RulesConfigured(result.value)
                }
                Err(error) => host_outcome(error),
            },
        }
    }

    fn apply(&mut self, command: Command, limits: &OperationLimits) -> Outcome {
        match self.engine.apply(&self.state, &command, limits) {
            Ok(result) => match result.value {
                ApplyOutcome::Accepted(candidate) => self.commit(candidate, limits),
                ApplyOutcome::Rejected(error) => Outcome::BusinessRejected(error),
            },
            Err(error) => host_outcome(error),
        }
    }

    fn preview(&mut self, bytes: Vec<u8>, limits: &OperationLimits) -> Outcome {
        self.preview = None;
        let snapshot = match codec::decode_snapshot(&bytes, limits) {
            Ok(snapshot) => snapshot,
            Err(error) => return codec_outcome(error),
        };
        let state = match self.engine.preview_import(&snapshot, limits) {
            Ok(result) => match result.value {
                ApplyOutcome::Accepted(state) => state,
                ApplyOutcome::Rejected(error) => return Outcome::BusinessRejected(error),
            },
            Err(error) => return host_outcome(error),
        };
        let id = self.next_preview;
        self.next_preview = match id.checked_add(1) {
            Some(next) => next,
            None => {
                return Outcome::InvalidInput(CodecError::new("PreviewIdExhausted", "请新建会话"))
            }
        };
        let info = ImportPreview {
            preview_id: id,
            record_count: state.snapshot().records.len(),
            next_id: state.snapshot().next_id,
            based_on_revision: self.revision,
        };
        self.preview = Some(Preview {
            id,
            state,
            revision: self.revision,
        });
        Outcome::ImportPreview(info)
    }

    fn commit(&mut self, candidate: EngineState, limits: &OperationLimits) -> Outcome {
        let shared = self.shared.clone();
        let observer = self.config.commit_observer.clone();
        let result = self.store.commit_observed(
            self.revision,
            candidate.snapshot(),
            limits,
            || {
                let mut control = lock(&shared.control);
                if control.closed || checkpoint(limits).is_err() {
                    return false;
                }
                match control.active.as_mut() {
                    Some(active) => {
                        active.phase = Phase::Committing;
                        true
                    }
                    None => false,
                }
            },
            |point| {
                if let Some(observe) = &observer {
                    observe(point);
                }
            },
        );
        match result {
            CommitResult::Committed { revision } => {
                self.revision = revision;
                self.state = candidate;
                self.preview = None;
                *lock(&self.shared.committed) = CommittedSnapshot {
                    revision,
                    snapshot: self.state.snapshot().clone(),
                };
                Outcome::Committed(self.state.snapshot().clone())
            }
            CommitResult::Cancelled => {
                if limits.execution.execution.cancellation.is_cancelled() {
                    Outcome::Cancelled
                } else {
                    Outcome::LimitExceeded("操作期限已到".into())
                }
            }
            CommitResult::Conflict { actual_revision } => {
                self.preview = None;
                Outcome::Conflict { actual_revision }
            }
            CommitResult::Failed(error) => {
                let passed_gate = lock(&self.shared.control)
                    .active
                    .as_ref()
                    .is_some_and(|active| active.phase == Phase::Committing);
                if !passed_gate && checkpoint(limits).is_err() {
                    codec_outcome(CodecError::new(
                        if limits.execution.execution.cancellation.is_cancelled() {
                            "Cancelled"
                        } else {
                            "LimitExceeded"
                        },
                        error.message,
                    ))
                } else {
                    Outcome::StorageFailed(error)
                }
            }
            CommitResult::Unknown(error) => Outcome::StorageUnknown(error),
        }
    }

    fn reload(&mut self, limits: &OperationLimits) -> Outcome {
        let committed = match self.store.recover(limits) {
            Ok(committed) => committed,
            Err(error) => return Outcome::StorageUnknown(error),
        };
        match restored(&self.engine, &committed.snapshot, limits) {
            Ok(state) => {
                self.state = state;
                self.revision = committed.revision;
                self.preview = None;
                *lock(&self.shared.committed) = committed.clone();
                lock(&self.shared.control).recovery_required = false;
                Outcome::Reloaded(committed.snapshot)
            }
            Err(error) => Outcome::StorageUnknown(StoreError {
                code: error.code,
                message: error.message,
                path: self.store.path().to_owned(),
            }),
        }
    }
}

fn request_limits(config: &SessionConfig) -> OperationLimits {
    let mut limits = config.profile.clone();
    limits.execution.execution.cancellation = CancellationToken::default();
    limits.execution.execution.deadline = Instant::now().checked_add(config.operation_timeout);
    limits
}
fn request_size(operation: &Operation) -> usize {
    let draft_size = |draft: &Draft| {
        draft
            .title
            .len()
            .saturating_add(draft.category.len())
            .saturating_add(draft.notes.len())
    };
    match operation {
        Operation::Add(draft) | Operation::Edit { draft, .. } => draft_size(draft),
        Operation::Query(query) => {
            query
                .title_contains
                .len()
                .saturating_add(match &query.category {
                    crate::dto::CategoryFilter::Any => 0,
                    crate::dto::CategoryFilter::Exact(text) => text.len(),
                })
        }
        Operation::PreviewImport(bytes) => bytes.len(),
        _ => 0,
    }
}
fn restored(
    engine: &Engine,
    snapshot: &Snapshot,
    limits: &OperationLimits,
) -> Result<EngineState, SessionError> {
    match engine
        .restore(snapshot, limits)
        .map_err(|error| SessionError::new("SourceFailure", error.to_string()))?
        .value
    {
        ApplyOutcome::Accepted(state) => Ok(state),
        ApplyOutcome::Rejected(error) => Err(SessionError::new(
            "InvalidStoredSnapshot",
            format!("{} {}", error.code, error.message),
        )),
    }
}
fn session_store_error(error: StoreError) -> SessionError {
    SessionError {
        code: error.code,
        message: error.message,
        path: Some(error.path),
    }
}
fn codec_outcome(error: CodecError) -> Outcome {
    match error.code.as_str() {
        "Cancelled" => Outcome::Cancelled,
        "LimitExceeded" => Outcome::LimitExceeded(error.message),
        _ => Outcome::InvalidInput(error),
    }
}
fn host_outcome(error: HostError) -> Outcome {
    match error.category() {
        "cancelled" => Outcome::Cancelled,
        "limit_exceeded" => Outcome::LimitExceeded(format!("{:?} {:?}", error.stage, error.kind)),
        "invalid_input" => {
            Outcome::InvalidInput(CodecError::new("InvalidInput", error.to_string()))
        }
        _ => Outcome::SourceFailure(FailureInfo {
            stage: format!("{:?}", error.stage),
            kind: format!("{:?}", error.kind),
            source_name: error
                .location
                .as_ref()
                .map(|location| location.source_name.clone()),
            line: error.location.as_ref().map(|location| location.line),
            column: error.location.as_ref().map(|location| location.column),
        }),
    }
}
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Positive 63-bit identifiers bind one slot and generation. Zero is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionHandle(pub i64);
struct Slot {
    generation: u32,
    session: Option<Arc<Session>>,
    retired: bool,
}
#[derive(Default)]
pub struct SessionRegistry {
    slots: Mutex<Vec<Slot>>,
}
impl SessionRegistry {
    pub fn create(&self, config: SessionConfig) -> Result<SessionHandle, SessionError> {
        let session = Arc::new(Session::open(config)?);
        let mut slots = lock(&self.slots);
        let index = match slots
            .iter()
            .position(|slot| !slot.retired && slot.session.is_none())
        {
            Some(index) => index,
            None => {
                if slots.len() >= u32::MAX as usize {
                    return Err(SessionError::new("HandleExhausted", "会话句柄已耗尽"));
                }
                slots.push(Slot {
                    generation: 1,
                    session: None,
                    retired: false,
                });
                slots.len() - 1
            }
        };
        slots[index].session = Some(session);
        Ok(SessionHandle(
            ((slots[index].generation as i64) << 32) | (index as i64 + 1),
        ))
    }

    pub fn session(&self, handle: SessionHandle) -> Result<Arc<Session>, SessionError> {
        let (index, generation) = decode_handle(handle)?;
        let slots = lock(&self.slots);
        slots
            .get(index)
            .filter(|slot| !slot.retired && slot.generation == generation)
            .and_then(|slot| slot.session.clone())
            .ok_or_else(|| SessionError::new("InvalidHandle", "会话句柄已失效"))
    }

    pub fn close(&self, handle: SessionHandle) -> Result<CloseAck, SessionError> {
        let (index, generation) = decode_handle(handle)?;
        let mut slots = lock(&self.slots);
        let slot = slots
            .get_mut(index)
            .filter(|slot| !slot.retired && slot.generation == generation && slot.session.is_some())
            .ok_or_else(|| SessionError::new("InvalidHandle", "会话句柄已失效"))?;
        let session = slot.session.take().expect("validated session slot");
        if slot.generation == i32::MAX as u32 {
            slot.retired = true;
        } else {
            slot.generation += 1;
        }
        drop(slots);
        Ok(session.close())
    }
}
fn decode_handle(handle: SessionHandle) -> Result<(usize, u32), SessionError> {
    let index = (handle.0 as u64 & u32::MAX as u64) as u32;
    let generation = (handle.0 as u64 >> 32) as u32;
    if handle.0 <= 0 || index == 0 || generation == 0 {
        return Err(SessionError::new("InvalidHandle", "无效会话句柄"));
    }
    Ok((index as usize - 1, generation))
}
