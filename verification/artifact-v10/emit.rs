//! Fixture producer for the independent v10 golden gate. No artifact reader
//! is implemented: execution uses the validated in-memory bytecode only.
#![forbid(unsafe_code)]

use std::fs;
use std::path::Path;

use lyi_build::{write_artifact, BuildError, ARTIFACT_FORMAT_VERSION, ARTIFACT_MAGIC};
use lyi_bytecode::{lower_typed_program, BYTECODE_VERSION};
use lyi_diagnostics::SourceMap;
use lyi_vm::{ExecutionLimits, Vm};
use qi_frontend::{analyze_with_source_function_count, QiSourceFile};

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    assert_eq!(
        args.len(),
        4,
        "expected: fixture-dir output-dir expected-stdout golden-or-dash"
    );
    let fixture = Path::new(&args[0]);
    let output = Path::new(&args[1]);
    let expected = fs::read_to_string(&args[2]).expect("read expected stdout");
    let mut paths: Vec<_> = fs::read_dir(fixture.join("src"))
        .expect("read fixture src")
        .map(|item| item.expect("read directory entry").path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "qi"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "fixture has no Qi files");
    let mut files = Vec::new();
    let mut ids = Vec::new();
    let mut map = SourceMap::new();
    for path in paths {
        let name = format!("src/{}", path.file_name().unwrap().to_str().unwrap());
        let text = fs::read_to_string(path).expect("read Qi fixture");
        ids.push(map.add_source(name.clone(), text.clone()));
        files.push(QiSourceFile { name, text });
    }
    let (hir, source_function_count) = analyze_with_source_function_count(&files, &ids)
        .unwrap_or_else(|errors| {
            panic!(
                "fixture analysis failed: {}",
                errors
                    .iter()
                    .map(|error| error.render(&map))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        });
    hir.validate().expect("valid typed program");
    let program = lower_typed_program(&hir).expect("lower typed fixture");
    program.validate().expect("valid in-memory bytecode");
    assert_eq!(
        BYTECODE_VERSION, 1,
        "internal version changed; review baseline"
    );
    assert_eq!(
        ARTIFACT_FORMAT_VERSION, 10,
        "envelope changed; review baseline"
    );
    let ordinary = Vm::default()
        .run(&program)
        .expect("ordinary in-memory execution");
    assert_eq!(ordinary.stdout, expected, "ordinary VM output mismatch");
    let bounded = Vm::default()
        .run_with_limits(
            &program,
            &ExecutionLimits {
                deadline: None,
                ..ExecutionLimits::default()
            },
        )
        .expect("bounded in-memory execution");
    assert_eq!(bounded.stdout, expected, "bounded VM output mismatch");

    // The caller provides a fresh directory. The actual shared writer owns
    // both writes, including its no-overwrite and structural validation rules.
    fs::create_dir_all(output).expect("create fresh output directory");
    let first = output.join("first.lybc");
    let second = output.join("second.lybc");
    write_artifact(&program, &first).expect("write first artifact");
    write_artifact(&program, &second).expect("write second artifact");
    let bytes = fs::read(&first).expect("read first artifact");
    let second_bytes = fs::read(&second).expect("read second artifact");
    assert!(bytes == second_bytes, "two fresh writes differ");
    assert!(bytes.len() >= 8, "artifact header truncated");
    assert_eq!(&bytes[..6], ARTIFACT_MAGIC, "artifact magic differs");
    assert_eq!(
        u16::from_le_bytes([bytes[6], bytes[7]]),
        10,
        "wrong envelope header"
    );
    if args[3] != "-" {
        let golden = fs::read(&args[3]).expect("read immutable golden artifact");
        assert!(
            bytes == golden,
            "generated artifact differs byte-for-byte from golden"
        );
    }
    assert!(
        matches!(
            write_artifact(&program, &first),
            Err(BuildError::ArtifactExists { .. })
        ),
        "writer must reject overwrite"
    );
    assert!(
        fs::read(&first).unwrap() == bytes,
        "refused overwrite changed bytes"
    );
    let mut invalid = program.clone();
    invalid.version = BYTECODE_VERSION + 1;
    let invalid_path = output.join("invalid.lybc");
    assert!(
        matches!(
            write_artifact(&invalid, &invalid_path),
            Err(BuildError::BytecodeValidation { .. })
        ),
        "writer must reject unsupported in-memory version"
    );
    assert!(!invalid_path.exists(), "writer created an invalid artifact");
    fs::write(output.join("vm-stdout.txt"), &ordinary.stdout).expect("save VM output");
    println!("{{\"source_function_count\":{source_function_count},\"total_function_count\":{},\"artifact_bytes\":{},\"internal_version\":1,\"envelope_version\":10,\"repeat_bytes_equal\":true,\"ordinary_and_bounded_output_match\":true,\"overwrite_rejected\":true,\"invalid_program_rejected\":true}}",
        hir.functions.len(), bytes.len());
}
