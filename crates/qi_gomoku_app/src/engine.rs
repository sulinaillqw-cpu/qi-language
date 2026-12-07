//! Bounded rule execution and atomic game-state publication. The UI only
//! exchanges snapshots/messages; it never executes or waits for VM work.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lyi_bytecode::{lower_typed_program, BytecodeProgram};
use lyi_diagnostics::{Diagnostic, Label, SourceMap, Span};
use lyi_vm::{CancellationToken, ExecutionLimits, RuntimeError, Value, Vm};
use qi_frontend::{analyze, QiSourceFile};

pub const EMPTY_CELL: i64 = 46;
pub const BLACK: i64 = 88;
pub const WHITE: i64 = 79;
const ACTION_TIME: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameState {
    pub board: String,
    pub player: i64,
    pub winner: Option<i64>,
    pub moves: usize,
    pub last_move: Option<usize>,
}

impl Default for GameState {
    fn default() -> Self {
        Self {
            board: ".".repeat(81),
            player: BLACK,
            winner: None,
            moves: 0,
            last_move: None,
        }
    }
}

impl GameState {
    pub fn finished(&self) -> bool {
        self.winner.is_some() || self.moves == 81
    }

    fn validate(&self) -> Result<(), EngineError> {
        if !valid_board(&self.board)
            || !matches!(self.player, BLACK | WHITE)
            || self.moves > 81
            || self.board.bytes().filter(|&b| b != b'.').count() != self.moves
            || self
                .last_move
                .is_some_and(|i| i >= 81 || self.board.as_bytes()[i] == b'.')
            || (self.moves == 0) != self.last_move.is_none()
            || self
                .winner
                .is_some_and(|p| p != self.player || !matches!(p, BLACK | WHITE))
        {
            return Err(EngineError::contract(Stage::Prepare, "当前棋局状态无效"));
        }
        Ok(())
    }
}

fn valid_board(board: &str) -> bool {
    board.len() == 81 && board.bytes().all(|b| matches!(b, b'.' | b'X' | b'O'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Prepare,
    Initial,
    CellEmpty,
    Place,
    Won,
    NextPlayer,
    Commit,
}

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Self::Prepare => "准备",
            Self::Initial => "initial_board",
            Self::CellEmpty => "cell_empty",
            Self::Place => "place",
            Self::Won => "won",
            Self::NextPlayer => "next_player",
            Self::Commit => "提交",
        }
    }
    fn budget(self) -> u64 {
        match self {
            Self::Initial => 10_000,
            Self::Won => 85_000,
            _ => 5_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Runtime,
    Contract,
    Cancelled,
    Deadline,
    Worker,
}

#[derive(Debug, Clone)]
pub struct EngineError {
    pub stage: Stage,
    pub kind: ErrorKind,
    pub code: Option<&'static str>,
    pub span: Option<Span>,
    pub message: String,
}

impl EngineError {
    fn contract(stage: Stage, message: impl Into<String>) -> Self {
        Self {
            stage,
            kind: ErrorKind::Contract,
            code: None,
            span: None,
            message: message.into(),
        }
    }
    fn control(stage: Stage, kind: ErrorKind) -> Self {
        Self {
            stage,
            kind,
            code: None,
            span: None,
            message: match kind {
                ErrorKind::Cancelled => "操作已取消",
                _ => "操作的 100 ms 期限已到",
            }
            .into(),
        }
    }
    pub fn display(&self) -> String {
        debug_assert_eq!(self.kind == ErrorKind::Runtime, self.code.is_some());
        debug_assert!(self.code.is_some() || self.span.is_none());
        format!("{}：{}", self.stage.name(), self.message)
    }
}

pub struct CompiledRules {
    program: BytecodeProgram,
    source_map: SourceMap,
}

impl CompiledRules {
    pub fn compile(source: &str) -> Result<Self, String> {
        let mut source_map = SourceMap::new();
        let source_id = source_map.add_source("src/game.qi", source);
        let typed = analyze(
            &[QiSourceFile {
                name: "src/game.qi".into(),
                text: source.into(),
            }],
            &[source_id],
        )
        .map_err(|errors| {
            errors
                .iter()
                .map(|error| error.render(&source_map))
                .collect::<Vec<_>>()
                .join("\n")
        })?;
        let program = lower_typed_program(&typed).map_err(|error| error.to_string())?;
        Ok(Self {
            program,
            source_map,
        })
    }

    fn runtime_error(&self, stage: Stage, error: RuntimeError) -> EngineError {
        let code = error.code();
        let span = error.span();
        let display = error.to_string();
        let prefix = format!("{code}: ");
        let mut diagnostic =
            Diagnostic::error(code, display.strip_prefix(&prefix).unwrap_or(&display));
        if let Some(span) = span {
            diagnostic = diagnostic.with_label(Label::primary(span));
        }
        EngineError {
            stage,
            kind: ErrorKind::Runtime,
            code: Some(code),
            span,
            message: diagnostic.render(&self.source_map),
        }
    }

    fn call(
        &self,
        stage: Stage,
        arguments: &[Value],
        control: &ActionControl,
    ) -> Result<Value, EngineError> {
        control.check(stage)?;
        let execution = Vm::default()
            .run_function_with_limits(
                &self.program,
                stage.name(),
                arguments,
                &control.limits(stage),
            )
            .map_err(|error| self.runtime_error(stage, error))?;
        control.check(stage)?;
        if !execution.stdout.is_empty() {
            return Err(EngineError::contract(stage, "规则不得输出文本"));
        }
        execution
            .return_value
            .ok_or_else(|| EngineError::contract(stage, "规则未返回值"))
    }

    fn execute(&self, request: &Request) -> Result<Outcome, EngineError> {
        self.execute_observed(request, |_| {})
    }

    fn execute_observed(
        &self,
        request: &Request,
        mut before: impl FnMut(Stage),
    ) -> Result<Outcome, EngineError> {
        request.control.check(Stage::Prepare)?;
        request.state.validate()?;
        let call = |stage, args: &[Value], before: &mut dyn FnMut(Stage)| {
            before(stage);
            self.call(stage, args, &request.control)
        };
        let candidate = match request.kind {
            Action::Reset => {
                let value = call(Stage::Initial, &[], &mut before)?;
                let Value::String(board) = value else {
                    return Err(EngineError::contract(
                        Stage::Initial,
                        "必须返回 String 棋盘",
                    ));
                };
                if !valid_board(&board) || board.bytes().any(|b| b != b'.') {
                    return Err(EngineError::contract(
                        Stage::Initial,
                        "必须返回 81 个 ASCII 空格标记 `.`",
                    ));
                }
                GameState {
                    board,
                    ..GameState::default()
                }
            }
            Action::Move(index) => {
                if index >= 81 || request.state.finished() {
                    return Err(EngineError::contract(
                        Stage::Prepare,
                        "棋局已结束或落子位置越界",
                    ));
                }
                let state = &request.state;
                let args = [Value::String(state.board.clone()), Value::Int(index as i64)];
                let Value::Bool(empty) = call(Stage::CellEmpty, &args, &mut before)? else {
                    return Err(EngineError::contract(Stage::CellEmpty, "必须返回 Bool"));
                };
                if empty != (state.board.as_bytes()[index] == b'.') {
                    return Err(EngineError::contract(
                        Stage::CellEmpty,
                        "空位结果与棋盘不符",
                    ));
                }
                if !empty {
                    request.control.check(Stage::Commit)?;
                    return Ok(Outcome::NoChange);
                }
                let Value::String(board) = call(
                    Stage::Place,
                    &[args[0].clone(), args[1].clone(), Value::Int(state.player)],
                    &mut before,
                )?
                else {
                    return Err(EngineError::contract(Stage::Place, "必须返回 String 棋盘"));
                };
                if !valid_board(&board)
                    || board.bytes().enumerate().any(|(i, b)| {
                        b != if i == index {
                            state.player as u8
                        } else {
                            state.board.as_bytes()[i]
                        }
                    })
                {
                    return Err(EngineError::contract(
                        Stage::Place,
                        "棋盘必须仅将目标空位改为当前棋子，其余格保持",
                    ));
                }
                let mut next = GameState {
                    board,
                    player: state.player,
                    winner: None,
                    moves: state.moves + 1,
                    last_move: Some(index),
                };
                let Value::Bool(won) = call(
                    Stage::Won,
                    &[
                        Value::String(next.board.clone()),
                        Value::Int(index as i64),
                        Value::Int(state.player),
                    ],
                    &mut before,
                )?
                else {
                    return Err(EngineError::contract(Stage::Won, "必须返回 Bool"));
                };
                if won {
                    next.winner = Some(state.player);
                } else if next.moves < 81 {
                    let Value::Int(player) =
                        call(Stage::NextPlayer, &[Value::Int(state.player)], &mut before)?
                    else {
                        return Err(EngineError::contract(
                            Stage::NextPlayer,
                            "必须返回 Int 玩家",
                        ));
                    };
                    if player != if state.player == BLACK { WHITE } else { BLACK } {
                        return Err(EngineError::contract(
                            Stage::NextPlayer,
                            "必须返回另一方玩家",
                        ));
                    }
                    next.player = player;
                }
                next
            }
        };
        before(Stage::Commit);
        request.control.check(Stage::Commit)?;
        candidate.validate()?;
        Ok(Outcome::Candidate(candidate))
    }
}

#[derive(Clone)]
struct ActionControl {
    deadline: Instant,
    token: CancellationToken,
}
impl ActionControl {
    fn new(now: Instant) -> Self {
        Self {
            deadline: now + ACTION_TIME,
            token: CancellationToken::default(),
        }
    }
    fn check(&self, stage: Stage) -> Result<(), EngineError> {
        self.check_at(stage, Instant::now())
    }
    fn check_at(&self, stage: Stage, now: Instant) -> Result<(), EngineError> {
        if self.token.is_cancelled() {
            return Err(EngineError::control(stage, ErrorKind::Cancelled));
        }
        if now >= self.deadline {
            return Err(EngineError::control(stage, ErrorKind::Deadline));
        }
        Ok(())
    }
    fn limits(&self, stage: Stage) -> ExecutionLimits {
        ExecutionLimits {
            max_instructions: stage.budget(),
            deadline: Some(self.deadline),
            cancellation: self.token.clone(),
            max_string_bytes: 4_096,
            max_stdout_bytes: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    generation: u64,
    version: u64,
    sequence: u64,
}
#[derive(Clone, Copy)]
enum Action {
    Reset,
    Move(usize),
}
struct Request {
    key: Key,
    state: GameState,
    kind: Action,
    control: ActionControl,
}
#[derive(Debug)]
enum Outcome {
    Candidate(GameState),
    NoChange,
}
struct Response {
    key: Key,
    result: Result<Outcome, EngineError>,
}
struct Pending {
    key: Key,
    control: ActionControl,
}

/// At most one running request, one channel request and one latest deferred
/// reset. Repeated restart replaces/cancels the deferred request, not threads.
pub struct GameController {
    state: GameState,
    generation: u64,
    version: u64,
    sequence: u64,
    pending: Option<Pending>,
    deferred: Option<Request>,
    requests: SyncSender<Request>,
    responses: Receiver<Response>,
    stopping: Arc<AtomicBool>,
    pub error: Option<EngineError>,
}

impl GameController {
    pub fn new(
        rules: Arc<CompiledRules>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let (requests, receiver) = mpsc::sync_channel::<Request>(1);
        let (sender, responses) = mpsc::sync_channel(1);
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stopping = stopping.clone();
        std::thread::Builder::new()
            .name("qi-gomoku-rules".into())
            .spawn(move || {
                while let Ok(request) = receiver.recv() {
                    if worker_stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let response = Response {
                        key: request.key,
                        result: rules.execute(&request),
                    };
                    wake(); // Also wake before a potentially full result channel.
                    if sender.send(response).is_err() {
                        break;
                    }
                    wake();
                }
            })
            .map_err(|error| format!("无法启动规则工作者：{error}"))?;
        Ok(Self {
            state: GameState::default(),
            generation: 0,
            version: 0,
            sequence: 0,
            pending: None,
            deferred: None,
            requests,
            responses,
            stopping,
            error: None,
        })
    }

    pub fn state(&self) -> &GameState {
        &self.state
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn play(&mut self, index: usize) {
        if self.busy() || index >= 81 || self.state.finished() {
            return;
        }
        self.accept(Action::Move(index));
    }

    pub fn reset(&mut self) {
        self.cancel_pending();
        let Some(next) = self.generation.checked_add(1) else {
            self.fail_identity();
            return;
        };
        self.generation = next;
        self.accept(Action::Reset);
    }

    pub fn cancel(&mut self) {
        self.cancel_pending();
        self.error = Some(EngineError::control(Stage::Prepare, ErrorKind::Cancelled));
    }

    fn cancel_pending(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.control.token.cancel();
        }
        self.deferred = None;
    }

    fn fail_identity(&mut self) {
        self.error = Some(EngineError::contract(
            Stage::Prepare,
            "棋局版本已耗尽，请关闭后重新启动",
        ));
        self.stopping.store(true, Ordering::Release);
    }

    fn accept(&mut self, kind: Action) {
        if self.stopping.load(Ordering::Acquire) {
            return;
        }
        let Some(sequence) = self.sequence.checked_add(1) else {
            self.fail_identity();
            return;
        };
        self.sequence = sequence;
        let key = Key {
            generation: self.generation,
            version: self.version,
            sequence,
        };
        let control = ActionControl::new(Instant::now());
        self.pending = Some(Pending {
            key,
            control: control.clone(),
        });
        self.error = None;
        self.deferred = Some(Request {
            key,
            state: self.state.clone(),
            kind,
            control,
        });
        self.dispatch();
    }

    fn dispatch(&mut self) {
        if let Some(request) = self.deferred.take() {
            match self.requests.try_send(request) {
                Ok(()) => {}
                Err(TrySendError::Full(request)) => self.deferred = Some(request),
                Err(TrySendError::Disconnected(_)) => {
                    self.cancel_pending();
                    let mut error = EngineError::contract(Stage::Prepare, "规则工作者已停止");
                    error.kind = ErrorKind::Worker;
                    self.error = Some(error);
                }
            }
        }
    }

    fn receive(&mut self, response: Response, now: Instant) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        if response.key != pending.key
            || response.key.generation != self.generation
            || response.key.version != self.version
        {
            return;
        }
        let active = pending.control.check_at(Stage::Commit, now);
        self.pending = None;
        self.deferred = None;
        match active.and(response.result) {
            Ok(Outcome::Candidate(candidate)) => {
                let Some(version) = self.version.checked_add(1) else {
                    self.fail_identity();
                    return;
                };
                self.state = candidate; // The only publication point for all five fields.
                self.version = version;
                self.error = None;
            }
            Ok(Outcome::NoChange) => self.error = None,
            Err(error) => self.error = Some(error),
        }
    }

    pub fn poll(&mut self) {
        loop {
            match self.responses.try_recv() {
                Ok(response) => self.receive(response, Instant::now()),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.busy() {
                        self.cancel_pending();
                        let mut error = EngineError::contract(Stage::Prepare, "规则工作者已停止");
                        error.kind = ErrorKind::Worker;
                        self.error = Some(error);
                    }
                    break;
                }
            }
        }
        if let Some(pending) = self.pending.as_ref() {
            if let Err(error) = pending.control.check(Stage::Commit) {
                self.cancel_pending();
                self.error = Some(error);
            }
        }
        self.dispatch();
    }
}

impl Drop for GameController {
    fn drop(&mut self) {
        self.cancel_pending();
        self.stopping.store(true, Ordering::Release);
        // Dropping channels releases recv/send; never join a worker on the UI.
    }
}

#[cfg(test)]
mod tests;
