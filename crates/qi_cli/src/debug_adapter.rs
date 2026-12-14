//! DAP control over the shared VM's read-only, pre-instruction observer.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lyi_bytecode::{schema::*, FunctionId, VerifiedProgram};
use lyi_diagnostics::{SourceMap, Span};
use lyi_vm::{
    run_checked_function_with_observer, CancellationToken, CheckedValue, CheckedValueKind,
    DebugAction, DebugState, ExecutionObserver, ListPolicy, ValueContext, ValueLimits,
};
use serde_json::{json, Value};

use crate::{artifact, language_server, project, CliError};

const THREAD_ID: i64 = 1;
const MAX_CHILDREN: usize = 100;
const MAX_HANDLES: usize = 4096;

#[derive(Clone)]
struct Transport(Arc<Mutex<(io::Stdout, u64)>>);

impl Transport {
    fn new() -> Self {
        Self(Arc::new(Mutex::new((io::stdout(), 0))))
    }
    fn send(&self, mut message: Value) -> io::Result<()> {
        let mut output = self
            .0
            .lock()
            .map_err(|_| io::Error::new(io::ErrorKind::Other, "DAP output lock failed"))?;
        output.1 += 1;
        message["seq"] = json!(output.1);
        language_server::send(&mut output.0, &message)
    }
    fn response(&self, request: &Value, result: Result<Value, String>) {
        let message = match result {
            Ok(body) => {
                json!({"type": "response", "request_seq": request["seq"], "command": request["command"], "success": true, "body": body})
            }
            Err(message) => {
                json!({"type": "response", "request_seq": request["seq"], "command": request["command"], "success": false, "message": message})
            }
        };
        let _ = self.send(message);
    }
    fn event(&self, event: &str, body: Value) -> io::Result<()> {
        self.send(json!({"type": "event", "event": event, "body": body}))
    }
}

struct Program {
    verified: VerifiedProgram,
    map: SourceMap,
    paths: BTreeMap<String, PathBuf>,
    executable_lines: BTreeMap<PathBuf, BTreeSet<u32>>,
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Program {
    fn load(root: &Path) -> Result<Self, CliError> {
        let package = project::load(root)?;
        let analyzed = crate::analyze_loaded_project(project::register(package.sources))?;
        let verified = artifact::prepare(&analyzed)?;
        let mut result = Self {
            verified,
            map: analyzed.map,
            paths: package.physical_paths,
            executable_lines: BTreeMap::new(),
        };
        for function in &result.verified.program().functions {
            for instruction in &function.instructions {
                if let Some((path, line, _)) = result.location(instruction.span()) {
                    result
                        .executable_lines
                        .entry(path)
                        .or_default()
                        .insert(line);
                }
            }
        }
        Ok(result)
    }
    fn location(&self, span: Span) -> Option<(PathBuf, u32, u32)> {
        let source = self.map.source(span.source_id())?;
        let path = canonical(self.paths.get(source.name())?);
        let position = self.map.span_start(span)?;
        let prefix = &source.text()[..span.start() as usize];
        let column = prefix
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .encode_utf16()
            .count()
            + 1;
        Some((path, position.line as u32, column as u32))
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Point {
    function: FunctionId,
    source: u32,
    line: u32,
}
enum Mode {
    Continue,
    Entry,
    In { point: Point, depth: usize },
    Next { point: Point, depth: usize },
    Out(usize),
}
enum Control {
    Start,
    Resume(Value),
    Inspect(Value),
    Pause,
    Disconnect,
}

struct Session {
    program: Arc<Program>,
    sender: mpsc::SyncSender<Control>,
    worker: Option<JoinHandle<()>>,
    cancellation: CancellationToken,
    breakpoints: Arc<Mutex<BTreeMap<PathBuf, BTreeSet<u32>>>>,
    started: bool,
    finished: Arc<AtomicBool>,
}

impl Session {
    fn stop(&mut self) {
        self.cancellation.cancel();
        let _ = self.sender.try_send(Control::Disconnect);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Observer {
    program: Arc<Program>,
    transport: Transport,
    receiver: mpsc::Receiver<Control>,
    breakpoints: Arc<Mutex<BTreeMap<PathBuf, BTreeSet<u32>>>>,
    mode: Mode,
    previous: BTreeMap<(usize, FunctionId), (Point, usize)>,
    next_handle: i64,
}

impl Observer {
    fn point(&self, state: &DebugState<'_>) -> Option<Point> {
        let frame = state.frames.last()?;
        let (_, line, _) = self.program.location(state.span)?;
        Some(Point {
            function: frame.function,
            source: state.span.source_id().raw(),
            line,
        })
    }
    fn breakpoint(&self, state: &DebugState<'_>, point: &Point) -> bool {
        if let Some(frame) = state.frames.last() {
            if let Some((previous, pc)) = self.previous.get(&(state.frames.len(), frame.function)) {
                if previous == point && frame.pc > *pc {
                    return false;
                }
            }
        }
        let Some((path, line, _)) = self.program.location(state.span) else {
            return false;
        };
        self.breakpoints
            .lock()
            .ok()
            .and_then(|breakpoints| breakpoints.get(&path).map(|lines| lines.contains(&line)))
            .unwrap_or(false)
    }
    fn pause(&mut self, state: &DebugState<'_>, reason: &str, point: Option<Point>) -> DebugAction {
        let mut inspection = match Inspection::new(state, self.next_handle, self.program.clone()) {
            Ok(inspection) => inspection,
            Err(error) => {
                let _ = self.transport.event("output", json!({"category": "stderr", "output": format!("debug inspection failed: {error}\n")}));
                return DebugAction::Cancel;
            }
        };
        if self
            .transport
            .event(
                "stopped",
                json!({"reason": reason, "threadId": THREAD_ID, "allThreadsStopped": true}),
            )
            .is_err()
        {
            return DebugAction::Cancel;
        }
        loop {
            if state.limits.execution.cancellation.is_cancelled()
                || state
                    .limits
                    .execution
                    .deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
            {
                return DebugAction::Cancel;
            }
            match self.receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(Control::Inspect(request)) => {
                    let result = inspection.request(&request, state, &self.program);
                    self.transport.response(&request, result);
                }
                Ok(Control::Resume(request)) => {
                    let command = request["command"].as_str().unwrap_or("");
                    self.mode = match (command, point.clone()) {
                        ("stepIn", Some(point)) => Mode::In {
                            point,
                            depth: state.frames.len(),
                        },
                        ("next", Some(point)) => Mode::Next {
                            point,
                            depth: state.frames.len(),
                        },
                        ("stepOut", _) => Mode::Out(state.frames.len()),
                        _ => Mode::Continue,
                    };
                    self.next_handle = inspection.next_handle;
                    self.transport
                        .response(&request, Ok(json!({"allThreadsContinued": true})));
                    let _ = self.transport.event(
                        "continued",
                        json!({"threadId": THREAD_ID, "allThreadsContinued": true}),
                    );
                    return DebugAction::Continue;
                }
                Ok(Control::Disconnect) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return DebugAction::Cancel
                }
                Ok(Control::Pause) => {}
                Ok(Control::Start) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

impl ExecutionObserver for Observer {
    fn before_instruction(&mut self, state: &DebugState<'_>) -> DebugAction {
        let mut requested_pause = false;
        while let Ok(command) = self.receiver.try_recv() {
            match command {
                Control::Disconnect => return DebugAction::Cancel,
                Control::Pause => requested_pause = true,
                Control::Inspect(request) | Control::Resume(request) => self
                    .transport
                    .response(&request, Err("the target is running".into())),
                Control::Start => {}
            }
        }
        let point = self.point(state);
        let reason = if requested_pause {
            Some("pause")
        } else if point
            .as_ref()
            .is_some_and(|point| self.breakpoint(state, point))
        {
            Some("breakpoint")
        } else {
            match (&self.mode, point.as_ref()) {
                (Mode::Entry, _) => Some("entry"),
                (
                    Mode::In {
                        point: previous,
                        depth,
                    },
                    Some(point),
                ) if previous != point || state.frames.len() != *depth => Some("step"),
                (
                    Mode::Next {
                        point: previous,
                        depth,
                    },
                    Some(point),
                ) if state.frames.len() <= *depth && previous != point => Some("step"),
                (Mode::Out(depth), _) if state.frames.len() < *depth => Some("step"),
                _ => None,
            }
        };
        let action = match reason {
            Some(reason) => self.pause(state, reason, point.clone()),
            None => DebugAction::Continue,
        };
        if let (Some(point), Some(frame)) = (point, state.frames.last()) {
            self.previous
                .insert((state.frames.len(), frame.function), (point, frame.pc));
        }
        action
    }
}

enum Handle {
    Parameters(usize),
    Locals(usize),
    Value(CheckedValue),
}
struct Inspection {
    values: ValueContext,
    schema: Schema,
    handles: BTreeMap<i64, Handle>,
    frames: BTreeMap<i64, usize>,
    next_handle: i64,
    program: Arc<Program>,
}

impl Inspection {
    fn new(
        state: &DebugState<'_>,
        next_handle: i64,
        program: Arc<Program>,
    ) -> Result<Self, String> {
        let schema = match state.schema {
            Some(schema) => schema.clone(),
            None => Schema::validate(
                &[],
                &SchemaLimits {
                    max_declarations: 0,
                    max_fields_per_struct: 0,
                    max_variants_per_enum: 0,
                    max_payloads_per_variant: 0,
                    max_total_members: 0,
                    max_name_bytes: 1,
                    max_total_name_bytes: 0,
                    max_depth: 1,
                    max_validation_work: 100,
                },
            )
            .map_err(|error| format!("{error:?}"))?,
        };
        let limits = ValueLimits {
            max_string_bytes: 65_536,
            max_logical_nodes: 100_000,
            max_logical_slots: 100_000,
            max_logical_string_bytes: 1_048_576,
            max_depth: 64,
            max_stored_nodes: 100_000,
            max_stored_slots: 100_000,
            max_stored_string_bytes: 1_048_576,
            max_reference_copies: 100_000,
            max_work: 500_000,
        };
        let values = if schema.list_type_count() == 0 {
            ValueContext::new(schema.clone(), limits)
        } else {
            ValueContext::new_with_lists(
                schema.clone(),
                limits,
                list_policy(),
                &state.limits.execution,
            )
            .map_err(|error| format!("{error:?}"))?
        };
        let mut result = Self {
            values,
            schema,
            handles: BTreeMap::new(),
            frames: BTreeMap::new(),
            next_handle,
            program,
        };
        for index in 0..state.frames.len() {
            let id = result.allocate()?;
            result.frames.insert(id, index);
        }
        Ok(result)
    }
    fn allocate(&mut self) -> Result<i64, String> {
        if self.handles.len() + self.frames.len() >= MAX_HANDLES
            || self.next_handle >= i32::MAX as i64
        {
            return Err("debug inspection handle limit exceeded".into());
        }
        self.next_handle += 1;
        Ok(self.next_handle)
    }
    fn handle(&mut self, value: Handle) -> Result<i64, String> {
        let id = self.allocate()?;
        self.handles.insert(id, value);
        Ok(id)
    }
    fn variable(&mut self, name: String, value: &CheckedValue) -> Result<Value, String> {
        let kind = value.kind();
        let mut children = false;
        let summary = match kind {
            CheckedValueKind::String => {
                let text = self
                    .values
                    .as_string(value)
                    .map_err(|error| format!("{error:?}"))?;
                let mut preview: String = text.chars().take(256).collect();
                if text.chars().take(257).count() > 256 {
                    preview.push('…');
                }
                serde_json::to_string(&preview).map_err(|error| error.to_string())?
            }
            CheckedValueKind::Bool => self
                .values
                .as_bool(value)
                .map_err(|error| format!("{error:?}"))?
                .to_string(),
            CheckedValueKind::Int => self
                .values
                .as_int(value)
                .map_err(|error| format!("{error:?}"))?
                .to_string(),
            CheckedValueKind::Float => self
                .values
                .as_float(value)
                .map_err(|error| format!("{error:?}"))?
                .to_string(),
            CheckedValueKind::Function => {
                let (target, captures, _) = self
                    .values
                    .function_parts(value, self.program.verified.identity())
                    .map_err(|error| format!("{error:?}"))?;
                children = !captures.is_empty();
                let function = self
                    .program
                    .verified
                    .program()
                    .function(target)
                    .ok_or("missing function target")?;
                format!("fun {} ({} captures)", function.name, captures.len())
            }
            CheckedValueKind::OptionInt => format!(
                "{:?}",
                self.values
                    .as_option_int(value)
                    .map_err(|error| format!("{error:?}"))?
            ),
            CheckedValueKind::ResultInt => {
                match self
                    .values
                    .as_result_int(value)
                    .map_err(|error| format!("{error:?}"))?
                {
                    Ok(value) => format!("Ok({value})"),
                    Err(error) => format!(
                        "Err({:?}, {:?})",
                        error.0.chars().take(256).collect::<String>(),
                        error.1
                    ),
                }
            }
            CheckedValueKind::List => {
                children = true;
                format!(
                    "List ({} items)",
                    self.values
                        .list_length(value)
                        .map_err(|error| format!("{error:?}"))?
                )
            }
            CheckedValueKind::Struct | CheckedValueKind::Enum => {
                children = true;
                let declaration = self
                    .schema
                    .declaration(value.nominal_type().ok_or("missing nominal type")?)
                    .map_err(|error| format!("{error:?}"))?;
                let mut name = declaration.name.clone();
                if let RawDeclKind::Enum(variants) = &declaration.kind {
                    let variant = self
                        .values
                        .variant(value)
                        .map_err(|error| format!("{error:?}"))?;
                    name.push_str("::");
                    name.push_str(&variants[variant].name);
                }
                name
            }
            CheckedValueKind::BytesView => {
                let len = self
                    .values
                    .as_view_bytes(value)
                    .map(|b| b.len())
                    .unwrap_or(0);
                format!("BytesView({len} bytes)")
            }
        };
        let reference = if children {
            let copy = self
                .values
                .copy(value)
                .map_err(|error| format!("{error:?}"))?;
            self.handle(Handle::Value(copy))?
        } else {
            0
        };
        Ok(
            json!({"name": name, "value": summary, "type": format!("{kind:?}"), "variablesReference": reference}),
        )
    }
    fn variables(&mut self, request: &Value, state: &DebugState<'_>) -> Result<Value, String> {
        let arguments = &request["arguments"];
        let reference = arguments["variablesReference"]
            .as_i64()
            .ok_or("variablesReference is required")?;
        let entry = self
            .handles
            .remove(&reference)
            .ok_or("variable reference is stale or unavailable")?;
        let start = arguments["start"].as_u64().unwrap_or(0) as usize;
        let count = arguments["count"]
            .as_u64()
            .filter(|count| *count > 0)
            .unwrap_or(MAX_CHILDREN as u64)
            .min(MAX_CHILDREN as u64) as usize;
        let result = (|| {
            let mut variables = Vec::new();
            match &entry {
                Handle::Parameters(frame) => {
                    for (index, value) in state.frames[*frame]
                        .parameters
                        .iter()
                        .enumerate()
                        .skip(start)
                        .take(count)
                    {
                        variables.push(self.variable(format!("param[{index}]"), value)?);
                    }
                }
                Handle::Locals(frame) => {
                    for (index, value) in state.frames[*frame]
                        .locals
                        .iter()
                        .enumerate()
                        .skip(start)
                        .take(count)
                    {
                        variables.push(match value {
                            Some(value) => self.variable(format!("local[{index}]"), value)?,
                            None => json!({"name": format!("local[{index}]"), "value": "<uninitialized>", "variablesReference": 0}),
                        });
                    }
                }
                Handle::Value(value) => match value.kind() {
                    CheckedValueKind::List => {
                        let length = self
                            .values
                            .list_length(value)
                            .map_err(|error| format!("{error:?}"))?
                            as usize;
                        for index in (start..length).take(count) {
                            let child = self
                                .values
                                .list_get(value, index as i64)
                                .map_err(|error| format!("{error:?}"))?;
                            variables.push(self.variable(format!("[{index}]"), &child)?);
                        }
                    }
                    CheckedValueKind::Struct | CheckedValueKind::Enum => {
                        let declaration = self
                            .schema
                            .declaration(value.nominal_type().ok_or("missing nominal type")?)
                            .map_err(|error| format!("{error:?}"))?;
                        let names: Vec<String> = match &declaration.kind {
                            RawDeclKind::Struct(fields) => fields
                                .iter()
                                .enumerate()
                                .skip(start)
                                .take(count)
                                .map(|(_, field)| field.name.clone())
                                .collect(),
                            RawDeclKind::Enum(variants) => {
                                let variant = self
                                    .values
                                    .variant(value)
                                    .map_err(|error| format!("{error:?}"))?;
                                (start..variants[variant].payloads.len())
                                    .take(count)
                                    .map(|index| format!("payload[{index}]"))
                                    .collect()
                            }
                            RawDeclKind::Function { .. } => {
                                return Err("aggregate has function declaration".into())
                            }
                        };
                        for (offset, name) in names.into_iter().enumerate() {
                            let child = if value.kind() == CheckedValueKind::Struct {
                                self.values.field(value, start + offset)
                            } else {
                                self.values.payload(value, start + offset)
                            }
                            .map_err(|error| format!("{error:?}"))?;
                            variables.push(self.variable(name, &child)?);
                        }
                    }
                    CheckedValueKind::Function => {
                        let (_, captures, _) = self
                            .values
                            .function_parts(value, self.program.verified.identity())
                            .map_err(|error| format!("{error:?}"))?;
                        for (index, capture) in captures.iter().enumerate().skip(start).take(count)
                        {
                            variables.push(self.variable(format!("capture[{index}]"), capture)?);
                        }
                    }
                    _ => {}
                },
            }
            Ok(json!({"variables": variables}))
        })();
        self.handles.insert(reference, entry);
        result
    }
    fn request(
        &mut self,
        request: &Value,
        state: &DebugState<'_>,
        program: &Program,
    ) -> Result<Value, String> {
        match request["command"].as_str().unwrap_or("") {
            "stackTrace" => {
                let start = request["arguments"]["startFrame"].as_u64().unwrap_or(0) as usize;
                let count = request["arguments"]["levels"]
                    .as_u64()
                    .filter(|count| *count > 0)
                    .unwrap_or(MAX_CHILDREN as u64)
                    .min(MAX_CHILDREN as u64) as usize;
                let frames: Vec<_> = self.frames.iter().rev().skip(start).take(count).map(|(id, index)| {
                    let frame = &state.frames[*index];
                    let function = program.verified.program().function(frame.function).expect("verified debug frame");
                    let span = if *index + 1 == state.frames.len() { state.span }
                        else { function.instructions.get(frame.pc.saturating_sub(1)).map(|instruction| instruction.span()).unwrap_or(function.span) };
                    let (path, line, column) = program.location(span).unwrap_or_else(|| (PathBuf::from("<generated>"), 1, 1));
                    json!({"id": id, "name": function.name, "source": {"name": path.file_name().map(|name| name.to_string_lossy()), "path": path}, "line": line, "column": column})
                }).collect();
                Ok(json!({"stackFrames": frames, "totalFrames": state.frames.len()}))
            }
            "scopes" => {
                let id = request["arguments"]["frameId"]
                    .as_i64()
                    .ok_or("frameId is required")?;
                let index = *self
                    .frames
                    .get(&id)
                    .ok_or("frame reference is stale or unavailable")?;
                let parameters = self.handle(Handle::Parameters(index))?;
                let locals = self.handle(Handle::Locals(index))?;
                Ok(json!({"scopes": [
                    {"name": "Parameters (slot names)", "variablesReference": parameters, "expensive": false, "indexedVariables": state.frames[index].parameters.len()},
                    {"name": "Locals (slot names)", "variablesReference": locals, "expensive": false, "indexedVariables": state.frames[index].locals.len()}
                ]}))
            }
            "variables" => self.variables(request, state),
            _ => Err("unsupported paused inspection request".into()),
        }
    }
}

fn list_policy() -> ListPolicy {
    ListPolicy {
        max_list_elements: 100_000,
        max_array_request_bytes: 67_108_864,
        checkpoint_batch_elements: 256,
    }
}

fn launch(root: &Path, stop_on_entry: bool, transport: Transport) -> Result<Session, CliError> {
    let program = Arc::new(Program::load(root)?);
    let breakpoints = Arc::new(Mutex::new(BTreeMap::new()));
    let (sender, receiver) = mpsc::sync_channel(128);
    let cancellation = CancellationToken::default();
    let finished = Arc::new(AtomicBool::new(false));
    let worker_finished = finished.clone();
    let mut limits = crate::checked_limits();
    limits.execution.deadline = None;
    limits.execution.cancellation = cancellation.clone();
    let worker_program = program.clone();
    let worker_breakpoints = breakpoints.clone();
    let worker = thread::spawn(move || {
        loop {
            match receiver.recv() {
                Ok(Control::Start) => break,
                Ok(Control::Disconnect) | Err(_) => {
                    let _ = transport.event("terminated", json!({}));
                    return;
                }
                Ok(Control::Inspect(request)) | Ok(Control::Resume(request)) => transport.response(
                    &request,
                    Err("configurationDone has not started execution".into()),
                ),
                Ok(Control::Pause) => {}
            }
        }
        let mut observer = Observer {
            program: worker_program.clone(),
            transport: transport.clone(),
            receiver,
            breakpoints: worker_breakpoints,
            mode: if stop_on_entry {
                Mode::Entry
            } else {
                Mode::Continue
            },
            previous: BTreeMap::new(),
            next_handle: 0,
        };
        let policy = list_policy();
        let result = run_checked_function_with_observer(
            &worker_program.verified,
            worker_program.verified.program().entry,
            &[],
            &limits,
            Some(&policy),
            &mut observer,
        );
        let exit_code = match result {
            Ok(execution) => {
                if !execution.stdout.is_empty() {
                    let _ = transport.event(
                        "output",
                        json!({"category": "stdout", "output": execution.stdout}),
                    );
                }
                0
            }
            Err(error) => {
                if !limits.execution.cancellation.is_cancelled() {
                    let rendered = crate::shared_diagnostic(
                        &worker_program.map,
                        "LYI5001",
                        error.to_string(),
                        error.span,
                    )
                    .render();
                    let _ = transport.event(
                        "output",
                        json!({"category": "stderr", "output": format!("{rendered}\n")}),
                    );
                }
                1
            }
        };
        worker_finished.store(true, Ordering::Release);
        let _ = transport.event("exited", json!({"exitCode": exit_code}));
        let _ = transport.event("terminated", json!({}));
        // Complete requests that raced the final instruction, and keep the
        // adapter responsive until the controller disconnects the session.
        while !limits.execution.cancellation.is_cancelled() {
            match observer.receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(Control::Inspect(request)) | Ok(Control::Resume(request)) => {
                    transport.response(&request, Err("the debug target has finished".into()))
                }
                Ok(Control::Disconnect) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
        }
    });
    Ok(Session {
        program,
        sender,
        worker: Some(worker),
        cancellation,
        breakpoints,
        started: false,
        finished,
    })
}

fn run_protocol() -> io::Result<u8> {
    let transport = Transport::new();
    let mut reader = io::stdin().lock();
    let mut initialized = false;
    let mut session: Option<Session> = None;
    while let Some(body) = language_server::read_message(&mut reader)? {
        let request: Value = match serde_json::from_slice(&body) {
            Ok(request) => request,
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid DAP JSON",
                ))
            }
        };
        if request["type"] != "request"
            || !request["command"].is_string()
            || !request["seq"].is_u64()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid DAP request",
            ));
        }
        let command = request["command"].as_str().unwrap();
        if command == "initialize" {
            if initialized {
                transport.response(&request, Err("initialize already completed".into()));
                continue;
            }
            if request["arguments"]["linesStartAt1"] == false
                || request["arguments"]["columnsStartAt1"] == false
                || request["arguments"]["pathFormat"]
                    .as_str()
                    .is_some_and(|format| format != "path")
            {
                transport.response(
                    &request,
                    Err("Qi DAP uses one-based positions and filesystem paths".into()),
                );
                continue;
            }
            initialized = true;
            transport.response(&request, Ok(json!({"supportsConfigurationDoneRequest": true, "supportsVariablePaging": true, "supportsTerminateRequest": true, "supportsRestartRequest": false})));
            continue;
        }
        if !initialized {
            transport.response(&request, Err("initialize is required".into()));
            continue;
        }
        if command == "disconnect" || command == "terminate" {
            transport.response(&request, Ok(json!({})));
            if let Some(mut session) = session.take() {
                session.stop();
            }
            return Ok(0);
        }
        if command == "launch" {
            if session.is_some() {
                transport.response(&request, Err("a debug target is already launched".into()));
                continue;
            }
            let root = request["arguments"]["project"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or(std::env::current_dir()?);
            match launch(
                &root,
                request["arguments"]["stopOnEntry"]
                    .as_bool()
                    .unwrap_or(true),
                transport.clone(),
            ) {
                Ok(launched) => {
                    session = Some(launched);
                    transport.response(&request, Ok(json!({})));
                    transport.event("initialized", json!({}))?;
                }
                Err(error) => transport.response(&request, Err(error.render())),
            }
            continue;
        }
        let Some(session) = session.as_mut() else {
            transport.response(&request, Err("launch a Qi project first".into()));
            continue;
        };
        match command {
            "setBreakpoints" => {
                let Some(path) = request["arguments"]["source"]["path"].as_str() else { transport.response(&request, Err("source.path is required".into())); continue; };
                let path = canonical(Path::new(path));
                let requested = request["arguments"]["breakpoints"].as_array().cloned().unwrap_or_default();
                let mut accepted = BTreeSet::new();
                let mut results = Vec::new();
                for item in requested {
                    let line = item["line"].as_u64().and_then(|line| u32::try_from(line).ok()).unwrap_or(0);
                    let verified = session.program.executable_lines.get(&path).is_some_and(|lines| lines.contains(&line));
                    if verified { accepted.insert(line); }
                    results.push(json!({"verified": verified, "line": line, "message": if verified { "executable source line" } else { "no executable instruction on this source line" }}));
                }
                if let Ok(mut breakpoints) = session.breakpoints.lock() { breakpoints.insert(path, accepted); }
                transport.response(&request, Ok(json!({"breakpoints": results})));
            }
            "configurationDone" => {
                if session.started { transport.response(&request, Err("execution was already configured".into())); }
                else {
                    session.started = true;
                    transport.response(&request, Ok(json!({})));
                    let _ = session.sender.send(Control::Start);
                }
            }
            "threads" => transport.response(&request, Ok(json!({"threads": if session.finished.load(Ordering::Acquire) { json!([]) } else { json!([{"id": THREAD_ID, "name": "Qi main"}]) }}))),
            "pause" => {
                if session.finished.load(Ordering::Acquire) { transport.response(&request, Err("the debug target has finished".into())); }
                else { transport.response(&request, Ok(json!({}))); let _ = session.sender.send(Control::Pause); }
            }
            "continue" | "next" | "stepIn" | "stepOut" | "stackTrace" | "scopes" | "variables" => {
                let control = if matches!(command, "continue" | "next" | "stepIn" | "stepOut") { Control::Resume(request.clone()) }
                    else { Control::Inspect(request.clone()) };
                if session.sender.send(control).is_err() { transport.response(&request, Err("the debug target has finished".into())); }
            }
            _ => transport.response(&request, Err(format!("unsupported DAP command `{command}`"))),
        }
    }
    Ok(0)
}

pub(crate) fn serve() -> u8 {
    match run_protocol() {
        Ok(status) => status,
        Err(error) => {
            eprintln!("qi dap: {error}");
            1
        }
    }
}
