//! Cooperative controls belong to compilation, without a VM dependency.
use std::cell::Cell;

use lyi_diagnostics::{SourceId, SourceMap};
use qi_frontend::{
    analyze, analyze_application, analyze_application_controlled, CompileAbort, CompileControl,
    ControlledCompileError, QiSourceFile,
};

fn inputs(text: &str) -> (Vec<QiSourceFile>, Vec<SourceId>) {
    let mut sources = SourceMap::new();
    let id = sources.add_source("src/main.qi", text);
    (
        vec![QiSourceFile {
            name: "src/main.qi".into(),
            text: text.into(),
        }],
        vec![id],
    )
}

fn application(body: &str) -> String {
    format!("fun app_main(args: List<String>) -> AppResult {{\n{body}\nreturn AppResult(exit_code: 0, stdout: \"\", stderr: \"\", output: OutputPlan::None)\n}}\n")
}

struct Budget {
    work: Cell<u64>,
    limit: u64,
}

impl Budget {
    fn new(limit: u64) -> Self {
        Self {
            work: Cell::new(0),
            limit,
        }
    }
}

impl CompileControl for Budget {
    fn observe(&self, work: u64) -> Result<(), CompileAbort> {
        let next = self
            .work
            .get()
            .checked_add(work)
            .ok_or(CompileAbort::ArithmeticOverflow)?;
        self.work.set(next);
        if next > self.limit {
            Err(CompileAbort::WorkExceeded)
        } else {
            Ok(())
        }
    }
}

struct Flip {
    calls: Cell<u64>,
    at: u64,
    abort: CompileAbort,
}

impl CompileControl for Flip {
    fn observe(&self, _work: u64) -> Result<(), CompileAbort> {
        let next = self.calls.get() + 1;
        self.calls.set(next);
        if next >= self.at {
            Err(self.abort)
        } else {
            Ok(())
        }
    }
}

#[test]
fn early_abort_preserves_the_first_host_reason_and_does_not_reobserve() {
    struct First(Cell<usize>);
    impl CompileControl for First {
        fn observe(&self, _: u64) -> Result<(), CompileAbort> {
            self.0.set(self.0.get() + 1);
            Err(if self.0.get() == 1 {
                CompileAbort::Cancelled
            } else {
                CompileAbort::DeadlineExceeded
            })
        }
    }
    let (files, ids) = inputs("not valid source");
    let control = First(Cell::new(0));
    assert_eq!(
        analyze_application_controlled(&files, &ids, &control),
        Err(ControlledCompileError::Abort(CompileAbort::Cancelled))
    );
    assert_eq!(control.0.get(), 1);
}

#[test]
fn mid_scan_abort_handles_comments_identifiers_and_utf8_strings() {
    let bodies = [
        format!("//{}\n", "x".repeat(10_000)),
        format!("let {} = 1", "x".repeat(10_000)),
        format!("let text = \"{}\"", "界".repeat(10_000)),
    ];
    for body in bodies {
        let (files, ids) = inputs(&application(&body));
        let control = Flip {
            calls: Cell::new(0),
            at: 500,
            abort: CompileAbort::DeadlineExceeded,
        };
        assert_eq!(
            analyze_application_controlled(&files, &ids, &control),
            Err(ControlledCompileError::Abort(
                CompileAbort::DeadlineExceeded
            ))
        );
        assert_eq!(control.calls.get(), 500);
    }
}

#[test]
fn exact_observed_work_boundary_and_mid_semantic_abort_are_deterministic() {
    let body = (0..100)
        .map(|i| format!("let item{i} = 1 + 2\n"))
        .collect::<String>();
    let (files, ids) = inputs(&application(&body));
    let full = Budget::new(u64::MAX);
    analyze_application_controlled(&files, &ids, &full)
        .unwrap()
        .validate()
        .unwrap();
    let work = full.work.get();
    assert!(work > files[0].text.len() as u64);
    analyze_application_controlled(&files, &ids, &Budget::new(work)).unwrap();
    assert_eq!(
        analyze_application_controlled(&files, &ids, &Budget::new(work - 1)),
        Err(ControlledCompileError::Abort(CompileAbort::WorkExceeded))
    );
    // The final 200 observations are after lexical and parser traversal, in
    // semantic statements/expressions and assembly. No timer or thread race.
    let flip = Flip {
        calls: Cell::new(0),
        at: work - 200,
        abort: CompileAbort::Cancelled,
    };
    assert_eq!(
        analyze_application_controlled(&files, &ids, &flip),
        Err(ControlledCompileError::Abort(CompileAbort::Cancelled))
    );
    assert_eq!(flip.calls.get(), work - 200);
}

#[test]
fn arithmetic_overflow_and_all_abort_variants_are_host_errors() {
    let (files, ids) = inputs(&application(""));
    let overflow = Budget {
        work: Cell::new(u64::MAX),
        limit: u64::MAX,
    };
    assert_eq!(
        analyze_application_controlled(&files, &ids, &overflow),
        Err(ControlledCompileError::Abort(
            CompileAbort::ArithmeticOverflow
        ))
    );
    for abort in [
        CompileAbort::Cancelled,
        CompileAbort::DeadlineExceeded,
        CompileAbort::WorkExceeded,
        CompileAbort::ArithmeticOverflow,
    ] {
        let control = Flip {
            calls: Cell::new(0),
            at: 25,
            abort,
        };
        assert_eq!(
            analyze_application_controlled(&files, &ids, &control),
            Err(ControlledCompileError::Abort(abort))
        );
    }
}

#[test]
fn ordinary_profiles_and_diagnostics_remain_compatible() {
    let (files, ids) = inputs(&application(
        "let text = string_slice(\"a界\", 0, 2)\nlet size = string_utf8_length(text)",
    ));
    let ordinary = analyze_application(&files, &ids).unwrap();
    let controlled = analyze_application_controlled(&files, &ids, &Budget::new(u64::MAX)).unwrap();
    ordinary.validate().unwrap();
    controlled.validate().unwrap();
    assert_eq!(ordinary.functions.len(), controlled.functions.len());
    assert_eq!(
        ordinary.entry_function().unwrap().name,
        controlled.entry_function().unwrap().name
    );
    assert_eq!(
        ordinary.entry_function().unwrap().body.len(),
        controlled.entry_function().unwrap().body.len()
    );
    let (bad, ids) = inputs("fun app_main(args: List<String>) -> AppResult { let x = missing }");
    assert_eq!(
        analyze_application_controlled(&bad, &ids, &Budget::new(u64::MAX)),
        Err(ControlledCompileError::Diagnostics(
            analyze_application(&bad, &ids).unwrap_err()
        ))
    );
    let (normal, ids) = inputs("fun main() { println(1) }");
    analyze(&normal, &ids).unwrap();
}

#[test]
fn controlled_parser_rejects_deep_recursion_and_long_left_associative_chains() {
    let expressions = [
        format!("{}1{}", "(".repeat(160), ")".repeat(160)),
        format!("{}1", "-".repeat(160)),
        std::iter::repeat("1")
            .take(160)
            .collect::<Vec<_>>()
            .join(" + "),
        format!("item{}", ".field".repeat(160)),
    ];
    for expression in expressions {
        let (files, ids) = inputs(&application(&format!("let value = {expression}")));
        let error =
            analyze_application_controlled(&files, &ids, &Budget::new(u64::MAX)).unwrap_err();
        let ControlledCompileError::Diagnostics(diagnostics) = error else {
            panic!("expected a syntax depth diagnostic")
        };
        assert!(
            diagnostics
                .iter()
                .any(|error| error.code() == "QI3002" && error.message().contains("128")),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn controlled_parser_bounds_nested_blocks_and_else_if_recursion() {
    let bodies = [
        format!("{}{}", "while false {\n".repeat(160), "}\n".repeat(160)),
        format!("if false {{}}{}", " else if false {}".repeat(160)),
    ];
    for body in bodies {
        let (files, ids) = inputs(&application(&body));
        let error =
            analyze_application_controlled(&files, &ids, &Budget::new(u64::MAX)).unwrap_err();
        let ControlledCompileError::Diagnostics(diagnostics) = error else {
            panic!()
        };
        assert!(
            diagnostics
                .iter()
                .any(|error| error.code() == "QI3002" && error.message().contains("128")),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn controlled_semantic_inference_bounds_a_flat_cross_function_chain() {
    let mut text = String::new();
    for i in 0..160 {
        text.push_str(&format!("fun f{i}() {{ return f{}() }}\n", i + 1));
    }
    text.push_str("fun f160() { return 1 }\n");
    text.push_str(&application("let number = f0()"));
    let (files, ids) = inputs(&text);
    let error = analyze_application_controlled(&files, &ids, &Budget::new(u64::MAX)).unwrap_err();
    let ControlledCompileError::Diagnostics(diagnostics) = error else {
        panic!()
    };
    assert!(
        diagnostics
            .iter()
            .any(|error| error.code() == "QI4102" && error.message().contains("128")),
        "{diagnostics:?}"
    );
}

#[test]
fn controlled_semantic_expression_depth_is_checked_after_bounded_parsing() {
    // 127 leaves produce an expression within the parser's 128 tree limit.
    // Semantic function and statement visits share the active depth budget.
    let expression = std::iter::repeat("1")
        .take(127)
        .collect::<Vec<_>>()
        .join(" + ");
    let (files, ids) = inputs(&application(&format!("let value = {expression}")));
    let error = analyze_application_controlled(&files, &ids, &Budget::new(u64::MAX)).unwrap_err();
    let ControlledCompileError::Diagnostics(diagnostics) = error else {
        panic!()
    };
    assert!(
        diagnostics
            .iter()
            .any(|error| error.code() == "QI4102" && error.message().contains("128")),
        "{diagnostics:?}"
    );
}
