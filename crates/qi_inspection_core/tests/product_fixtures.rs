//! The shared language-comparison corpus exercises the actual codec and Qi VM.
use std::{
    fs,
    path::{Path, PathBuf},
};

use qi_inspection_core::{
    codec,
    dto::{Command, Draft, Record, Snapshot},
    ApplyOutcome, Engine, OperationLimits,
};
use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/inspection-records/fixtures")
}
fn bytes(path: &str) -> Vec<u8> {
    fs::read(root().join(path)).unwrap()
}
fn snapshot(path: &str) -> Snapshot {
    codec::decode_snapshot(&bytes(path), &OperationLimits::default()).unwrap()
}
fn accepted(result: ApplyOutcome) -> qi_inspection_core::EngineState {
    match result {
        ApplyOutcome::Accepted(state) => state,
        ApplyOutcome::Rejected(error) => panic!("unexpected {error:?}"),
    }
}

#[test]
fn all_74_exchange_snapshots_run_through_strict_codec_and_actual_qi() {
    let manifest: Value = serde_json::from_slice(&bytes("manifest.json")).unwrap();
    let engine = Engine::new().unwrap();
    let cases = manifest["snapshot_cases"].as_array().unwrap();
    assert_eq!(cases.len(), 74);
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let expected = &case["expected"];
        let decoded = codec::decode_snapshot(
            &bytes(case["path"].as_str().unwrap()),
            &OperationLimits::default(),
        );
        if expected["layer"] == "input" {
            assert!(decoded.is_err(), "{id} accepted invalid input");
            continue;
        }
        let decoded = decoded.unwrap_or_else(|error| panic!("{id} {error:?}"));
        let result = engine
            .restore(&decoded, &OperationLimits::default())
            .unwrap()
            .value;
        if expected["result"] == "accepted" {
            let state = accepted(result);
            assert_eq!(
                state.snapshot(),
                &snapshot(expected["normalized_snapshot"].as_str().unwrap()),
                "{id}"
            );
            let exported =
                codec::encode_snapshot(state.snapshot(), &OperationLimits::default()).unwrap();
            // An independent JSON deserializer compares every persisted field.
            let actual: Value = serde_json::from_slice(&exported).unwrap();
            let expected: Value =
                serde_json::from_slice(&bytes(expected["normalized_snapshot"].as_str().unwrap()))
                    .unwrap();
            assert_eq!(actual, expected, "{id} export");
        } else {
            match result {
                ApplyOutcome::Rejected(error) => {
                    assert_eq!(error.code, expected["code"].as_str().unwrap(), "{id}")
                }
                ApplyOutcome::Accepted(_) => panic!("{id} accepted invalid business data"),
            }
        }
    }
}

#[test]
fn all_25_reference_operation_steps_run_through_actual_qi_and_product_codec() {
    let manifest: Value = serde_json::from_slice(&bytes("manifest.json")).unwrap();
    let engine = Engine::new().unwrap();
    let mut count = 0;
    for suite in manifest["operation_suites"].as_array().unwrap() {
        let mut state = accepted(
            engine
                .restore(
                    &snapshot(suite["initial_snapshot"].as_str().unwrap()),
                    &OperationLimits::default(),
                )
                .unwrap()
                .value,
        );
        for step in suite["steps"].as_array().unwrap() {
            count += 1;
            let expected = &step["expected"];
            let operation = step["operation"].as_str().unwrap();
            let mut input_failed = false;
            let command = match operation {
                "add" => Some(Command::Add(
                    serde_json::from_value::<Draft>(step["draft"].clone()).unwrap(),
                )),
                "edit" => Some(Command::Edit(
                    step["id"].as_i64().unwrap(),
                    serde_json::from_value::<Draft>(step["draft"].clone()).unwrap(),
                )),
                "import_replace" => match codec::decode_snapshot(
                    &bytes(step["snapshot"].as_str().unwrap()),
                    &OperationLimits::default(),
                ) {
                    Ok(snapshot) => Some(Command::ImportReplace(snapshot)),
                    Err(_) => {
                        input_failed = true;
                        None
                    }
                },
                "filter" => {
                    let query: codec::Query =
                        serde_json::from_value(step["query"].clone()).unwrap();
                    let result = engine
                        .filter(&state, &query.into(), &OperationLimits::default())
                        .unwrap()
                        .value;
                    let expected: Vec<Record> =
                        serde_json::from_slice(&bytes(expected["output"].as_str().unwrap()))
                            .unwrap();
                    assert_eq!(result, expected);
                    None
                }
                "export" => {
                    let actual: Value = serde_json::from_slice(
                        &codec::encode_snapshot(state.snapshot(), &OperationLimits::default())
                            .unwrap(),
                    )
                    .unwrap();
                    let expected: Value =
                        serde_json::from_slice(&bytes(expected["output"].as_str().unwrap()))
                            .unwrap();
                    assert_eq!(actual, expected);
                    None
                }
                "cancel_draft" => None,
                other => panic!("unknown corpus operation {other}"),
            };
            if input_failed {
                assert_eq!(expected["layer"], "input");
            }
            if let Some(command) = command {
                match engine
                    .apply(&state, &command, &OperationLimits::default())
                    .unwrap()
                    .value
                {
                    ApplyOutcome::Accepted(candidate) => {
                        assert_eq!(expected["result"], "accepted");
                        state = candidate;
                    }
                    ApplyOutcome::Rejected(error) => {
                        assert_eq!(expected["result"], "rejected");
                        assert_eq!(error.code, expected["code"].as_str().unwrap());
                    }
                }
            }
            assert_eq!(
                state.snapshot(),
                &snapshot(expected["snapshot"].as_str().unwrap()),
                "{} step {count}",
                suite["id"]
            );
        }
    }
    assert_eq!(count, 25);
}
