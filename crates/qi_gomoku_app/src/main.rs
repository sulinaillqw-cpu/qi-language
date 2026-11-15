#![forbid(unsafe_code)]

//! qi_gomoku: a double-clickable Windows Gomoku app.
//!
//! Split of responsibilities (the qi story in one binary):
//! - game.qi (embedded source) owns the RULES: board, placement, win check.
//!   It is compiled to shared lyi bytecode at startup and runs on lyi_vm.
//! - this shell owns the WINDOW: egui rendering, mouse clicks, status text.
//!   One bounded background worker derives and publishes complete candidates.

mod engine;

use eframe::egui;
use engine::{CompiledRules, GameController, GameState, BLACK, EMPTY_CELL, WHITE};
use std::sync::Arc;
use std::time::Duration;

/// The qi rules engine, embedded at compile time and compiled at startup.
const GAME_QI: &str = include_str!("game.qi");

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
            Ok(Box::new(GomokuApp::new(&creation_context.egui_ctx)))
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
            fonts.font_data.insert(
                "qi_cjk".to_owned(),
                egui::FontData::from_owned(bytes).into(),
            );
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

/// Defer automatic initialization until one placeholder frame has completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupReset {
    AwaitFirstFrame,
    AwaitNextFrame(u64),
    Done,
}

impl StartupReset {
    fn pending(self) -> bool {
        self != Self::Done
    }

    fn advance(&mut self, frame: u64) -> bool {
        match *self {
            Self::AwaitFirstFrame => {
                *self = Self::AwaitNextFrame(frame);
                false
            }
            Self::AwaitNextFrame(first) if frame > first => {
                *self = Self::Done;
                true
            }
            _ => false,
        }
    }

    fn finish(&mut self) {
        *self = Self::Done;
    }
}

/// One running game: qi-compiled rules plus Rust-side view state.
struct GomokuApp {
    controller: Option<GameController>,
    startup_error: Option<String>,
    fallback: GameState,
    startup_reset: StartupReset,
}

impl GomokuApp {
    fn new(context: &egui::Context) -> Self {
        let wake = context.clone();
        let (controller, startup_error) = match CompiledRules::compile(GAME_QI)
            .and_then(|rules| GameController::new(Arc::new(rules), move || wake.request_repaint()))
        {
            Ok(controller) => (Some(controller), None),
            Err(error) => (None, Some(error)),
        };
        let startup_reset = if controller.is_some() {
            StartupReset::AwaitFirstFrame
        } else {
            StartupReset::Done
        };
        Self {
            controller,
            startup_error,
            fallback: GameState::default(),
            startup_reset,
        }
    }

    fn game_state(&self) -> &GameState {
        self.controller
            .as_ref()
            .map(GameController::state)
            .unwrap_or(&self.fallback)
    }

    fn busy(&self) -> bool {
        self.startup_reset.pending() || self.controller.as_ref().is_some_and(GameController::busy)
    }

    fn reset(&mut self) {
        self.startup_reset.finish();
        if let Some(controller) = &mut self.controller {
            controller.reset();
        }
    }

    fn play(&mut self, index: usize) {
        if self.busy() {
            return;
        }
        if let Some(controller) = &mut self.controller {
            controller.play(index);
        }
    }

    fn cancel(&mut self) {
        self.startup_reset.finish();
        if let Some(controller) = &mut self.controller {
            controller.cancel();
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
        let state = self.game_state().clone();
        let board_bytes = state.board.as_bytes();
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
        if let Some(last) = state.last_move {
            painter.circle_stroke(
                cell_center(rect, cell, last),
                stone_radius * 0.45,
                egui::Stroke::new(1.6, egui::Color32::from_rgb(200, 40, 40)),
            );
        }

        // Hover ghost of the current player's stone on an empty cell.
        if self.controller.is_some() && !self.busy() && !state.finished() {
            if let Some(hover) = response.hover_pos() {
                if let Some(index) = cell_at(rect, cell, hover) {
                    if board_bytes[index] == EMPTY_CELL as u8 {
                        let center = cell_center(rect, cell, index);
                        let ghost = if state.player == WHITE {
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
        // Draw and present the placeholder frame before accepting a VM action.
        // egui can repeat passes within one frame, so track actual frame numbers.
        if self.startup_reset.advance(ui.ctx().cumulative_frame_nr()) {
            self.reset();
        }
        if let Some(controller) = &mut self.controller {
            controller.poll();
        }
        if self.busy() {
            ui.ctx().request_repaint_after(Duration::from_millis(10));
        }
        let state = self.game_state().clone();
        // Status row: title, restart, hint, and any engine diagnostics.
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.heading(status_title(state.winner, state.moves, state.player));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("重新开局").clicked() {
                    self.reset();
                }
                if self.busy() && ui.button("取消").clicked() {
                    self.cancel();
                }
            });
        });
        if self.busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在处理…");
            });
        }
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
        } else if let Some(error) = self
            .controller
            .as_ref()
            .and_then(|controller| controller.error.as_ref())
        {
            ui.label(
                egui::RichText::new(format!("规则调用失败：{}", error.display()))
                    .color(egui::Color32::RED),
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

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn initialization_waits_for_the_next_frame_and_ignores_repeated_passes() {
        let mut startup = StartupReset::AwaitFirstFrame;
        assert!(startup.pending());
        assert!(!startup.advance(0));
        assert!(!startup.advance(0));
        assert!(startup.pending());
        assert!(startup.advance(1));
        assert!(!startup.pending());
        assert!(!startup.advance(1));
        assert!(!startup.advance(2));
    }

    #[test]
    fn explicit_placeholder_actions_are_not_followed_by_automatic_reset() {
        for first_frame_seen in [false, true] {
            let mut app = GomokuApp {
                controller: None,
                startup_error: None,
                fallback: GameState::default(),
                startup_reset: StartupReset::AwaitFirstFrame,
            };
            if first_frame_seen {
                assert!(!app.startup_reset.advance(0));
            }
            assert!(app.busy());
            app.play(0);
            assert!(app.startup_reset.pending());
            app.reset();
            assert!(!app.busy());
            assert!(!app.startup_reset.advance(1));

            app.startup_reset = StartupReset::AwaitNextFrame(0);
            app.cancel();
            assert!(!app.busy());
            assert!(!app.startup_reset.advance(1));
            assert_eq!(app.game_state(), &GameState::default());
        }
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
