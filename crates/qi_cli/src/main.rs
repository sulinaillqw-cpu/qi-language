#![forbid(unsafe_code)]

//! Qi project toolchain and shared checked-artifact runtime.
//!
//! Source pipeline: read `qi.toml` + sorted local package sources -> qi frontend
//! (lex/parse/sema, `QI####` diagnostics) -> `lyi_bytecode::lower_typed_program`
//! -> shared VM execution, optionally with fixed cooperative limits.
//! Exit codes: 0 success, 1 diagnostics/runtime failure, 2 usage errors.

use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use lyi_bytecode::{
    lower_typed_program, lower_typed_program_for_preparation, prepare_program,
    BytecodeLoweringError, PreparationLimits, TypedLoweringOptions,
};
use lyi_diagnostics::{Diagnostic, Label, SourceId, SourceMap};
use lyi_vm::{
    run, run_checked, run_checked_with_lists, CancellationToken, CheckedExecutionLimitKind,
    CheckedExecutionLimits, CheckedRuntimeErrorKind, ExecutionLimits, ListPolicy, RuntimeError,
    ValueLimits, Vm,
};
use qi_frontend::{DcePolicy, QiSourceFile};

mod ai_native;
mod artifact;
mod bench;
mod bindgen;
mod cache;
mod cartridge;
mod commands;
mod daemon;
mod debug_adapter;
mod dependencies;
mod formatter;
mod fuzz;
mod hub;
mod language_server;
mod playground;
mod project;
mod release;
mod repl;
mod replay;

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

/// Returns the host's available logical hardware parallelism with no artificial
/// upper cap, scaling automatically from laptops to 128–384+ core servers.
pub(crate) fn adaptive_parallelism() -> usize {
    std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1)
}

/// Parses `--jobs auto|N` / `-j auto|N` without imposing an artificial core cap.
pub(crate) fn parse_jobs_value(raw: &str, flag_name: &str) -> Result<usize, CliError> {
    if raw.eq_ignore_ascii_case("auto") {
        return Ok(adaptive_parallelism());
    }
    let parsed = raw.parse::<usize>().map_err(|_| {
        CliError::Usage(format!(
            "invalid `{flag_name}` value `{raw}` (expected `auto` or positive integer)"
        ))
    })?;
    if parsed == 0 {
        return Err(CliError::Usage(format!(
            "`{flag_name}` must be `auto` or greater than 0"
        )));
    }
    Ok(parsed)
}

fn help_text() -> String {
    [
        concat!("Qi Language toolchain (v", env!("CARGO_PKG_VERSION"), ")\n"),
        "\n",
        "USAGE:\n",
        "    qi new <name> [--template crm|cmdb|guardrail]  Create a new Qi project (never overwrites)\n",
        "    qi check [FILE.qi] [--json] [--daemon]  Analyze current project or standalone .qi file\n",
        "    qi run [FILE.qi] [--bounded [--metrics] | --profile|--trace [--json]] [--max-instructions N] [--timeout-ms M] [--no-cache] [--no-dce] [--daemon]  Execute, profile, or emit OTLP decision trace\n",
        "    qi eval EXPR           Evaluate a Qi expression or snippet immediately\n",
        "    qi repl                Launch interactive Qi terminal REPL (auto-attaches qi_std)\n",
        "    qi playground [--bind ADDR] [--file FILE.qi]  Launch local interactive Qi Web Playground\n",
        "    qi build [FILE.qi] [--out FILE] [--no-dce] [--daemon]  Compile a verified artifact and source identity\n",
        "    qi build --native [FILE.qi] [--out FILE.qiaot] [--c-header FILE.h] [--target host|aarch64-unix] [--json]  Export SHA-256-sealed native AOT machine code\n",
        "    qi bindgen FILE.qi [--lang c|rust|jin|rust-bridge|jin-bridge|all] [--out-dir DIR] [--prefix NAME] [--stdlib-prefix std/] [--json]  Generate zero-glue C99/Rust/Jin POD & dual-track typed host bridges\n",
        "    qi run-artifact FILE   Decode, verify and execute an artifact\n",
        "    qi run-native FILE.qiaot [--function NAME] [--arg VAL ...] [--max-instructions N] [--timeout-ms N] [--json]  Load & run native AOT artifact with zero compile latency\n",
        "    qi audit FILE.qi [--dataset FILE.jsonl] [--function NAME] [--fuzz-iters N] [--json]  One-command static check + golden replay + adversarial fuzz audit\n",
        "    qi test [--filter SUBSTR] [--jobs auto|N] [--metrics] [--coverage] [--no-cache] [--json]  Compile and run tests/*.qi entries\n",
        "    qi fuzz [FILE.qi] --function NAME [--iterations N] [--seed S] [--jobs auto|N] [--max-instructions M] [--save-corpus FILE] [--json]  Seeded boundary & adversarial fuzzer\n",
        "    qi replay --dataset FILE.jsonl [--golden FILE.jsonl] [--record] [--source FILE.qi] [--artifact FILE.lybc] [--project DIR] [--function NAME] [--jobs auto|N] [--max-instructions N] [--timeout-ms N] [--no-cache] [--json]\n",
        "    qi daemon start [--idle-secs N] | status [--json] | stop  Opt-in warm local worker (default off, auto-exits after 300s idle)\n",
        "    qi bench [--dataset FILE.jsonl] [--source FILE.qi | --artifact FILE.lybc | --project DIR] [--function NAME] [--iterations N] [--warmup N] [--save FILE.json] [--baseline FILE.json] [--max-instruction-regression-pct P] [--json]\n",
        "    qi cartridge keygen --private FILE --public FILE [--force] [--json]\n",
        "    qi cartridge pack --id ID --entry FN --sign-key FILE --out FILE.qicart [--source FILE.qi|--artifact FILE.lybc|--project DIR] [--permissions P1,P2] [--version V] [--version-seq N] [--max-instructions N] [--timeout-ms M] [--force] [--json]\n",
        "    qi cartridge inspect --file FILE.qicart [--json]\n",
        "    qi cartridge sign --tenant ID --version V (--sign-key FILE | --publisher DIR) --out FILE [--source FILE.qi | --artifact FILE.lybc | --project DIR] [--force] [--json]\n",
        "    qi cartridge verify --envelope FILE (--public-key FILE|HEX | --trust-root FILE --keys FILE --source URL) [--min-version-seq N] [--allowed-permissions P1,P2] [--json]\n",
        "    qi hub serve (--public-key FILE|HEX | --trust-root FILE --keys FILE --source URL) [--bind ADDR] [--dir DIR] [--admin-token SECRET] [--audit-jsonl FILE] [--audit-webhook URL] [--max-requests N]\n",
        "    qi fmt [FILE.qi] [--check]  Normalize indentation while preserving tokens\n",
        "    qi pack [--out DIR]    Create a new standalone runtime package\n",
        "    qi check --json        Emit editor-friendly structured diagnostics\n",
        "    qi debug               Print prepared instructions with source origins\n",
        "    qi explain CODE        Explain a Qi or shared runtime diagnostic\n",
        "    qi editor              Create .vscode/tasks.json for this project\n",
        "    qi lsp                 Run the stdio language server\n",
        "    qi dap                 Run the checked VM debug adapter\n",
        "    qi spec --ai [--json] [--module NAME]  Print compact AI reference card (llms.txt)\n",
        "    qi fix [FILE.qi] [--dry-run] [--json]  Auto-repair imports/typos/syntax and format\n",
        "    qi mcp                 Run zero-unsafe stdio JSON-RPC 2.0 MCP server for coding agents\n",
        "    qi deps lock           Resolve local catalogs and install locked snapshots\n",
        "    qi deps update         Re-resolve dependency versions and replace qi.lock\n",
        "    qi deps bundle --out DIR  Create a portable offline dependency bundle\n",
        "    qi deps bundle --out DIR --sign-key FILE  Sign a bundle using Ed25519 PKCS8\n",
        "    qi deps publisher init --dir DIR --source URL  Create a root and automatic signer\n",
        "        Set --rotate-after SECONDS and --valid-for SECONDS (default 604800)\n",
        "    qi deps publisher rotate|renew --dir DIR  Manage the signing key directory\n",
        "    qi deps publisher revoke --dir DIR --key-id SHA256  Revoke a signing key\n",
        "    qi deps publisher export --dir DIR --out FILE  Export root-signed keys.json\n",
        "    qi deps bundle --publisher DIR --out DIR  Rotate aged keys and sign a new bundle\n",
        "    qi deps keygen --private FILE --public FILE  Create a new Ed25519 key pair\n",
        "    qi deps fetch --from URL --trusted-key FILE --out DIR  Download a signed bundle\n",
        "    qi deps install --from URL --trusted-key FILE  Verify, download and install\n",
        "    qi deps install --offline --from DIR  Verify and install an offline bundle\n",
        "        Add --trusted-key FILE for offline signatures; --allow-http for HTTP URLs\n",
        "        Use --trust-root FILE for automatic keys.json rotation and revocation\n",
        "        Offline --trust-root also requires --source URL and an unexpired keys.json\n",
        "    qi deps publish --publisher DIR --registry DIR [--channel NAME]  Publish signed bundle to registry\n",
        "    qi deps serve --dir DIR [--bind ADDR] [--max-requests N]  Serve signed HTTP package registry\n",
        "    qi release sign --publisher DIR --version V --artifact FILE --target T --url U --out DIR\n",
        "    qi release verify --dir DIR --trust-root FILE --source URL [--artifact FILE] [--min-version V]\n",
        "    qi self-update --check --from URL --trust-root FILE [--current-version V] [--target T]\n",
        "    qi --version     Print the toolchain version\n",
        "    qi --help        Print this help\n",
        "\n",
        "DEFAULT & BOUNDED LIMITS:\n",
        "    Default `qi run`: 50,000,000 instructions; 10,000 ms execution deadline\n",
        "    (interactive `read_line` programs read live stdin). Override with\n",
        "    `--max-instructions N` and `--timeout-ms M`.\n",
        "    `--bounded`: 100,000 instructions; 1,000 ms execution deadline; 65,536 UTF-8\n",
        "    bytes each for VM stdout and one string. read_line is rejected.\n",
        "    Limits are cooperative and do not cover compilation or total memory.\n",
    ]
    .concat()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.as_slice() == ["lsp"] {
        return ExitCode::from(language_server::serve());
    }
    if args.as_slice() == ["dap"] {
        return ExitCode::from(debug_adapter::serve());
    }
    if args.as_slice() == ["repl"] {
        return ExitCode::from(repl::run());
    }
    if args.as_slice() == ["mcp"] {
        return match ai_native::serve_mcp() {
            Ok(_) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{}", error.render());
                ExitCode::from(error.exit_code())
            }
        };
    }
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
    if args.iter().any(|arg| arg == "--daemon") {
        let stripped: Vec<String> = args
            .iter()
            .filter(|arg| arg.as_str() != "--daemon")
            .cloned()
            .collect();
        if matches!(
            stripped.first().map(String::as_str),
            Some("run" | "check" | "build" | "test" | "replay" | "audit")
        ) {
            return daemon::forward_cli(&stripped);
        }
    }
    match args {
        [command, rest @ ..] if command == "daemon" => daemon::dispatch(rest),
        [] => Err(CliError::Usage("a command is required".into())),
        [flag] if flag == "--help" || flag == "-h" => Ok(help_text()),
        [flag] if flag == "--version" || flag == "-V" => Ok(format!(
            "qi {} (shared lyi VM, latest artifact v{}, reads v10/v11/v12/v13/v14/v15/v16/v{})",
            env!("CARGO_PKG_VERSION"),
            lyi_build::LATEST_ARTIFACT_FORMAT_VERSION,
            lyi_build::LATEST_ARTIFACT_FORMAT_VERSION
        )),
        [command, name] if command == "new" => new_project(name),
        [command, name, flag, template] if command == "new" && flag == "--template" => {
            cartridge::new_template_project(name, template)
        }
        [command] if command == "new" => {
            Err(CliError::Usage("`qi new` needs a project name".into()))
        }
        [command] if command == "check" => check_current_project(),
        [command, flag] if command == "check" && flag == "--json" => commands::check_json(),
        [command, file] if command == "check" && is_qi_file_arg(file) => {
            check_single_file(Path::new(file))
        }
        [command, file, flag]
            if command == "check" && is_qi_file_arg(file) && flag == "--json" =>
        {
            commands::check_json_file(Path::new(file))
        }
        [command, flag, file]
            if command == "check" && flag == "--json" && is_qi_file_arg(file) =>
        {
            commands::check_json_file(Path::new(file))
        }
        [command, rest @ ..] if command == "run" => dispatch_run(rest),
        [command, expr] if command == "eval" && !expr.starts_with('-') => {
            run_inline_eval(expr)
        }
        [command, flag, expr] if command == "eval" && flag == "--bounded" => {
            run_inline_eval(expr)
        }
        [command, rest @ ..]
            if command == "build" && rest.iter().any(|a| a == "--native") =>
        {
            artifact::build_native(rest)
        }
        [command, rest @ ..] if command == "build" => dispatch_build(rest),
        [command, path] if command == "run-artifact" => artifact::run_artifact(Path::new(path)),
        [command, rest @ ..] if command == "run-native" => artifact::run_native(rest),
        [command, rest @ ..] if command == "audit" => ai_native::audit_command(rest),
        [command, rest @ ..] if command == "bindgen" => bindgen::dispatch(rest),
        [command] if command == "pack" => artifact::pack(None),
        [command, flag, path] if command == "pack" && flag == "--out" => {
            artifact::pack(Some(Path::new(path)))
        }
        [command, rest @ ..] if command == "test" => commands::test_project_with_args(rest),
        [command] if command == "fmt" => formatter::format_project(false),
        [command, flag] if command == "fmt" && flag == "--check" => formatter::format_project(true),
        [command, file] if command == "fmt" && is_qi_file_arg(file) => {
            formatter::format_file(Path::new(file), false)
        }
        [command, file, flag]
            if command == "fmt" && is_qi_file_arg(file) && flag == "--check" =>
        {
            formatter::format_file(Path::new(file), true)
        }
        [command, flag, file]
            if command == "fmt" && flag == "--check" && is_qi_file_arg(file) =>
        {
            formatter::format_file(Path::new(file), true)
        }
        [command] if command == "debug" => commands::debug_project(),
        [command, code] if command == "explain" => commands::explain(code),
        [command] if command == "editor" => commands::editor(),
        [command, action, rest @ ..] if command == "deps" => dependencies::dispatch(action, rest),
        [command, rest @ ..] if command == "replay" => replay::dispatch(rest),
        [command, rest @ ..] if command == "bench" => bench::dispatch(rest),
        [command, action, rest @ ..] if command == "cartridge" => {
            cartridge::dispatch(action, rest)
        }
        [command, action, rest @ ..] if command == "hub" => hub::dispatch(action, rest),
        [command, rest @ ..] if command == "playground" => playground::dispatch(rest),
        [command, rest @ ..] if command == "spec" => ai_native::spec_command(rest),
        [command, rest @ ..] if command == "fix" => ai_native::fix_command(rest),
        [command, rest @ ..] if command == "fuzz" => fuzz::dispatch(rest),
        [command] if command == "mcp" => ai_native::serve_mcp(),
        [command, action, rest @ ..] if command == "release" => {
            release::dispatch_release(action, rest)
        }
        [command, rest @ ..] if command == "self-update" => release::dispatch_self_update(rest),
        [command, ..] => Err(CliError::Usage(format!(
            "unknown command or arguments for `{command}`; see qi --help"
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
    fs::write(root.join("src").join("main.qi"), template).map_err(|error| {
        CliError::InvalidProject(format!("cannot write `src/main.qi`: {error}"))
    })?;

    Ok(format!(
        "created project `{name}`; next: cd {name} then qi run"
    ))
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

/// Keep the exact source map alive for runtime instruction-origin diagnostics.
struct AnalyzedProject {
    program: lyi_hir::TypedProgram,
    map: SourceMap,
    source_function_count: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunMode {
    Interactive,
    Bounded,
}

#[derive(Clone, Copy)]
pub(crate) struct RunOptions {
    pub(crate) mode: RunMode,
    pub(crate) max_instructions: Option<u64>,
    pub(crate) timeout_ms: Option<u64>,
    pub(crate) no_cache: bool,
    pub(crate) no_dce: bool,
}

const INTERACTIVE_MAX_INSTRUCTIONS: u64 = 50_000_000;
const INTERACTIVE_TIMEOUT_MS: u64 = 10_000;
const BOUNDED_MAX_INSTRUCTIONS: u64 = 100_000;
const BOUNDED_TIMEOUT_MS: u64 = 1_000;

/// Loads `./qi.toml` and every sorted `src/*.qi` into one source map.
///
/// The map must be built in the same sorted order as the file list so each
/// `SourceId` points at the exact text its spans refer to.
fn load_current_project() -> Result<LoadedProject, CliError> {
    Ok(project::register(project::load(Path::new("."))?.sources))
}

fn is_qi_file_arg(arg: &str) -> bool {
    !arg.starts_with('-') && arg.ends_with(".qi")
}

/// Loads one standalone `.qi` file (no `qi.toml` required) and automatically
/// attaches referenced embedded `qi_std.*` modules.
fn load_single_file(path: &Path) -> Result<LoadedProject, CliError> {
    let display_name = path.to_string_lossy().replace('\\', "/");
    load_single_file_with_display(path, &display_name).map(|(loaded, _)| loaded)
}

pub(crate) fn load_single_file_with_display(
    path: &Path,
    display_name: &str,
) -> Result<(LoadedProject, String), CliError> {
    let meta = fs::metadata(path).map_err(|error| {
        CliError::InvalidProject(format!("cannot read `{}`: {error}", path.display()))
    })?;
    if !meta.is_file() {
        return Err(CliError::InvalidProject(format!(
            "`{}` is not a regular .qi file",
            path.display()
        )));
    }
    let text = fs::read_to_string(path).map_err(|error| {
        CliError::InvalidProject(format!("cannot read `{}`: {error}", path.display()))
    })?;
    let loaded = load_standalone_source(display_name, text.clone());
    Ok((loaded, text))
}

fn load_standalone_source(display_name: &str, text: String) -> LoadedProject {
    let base = vec![QiSourceFile {
        name: "src/main.qi".to_owned(),
        text,
    }];
    let files = qi_host_sdk::stdlib::attach_qi_std(&base, qi_host_sdk::StdAttachmentMode::Auto);
    let mut map = SourceMap::new();
    let mut sources = Vec::with_capacity(files.len());
    for (index, file) in files.into_iter().enumerate() {
        let diag_name = if index == 0 {
            display_name.to_owned()
        } else {
            file.name.clone()
        };
        let source_id = map.add_source(diag_name, file.text.clone());
        sources.push(LoadedSource { file, source_id });
    }
    LoadedProject { sources, map }
}

fn wrap_eval_snippet(snippet: &str) -> String {
    let trimmed = snippet.trim();
    if trimmed.contains("fun main(") || trimmed.contains("fun main (") {
        return format!("{trimmed}\n");
    }
    let mut imports = Vec::new();
    let mut body_lines = Vec::new();
    let mut in_header = true;
    for line in trimmed.lines() {
        let l = line.trim();
        if in_header && (l.starts_with("import ") || l.is_empty()) {
            if !l.is_empty() {
                imports.push(l);
            }
        } else {
            in_header = false;
            body_lines.push(line);
        }
    }
    let header = if imports.is_empty() {
        String::new()
    } else {
        format!("{}\n", imports.join("\n"))
    };
    let body = body_lines.join("\n");
    let body_trimmed = body.trim();
    let is_stmt = body_trimmed.contains('\n')
        || body_trimmed.starts_with("let ")
        || body_trimmed.starts_with("for ")
        || body_trimmed.starts_with("while ")
        || body_trimmed.starts_with("if ")
        || body_trimmed.starts_with("match ")
        || body_trimmed.starts_with("assert(")
        || body_trimmed.starts_with("println(")
        || body_trimmed.starts_with("print(");
    if is_stmt {
        format!("{header}fun main() {{\n{body_trimmed}\n}}\n")
    } else {
        format!("{header}fun main() {{\n    println({body_trimmed})\n}}\n")
    }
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
fn frontend_pass() -> Result<AnalyzedProject, CliError> {
    let project = load_current_project()?;
    analyze_loaded_project(project)
}

fn analyze_loaded_project(project: LoadedProject) -> Result<AnalyzedProject, CliError> {
    let dce = cache::effective_dce(false, DcePolicy::PruneQiStd);
    analyze_loaded_project_with_dce(project, dce)
}

fn analyze_loaded_project_with_dce(
    project: LoadedProject,
    dce: DcePolicy,
) -> Result<AnalyzedProject, CliError> {
    analyze_loaded_project_with_dce_and_compat(project, dce, true)
}

fn analyze_loaded_project_with_dce_and_compat(
    project: LoadedProject,
    dce: DcePolicy,
    emit_rodata_ac: bool,
) -> Result<AnalyzedProject, CliError> {
    let files: Vec<QiSourceFile> = project
        .sources
        .iter()
        .map(|item| item.file.clone())
        .collect();
    let ids: Vec<SourceId> = project.sources.iter().map(|item| item.source_id).collect();

    let (program, source_function_count) =
        qi_frontend::analyze_with_dce_and_compat(&files, &ids, dce, emit_rodata_ac).map_err(
            |diagnostics| CliError::Diagnostics {
                rendered: render_diagnostics(&project.map, &diagnostics),
            },
        )?;
    Ok(AnalyzedProject {
        program,
        map: project.map,
        source_function_count,
    })
}

fn dispatch_build(args: &[String]) -> Result<String, CliError> {
    let mut file: Option<&Path> = None;
    let mut output: Option<&Path> = None;
    let mut no_dce = false;
    let mut artifact_version: Option<u16> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                if output.is_some() {
                    return Err(CliError::Usage("duplicate `--out` flag".into()));
                }
                let val = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage("`qi build --out` requires an output path".into())
                })?;
                output = Some(Path::new(val));
                i += 2;
            }
            "--artifact-version" => {
                if artifact_version.is_some() {
                    return Err(CliError::Usage(
                        "duplicate `--artifact-version` flag".into(),
                    ));
                }
                let val = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage("`qi build --artifact-version` requires 16 or 17".into())
                })?;
                let parsed = val.parse::<u16>().map_err(|_| {
                    CliError::Usage(format!(
                        "invalid `--artifact-version` value `{val}`; expected 16 or 17"
                    ))
                })?;
                artifact_version = Some(parsed);
                i += 2;
            }
            "--no-dce" => {
                if no_dce {
                    return Err(CliError::Usage("duplicate `--no-dce` flag".into()));
                }
                no_dce = true;
                i += 1;
            }
            arg if is_qi_file_arg(arg) => {
                if file.is_some() {
                    return Err(CliError::Usage(
                        "`qi build` accepts at most one .qi file path".into(),
                    ));
                }
                file = Some(Path::new(arg));
                i += 1;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown argument `{other}` for `qi build`; see qi --help"
                )));
            }
        }
    }
    artifact::build_with_options(file, output, no_dce, artifact_version)
}

/// `qi check`: frontend only; no bytecode, no execution.
fn check_current_project() -> Result<String, CliError> {
    check_loaded_project(load_current_project()?)
}

fn check_single_file(path: &Path) -> Result<String, CliError> {
    let display_name = path.to_string_lossy().replace('\\', "/");
    check_single_file_resolved(path, &display_name)
}

pub(crate) fn check_single_file_resolved(
    path: &Path,
    display_name: &str,
) -> Result<String, CliError> {
    let dce = cache::effective_dce(false, DcePolicy::PruneQiStd);
    if cache::cache_enabled(false) {
        if let Some(cached) = cache::hot_check_lookup(path, display_name, dce, false) {
            return match cached {
                Ok(msg) => Ok(msg),
                Err(rendered) => Err(CliError::Diagnostics { rendered }),
            };
        }
    }
    let (loaded, text) = load_single_file_with_display(path, display_name)?;
    let outcome = check_loaded_project(loaded);
    if cache::cache_enabled(false) {
        match &outcome {
            Ok(msg) => cache::hot_check_insert(
                path,
                display_name,
                dce,
                false,
                &text,
                Ok(msg.clone()),
            ),
            Err(CliError::Diagnostics { rendered }) => cache::hot_check_insert(
                path,
                display_name,
                dce,
                false,
                &text,
                Err(rendered.clone()),
            ),
            Err(_) => {}
        }
    }
    outcome
}

fn check_loaded_project(loaded: LoadedProject) -> Result<String, CliError> {
    let analyzed = analyze_loaded_project(loaded)?;
    let program = &analyzed.program;
    Ok(format!(
        "check ok: {} module(s), {} function(s), entry `main`",
        program.modules.len(),
        analyzed.source_function_count
    ))
}

/// `qi run [FILE.qi] [--bounded [--metrics] | --profile|--trace [--json]] [--max-instructions N] [--timeout-ms M]`
fn dispatch_run(args: &[String]) -> Result<String, CliError> {
    let mut file: Option<&Path> = None;
    let mut bounded = false;
    let mut metrics = false;
    let mut profile = false;
    let mut trace = false;
    let mut as_json = false;
    let mut max_instructions: Option<u64> = None;
    let mut timeout_ms: Option<u64> = None;
    let mut no_cache = false;
    let mut no_dce = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bounded" => {
                if bounded {
                    return Err(CliError::Usage("duplicate `--bounded` flag".into()));
                }
                bounded = true;
                i += 1;
            }
            "--metrics" => {
                if metrics {
                    return Err(CliError::Usage("duplicate `--metrics` flag".into()));
                }
                metrics = true;
                i += 1;
            }
            "--profile" => {
                if profile {
                    return Err(CliError::Usage("duplicate `--profile` flag".into()));
                }
                profile = true;
                i += 1;
            }
            "--trace" => {
                if trace {
                    return Err(CliError::Usage("duplicate `--trace` flag".into()));
                }
                trace = true;
                i += 1;
            }
            "--json" => {
                if as_json {
                    return Err(CliError::Usage("duplicate `--json` flag".into()));
                }
                as_json = true;
                i += 1;
            }
            "--max-instructions" => {
                if max_instructions.is_some() {
                    return Err(CliError::Usage("duplicate `--max-instructions` flag".into()));
                }
                let raw = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage("`--max-instructions` requires a positive integer".into())
                })?;
                let parsed = raw.parse::<u64>().map_err(|_| {
                    CliError::Usage(format!(
                        "`--max-instructions` expects a positive integer, got `{raw}`"
                    ))
                })?;
                if parsed == 0 {
                    return Err(CliError::Usage(
                        "`--max-instructions` must be greater than 0".into(),
                    ));
                }
                max_instructions = Some(parsed);
                i += 2;
            }
            "--timeout-ms" => {
                if timeout_ms.is_some() {
                    return Err(CliError::Usage("duplicate `--timeout-ms` flag".into()));
                }
                let raw = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage("`--timeout-ms` requires a positive integer".into())
                })?;
                let parsed = raw.parse::<u64>().map_err(|_| {
                    CliError::Usage(format!(
                        "`--timeout-ms` expects a positive integer, got `{raw}`"
                    ))
                })?;
                if parsed == 0 {
                    return Err(CliError::Usage(
                        "`--timeout-ms` must be greater than 0".into(),
                    ));
                }
                timeout_ms = Some(parsed);
                i += 2;
            }
            "--no-cache" => {
                if no_cache {
                    return Err(CliError::Usage("duplicate `--no-cache` flag".into()));
                }
                no_cache = true;
                i += 1;
            }
            "--no-dce" => {
                if no_dce {
                    return Err(CliError::Usage("duplicate `--no-dce` flag".into()));
                }
                no_dce = true;
                i += 1;
            }
            arg if is_qi_file_arg(arg) => {
                if file.is_some() {
                    return Err(CliError::Usage(
                        "`qi run` accepts at most one .qi file path".into(),
                    ));
                }
                file = Some(Path::new(arg));
                i += 1;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown argument `{other}` for `qi run`; see qi --help"
                )));
            }
        }
    }

    if profile && trace {
        return Err(CliError::Usage(
            "`--profile` and `--trace` cannot be combined; choose one".into(),
        ));
    }
    if profile {
        if metrics {
            return Err(CliError::Usage(
                "`--profile` cannot be combined with `--metrics`; use `--profile --json`".into(),
            ));
        }
        return commands::run_profile(file, as_json, max_instructions);
    }
    if trace {
        if metrics {
            return Err(CliError::Usage(
                "`--trace` cannot be combined with `--metrics`; use `--trace --json`".into(),
            ));
        }
        return commands::run_trace(file, as_json, max_instructions);
    }
    if as_json {
        return Err(CliError::Usage(
            "`--json` on `qi run` requires `--profile` or `--trace`".into(),
        ));
    }
    let options = RunOptions {
        mode: if bounded {
            RunMode::Bounded
        } else {
            RunMode::Interactive
        },
        max_instructions,
        timeout_ms,
        no_cache,
        no_dce,
    };
    if metrics {
        if !bounded {
            return Err(CliError::Usage(
                "`qi run --metrics` requires `--bounded`".into(),
            ));
        }
        return match file {
            Some(path) => commands::run_metrics_file(path, options),
            None => commands::run_metrics(options),
        };
    }
    match file {
        Some(path) => run_single_file(path, options),
        None => run_current_project(options),
    }
}

/// `qi run [--bounded]`: frontend -> shared bytecode -> selected VM mode.
fn run_current_project(options: RunOptions) -> Result<String, CliError> {
    run_loaded_project(load_current_project()?, options)
}

fn run_single_file(path: &Path, options: RunOptions) -> Result<String, CliError> {
    let display_name = path.to_string_lossy().replace('\\', "/");
    run_single_file_resolved(path, &display_name, options)
}

pub(crate) fn run_single_file_resolved(
    path: &Path,
    display_name: &str,
    options: RunOptions,
) -> Result<String, CliError> {
    let dce = cache::effective_dce(options.no_dce, DcePolicy::PruneQiStd);
    if cache::cache_enabled(options.no_cache) {
        if let Some(hot) = cache::hot_run_lookup(path, display_name, dce) {
            return execute_hot_artifact(&hot, options);
        }
    }
    let (loaded, text) = load_single_file_with_display(path, display_name)?;
    run_loaded_project_inner(loaded, options, Some((path, display_name, &text)))
}

fn execute_hot_artifact(
    hot: &cache::HotProgramArtifact,
    options: RunOptions,
) -> Result<String, CliError> {
    match hot {
        cache::HotProgramArtifact::Prepared {
            verified,
            map,
            jit_key,
        } => {
            let limits = checked_limits_for(options);
            execute_prepared_with_limits(verified, map, &limits, *jit_key)
        }
        cache::HotProgramArtifact::Simple {
            bytecode,
            map,
            uses_input_line,
        } => {
            let execution = if options.mode == RunMode::Interactive
                && *uses_input_line
                && options.max_instructions.is_none()
                && options.timeout_ms.is_none()
            {
                run(bytecode).map_err(|error| CliError::Runtime {
                    rendered: format!("runtime error from the shared lyi VM ({error:?})"),
                })?
            } else {
                let vm = Vm::default();
                let limits = execution_limits_for(options);
                vm.run_with_limits(bytecode, &limits)
                    .map_err(|error| CliError::Runtime {
                        rendered: render_runtime_error(map, &error),
                    })?
            };
            Ok(execution.stdout)
        }
    }
}

/// Parses a CWD-free standalone `qi run <file.qi> [flags]` invocation for
/// lock-free concurrent execution inside `qi daemon`.
pub(crate) fn parse_standalone_run_for_daemon(args: &[String]) -> Option<(String, RunOptions)> {
    if args.first().map(String::as_str) != Some("run") {
        return None;
    }
    let rest = &args[1..];
    let mut file: Option<String> = None;
    let mut bounded = false;
    let mut max_instructions: Option<u64> = None;
    let mut timeout_ms: Option<u64> = None;
    let mut no_cache = false;
    let mut no_dce = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--bounded" if !bounded => {
                bounded = true;
                i += 1;
            }
            "--no-cache" if !no_cache => {
                no_cache = true;
                i += 1;
            }
            "--no-dce" if !no_dce => {
                no_dce = true;
                i += 1;
            }
            "--max-instructions" if max_instructions.is_none() => {
                let parsed = rest.get(i + 1)?.parse::<u64>().ok()?;
                if parsed == 0 {
                    return None;
                }
                max_instructions = Some(parsed);
                i += 2;
            }
            "--timeout-ms" if timeout_ms.is_none() => {
                let parsed = rest.get(i + 1)?.parse::<u64>().ok()?;
                if parsed == 0 {
                    return None;
                }
                timeout_ms = Some(parsed);
                i += 2;
            }
            arg if is_qi_file_arg(arg) && file.is_none() => {
                file = Some(arg.to_owned());
                i += 1;
            }
            _ => return None,
        }
    }
    let file = file?;
    Some((
        file,
        RunOptions {
            mode: if bounded {
                RunMode::Bounded
            } else {
                RunMode::Interactive
            },
            max_instructions,
            timeout_ms,
            no_cache,
            no_dce,
        },
    ))
}

fn run_loaded_project(loaded: LoadedProject, options: RunOptions) -> Result<String, CliError> {
    run_loaded_project_inner(loaded, options, None)
}

fn run_inline_eval(snippet: &str) -> Result<String, CliError> {
    let wrapped = wrap_eval_snippet(snippet);
    let loaded = load_standalone_source("<eval>", wrapped);
    let out = run_loaded_project(
        loaded,
        RunOptions {
            mode: RunMode::Bounded,
            max_instructions: None,
            timeout_ms: None,
            no_cache: true,
            no_dce: false,
        },
    )?;
    Ok(out.trim_end_matches(&['\r', '\n'][..]).to_owned())
}

fn run_loaded_project_inner(
    loaded: LoadedProject,
    options: RunOptions,
    hot_slot: Option<(&Path, &str, &str)>,
) -> Result<String, CliError> {
    let dce = cache::effective_dce(options.no_dce, DcePolicy::PruneQiStd);
    let files: Vec<QiSourceFile> = loaded.sources.iter().map(|s| s.file.clone()).collect();
    let may_use_read_line = files.iter().any(|f| f.text.contains("read_line"));
    let cache_enabled = cache::cache_enabled(options.no_cache);
    let cache_key = if cache_enabled && cache::should_cache_sources(&files) && !may_use_read_line {
        Some(cache::compute_key("run_entry", dce, &files))
    } else {
        None
    };

    if let Some(ref key) = cache_key {
        if let Some(verified) = cache::load_verified_arc(key) {
            let jit_key = parse_jit_cache_key(key);
            let map_arc = std::sync::Arc::new(loaded.map);
            if let Some((path, display_name, user_text)) = hot_slot {
                cache::hot_run_insert(
                    path,
                    display_name,
                    dce,
                    user_text,
                    cache::HotProgramArtifact::Prepared {
                        verified: std::sync::Arc::clone(&verified),
                        map: std::sync::Arc::clone(&map_arc),
                        jit_key,
                    },
                );
            }
            let limits = checked_limits_for(options);
            return execute_prepared_with_limits(&verified, &map_arc, &limits, jit_key);
        }
    }

    let mut analyzed = analyze_loaded_project_with_dce(loaded, dce)?;
    if dce != DcePolicy::None {
        analyzed.program = qi_frontend::prune_to_entry(analyzed.program);
    }
    if analyzed.program.schema().is_some() {
        return run_aggregate_project_cached(
            analyzed,
            options,
            cache_key.as_deref(),
            dce,
            cache_enabled,
            hot_slot,
        );
    }
    let bytecode =
        lower_typed_program(&analyzed.program).map_err(|error| CliError::Diagnostics {
            rendered: format!(
                "error (LYI0009): shared bytecode lowering rejected the typed program: {error}"
            ),
        })?;
    if bytecode.functions.iter().any(|function| {
        function.instructions.iter().any(|instruction| {
            instruction.requires_v16()
                || instruction.requires_v15()
                || instruction.requires_v14()
                || instruction.requires_v13()
        })
    }) {
        return run_aggregate_project_cached(
            analyzed,
            options,
            cache_key.as_deref(),
            dce,
            cache_enabled,
            hot_slot,
        );
    }
    let uses_input_line = bytecode.functions.iter().any(|function| {
        function
            .instructions
            .iter()
            .any(|instruction| matches!(instruction, lyi_bytecode::Instruction::InputLine { .. }))
    });
    let hot = cache::HotProgramArtifact::Simple {
        bytecode: std::sync::Arc::new(bytecode),
        map: std::sync::Arc::new(analyzed.map),
        uses_input_line,
    };
    if cache_enabled && !uses_input_line {
        if let Some((path, display_name, user_text)) = hot_slot {
            cache::hot_run_insert(path, display_name, dce, user_text, hot.clone());
        }
    }
    execute_hot_artifact(&hot, options)
}

/// Schema programs and v13+ bytecode programs always use the finite typed
/// preparation and checked VM path with mode-appropriate limits.
fn run_aggregate_project_cached(
    analyzed: AnalyzedProject,
    options: RunOptions,
    cache_key: Option<&str>,
    dce: DcePolicy,
    cache_enabled: bool,
    hot_slot: Option<(&Path, &str, &str)>,
) -> Result<String, CliError> {
    let bytecode = lower_typed_program_for_preparation(
        &analyzed.program,
        &TypedLoweringOptions {
            max_functions: 4096,
            max_instructions: 100_000,
            max_type_slots: 100_000,
            max_text_bytes: 1_048_576,
            max_pending_nodes: 100_000,
            max_workspace_bytes: 268_435_456,
            max_work: 100_000_000,
        },
    )
    .map_err(|error| {
        let span = match &error {
            BytecodeLoweringError::Typed { span, .. } => *span,
            _ => None,
        };
        shared_diagnostic(&analyzed.map, "LYI0009", error.to_string(), span)
    })?;
    let verified = std::sync::Arc::new(
        prepare_program(
            bytecode,
            &PreparationLimits {
                max_functions: 4096,
                max_instructions: 100_000,
                max_type_slots: 100_000,
                max_stack_depth: 4096,
                max_pending_nodes: 100_000,
                max_input_text_bytes: 1_048_576,
                max_saved_state_slots: 4_000_000,
                max_workspace_bytes: 268_435_456,
                max_work: 100_000_000,
            },
        )
        .map_err(|error| {
            shared_diagnostic(&analyzed.map, "LYI0009", error.to_string(), error.span)
        })?,
    );
    if let Some(key) = cache_key {
        cache::store_verified(key, &verified, &analyzed.map);
        cache::store_verified_in_memory(key, std::sync::Arc::clone(&verified));
    }
    let jit_key = cache_key.and_then(parse_jit_cache_key);
    let map_arc = std::sync::Arc::new(analyzed.map);
    if cache_enabled {
        if let Some((path, display_name, user_text)) = hot_slot {
            cache::hot_run_insert(
                path,
                display_name,
                dce,
                user_text,
                cache::HotProgramArtifact::Prepared {
                    verified: std::sync::Arc::clone(&verified),
                    map: std::sync::Arc::clone(&map_arc),
                    jit_key,
                },
            );
        }
    }
    let limits = checked_limits_for(options);
    execute_prepared_with_limits(&verified, &map_arc, &limits, jit_key)
}

fn execution_limits_for(options: RunOptions) -> ExecutionLimits {
    let (default_instr, default_ms, default_bytes) = match options.mode {
        RunMode::Bounded => (BOUNDED_MAX_INSTRUCTIONS, BOUNDED_TIMEOUT_MS, 65_536usize),
        RunMode::Interactive => (
            INTERACTIVE_MAX_INSTRUCTIONS,
            INTERACTIVE_TIMEOUT_MS,
            1_048_576usize,
        ),
    };
    let max_instructions = options.max_instructions.unwrap_or(default_instr);
    let timeout_ms = options.timeout_ms.unwrap_or(default_ms);
    ExecutionLimits {
        max_instructions,
        deadline: Some(Instant::now() + Duration::from_millis(timeout_ms)),
        cancellation: CancellationToken::default(),
        max_stdout_bytes: default_bytes,
        max_string_bytes: default_bytes,
    }
}

fn checked_limits() -> CheckedExecutionLimits {
    checked_limits_for(RunOptions {
        mode: RunMode::Bounded,
        max_instructions: None,
        timeout_ms: None,
        no_cache: false,
        no_dce: false,
    })
}

pub(crate) fn checked_limits_for(options: RunOptions) -> CheckedExecutionLimits {
    let execution = execution_limits_for(options);
    let max_instr = execution.max_instructions;
    let scaled_work = max_instr.saturating_mul(100).max(100_000_000);
    let scaled_val_work = max_instr.saturating_mul(20).max(10_000_000);
    let scaled_nodes = max_instr.saturating_mul(2).max(1_000_000);
    CheckedExecutionLimits {
        execution,
        values: ValueLimits {
            max_string_bytes: match options.mode {
                RunMode::Bounded => 65_536,
                RunMode::Interactive => 1_048_576,
            },
            max_logical_nodes: 100_000,
            max_logical_slots: 100_000,
            max_logical_string_bytes: 1_048_576,
            max_depth: 64,
            max_stored_nodes: scaled_nodes,
            max_stored_slots: scaled_nodes,
            max_stored_string_bytes: 16_777_216,
            max_reference_copies: scaled_nodes,
            max_work: scaled_val_work,
        },
        max_call_depth: 1024,
        max_operand_slots: 4096,
        max_frame_slots: 65_536,
        max_workspace_bytes: 268_435_456,
        max_work: scaled_work,
    }
}

pub(crate) fn parse_jit_cache_key(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = (bytes[i * 2] as char).to_digit(16)? as u8;
        let lo = (bytes[i * 2 + 1] as char).to_digit(16)? as u8;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn execute_prepared_with_limits(
    verified: &lyi_bytecode::VerifiedProgram,
    map: &SourceMap,
    limits: &CheckedExecutionLimits,
    jit_cache_key: Option<[u8; 32]>,
) -> Result<String, CliError> {
    let execution = execute_checked_cached(verified, limits, jit_cache_key)
        .map_err(|error| checked_error(map, &error))?;
    Ok(execution.stdout)
}

fn execute_prepared(
    verified: &lyi_bytecode::VerifiedProgram,
    map: &SourceMap,
) -> Result<String, CliError> {
    let limits = checked_limits();
    execute_prepared_with_limits(verified, map, &limits, None)
}

fn execute_checked(
    verified: &lyi_bytecode::VerifiedProgram,
    limits: &CheckedExecutionLimits,
) -> Result<lyi_vm::CheckedExecution, lyi_vm::CheckedRuntimeError> {
    execute_checked_cached(verified, limits, None)
}

pub(crate) fn execute_checked_cached(
    verified: &lyi_bytecode::VerifiedProgram,
    limits: &CheckedExecutionLimits,
    jit_cache_key: Option<[u8; 32]>,
) -> Result<lyi_vm::CheckedExecution, lyi_vm::CheckedRuntimeError> {
    if verified
        .program()
        .schema()
        .is_some_and(|schema| schema.list_type_count() > 0)
    {
        // Development CLI policy, separate from any application/product profile.
        // Legacy Named-only execution retains the existing entry and fees.
        let policy = ListPolicy {
            max_list_elements: 100_000,
            max_array_request_bytes: 67_108_864,
            checkpoint_batch_elements: 256,
        };
        if let Some(jit_result) = qi_jit::try_run_checked_function_with_lists(
            verified,
            jit_cache_key,
            verified.program().entry,
            &[],
            limits,
            &policy,
        ) {
            return jit_result
                .map(|result| result.execution)
                .map_err(|failure| failure.error);
        }
        run_checked_with_lists(verified, limits, &policy)
            .map(|result| result.execution)
            .map_err(|failure| failure.error)
    } else {
        if let Some(jit_result) = qi_jit::try_run_checked_function(
            verified,
            jit_cache_key,
            verified.program().entry,
            &[],
            limits,
        ) {
            return jit_result;
        }
        run_checked(verified, limits)
    }
}

fn checked_error(map: &SourceMap, error: &lyi_vm::CheckedRuntimeError) -> CliError {
    let backtrace_suffix = render_backtrace(map, &error.backtrace);
    let code = match &error.kind {
        CheckedRuntimeErrorKind::Runtime(runtime) => {
            let mut rendered = render_runtime_error(map, runtime);
            if !backtrace_suffix.is_empty() {
                rendered.push_str(&backtrace_suffix);
            }
            return CliError::Runtime { rendered };
        }
        CheckedRuntimeErrorKind::InputDisabled => "LYI5024",
        CheckedRuntimeErrorKind::Cancelled
        | CheckedRuntimeErrorKind::Value {
            error: lyi_vm::ValueError::Cancelled,
        } => "LYI5022",
        CheckedRuntimeErrorKind::DeadlineExceeded
        | CheckedRuntimeErrorKind::Value {
            error: lyi_vm::ValueError::DeadlineExceeded,
        } => "LYI5023",
        CheckedRuntimeErrorKind::LimitExceeded {
            kind: CheckedExecutionLimitKind::Instructions,
        } => "LYI5021",
        CheckedRuntimeErrorKind::LimitExceeded {
            kind: CheckedExecutionLimitKind::CallDepth,
        } => "LYI5006",
        CheckedRuntimeErrorKind::LimitExceeded { .. } | CheckedRuntimeErrorKind::Value { .. } => {
            "LYI5025"
        }
        _ => "LYI5001",
    };
    let mut err = shared_diagnostic(map, code, error.to_string(), error.span);
    if !backtrace_suffix.is_empty() {
        if let CliError::Diagnostics { ref mut rendered } = err {
            rendered.push_str(&backtrace_suffix);
        }
    }
    err
}

fn render_backtrace(map: &SourceMap, frames: &[lyi_vm::RuntimeStackFrame]) -> String {
    if frames.len() <= 1 {
        return String::new();
    }
    let mut out = String::from("\nstack backtrace:\n");
    for (idx, frame) in frames.iter().enumerate() {
        let loc = frame
            .span
            .and_then(|span| {
                let source = map.source(span.source_id())?;
                let pos = map.span_start(span)?;
                Some(format!("{}:{}:{}", source.name(), pos.line, pos.column))
            })
            .unwrap_or_else(|| format!("pc={}", frame.pc));
        out.push_str(&format!("  {idx}: {} ({loc})\n", frame.name));
    }
    out
}

fn shared_diagnostic(
    map: &SourceMap,
    code: &'static str,
    message: String,
    span: Option<lyi_diagnostics::Span>,
) -> CliError {
    let mut diagnostic = Diagnostic::error(code, message);
    if let Some(span) = span {
        diagnostic = diagnostic.with_label(Label::primary(span));
    }
    CliError::Diagnostics {
        rendered: diagnostic.render(map),
    }
}

/// Bounded errors expose the shared code and source origin when available.
fn render_runtime_error(map: &SourceMap, error: &RuntimeError) -> String {
    let display = error.to_string();
    let prefix = format!("{}: ", error.code());
    let message = display.strip_prefix(prefix.as_str()).unwrap_or(&display);
    let mut diagnostic = Diagnostic::error(error.code(), message);
    if let Some(span) = error.span() {
        diagnostic = diagnostic.with_label(Label::primary(span));
    }
    diagnostic.render(map)
}
