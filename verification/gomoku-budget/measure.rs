//! Independent measurement tool; never edits the desktop rules or VM.
use std::{collections::BTreeMap, fs, time::Instant};

use lyi_bytecode::{lower_typed_program, BytecodeProgram};
use lyi_diagnostics::SourceMap;
use lyi_vm::{CancellationToken, ExecutionLimits, Value, Vm};
use qi_frontend::{analyze, QiSourceFile};

const DIRECTIONS: [(i64, i64); 4] = [(0, 1), (1, 0), (1, 1), (1, -1)];

struct Case {
    label: String,
    group: &'static str,
    function: &'static str,
    arguments: Vec<Value>,
    expected: Value,
}

fn text(board: &[u8]) -> Value {
    Value::String(String::from_utf8(board.to_vec()).unwrap())
}

fn ints(values: &[i64]) -> Vec<Value> {
    values.iter().copied().map(Value::Int).collect()
}

fn arguments(board: &[u8], values: &[i64]) -> Vec<Value> {
    let mut args = vec![text(board)];
    args.extend(ints(values));
    args
}

fn add(
    cases: &mut Vec<Case>,
    group: &'static str,
    label: String,
    function: &'static str,
    arguments: Vec<Value>,
    expected: Value,
) {
    cases.push(Case {
        group,
        label,
        function,
        arguments,
        expected,
    });
}

fn oracle_won(board: &[u8], index: usize, player: u8) -> bool {
    DIRECTIONS.iter().any(|&(dr, dc)| {
        let mut length = 1;
        for sign in [-1, 1] {
            for distance in 1..9 {
                let r = index as i64 / 9 + dr * sign * distance;
                let c = index as i64 % 9 + dc * sign * distance;
                if !(0..9).contains(&r)
                    || !(0..9).contains(&c)
                    || board[(r * 9 + c) as usize] != player
                {
                    break;
                }
                length += 1;
            }
        }
        length >= 5
    })
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    let empty = vec![b'.'; 81];
    add(
        &mut cases,
        "initialization",
        "initial_board".into(),
        "initial_board",
        vec![],
        text(&empty),
    );
    for player in [88, 79] {
        add(
            &mut cases,
            "turn",
            format!("next_player_{player}"),
            "next_player",
            ints(&[player]),
            Value::Int(if player == 88 { 79 } else { 88 }),
        );
        for index in 0..81 {
            let mut board = empty.clone();
            board[index] = player as u8;
            let values = [index as i64, player];
            add(
                &mut cases,
                "simple_positions",
                format!("empty_{player}_{index}"),
                "cell_empty",
                arguments(&empty, &values[..1]),
                Value::Bool(true),
            );
            add(
                &mut cases,
                "simple_positions",
                format!("place_{player}_{index}"),
                "place",
                arguments(&empty, &values),
                text(&board),
            );
            add(
                &mut cases,
                "simple_positions",
                format!("occupied_{player}_{index}"),
                "cell_empty",
                arguments(&board, &values[..1]),
                Value::Bool(false),
            );
            add(
                &mut cases,
                "simple_positions",
                format!("single_won_{player}_{index}"),
                "won",
                arguments(&board, &values),
                Value::Bool(false),
            );
        }
    }

    // A reachable alternating sequence ends with the ninth move's diagonal win.
    let mut board = empty.clone();
    for (turn, index) in [40, 39, 30, 31, 50, 49, 20, 21, 60].into_iter().enumerate() {
        let player = if turn % 2 == 0 { 88 } else { 79 };
        let mut next = board.clone();
        assert_eq!(next[index], b'.');
        next[index] = player as u8;
        let won = oracle_won(&next, index, player as u8);
        assert_eq!(won, turn == 8);
        for (name, args, expected) in [
            (
                "cell_empty",
                arguments(&board, &[index as i64]),
                Value::Bool(true),
            ),
            (
                "place",
                arguments(&board, &[index as i64, player]),
                text(&next),
            ),
            (
                "won",
                arguments(&next, &[index as i64, player]),
                Value::Bool(won),
            ),
        ] {
            add(
                &mut cases,
                "reachable_sequence",
                format!("move_{}_{}", turn + 1, name),
                name,
                args,
                expected,
            );
        }
        board = next;
    }
    // The two-by-two row phase shift prevents a five on all four axes.
    let draw: Vec<u8> = (0..81)
        .map(|i| {
            if (i / 9 + 2 * (i % 9)) % 4 < 2 {
                b'X'
            } else {
                b'O'
            }
        })
        .collect();
    for index in 0..81 {
        assert!(!oracle_won(&draw, index, draw[index]));
    }
    assert_eq!(draw.iter().filter(|&&v| v == b'X').count(), 41);
    let mut before_draw = draw.clone();
    before_draw[80] = b'.';
    add(
        &mut cases,
        "full_draw",
        "draw_place".into(),
        "place",
        arguments(&before_draw, &[80, 88]),
        text(&draw),
    );
    add(
        &mut cases,
        "full_draw",
        "draw_won".into(),
        "won",
        arguments(&draw, &[80, 88]),
        Value::Bool(false),
    );

    for player in [88, 79] {
        // All nine origins on each maximum-length line; these are stress boards,
        // not claims of legally reachable games after the first win.
        for (axis, &(dr, dc)) in DIRECTIONS.iter().enumerate() {
            let mut line = empty.clone();
            for offset in -4..=4 {
                line[((4 + dr * offset) * 9 + 4 + dc * offset) as usize] = player as u8;
            }
            for position in 0..9 {
                let offset = position - 4;
                let r = 4 + dr * offset;
                let c = 4 + dc * offset;
                let id = format!("axis_{axis}_origin_{position}_player_{player}");
                add(
                    &mut cases,
                    "long_lines",
                    format!("won_{id}"),
                    "won",
                    arguments(&line, &[r * 9 + c, player]),
                    Value::Bool(true),
                );
                add(
                    &mut cases,
                    "long_lines",
                    format!("won_line_{id}"),
                    "won_line",
                    arguments(&line, &[r, c, player, dr, dc]),
                    Value::Bool(true),
                );
                for sign in [-1, 1] {
                    add(
                        &mut cases,
                        "long_lines",
                        format!("count_dir_{id}_sign_{sign}"),
                        "count_dir",
                        arguments(&line, &[r, c, player, dr * sign, dc * sign]),
                        Value::Int(if sign == 1 { 8 - position } else { position }),
                    );
                }
            }
        }
        // For a non-winning origin, each axis can contain at most four
        // contiguous pieces. Enumerate all four window splits on four axes.
        for code in 0..256 {
            let mut board = empty.clone();
            for (axis, &(dr, dc)) in DIRECTIONS.iter().enumerate() {
                let start = ((code >> (axis * 2)) & 3) as i64 - 3;
                for offset in start..start + 4 {
                    board[((4 + dr * offset) * 9 + 4 + dc * offset) as usize] = player as u8;
                }
            }
            assert!(!oracle_won(&board, 40, player as u8));
            add(
                &mut cases,
                "four_piece_windows",
                format!("four_windows_{player}_{code}"),
                "won",
                arguments(&board, &[40, player]),
                Value::Bool(false),
            );
        }
        // Delay a winning axis until earlier axes have scanned maximal
        // non-winning windows. All boards here are synthetic stress inputs.
        for winning_axis in 0..4 {
            for code in 0..4usize.pow(winning_axis as u32) {
                let mut board = empty.clone();
                for (axis, &(dr, dc)) in DIRECTIONS.iter().enumerate().take(winning_axis + 1) {
                    let (start, length) = if axis == winning_axis {
                        (-4, 9)
                    } else {
                        (((code >> (axis * 2)) & 3) as i64 - 3, 4)
                    };
                    for offset in start..start + length {
                        board[((4 + dr * offset) * 9 + 4 + dc * offset) as usize] = player as u8;
                    }
                }
                assert!(oracle_won(&board, 40, player as u8));
                add(
                    &mut cases,
                    "delayed_wins",
                    format!("delayed_{player}_{winning_axis}_{code}"),
                    "won",
                    arguments(&board, &[40, player]),
                    Value::Bool(true),
                );
            }
        }
    }
    cases
}

fn limits(budget: u64) -> ExecutionLimits {
    ExecutionLimits {
        max_instructions: budget,
        deadline: None,
        cancellation: CancellationToken::default(),
        max_stdout_bytes: 0,
        max_string_bytes: 4096,
    }
}

fn succeeds(program: &BytecodeProgram, case: &Case, budget: u64) -> bool {
    match Vm::default().run_function_with_limits(
        program,
        case.function,
        &case.arguments,
        &limits(budget),
    ) {
        Ok(execution) => {
            assert_eq!(
                execution.return_value.as_ref(),
                Some(&case.expected),
                "{}",
                case.label
            );
            assert!(
                execution.stdout.is_empty(),
                "unexpected output: {}",
                case.label
            );
            true
        }
        Err(error) => {
            assert_eq!(error.code(), "LYI5021", "{}: {error:?}", case.label);
            false
        }
    }
}

fn minimum(program: &BytecodeProgram, case: &Case) -> u64 {
    let mut high = 1;
    while !succeeds(program, case, high) {
        high *= 2;
        assert!(high <= 1_048_576, "measurement ceiling: {}", case.label);
    }
    let mut low = 0;
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if succeeds(program, case, middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    assert!(succeeds(program, case, high));
    assert!(!succeeds(program, case, high - 1));
    high
}

fn quoted(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

fn value_json(value: &Value) -> String {
    match value {
        Value::Int(v) => v.to_string(),
        Value::Bool(v) => v.to_string(),
        Value::String(v) => quoted(v),
        _ => panic!("unsupported fixture value"),
    }
}

fn proposed(function: &str) -> Option<u64> {
    match function {
        "cell_empty" | "place" | "next_player" => Some(5000),
        "won" => Some(85000),
        "initial_board" => Some(10000),
        _ => None,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args.len(), 3, "usage: measure RULES_PATH OUTPUT_JSON");
    let source = fs::read_to_string(&args[1]).unwrap();
    let mut map = SourceMap::new();
    let id = map.add_source("src/game.qi", &source);
    let typed = analyze(
        &[QiSourceFile {
            name: "src/game.qi".into(),
            text: source,
        }],
        &[id],
    )
    .unwrap_or_else(|errors| {
        panic!(
            "{}",
            errors
                .iter()
                .map(|e| e.render(&map))
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    typed.validate().unwrap();
    let program = lower_typed_program(&typed).unwrap();
    program.validate().unwrap();
    let cases = cases();
    let mut maxima: BTreeMap<&str, (u64, usize)> = BTreeMap::new();
    let mut groups: BTreeMap<&str, usize> = BTreeMap::new();
    let mut rows = Vec::new();
    let started = Instant::now();
    for (index, case) in cases.iter().enumerate() {
        let count = minimum(&program, case);
        if let Some(cap) = proposed(case.function) {
            assert!(count <= cap, "proposed cap insufficient: {}", case.label);
        }
        let maximum = maxima.entry(case.function).or_insert((0, index));
        if count > maximum.0 {
            *maximum = (count, index);
        }
        *groups.entry(case.group).or_default() += 1;
        rows.push(format!("{{\"label\":{},\"group\":{},\"function\":{},\"instructions\":{},\"arguments\":[{}],\"expected\":{},\"exact_and_one_less_checked\":true}}",
            quoted(&case.label), quoted(case.group), quoted(case.function), count,
            case.arguments.iter().map(value_json).collect::<Vec<_>>().join(","), value_json(&case.expected)));
    }
    let mut summaries = Vec::new();
    for (function, &(count, index)) in &maxima {
        let mut max_ns = 0;
        for _ in 0..10 {
            let time = Instant::now();
            assert!(succeeds(&program, &cases[index], count));
            max_ns = max_ns.max(time.elapsed().as_nanos());
        }
        summaries.push(format!("{}:{{\"max_instructions\":{},\"case\":{},\"proposed_budget\":{},\"ten_sample_max_ns\":{}}}",
            quoted(function), count, quoted(&cases[index].label),
            proposed(function).map(|v| v.to_string()).unwrap_or("null".into()), max_ns));
    }
    let groups = groups
        .iter()
        .map(|(name, count)| format!("{}:{count}", quoted(name)))
        .collect::<Vec<_>>()
        .join(",");
    let result = format!("{{\"schema\":\"qi-gomoku-budget-v1\",\"case_count\":{},\"measurement_method\":\"minimum successful VM instruction budget and one-less LYI5021\",\"deadline_during_counting\":null,\"max_stdout_bytes\":0,\"max_string_bytes\":4096,\"measurement_elapsed_ms\":{},\"groups\":{{{groups}}},\"functions\":{{{}}},\"all_results_and_boundaries_checked\":true,\"exhaustive_board_coverage\":false,\"gui_modified\":false,\"cases\":[{}]}}\n",
        cases.len(), started.elapsed().as_millis(), summaries.join(","), rows.join(",\n"));
    fs::write(&args[2], result).unwrap();
    println!(
        "Measured {} cases; all return values and exact/one-less boundaries passed.",
        cases.len()
    );
}
