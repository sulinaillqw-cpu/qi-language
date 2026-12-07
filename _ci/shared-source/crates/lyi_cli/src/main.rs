#![forbid(unsafe_code)]

//! `lyi` command-line toolchain.
//!
//! Reconstruction scope note (2026-10-31): the original workspace carried a
//! full Jin-language frontend (new/fmt/check/run/test/build/pack). That
//! frontend was lost with the workspace and is scheduled for reconstruction
//! as phase R2. This phase restores the identity commands and the `lyi
//! explain` diagnostic-reference surface on top of the reconstructed shared
//! foundation (diagnostics, stdlib, typed IR, bytecode, VM, artifact writer).

use std::process::ExitCode;

use lyi_diagnostics::catalog::{diagnostic_references, lookup};

fn help_text() -> String {
    [
        "Jin Language toolchain\n",
        "\n",
        "USAGE:\n",
        "    lyi --help                  Print this help\n",
        "    lyi --version               Print the toolchain version\n",
        "    lyi explain <LYI####>       Print the reference for one error code\n",
        "\n",
        "RECONSTRUCTION SCOPE:\n",
        "    The Jin language frontend (new/fmt/check/run/test/build/pack) is\n",
        "    scheduled for reconstruction in a later phase. The shared foundation\n",
        "    (typed IR, bytecode v10, VM, artifact writer) is fully restored and\n",
        "    is consumed by the qi language workspace.\n",
    ]
    .concat()
}

fn explain(code: &str) -> Result<String, String> {
    let Some(reference) = lookup(code) else {
        return Err(format!(
            "error (LYI0004): `{code}` is not a canonical code in the diagnostic catalog\n\nRun `lyi explain LYI0004` to see this reference."
        ));
    };
    Ok(format!(
        "{} [{}] ({})\n\n{}\n\nNext step: {}",
        reference.title,
        reference.code,
        reference.category.as_str(),
        reference.explanation,
        reference.next_step
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [] => Err(format!("error (LYI0001): a command is required\n\n{}", help_text())),
        [flag] if flag == "--help" || flag == "-h" => Ok(help_text()),
        [flag] if flag == "--version" || flag == "-V" => {
            Ok("lyi 0.1.0-reconstruction (shared bytecode v10 artifact envelope)".into())
        }
        [command, code] if command == "explain" => explain(code),
        [command] if command == "explain" => Err(format!(
            "error (LYI0002): `lyi explain` needs exactly one LYI#### code\n\nTry `lyi explain LYI5007`."
        )),
        [command, ..] => Err(format!(
            "error (LYI0001): unknown command `{command}`\n\n{}",
            help_text()
        )),
    };
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}

/// Count kept as a compile-time sanity guard for the closed catalog.
const _CATALOG_LEN: usize = diagnostic_references().len();
