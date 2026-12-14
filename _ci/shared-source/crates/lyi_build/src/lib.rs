#![forbid(unsafe_code)]

//! Deterministic, versioned bytecode artifact writing.
//!
//! Artifact opcodes are an append-only on-disk contract: previously written
//! `program.lybc` files stay byte-stable, and every language evolution appends
//! new opcode numbers after the historical ones.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use lyi_bytecode::{check_legacy_program, BytecodeProgram, Instruction};

mod codec;
mod legacy_codec;
pub use codec::*;
pub use legacy_codec::VerifiedLegacyArtifact;

/// Version of the deterministic artifact envelope, separate from the
/// in-memory bytecode version.
///
/// Version 9 appended the loop-support string/parse opcodes plus the single
/// host-input opcode and allowed in-function backward branches. Version 10
/// appends exact string equality (`string_equals`) and decimal integer
/// rendering (`int_to_string`). A future reader can distinguish every
/// envelope revision before decoding an instruction stream.
pub const ARTIFACT_FORMAT_VERSION: u16 = 10;

/// Exact file name written into every immutable build directory.
pub const BYTECODE_ARTIFACT_FILE: &str = "program.lybc";

/// Five-byte magic identifying a Lianyi bytecode artifact.
pub const ARTIFACT_MAGIC: &[u8] = b"LYIBC\0";

/// Artifact-writing failures surfaced to the CLI.
#[derive(Debug)]
pub enum BuildError {
    /// The program failed legacy-shape or structural validation before writing.
    BytecodeValidation { detail: String },
    /// The output directory or file could not be created.
    ArtifactWrite {
        path: std::path::PathBuf,
        source: io::Error,
    },
    /// The target artifact file already exists; artifacts never overwrite.
    ArtifactExists { path: std::path::PathBuf },
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BytecodeValidation { detail } => {
                write!(formatter, "bytecode validation failed: {detail}")
            }
            Self::ArtifactWrite { path, source } => {
                write!(
                    formatter,
                    "cannot write artifact {}: {source}",
                    path.display()
                )
            }
            Self::ArtifactExists { path } => {
                write!(
                    formatter,
                    "artifact {} already exists; builds never overwrite",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for BuildError {}

/// Writes one validated program as a deterministic artifact, refusing to
/// overwrite an existing file.
pub fn write_artifact(program: &BytecodeProgram, path: &Path) -> Result<(), BuildError> {
    if program
        .functions
        .iter()
        .any(|function| function.instructions.iter().any(Instruction::requires_v12))
    {
        return Err(BuildError::BytecodeValidation {
            detail: "Float instructions require the v12 artifact writer".into(),
        });
    }
    check_legacy_program(program).map_err(|error| BuildError::BytecodeValidation {
        detail: error.to_string(),
    })?;
    if path.exists() {
        return Err(BuildError::ArtifactExists {
            path: path.to_path_buf(),
        });
    }
    if let Err(error) = program.validate() {
        return Err(BuildError::BytecodeValidation {
            detail: error.to_string(),
        });
    }

    let result = (|| {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        write_envelope(&mut file, program)?;
        file.sync_all()
    })();
    result.map_err(|source| BuildError::ArtifactWrite {
        path: path.to_path_buf(),
        source,
    })
}

/// Encodes the complete envelope: magic, envelope version, entry index,
/// function table, and every instruction with its exact historical opcode.
fn write_envelope(writer: &mut File, program: &BytecodeProgram) -> io::Result<()> {
    writer.write_all(ARTIFACT_MAGIC)?;
    write_u16(writer, ARTIFACT_FORMAT_VERSION)?;
    write_u32(writer, program.entry.raw())?;
    write_len(writer, program.functions.len())?;
    for function in &program.functions {
        write_text(writer, &function.name)?;
        write_span(writer, function.span)?;
        write_len(writer, function.arity)?;
        write_len(writer, function.local_count)?;
        write_len(writer, function.instructions.len())?;
        for instruction in &function.instructions {
            write_instruction(writer, instruction)?;
        }
    }
    Ok(())
}

/// Exact opcode byte for every instruction, append-only across versions:
/// v1 opcodes 1-11, v2 call (9 with arity), v3 stdlib (12-13), v4 locals
/// (14-15), v5 branches (16-17), v6 string composition (18-19), v7 Int
/// (20-31), v8 OptionInt/ResultInt (32-43), v9 loop support + input (44-49),
/// v10 equality and rendering (50-51). No v1-v9 byte is renumbered.
fn write_instruction(writer: &mut impl Write, instruction: &Instruction) -> io::Result<()> {
    match instruction {
        Instruction::ConstString { value, span } => {
            writer.write_all(&[1])?;
            write_text(writer, value)?;
            write_span(writer, *span)
        }
        Instruction::ConstBool { value, span } => {
            writer.write_all(&[2, u8::from(*value)])?;
            write_span(writer, *span)
        }
        Instruction::Call { target, argc, span } => {
            // Opcode 3 remains reserved for the historical zero-argument call
            // layout; the arity-aware call appends as opcode 9 so previously
            // written bytes never change meaning.
            writer.write_all(&[9])?;
            write_u32(writer, target.raw())?;
            write_len(writer, *argc)?;
            write_span(writer, *span)
        }
        Instruction::LoadParam { index, span } => {
            writer.write_all(&[10])?;
            write_len(writer, *index)?;
            write_span(writer, *span)
        }
        Instruction::Print { span } => {
            writer.write_all(&[4])?;
            write_span(writer, *span)
        }
        Instruction::Println { span } => {
            writer.write_all(&[5])?;
            write_span(writer, *span)
        }
        Instruction::Pop { span } => {
            writer.write_all(&[6])?;
            write_span(writer, *span)
        }
        Instruction::Return { span } => {
            writer.write_all(&[7])?;
            write_span(writer, *span)
        }
        Instruction::Assert { span } => {
            writer.write_all(&[8])?;
            write_span(writer, *span)
        }
        Instruction::ReturnValue { span } => {
            writer.write_all(&[11])?;
            write_span(writer, *span)
        }
        Instruction::StringIsEmpty { span } => {
            writer.write_all(&[12])?;
            write_span(writer, *span)
        }
        Instruction::PathIsAbsolute { span } => {
            writer.write_all(&[13])?;
            write_span(writer, *span)
        }
        Instruction::StoreLocal { index, span } => {
            writer.write_all(&[14])?;
            write_len(writer, *index)?;
            write_span(writer, *span)
        }
        Instruction::LoadLocal { index, span } => {
            writer.write_all(&[15])?;
            write_len(writer, *index)?;
            write_span(writer, *span)
        }
        Instruction::JumpIfFalse { target, span } => {
            writer.write_all(&[16])?;
            write_len(writer, *target)?;
            write_span(writer, *span)
        }
        Instruction::Jump { target, span } => {
            writer.write_all(&[17])?;
            write_len(writer, *target)?;
            write_span(writer, *span)
        }
        Instruction::StringConcat { span } => {
            writer.write_all(&[18])?;
            write_span(writer, *span)
        }
        Instruction::StringContains { span } => {
            writer.write_all(&[19])?;
            write_span(writer, *span)
        }
        Instruction::ConstInt { value, span } => {
            writer.write_all(&[20])?;
            write_i64(writer, *value)?;
            write_span(writer, *span)
        }
        Instruction::IntNeg { span } => {
            writer.write_all(&[21])?;
            write_span(writer, *span)
        }
        Instruction::IntMultiply { span } => {
            writer.write_all(&[22])?;
            write_span(writer, *span)
        }
        Instruction::IntDivide { span } => {
            writer.write_all(&[23])?;
            write_span(writer, *span)
        }
        Instruction::IntAdd { span } => {
            writer.write_all(&[24])?;
            write_span(writer, *span)
        }
        Instruction::IntSubtract { span } => {
            writer.write_all(&[25])?;
            write_span(writer, *span)
        }
        Instruction::IntLess { span } => {
            writer.write_all(&[26])?;
            write_span(writer, *span)
        }
        Instruction::IntLessOrEqual { span } => {
            writer.write_all(&[27])?;
            write_span(writer, *span)
        }
        Instruction::IntGreater { span } => {
            writer.write_all(&[28])?;
            write_span(writer, *span)
        }
        Instruction::IntGreaterOrEqual { span } => {
            writer.write_all(&[29])?;
            write_span(writer, *span)
        }
        Instruction::IntEqual { span } => {
            writer.write_all(&[30])?;
            write_span(writer, *span)
        }
        Instruction::IntNotEqual { span } => {
            writer.write_all(&[31])?;
            write_span(writer, *span)
        }
        Instruction::OptionSomeInt { span } => {
            writer.write_all(&[32])?;
            write_span(writer, *span)
        }
        Instruction::OptionNoneInt { span } => {
            writer.write_all(&[33])?;
            write_span(writer, *span)
        }
        Instruction::OptionUnwrapOrInt { span } => {
            writer.write_all(&[34])?;
            write_span(writer, *span)
        }
        Instruction::OptionIsSomeInt { span } => {
            writer.write_all(&[35])?;
            write_span(writer, *span)
        }
        Instruction::ResultOkInt { span } => {
            writer.write_all(&[36])?;
            write_span(writer, *span)
        }
        Instruction::ResultErrInt { span } => {
            writer.write_all(&[37])?;
            write_span(writer, *span)
        }
        Instruction::ResultUnwrapOrInt { span } => {
            writer.write_all(&[38])?;
            write_span(writer, *span)
        }
        Instruction::ResultIsOkInt { span } => {
            writer.write_all(&[39])?;
            write_span(writer, *span)
        }
        Instruction::ResultErrorOrInt { span } => {
            writer.write_all(&[40])?;
            write_span(writer, *span)
        }
        Instruction::IntCheckedDivide { span } => {
            writer.write_all(&[41])?;
            write_span(writer, *span)
        }
        Instruction::TryOptionInt { span } => {
            writer.write_all(&[42])?;
            write_span(writer, *span)
        }
        Instruction::TryResultInt { span } => {
            writer.write_all(&[43])?;
            write_span(writer, *span)
        }
        Instruction::StringLength { span } => {
            writer.write_all(&[44])?;
            write_span(writer, *span)
        }
        Instruction::StringCharAt { span } => {
            writer.write_all(&[45])?;
            write_span(writer, *span)
        }
        Instruction::StringFromChar { span } => {
            writer.write_all(&[46])?;
            write_span(writer, *span)
        }
        Instruction::StringWithCharAt { span } => {
            writer.write_all(&[47])?;
            write_span(writer, *span)
        }
        Instruction::IntFromString { span } => {
            writer.write_all(&[48])?;
            write_span(writer, *span)
        }
        Instruction::InputLine { span } => {
            writer.write_all(&[49])?;
            write_span(writer, *span)
        }
        Instruction::StringEquals { span } => {
            writer.write_all(&[50])?;
            write_span(writer, *span)
        }
        Instruction::IntToString { span } => {
            writer.write_all(&[51])?;
            write_span(writer, *span)
        }
        Instruction::ListFindKey { .. }
        | Instruction::MakeClosure { .. }
        | Instruction::CallIndirect { .. }
        | Instruction::ListSet { .. }
        | Instruction::ListRemove { .. }
        | Instruction::IntBitAnd { .. }
        | Instruction::IntBitOr { .. }
        | Instruction::IntBitXor { .. }
        | Instruction::IntShiftLeft { .. }
        | Instruction::IntShiftRight { .. }
        | Instruction::CryptoSha256 { .. }
        | Instruction::CryptoHmacSha256 { .. }
        | Instruction::CryptoConstantTimeEq { .. }
        | Instruction::StringSliceChars { .. }
        | Instruction::StringIndexOf { .. }
        | Instruction::CodecBase64UrlEncode { .. }
        | Instruction::CodecBase64UrlDecode { .. }
        | Instruction::CodecHexToBase64Url { .. }
        | Instruction::StringToLowerAscii { .. }
        | Instruction::StringToUpperAscii { .. }
        | Instruction::StringTrimAscii { .. }
        | Instruction::PatternExecNative { .. }
        | Instruction::JsonQueryNative { .. }
        | Instruction::NetInspectNative { .. }
        | Instruction::ConstFloat { .. }
        | Instruction::FloatNeg { .. }
        | Instruction::FloatMultiply { .. }
        | Instruction::FloatDivide { .. }
        | Instruction::FloatAdd { .. }
        | Instruction::FloatSubtract { .. }
        | Instruction::FloatLess { .. }
        | Instruction::FloatLessOrEqual { .. }
        | Instruction::FloatGreater { .. }
        | Instruction::FloatGreaterOrEqual { .. }
        | Instruction::FloatEqual { .. }
        | Instruction::FloatNotEqual { .. }
        | Instruction::FloatFromString { .. }
        | Instruction::FloatToString { .. }
        | Instruction::IntToFloat { .. }
        | Instruction::FloatToInt { .. }
        | Instruction::ConstructStruct { .. }
        | Instruction::ConstructEnum { .. }
        | Instruction::ReadField { .. }
        | Instruction::TestVariant { .. }
        | Instruction::DecomposeVariant { .. }
        | Instruction::ListNew { .. }
        | Instruction::ListLength { .. }
        | Instruction::ListGet { .. }
        | Instruction::ListAppend { .. }
        | Instruction::LoadViewU8 { .. }
        | Instruction::LoadRodataU32 { .. }
        | Instruction::ViewLen { .. }
        | Instruction::ScanRodataAc { .. }
        | Instruction::SystemCall { .. } => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "aggregate instructions have no legacy wire encoding",
        )),
    }
}

fn write_span(writer: &mut impl Write, span: lyi_diagnostics::Span) -> io::Result<()> {
    write_u32(writer, span.source_id().raw())?;
    write_u32(writer, span.start())?;
    write_u32(writer, span.end())
}

fn write_text(writer: &mut impl Write, value: &str) -> io::Result<()> {
    write_len(writer, value.len())?;
    writer.write_all(value.as_bytes())
}

fn write_len(writer: &mut impl Write, length: usize) -> io::Result<()> {
    let length = u32::try_from(length).map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidInput, "artifact section is too large")
    })?;
    write_u32(writer, length)
}

fn write_u16(writer: &mut impl Write, value: u16) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

fn write_u32(writer: &mut impl Write, value: u32) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

fn write_i64(writer: &mut impl Write, value: i64) -> io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyi_bytecode::{BytecodeFunction, FunctionId};
    use lyi_diagnostics::{SourceId, Span};

    fn span() -> Span {
        Span::empty(SourceId::new(0), 0)
    }

    #[test]
    fn writes_a_v10_envelope_and_refuses_overwrite() {
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span(),
                vec![lyi_bytecode::Instruction::Return { span: span() }],
            )],
        );

        let directory = std::env::temp_dir().join(format!("lyi-build-test-{}", std::process::id()));
        let artifact = directory.join(BYTECODE_ARTIFACT_FILE);
        let _ = fs::remove_file(&artifact);

        write_artifact(&program, &artifact).expect("first write succeeds");
        let bytes = fs::read(&artifact).expect("artifact readable");
        assert_eq!(&bytes[..6], ARTIFACT_MAGIC);
        assert_eq!(&bytes[6..8], &10u16.to_le_bytes());
        assert!(bytes.len() > 8);

        let second = write_artifact(&program, &artifact);
        assert!(matches!(second, Err(BuildError::ArtifactExists { .. })));

        let _ = fs::remove_dir_all(&directory);
    }
}
