#![forbid(unsafe_code)]

//! Stable bytecode data model and deterministic typed-IR lowering.
//!
//! Artifact opcodes are an append-only on-disk contract: v1 through v10 keep
//! their original byte layouts, and every language evolution appends new
//! opcode numbers after the historical ones.

mod lowering;
mod model;
mod verifier;

pub use lowering::{
    lower_application_for_preparation, lower_application_for_preparation_controlled,
    lower_typed_program, lower_typed_program_for_preparation, BytecodeLoweringError,
    TypedLoweringErrorKind, TypedLoweringLimitKind, TypedLoweringOptions,
};
pub use model::{
    check_legacy_program, BytecodeFunction, BytecodeProfile, BytecodeProgram,
    BytecodeValidationError, FunctionId, FunctionSignature, Instruction, LegacyProgramError,
    BYTECODE_VERSION,
};

// These are the same HIR identities, not a second schema or type layer.
pub use lyi_hir::schema::ListTypeId;
pub use lyi_hir::{
    schema, FiniteFloat, FloatError, RodataTable, RodataTableKind, RodataValidationError,
    SystemOperation, Type, MAX_RODATA_TABLE_BYTES,
};
pub use verifier::{
    prepare_application, prepare_application_controlled, prepare_program,
    prepare_program_controlled, PreparationError, PreparationErrorKind, PreparationLimitKind,
    PreparationLimits, PreparationUsage, ProgramIdentity, VerifiedProgram,
};
