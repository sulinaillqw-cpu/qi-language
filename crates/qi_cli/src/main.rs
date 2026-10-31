#![forbid(unsafe_code)]

//! `qi` command-line toolchain (v0.3): `new`, `check`, `run`.
//!
//! Pipeline per invocation: read `qi.toml` + sorted `src/*.qi` -> qi frontend
//! (lex/parse/sema, `QI####` diagnostics) -> `lyi_bytecode::lower_typed_program`
//! -> `lyi_vm::run`. Exit codes: 0 success, 1 diagnostics/runtime failure,
//! 2 usage errors. Runtime failures keep the shared VM's `LYI5xxx` codes.

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use lyi_bytecode::lower_typed_program;
use lyi_diagnostics::{Diagnostic, SourceId, SourceMap};
use lyi_vm::run;
use qi_frontend::{analyze, QiSourceFile};

/// CLI usage failures (`QI0001`) and template/validation failures.
enum CliError {
    /// Usage problem; rendered with the help text.
    Usage(String),
    /// Project layout problem in the current directory.
    InvalidProject(String),
    /// `qi new` target already exists; never overwritten.
    AlreadyExists(String),
    /// Rendered frontend diagnostics; exit 1.
    Diagnostics { rendered: String },
    /// Shared-VM runtime failure; exit 1.
    Runtime { rendered: String },
}

impl CliError {
    fn render(&self) -> String {
        match self {
            CliError::Usage(message) => format!("error (QI0001): {message}\n\n{}", help_text()),
            CliError::InvalidProject(message) => format!("error (QI0002): {message}"),
            CliError::AlreadyExists(message) => format!("error (QI0003): {message}"),
            CliError::Diagnostics { rendered } => rendered.clone(),
            CliError::Runtime { rendered } => rendered.clone(),
        }
    }

    /// Usage problems exit 2; everything else exits 1.
    fn exit_code(&self) -> u8 {
        match self {
            CliError::Usage(_) => 2,
            _ => 1,
        }
    }
}

fn help_text() -> String {
    [
        "Qi Language toolchain (v0.3)\n",
        "\n",
        "USAGE:\n",
        "    qi new <name>    Create <name>/qi.toml and <name>/src/main.qi (never overwrites)\n",
        "    qi check         Analyze the project in the current directory\n",
        "    qi run           Check, then execute on the shared lyi VM\n",
        "    qi --version     Print the toolchain version\n",
        "    qi --help        Print this help\n",
    ]
    .concat()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", error.render());
            ExitCode::from(error.exit_code())
        }
    }
}

/// Command routing; stdout for results, stderr for failures.
fn dispatch(args: &[String]) -> Result<String, CliError> {
    match args {
        [] => Err(CliError::Usage("a command is required".into())),
        [flag] if flag == "--help" || flag == "-h" => Ok(help_text()),
        [flag] if flag == "--version" || flag == "-V" => {
            Ok("qi 0.3.0 (shared lyi VM, artifact envelope v10)".into())
        }
        [command, name] if command == "new" => new_project(name),
        [command] if command == "new" => {
            Err(CliError::Usage("`qi new` needs a project name".into()))
        }
        [command] if command == "check" => check_current_project(),
        [command] if command == "run" => run_current_project(),
        [command, ..] => Err(CliError::Usage(format!(
            "unknown command `{command}`; supported commands: new, check, run"
        ))),
    }
}

/// `qi new <name>`: scaffold `<name>/qi.toml` + `<name>/src/main.qi`.
///
/// The template deliberately demonstrates recursion, loops, and `+` string
/// sugar so a first `qi run` shows capabilities the bounded Jin subset does
/// not have.
fn new_project(name: &str) -> Result<String, CliError> {
    if !is_valid_project_name(name) {
        return Err(CliError::Usage(format!(
            "`{name}` is not a valid project name; use ASCII letters, digits, `-` or `_`, not starting with a digit"
        )));
    }
    let root = Path::new(name);
    if root.exists() {
        return Err(CliError::AlreadyExists(format!(
            "`{name}` already exists; qi never overwrites an existing project"
        )));
    }

    let template = [
        "// Welcome to Qi Language. Try `qi run` from this folder.\n",
        "fun main() {\n",
        "    println(\"Hello, Qi!\")\n",
        "    let total = 0\n",
        "    for i in 1..11 {\n",
        "        total = total + i\n",
        "    }\n",
        "    println(\"1..10 sum = \" + int_to_string(total))\n",
        "    println(\"countdown: \" + dashes(3))\n",
        "}\n",
        "\n",
        "// qi supports recursion; the return type is inferred here.\n",
        "fun dashes(n: Int) -> String {\n",
        "    if n <= 0 {\n",
        "        return \"go\"\n",
        "    }\n",
        "    return \"-\" + dashes(n - 1)\n",
        "}\n",
    ]
    .concat();

    fs::create_dir_all(root.join("src")).map_err(|error| {
        CliError::InvalidProject(format!("cannot create `{name}/src`: {error}"))
    })?;
    fs::write(
        root.join("qi.toml"),
        format!("[project]\nname = \"{name}\"\n"),
    )
    .map_err(|error| CliError::InvalidProject(format!("cannot write `qi.toml`: {error}")))?;
    fs::write(root.join("src").join("main.qi"), template)
        .map_err(|error| CliError::InvalidProject(format!("cannot write `src/main.qi`: {error}")))?;

    Ok(format!("created project `{name}`; next: cd {name} then qi run"))
}

/// ASCII-only project names keep folder and manifest handling boring and
/// predictable, mirroring the lyi toolchain's validation stance.
fn is_valid_project_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// One located source file plus its registered identity in the source map.
struct LoadedSource {
    file: QiSourceFile,
    source_id: SourceId,
}

/// A fully loaded current-directory project: files plus the aligned map that
/// diagnostics need for exact source quoting.
struct LoadedProject {
    sources: Vec<LoadedSource>,
    map: SourceMap,
}

/// Loads `./qi.toml` and every sorted `src/*.qi` into one source map.
///
/// The map must be built in the same sorted order as the file list so each
/// `SourceId` points at the exact text its spans refer to.
fn load_current_project() -> Result<LoadedProject, CliError> {
    if !Path::new("qi.toml").is_file() {
        return Err(CliError::InvalidProject(
            "no `qi.toml` here; run qi from inside a project folder (create one with `qi new <name>`)".into(),
        ));
    }
    let entries =
        fs::read_dir("src").map_err(|_| {
            CliError::InvalidProject("no `src` folder here; expected `<project>/src/*.qi`".into())
        })?;

    let mut paths: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().map(|ext| ext == "qi").unwrap_or(false))
        .map(|path| path.to_string_lossy().to_string().replace('\\', "/"))
        .collect();
    paths.sort();
    if paths.is_empty() {
        return Err(CliError::InvalidProject("`src` contains no `.qi` files".into()));
    }

    let mut map = SourceMap::new();
    let mut sources = Vec::with_capacity(paths.len());
    for path in &paths {
        let text = fs::read_to_string(path)
            .map_err(|error| CliError::InvalidProject(format!("cannot read `{path}`: {error}")))?;
        let source_id = map.add_source(path.clone(), text.clone());
        sources.push(LoadedSource {
            file: QiSourceFile {
                name: path.clone(),
                text,
            },
            source_id,
        });
    }
    Ok(LoadedProject { sources, map })
}

/// Renders frontend diagnostics against the project's own source map.
fn render_diagnostics(map: &SourceMap, diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.render(map))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Full frontend pass; returns the typed program for lowering.
fn frontend_pass() -> Result<lyi_hir::TypedProgram, CliError> {
    let project = load_current_project()?;
    let files: Vec<QiSourceFile> = project
        .sources
        .iter()
        .map(|item| item.file.clone())
        .collect();
    let ids: Vec<SourceId> = project.sources.iter().map(|item| item.source_id).collect();

    analyze(&files, &ids).map_err(|diagnostics| CliError::Diagnostics {
        rendered: render_diagnostics(&project.map, &diagnostics),
    })
}

/// `qi check`: frontend only; no bytecode, no execution.
fn check_current_project() -> Result<String, CliError> {
    let program = frontend_pass()?;
    Ok(format!(
        "check ok: {} module(s), {} function(s), entry `main`",
        program.modules.len(),
        program.functions.len()
    ))
}

/// `qi run`: frontend -> shared bytecode -> shared VM.
fn run_current_project() -> Result<String, CliError> {
    let program = frontend_pass()?;
    let bytecode = lower_typed_program(&program).map_err(|error| CliError::Diagnostics {
        rendered: format!(
            "error (LYI0009): shared bytecode lowering rejected the typed program: {error}"
        ),
    })?;
    let execution = run(&bytecode).map_err(|error| CliError::Runtime {
        rendered: format!("runtime error from the shared lyi VM ({error:?})"),
    })?;
    Ok(execution.stdout)
}
