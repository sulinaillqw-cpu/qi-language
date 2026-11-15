use lyi_vm::application::{AppControl, PublicationState};
use qi_app_runner::{
    artifact::{load_application_artifact, LoadedApplication},
    compile_application, execute_phased, parse_controlled_command, FailureSources, RunnerError,
    RunnerPhase,
};
use std::io::{self, Write};

const APPLICATION: &str = include_str!("../../../apps/config-checker/src/main.qi");

fn main() {
    // Keep a successfully loaded artifact pinned even while reporting a final
    // runner error after run() returns.
    let mut loaded = None;
    let mut phase = RunnerPhase::Load;
    let mut control = None;
    let status = match run(&mut loaded, &mut phase, &mut control) {
        Ok(code) => code,
        Err(error) => {
            let publication = control
                .as_ref()
                .map_or(PublicationState::Pending, AppControl::state);
            let sources = loaded
                .as_ref()
                .map_or(FailureSources::Embedded(APPLICATION), |loaded| {
                    FailureSources::ArtifactDeclared(loaded.declared_metadata())
                });
            let diagnostic = error.diagnostic(phase, publication, sources);
            if writeln!(io::stderr().lock(), "qi runner: {diagnostic}").is_err() {
                70
            } else {
                error.exit_code_at(phase, publication)
            }
        }
    };
    drop(loaded);
    std::process::exit(status);
}
fn run(
    loaded: &mut Option<LoadedApplication>,
    phase: &mut RunnerPhase,
    active_control: &mut Option<AppControl>,
) -> Result<i32, RunnerError> {
    let parsed = parse_controlled_command(std::env::args_os().skip(1))?;
    let command = parsed.command;
    let (limits, control) = parsed.policy.start();
    let control = active_control.insert(control);
    // Keep the artifact binding alive through execution and terminal output.
    let compiled;
    let program = if let Some(path) = &command.artifact {
        loaded
            .insert(load_application_artifact(path, &control)?)
            .program()
    } else {
        *phase = RunnerPhase::Compile;
        compiled = compile_application(APPLICATION, &limits, &control)?;
        &compiled
    };
    *phase = RunnerPhase::Run;
    let outcome = execute_phased(program, command.config, &limits, &control, phase)?;
    // Output strings are emitted exactly as returned, only after publication.
    // An OS terminal failure leaves the publication fact intact.
    let terminal_checkpoint = || {
        control
            .checkpoint()
            .map_err(|failure| RunnerError::TerminalControl {
                publication: control.state(),
                failure,
            })
    };
    terminal_checkpoint()?;
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    for part in outcome.result.stdout.as_bytes().chunks(8192) {
        terminal_checkpoint()?;
        stdout
            .write_all(part)
            .map_err(|error| RunnerError::Terminal {
                publication: control.state(),
                code: error.raw_os_error(),
            })?;
    }
    stdout.flush().map_err(|error| RunnerError::Terminal {
        publication: control.state(),
        code: error.raw_os_error(),
    })?;
    for part in outcome.result.stderr.as_bytes().chunks(8192) {
        terminal_checkpoint()?;
        stderr
            .write_all(part)
            .map_err(|error| RunnerError::Terminal {
                publication: control.state(),
                code: error.raw_os_error(),
            })?;
    }
    stderr.flush().map_err(|error| RunnerError::Terminal {
        publication: control.state(),
        code: error.raw_os_error(),
    })?;
    i32::try_from(outcome.result.exit_code)
        .map_err(|_| RunnerError::Arguments("exit code outside OS range"))
}
