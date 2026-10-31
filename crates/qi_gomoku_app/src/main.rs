#![forbid(unsafe_code)]

//! qi_gomoku: a double-clickable Windows Gomoku app.
//!
//! Split of responsibilities (the qi story in one binary):
//! - game.qi (embedded source) owns the RULES: board, placement, win check.
//!   It is compiled to shared lyi bytecode at startup and runs on lyi_vm.
//! - this shell owns the WINDOW: egui rendering, mouse clicks, status text.
//!   Every click is a `Vm::run_function` call into the qi rules engine.

use eframe::egui;
use lyi_bytecode::lower_typed_program;
use lyi_diagnostics::SourceMap;
use lyi_vm::{Value, Vm};
use qi_frontend::{analyze, QiSourceFile};

/// The qi rules engine, embedded at compile time and compiled at startup.
const GAME_QI: &str = include_str!("game.qi");

const EMPTY_CELL: i64 = 46; // '.'
const BLACK: i64 = 88; // 'X'
const WHITE: i64 = 79; // 'O'

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Qi 五子棋")
            .with_inner_size([460.0, 580.0])
            .with_min_inner_size([380.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "qi_gomoku",
        options,
        Box::new(|creation_context| {
            install_cjk_font(&creation_context.egui_ctx);
            Ok(Box::new(GomokuApp::new()))
        }),
    )
}

/// Loads a Windows system CJK font so Chinese status text renders; without
/// it egui's default fonts show placeholder boxes for non-Latin glyphs.
fn install_cjk_font(context: &egui::Context) {
    let candidates = ["msyh.ttc", "msyhbd.ttc", "simhei.ttf", "simsun.ttc"];
    for file in candidates {
        let path = format!("C:\\Windows\\Fonts\\{file}");
        if let Ok(bytes) = std::fs::read(&path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts
                .font_data
                .insert("qi_cjk".to_owned(), egui::FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "qi_cjk".to_owned());
            context.set_fonts(fonts);
            return;
        }
    }
}

/// One running game: qi-compiled rules plus Rust-side view state.
struct GomokuApp {
    vm: Vm,
    program: Option<lyi_bytecode::BytecodeProgram>,
    startup_error: Option<String>,
    runtime_error: Option<String>,
    board: String,
    player: i64,
    winner: Option<i64>,
    moves: usize,
    last_move: Option<usize>,
}

impl GomokuApp {
    fn new() -> Self {
        let (program, startup_error) = match compile_rules() {
            Ok(program) => (Some(program), None),
            Err(error) => (None, Some(error)),
        };
        let mut app = Self {
            vm: Vm::default(),
            program,
            startup_error,
            runtime_error: None,
            board: ".".repeat(81),
            player: BLACK,
            winner: None,
            moves: 0,
            last_move: None,
        };
        app.reset();
        app
    }

    /// Calls one qi rules function; failures land in the status line instead
    /// of panicking so a bad move can never take the window down.
    fn call(&mut self, name: &str, arguments: &[Value]) -> Option<Value> {
        let Some(program) = self.program.as_ref() else {
            return None;
        };
        match self.vm.run_function(program, name, arguments) {
            Ok(execution) => execution.return_value,
            Err(error) => {
                self.runtime_error = Some(format!("{error}"));
                None
            }
        }
    }

    fn reset(&mut self) {
        self.runtime_error = None;
        self.winner = None;
        self.moves = 0;
        self.last_move = None;
        self.player = BLACK;
        if let Some(Value::String(board)) = self.call("initial_board", &[]) {
            self.board = board;
        } else if self.program.is_some() {
            self.runtime_error = Some("initial_board 未返回棋盘".to_string());
        }
    }

    /// One clicked cell: the qi engine validates, places, and reports a win.
    fn play(&mut self, index: usize) {
        if self.program.is_none() || self.winner.is_some() || self.moves >= 81 {
            return;
        }
        self.runtime_error = None;
        let empty = self.call(
            "cell_empty",
            &[Value::String(self.board.clone()), Value::Int(index as i64)],
        );
        if empty != Some(Value::Bool(true)) {
            return;
        }
        let placed = self.call(
            "place",
            &[
                Value::String(self.board.clone()),
                Value::Int(index as i64),
                Value::Int(self.player),
            ],
        );
        let Some(Value::String(board)) = placed else {
            return;
        };
        self.board = board;
        self.last_move = Some(index);
        self.moves += 1;

        let won = self.call(
            "won",
            &[
                Value::String(self.board.clone()),
                Value::Int(index as i64),
                Value::Int(self.player),
            ],
        );
        if won == Some(Value::Bool(true)) {
            self.winner = Some(self.player);
        } else if self.moves < 81 {
            let Value::Int(next) = self
                .call("next_player", &[Value::Int(self.player)])
                .unwrap_or(Value::Int(self.player))
            else {
                return;
            };
            self.player = next;
        }
    }

    /// Draws the 9x9 board centered inside `rect` with `cell`-sized cells.
    fn board_ui(&mut self, ui: &mut egui::Ui, rect: egui::Rect, cell: f32) {
        let response = ui.allocate_rect(rect, egui::Sense::click());
        let painter = ui.painter_at(rect.expand(2.0));

        // Wooden board face plus the 9x9 grid.
        painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(226, 184, 132));
        let grid = egui::Stroke::new(1.2, egui::Color32::from_rgb(96, 64, 30));
        for line in 0..9 {
            let offset = line as f32 * cell;
            painter.line_segment(
                [
                    egui::pos2(rect.left() + offset, rect.top()),
                    egui::pos2(rect.left() + offset, rect.bottom()),
                ],
                grid,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.left(), rect.top() + offset),
                    egui::pos2(rect.right(), rect.top() + offset),
                ],
                grid,
            );
        }

        // Stones: dark for X, off-white with an outline for O.
        let board_bytes = self.board.as_bytes();
        let stone_radius = cell * 0.40;
        for index in 0..81usize {
            let stone = board_bytes[index] as i64;
            if stone == EMPTY_CELL {
                continue;
            }
            let center = cell_center(rect, cell, index);
            if stone == BLACK {
                painter.circle_filled(center, stone_radius, egui::Color32::from_rgb(38, 38, 42));
            } else {
                painter.circle_filled(center, stone_radius, egui::Color32::from_rgb(248, 246, 240));
                painter.circle_stroke(
                    center,
                    stone_radius,
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(96, 64, 30)),
                );
            }
        }

        // Small red ring marking the most recent placement.
        if let Some(last) = self.last_move {
            painter.circle_stroke(
                cell_center(rect, cell, last),
                stone_radius * 0.45,
                egui::Stroke::new(1.6, egui::Color32::from_rgb(200, 40, 40)),
            );
        }

        // Hover ghost of the current player's stone on an empty cell.
        if self.winner.is_none() && self.moves < 81 {
            if let Some(hover) = response.hover_pos() {
                if let Some(index) = cell_at(rect, cell, hover) {
                    if board_bytes[index] == EMPTY_CELL as u8 {
                        let center = cell_center(rect, cell, index);
                        let ghost = if self.player == WHITE {
                            egui::Color32::from_rgba_unmultiplied(248, 246, 240, 110)
                        } else {
                            egui::Color32::from_rgba_unmultiplied(38, 38, 42, 70)
                        };
                        painter.circle_filled(center, stone_radius, ghost);
                    }
                }
            }
        }

        if response.clicked() {
            if let Some(pointer) = response.interact_pointer_pos() {
                if let Some(index) = cell_at(rect, cell, pointer) {
                    self.play(index);
                }
            }
        }
    }
}

impl eframe::App for GomokuApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Status row: title, restart, hint, and any engine diagnostics.
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.heading(status_title(self.winner, self.moves, self.player));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("重新开局").clicked() {
                    self.reset();
                }
            });
        });
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new("点击棋盘落子；黑白轮流，先连成五子者胜")
                .small()
                .weak(),
        );
        if let Some(error) = &self.startup_error {
            ui.label(
                egui::RichText::new(format!("规则引擎编译失败：{error}")).color(egui::Color32::RED),
            );
        } else if let Some(error) = &self.runtime_error {
            ui.label(
                egui::RichText::new(format!("规则调用失败：{error}")).color(egui::Color32::RED),
            );
        }
        ui.add_space(4.0);

        // Center a square 9x9 board inside whatever room remains.
        let area = ui.available_rect_before_wrap();
        let cell = ((area.width().min(area.height()) - 24.0) / 9.0).max(24.0);
        let side = cell * 9.0;
        let left = area.left() + (area.width() - side) * 0.5;
        let top = area.top() + (area.height() - side) * 0.5;
        let rect = egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(side, side));
        self.board_ui(ui, rect, cell);
    }
}

fn status_title(winner: Option<i64>, moves: usize, player: i64) -> String {
    if let Some(stone) = winner {
        if stone == BLACK {
            return "X（黑）获胜！".to_string();
        }
        return "O（白）获胜！".to_string();
    }
    if moves >= 81 {
        return "棋盘已满，平局".to_string();
    }
    if player == BLACK {
        "轮到 X（黑）".to_string()
    } else {
        "轮到 O（白）".to_string()
    }
}

fn cell_center(board: egui::Rect, cell: f32, index: usize) -> egui::Pos2 {
    let row = (index / 9) as f32;
    let col = (index % 9) as f32;
    egui::pos2(
        board.left() + col * cell + cell * 0.5,
        board.top() + row * cell + cell * 0.5,
    )
}

fn cell_at(board: egui::Rect, cell: f32, pointer: egui::Pos2) -> Option<usize> {
    if !board.contains(pointer) {
        return None;
    }
    let col = (((pointer.x - board.left()) / cell) as usize).min(8);
    let row = (((pointer.y - board.top()) / cell) as usize).min(8);
    Some(row * 9 + col)
}

/// Compiles the embedded qi rules into shared bytecode; any qi diagnostic
/// surfaces in the window instead of aborting the process.
fn compile_rules() -> Result<lyi_bytecode::BytecodeProgram, String> {
    let mut source_map = SourceMap::new();
    let source_id = source_map.add_source("src/game.qi", GAME_QI);
    let files = [QiSourceFile {
        name: "src/game.qi".to_string(),
        text: GAME_QI.to_string(),
    }];
    let typed = analyze(&files, &[source_id]).map_err(|diagnostics| {
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.render(&source_map))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    lower_typed_program(&typed).map_err(|error| error.to_string())
}
