//! Source-oriented testing, editor diagnostics and instruction inspection.

use std::fs;
use std::path::Path;

use lyi_diagnostics::{Diagnostic, SourceId, SourceMap};
use qi_frontend::{analyze_with_source_function_count, lexer, parser, QiSourceFile};
use serde_json::{json, Value};

use crate::{artifact, project, CliError, LoadedProject};

pub(crate) fn run_metrics() -> Result<String, CliError> {
    run_metrics_loaded(crate::load_current_project()?)
}

pub(crate) fn run_metrics_file(path: &Path) -> Result<String, CliError> {
    run_metrics_loaded(crate::load_single_file(path)?)
}

fn run_metrics_loaded(loaded: LoadedProject) -> Result<String, CliError> {
    let analyzed = crate::analyze_loaded_project(loaded)?;
    let prepared = artifact::prepare(&analyzed)?;
    let limits = crate::checked_limits();
    let result = crate::execute_checked(&prepared, &limits);
    let (outcome, stdout, error, execution, values) = match &result {
        Ok(execution) => (
            "ok",
            execution.stdout.as_str(),
            None,
            execution.execution_usage,
            execution.value_usage,
        ),
        Err(error) => (
            "runtime_error",
            "",
            Some(crate::checked_error(&analyzed.map, error).render()),
            error.execution_usage,
            error.value_usage,
        ),
    };
    let record = json!({"metrics_format_version": 1, "outcome": outcome, "stdout": stdout, "error": error,
        "usage": {
            "instructions": execution.instructions, "execution_work": execution.work,
            "workspace_bytes": execution.workspace_bytes, "peak_operand_slots": execution.peak_operand_slots,
            "peak_frames": execution.peak_frames, "peak_frame_slots": execution.peak_frame_slots,
            "stdout_bytes": execution.stdout_bytes, "value_work": values.work,
            "stored_nodes": values.stored_nodes, "stored_slots": values.stored_slots,
            "stored_string_bytes": values.stored_string_bytes, "reference_copies": values.reference_copies,
        }}).to_string();
    if result.is_ok() {
        Ok(record)
    } else {
        Err(CliError::Runtime { rendered: record })
    }
}

fn diagnostics_json(map: &SourceMap, diagnostics: &[Diagnostic]) -> Value {
    let diagnostics: Vec<_> = diagnostics
        .iter()
        .map(|diagnostic| {
            let labels: Vec<_> = diagnostic
                .labels()
                .iter()
                .map(|label| {
                    let span = label.span();
                    let position = map.span_start(span);
                    json!({"path": map.source(span.source_id()).map(|source| source.name()),
                "start_byte": span.start(), "end_byte": span.end(),
                "line": position.map(|position| position.line),
                "column": position.map(|position| position.column), "message": label.message(),
                "style": format!("{:?}", label.style()).to_lowercase()})
                })
                .collect();
            json!({"severity": diagnostic.severity().as_str(), "code": diagnostic.code(),
            "message": diagnostic.message(), "labels": labels, "notes": diagnostic.notes()})
        })
        .collect();
    json!({"diagnostic_format_version": 1, "ok": diagnostics.is_empty(), "diagnostics": diagnostics})
}

pub(crate) fn check_json() -> Result<String, CliError> {
    let loaded = crate::load_current_project().map_err(|error| CliError::Diagnostics {
        rendered: json!({"diagnostic_format_version": 1, "ok": false, "diagnostics": [{"severity": "error", "code": "QI0002", "message": error.render(), "labels": []}]}).to_string(),
    })?;
    check_json_loaded(loaded)
}

pub(crate) fn check_json_file(path: &Path) -> Result<String, CliError> {
    let loaded = crate::load_single_file(path).map_err(|error| CliError::Diagnostics {
        rendered: json!({"diagnostic_format_version": 1, "ok": false, "diagnostics": [{"severity": "error", "code": "QI0002", "message": error.render(), "labels": []}]}).to_string(),
    })?;
    check_json_loaded(loaded)
}

fn check_json_loaded(project: LoadedProject) -> Result<String, CliError> {
    let files: Vec<_> = project
        .sources
        .iter()
        .map(|source| source.file.clone())
        .collect();
    let ids: Vec<_> = project
        .sources
        .iter()
        .map(|source| source.source_id)
        .collect();
    match analyze_with_source_function_count(&files, &ids) {
        Ok(_) => Ok(diagnostics_json(&project.map, &[]).to_string()),
        Err(diagnostics) => Err(CliError::Diagnostics {
            rendered: diagnostics_json(&project.map, &diagnostics).to_string(),
        }),
    }
}

/// Remove only application entry declarations while keeping source offsets and
/// every helper in the same file available to each real Qi test program.
fn without_main(file: &QiSourceFile, id: SourceId) -> Result<QiSourceFile, CliError> {
    let tokens = lexer::lex(id, &file.text).map_err(|error| CliError::Diagnostics {
        rendered: format!("{} in {}: {}", error.code, file.name, error.message),
    })?;
    let unit = parser::parse(id, &file.name, &tokens).map_err(|error| CliError::Diagnostics {
        rendered: format!("{} in {}: {}", error.code, file.name, error.message),
    })?;
    let mut bytes = file.text.as_bytes().to_vec();
    for function in unit
        .functions
        .iter()
        .filter(|function| function.name == "main")
    {
        for byte in &mut bytes[function.span.start() as usize..function.span.end() as usize] {
            if *byte != b'\r' && *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    Ok(QiSourceFile {
        name: file.name.clone(),
        text: String::from_utf8(bytes).expect("blanked UTF-8 declaration"),
    })
}

pub(crate) fn test_project() -> Result<String, CliError> {
    let root =
        fs::canonicalize(".").map_err(|error| CliError::InvalidProject(error.to_string()))?;
    let package = project::load(&root)?;
    if !root.join("tests").is_dir() {
        return Err(CliError::InvalidProject(
            "no tests directory; add tests/example.qi with a zero-parameter main and assert(...)"
                .into(),
        ));
    }
    let paths = project::source_paths(&root, &root.join("tests"))?;
    if paths.is_empty() {
        return Err(CliError::InvalidProject(
            "tests contains no .qi programs".into(),
        ));
    }
    let mut base = Vec::new();
    for (index, file) in package.sources.iter().enumerate() {
        if file.name.starts_with("deps/") {
            base.push(file.clone());
        } else {
            base.push(without_main(file, SourceId::new(index as u32))?);
        }
    }
    let mut report = Vec::new();
    let mut failed = 0;
    for (index, path) in paths.iter().enumerate() {
        let relative = path
            .strip_prefix(&root)
            .expect("validated test path")
            .to_string_lossy()
            .replace('\\', "/");
        let result = (|| {
            let text = fs::read_to_string(path)
                .map_err(|error| CliError::InvalidProject(error.to_string()))?;
            let mut files = base.clone();
            // Root-level source identity keeps the test's main in the same
            // compatibility namespace as existing unqualified source helpers.
            let source_name = format!("src/__qi_test_{index}.qi");
            if files.iter().any(|file| file.name == source_name) {
                return Err(CliError::InvalidProject(format!(
                    "reserved test source identity `{source_name}` already exists"
                )));
            }
            files.push(QiSourceFile {
                name: source_name.clone(),
                text,
            });
            let mut loaded = project::register(files);
            // Register the physical relative name for diagnostics while the
            // frontend receives its root-module logical name.
            let last = loaded.sources.len() - 1;
            let mut map = SourceMap::new();
            for (source_index, source) in loaded.sources.iter_mut().enumerate() {
                let diagnostic_name = if source_index == last {
                    relative.clone()
                } else {
                    source.file.name.clone()
                };
                source.source_id = map.add_source(diagnostic_name, source.file.text.clone());
            }
            loaded.map = map;
            let analyzed = crate::analyze_loaded_project(loaded)?;
            let prepared = artifact::prepare(&analyzed)?;
            crate::execute_prepared(&prepared, &analyzed.map)
        })();
        match result {
            Ok(stdout) => {
                report.push(format!("PASS {relative}"));
                if !stdout.is_empty() {
                    report.push(stdout.trim_end().to_owned());
                }
            }
            Err(error) => {
                failed += 1;
                report.push(format!("FAIL {relative}\n{}", error.render()));
            }
        }
    }
    report.push(format!(
        "Qi tests: {} passed, {failed} failed",
        paths.len() - failed
    ));
    let rendered = report.join("\n");
    if failed != 0 {
        Err(CliError::Diagnostics { rendered })
    } else {
        Ok(rendered)
    }
}

pub(crate) fn debug_project() -> Result<String, CliError> {
    let analyzed = crate::frontend_pass()?;
    let prepared = artifact::prepare(&analyzed)?;
    let mut output = vec![format!(
        "verified bytecode v{} entry {}",
        prepared.program().version,
        prepared.program().entry.raw()
    )];
    for function in &prepared.program().functions {
        output.push(format!(
            "function {} ({} parameter(s))",
            function.name, function.arity
        ));
        for (index, instruction) in function.instructions.iter().enumerate() {
            let span = instruction.span();
            let origin = match (
                analyzed.map.source(span.source_id()),
                analyzed.map.span_start(span),
            ) {
                (Some(source), Some(position)) => {
                    format!("{}:{}:{}", source.name(), position.line, position.column)
                }
                _ => format!(
                    "source {} bytes {}..{}",
                    span.source_id().raw(),
                    span.start(),
                    span.end()
                ),
            };
            output.push(format!("  {index:04} {origin} {instruction:?}"));
        }
    }
    for index in 0..analyzed.map.len() {
        let source = analyzed
            .map
            .source(SourceId::new(index as u32))
            .expect("registered source");
        output.push(format!(
            "source {index} {} sha256 {}",
            source.name(),
            artifact::fingerprint(source.text().as_bytes())
        ));
    }
    Ok(output.join("\n"))
}

pub(crate) fn editor() -> Result<String, CliError> {
    use std::io::Write;
    let _ = project::load(std::path::Path::new("."))?;
    let tasks: Vec<_> = ["check", "test", "build", "run"].iter().map(|command| json!({
        "label": format!("qi {command}"), "type": "process", "command": "qi", "args": [command],
        "options": {"cwd": "${workspaceFolder}"},
        "problemMatcher": {"owner": "qi", "fileLocation": ["relative", "${workspaceFolder}"],
            "pattern": [
                {"regexp": "^error\\[([^\\]]+)\\]:\\s*(.*)$", "code": 1, "message": 2},
                {"regexp": "^\\s*-->\\s*(.+):(\\d+):(\\d+)$", "file": 1, "line": 2, "column": 3}
            ]}
    })).collect();
    fs::create_dir_all(".vscode").map_err(|error| CliError::InvalidProject(error.to_string()))?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(".vscode/tasks.json")
        .map_err(|error| {
            CliError::InvalidProject(format!("cannot create .vscode/tasks.json: {error}"))
        })?;
    let bytes = serde_json::to_vec_pretty(&json!({"version": "2.0.0", "tasks": tasks}))
        .map_err(|error| CliError::InvalidProject(error.to_string()))?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|error| CliError::InvalidProject(error.to_string()))?;
    Ok("created .vscode/tasks.json; the editor task runner must have qi on PATH".into())
}

pub(crate) fn explain(code: &str) -> Result<String, CliError> {
    if let Some(reference) = lyi_diagnostics::lookup(code) {
        return Ok(format!(
            "{} {}\n{}\n{}",
            reference.code, reference.title, reference.explanation, reference.next_step
        ));
    }
    let explanation = match code {
        "QI0001" => "Command usage is invalid. Run qi --help for supported command forms.",
        "QI0002" => "Project, dependency, artifact or file handling failed. Check the named path and qi.toml.",
        "QI0003" => "The qi new target already exists. Choose a new project directory.",
        "QI3001" => "Lexical input is invalid. Check the highlighted character, string delimiter or escape sequence.",
        "QI3002" => "The source does not match Qi grammar. Check the highlighted token and surrounding declaration or statement.",
        "QI4001" => "The application entry is missing. Provide a zero-parameter main in the root package.",
        "QI4002" => "A declaration or application entry is invalid. Check duplicate names and the main signature.",
        "QI4003" => "A function name is declared more than once. Rename it or use distinct module namespaces.",
        "QI4004" => "The called function is unavailable. Check its spelling and module imports.",
        "QI4005" => "A declaration name is reserved for a builtin or standard-library function. Choose another name.",
        "QI4006" => "Function arguments, aggregate declarations, constructors or patterns have an invalid shape. Check arity and members.",
        "QI4007" => "The program exceeds the shared IR function identifier range. Reduce source or generated declarations.",
        "QI4101" => "A referenced name is unavailable. Check spelling, lexical scope, module imports and dependency aliases.",
        "QI4102" => "An expression or operation has incompatible types. Match the required scalar or nominal type.",
        "QI4103" => "A condition must have type Bool. Produce a Bool expression at the highlighted location.",
        "QI4104" => "A parameter, local or pattern binding is duplicated. Use distinct names within its scope.",
        "QI4106" => "An expression statement produces a value. Store it in a let binding or pass it to another call.",
        "QI4107" => "A bare return is unavailable. A Unit function ends by reaching its closing brace.",
        "QI4108" => "A value-returning function can finish without returning a value. Return on every reachable path.",
        "QI4109" => "Recursive return-type inference needs an explicit return annotation.",
        "QI4110" => "A parameter or match pattern binding is immutable. Introduce a let binding for mutable local state.",
        "QI4111" => "A loop-control statement appears outside a loop.",
        "QI4112" => "A for statement reached an internal compiler stage without desugaring. Report this compiler diagnostic with its source.",
        "QI4201" => "An operator cannot accept these operand types. Check Bool logic, numeric operations and same-type equality operands.",
        "QI4202" => "A Float literal is not finite. Use a finite floating-point value in the supported range.",
        "QI4301" => "An imported module is unavailable. Check the source path and local dependency manifest.",
        "QI4302" => "Two source files declare the same logical module name. Rename one module or source path.",
        "QI4303" => "An import alias is duplicated or conflicts with a declaration in this source file.",
        "QI4304" => "A qualified name refers to an unimported module, unavailable member or incompatible declaration kind.",
        "QI4305" => "A source path cannot form an ASCII module identifier. Rename its module path components.",
        "QI4401" => "A generic or Map type cannot be represented. Check the admitted element, key and value types.",
        "QI4402" => "Generic type arguments have the wrong count or cannot be inferred. Provide compatible explicit arguments.",
        "QI4403" => "Generic instantiation exceeded the compiler's work, depth or instance limit.",
        "QI4410" => "A local closure escaped its supported scope or its binding was changed. Keep it local and immutable.",
        _ => return Err(CliError::Usage(format!("no explanation is registered for `{code}`"))),
    };
    Ok(format!(
        "{code}\n{explanation}\nUse qi check --json for byte ranges, paths and source positions."
    ))
}
