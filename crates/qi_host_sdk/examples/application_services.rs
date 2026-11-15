//! Runs the standalone Qi Application service example against an allowed URL.
use lyi_vm::application::{AppCapabilities, AppRunOptions};
use qi_host_sdk::{
    services::{
        application::{default_application_limits, new_control, HostServices},
        sqlite::Database,
    },
    OperationLimits, Program,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::args()
        .nth(1)
        .ok_or("expected an explicitly authorized HTTP URL")?;
    let parsed = url::Url::parse(&url)?;
    let program = Program::compile_application(
        "services.qi",
        include_str!("../../../libraries/qi_std/examples/services.qi"),
    )?;
    let mut services = HostServices::default();
    services
        .http
        .allow_origin(&parsed.origin().ascii_serialization())?;
    services.register_database("main", Database::memory(&OperationLimits::default())?);
    let limits = default_application_limits();
    let control = new_control();
    let capabilities = AppCapabilities::new(
        std::env::current_dir()?.to_string_lossy().into_owned(),
        Vec::new(),
        None,
    );
    let result = program.run_application(
        &[url],
        &mut services,
        AppRunOptions {
            limits: &limits,
            control: &control,
            capabilities: &capabilities,
        },
    )?;
    print!("{}", result.stdout);
    eprint!("{}", result.stderr);
    if result.exit_code != 0 {
        return Err(format!("Qi application exited with {}", result.exit_code).into());
    }
    Ok(())
}
