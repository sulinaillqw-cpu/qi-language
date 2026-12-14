//! Deterministic lowering from semantic typed IR into bytecode.
//!
//! The typed IR uses opaque semantic IDs, while bytecode uses compact function
//! table indices. This module builds one explicit mapping before it lowers any
//! instruction so a future linker can preserve the same boundary safely.

use std::fmt;

use lyi_diagnostics::Span;
use lyi_hir::{
    BinaryOperator, Builtin, CallTarget, FunctionId as HirFunctionId, LocalBindingKind, LocalId,
    StdlibFunction, Type, TypeBindingError, TypedBlock, TypedExpr, TypedExprKind, TypedFunction,
    TypedMatchArm, TypedMatchPattern, TypedProgram, TypedProgramValidationError, TypedStmt,
    TypedStmtKind, UnaryOperator,
};

use crate::{BytecodeFunction, BytecodeProgram, FunctionId, Instruction};

pub use controlled_lowering::{
    lower_application_for_preparation, lower_application_for_preparation_controlled,
    lower_typed_program_for_preparation, TypedLoweringErrorKind, TypedLoweringLimitKind,
    TypedLoweringOptions,
};

/// Lowers a semantically valid typed program into CPU-reference bytecode.
pub fn lower_typed_program(
    program: &TypedProgram,
) -> Result<BytecodeProgram, BytecodeLoweringError> {
    // The legacy bytecode model has no schema slot. Reject even an empty
    // attached schema before lowering can silently discard its identity.
    if program.schema().is_some() {
        return Err(BytecodeLoweringError::UnsupportedSchema);
    }

    // HIR remains publicly constructible for semantic producers and tests. Do
    // not begin opaque-ID remapping until cross-table ownership and every type
    // annotation are checked. Reuse HIR's complete iterative traversal so unused
    // declarations, unreachable statements and nested expressions are covered.
    program.validate().map_err(|error| match error {
        TypedProgramValidationError::TypeBinding {
            function,
            span,
            error: TypeBindingError::MissingSchema,
        } => BytecodeLoweringError::UnsupportedNamedType { function, span },
        error => BytecodeLoweringError::InvalidTypedProgram { error },
    })?;

    let function_ids = build_function_ids(&program.functions)?;
    let entry = bytecode_function_id(&function_ids, program.entry).ok_or(
        BytecodeLoweringError::MissingEntry {
            entry: program.entry,
        },
    )?;
    let mut functions = Vec::with_capacity(program.functions.len());

    for typed_function in &program.functions {
        functions.push(lower_function(
            typed_function,
            &program.functions,
            &function_ids,
        )?);
    }

    Ok(BytecodeProgram::new(entry, functions))
}

fn build_function_ids(
    functions: &[TypedFunction],
) -> Result<Vec<(HirFunctionId, FunctionId)>, BytecodeLoweringError> {
    let mut mapping = Vec::with_capacity(functions.len());

    for (index, function) in functions.iter().enumerate() {
        if mapping.iter().any(|(id, _)| *id == function.id) {
            return Err(BytecodeLoweringError::DuplicateFunctionId {
                function: function.id,
                span: function.span,
            });
        }
        let raw = u32::try_from(index).map_err(|_| BytecodeLoweringError::TooManyFunctions {
            count: functions.len(),
        })?;
        mapping.push((function.id, FunctionId::new(raw)));
    }

    Ok(mapping)
}

fn lower_function(
    function: &TypedFunction,
    all_functions: &[TypedFunction],
    function_ids: &[(HirFunctionId, FunctionId)],
) -> Result<BytecodeFunction, BytecodeLoweringError> {
    validate_local_declarations(function)?;
    let mut instructions = Vec::new();
    // This tracks statement-order initialization independently from the
    // declaration table. A hand-constructed Typed IR must not turn a forward
    // read or self-reference into a VM-only uninitialized-slot failure.
    let mut initialized_locals = Vec::with_capacity(function.locals.len());
    let mut loops = Vec::new();
    lower_statements(
        function,
        &function.body,
        all_functions,
        function_ids,
        &mut instructions,
        &mut initialized_locals,
        &mut loops,
    )?;
    if !statements_guarantee_return(&function.body) {
        if function.return_type != Type::Unit {
            return Err(BytecodeLoweringError::MissingReturnValue {
                function: function.id,
                span: function.span,
            });
        }
        instructions.push(Instruction::Return {
            span: function.span,
        });
    }

    Ok(BytecodeFunction::with_arity_and_locals(
        &function.name,
        function.span,
        function.parameters.len(),
        function.locals.len(),
        instructions,
    ))
}

/// One enclosing loop while its body lowers: where `Continue` re-runs the
/// condition, and which emitted `Break` jumps still need the exit target.
#[derive(Debug)]
struct LoopContext {
    continue_target: usize,
    break_patches: Vec<usize>,
}

/// Lowers one sequential body while retaining only bindings that are visible
/// to the current lexical scope. A conditional receives a clone and does not
/// merge branch-only bindings back into this vector.
#[allow(
    clippy::too_many_arguments,
    reason = "statement lowering keeps the explicit owner, mapping, buffer, scope, and loop-context dependencies visible"
)]
fn lower_statements(
    owner: &TypedFunction,
    statements: &[TypedStmt],
    all_functions: &[TypedFunction],
    function_ids: &[(HirFunctionId, FunctionId)],
    instructions: &mut Vec<Instruction>,
    initialized_locals: &mut Vec<LocalId>,
    loops: &mut Vec<LoopContext>,
) -> Result<(), BytecodeLoweringError> {
    for statement in statements {
        lower_statement(
            owner,
            statement,
            all_functions,
            function_ids,
            instructions,
            initialized_locals,
            loops,
        )?;
    }
    Ok(())
}

/// Returns true if any reachable statement breaks out of the immediately
/// enclosing loop (without descending into nested loops).
fn statements_contain_break(statements: &[TypedStmt]) -> bool {
    for statement in statements {
        match &statement.kind {
            TypedStmtKind::Break => return true,
            TypedStmtKind::Return(_) | TypedStmtKind::ReturnUnit | TypedStmtKind::Continue => {
                return false;
            }
            TypedStmtKind::Conditional {
                then_block,
                else_block,
                ..
            } => {
                if statements_contain_break(&then_block.statements)
                    || else_block
                        .as_ref()
                        .is_some_and(|b| statements_contain_break(&b.statements))
                {
                    return true;
                }
            }
            TypedStmtKind::Match { arms, .. } => {
                if arms
                    .iter()
                    .any(|arm| statements_contain_break(&arm.body.statements))
                {
                    return true;
                }
            }
            // Breaks inside nested loops target those inner loops, not the outer loop.
            TypedStmtKind::Loop { .. } => {}
            _ => {}
        }
    }
    false
}

/// Returns true when one sequential body cannot fall through. This is a small
/// structural proof; source sema supplies the user diagnostic, while lowering
/// protects publicly constructible HIR.
fn statements_guarantee_return(statements: &[TypedStmt]) -> bool {
    for statement in statements {
        match &statement.kind {
            TypedStmtKind::Return(_) | TypedStmtKind::ReturnUnit => return true,
            TypedStmtKind::Break | TypedStmtKind::Continue => return false,
            TypedStmtKind::Conditional {
                then_block,
                else_block: Some(else_block),
                ..
            } if statements_guarantee_return(&then_block.statements)
                && statements_guarantee_return(&else_block.statements) =>
            {
                return true;
            }
            // A loop whose condition is the constant `true` cannot fall through
            // iff its body has no `Break` targeting this loop AND either returns
            // or loops unconditionally.
            TypedStmtKind::Loop { condition, body }
                if matches!(condition.kind, TypedExprKind::Bool(true))
                    && !statements_contain_break(&body.statements)
                    && statements_guarantee_return(&body.statements) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Rejects impossible local metadata before it can become a bytecode frame size.
fn validate_local_declarations(function: &TypedFunction) -> Result<(), BytecodeLoweringError> {
    let mut seen = Vec::with_capacity(function.locals.len());
    for local in &function.locals {
        if seen.contains(&local.id) {
            return Err(BytecodeLoweringError::DuplicateLocal {
                function: function.id,
                local: local.id,
                span: local.span,
            });
        }
        if !matches!(
            &local.ty,
            Type::String | Type::Bool | Type::Int | Type::Float | Type::OptionInt | Type::ResultInt
        ) {
            return Err(BytecodeLoweringError::UnsupportedLocalType {
                function: function.id,
                local: local.id,
                found: local.ty.clone(),
                span: local.span,
            });
        }
        seen.push(local.id);
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "statement lowering keeps the explicit owner, mapping, buffer, scope, and loop-context dependencies visible"
)]
fn lower_statement(
    owner: &TypedFunction,
    statement: &TypedStmt,
    all_functions: &[TypedFunction],
    function_ids: &[(HirFunctionId, FunctionId)],
    instructions: &mut Vec<Instruction>,
    initialized_locals: &mut Vec<LocalId>,
    loops: &mut Vec<LoopContext>,
) -> Result<(), BytecodeLoweringError> {
    match &statement.kind {
        TypedStmtKind::Match { .. } => {
            return Err(BytecodeLoweringError::UnsupportedNamedType {
                function: owner.id,
                span: statement.span,
            });
        }
        TypedStmtKind::Expression(expression) => {
            let result_type = lower_expression(
                owner,
                expression,
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
            )?;
            if result_type != Type::Unit {
                instructions.push(Instruction::Pop {
                    span: statement.span,
                });
            }
        }
        TypedStmtKind::Return(expression) => {
            expect_expression_type(expression, owner.return_type.clone())?;
            let result_type = lower_expression(
                owner,
                expression,
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
            )?;
            instructions.push(if result_type == Type::Unit {
                Instruction::Return {
                    span: statement.span,
                }
            } else {
                Instruction::ReturnValue {
                    span: statement.span,
                }
            });
        }
        TypedStmtKind::ReturnUnit => {
            if owner.return_type != Type::Unit {
                return Err(BytecodeLoweringError::InconsistentExpressionType {
                    expected: owner.return_type.clone(),
                    found: Type::Unit,
                    span: statement.span,
                });
            }
            instructions.push(Instruction::Return {
                span: statement.span,
            });
        }
        TypedStmtKind::Let { local, initializer } => {
            let Some((index, declared)) = owner
                .locals
                .iter()
                .enumerate()
                .find(|(_, candidate)| candidate.id == *local)
            else {
                return Err(BytecodeLoweringError::MissingLocal {
                    function: owner.id,
                    local: *local,
                    span: statement.span,
                });
            };
            // Since the shared v9 evolution a `Let` may re-store an existing
            // slot: frontends that expose assignment lower it as another
            // `Let` over the same local. Overwriting a frame slot is
            // runtime-safe (slots start `None`, reads stay checked), so
            // immutability remains each frontend's semantic contract.
            let initializer_type = lower_expression(
                owner,
                initializer,
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
            )?;
            if initializer_type != declared.ty {
                return Err(BytecodeLoweringError::LocalInitializerType {
                    function: owner.id,
                    local: *local,
                    expected: declared.ty.clone(),
                    found: initializer_type,
                    span: initializer.span,
                });
            }
            instructions.push(Instruction::StoreLocal {
                index,
                span: statement.span,
            });
            if !initialized_locals.contains(local) {
                initialized_locals.push(*local);
            }
        }
        TypedStmtKind::Conditional {
            condition,
            then_block,
            else_block,
        } => {
            lower_conditional(
                owner,
                condition,
                then_block,
                else_block.as_ref(),
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
                loops,
            )?;
        }
        TypedStmtKind::Loop { condition, body } => {
            lower_loop(
                owner,
                condition,
                body,
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
                loops,
            )?;
        }
        // Shared v10 loop jumps. `Continue` targets the known condition index
        // (backward, legal since v9); `Break` targets the not-yet-emitted
        // loop exit, so it is backpatched when the loop finishes.
        TypedStmtKind::Break => {
            let Some(context) = loops.last_mut() else {
                return Err(BytecodeLoweringError::BreakOutsideLoop {
                    span: statement.span,
                });
            };
            context.break_patches.push(instructions.len());
            instructions.push(Instruction::Jump {
                target: usize::MAX,
                span: statement.span,
            });
        }
        TypedStmtKind::Continue => {
            let Some(context) = loops.last() else {
                return Err(BytecodeLoweringError::ContinueOutsideLoop {
                    span: statement.span,
                });
            };
            instructions.push(Instruction::Jump {
                target: context.continue_target,
                span: statement.span,
            });
        }
    }
    Ok(())
}

/// Lowers one structured Boolean conditional with backpatched, in-function
/// instruction targets. Both blocks inherit outer bindings, but their newly
/// initialized local IDs intentionally disappear when the block ends.
#[allow(
    clippy::too_many_arguments,
    reason = "conditional lowering keeps the existing explicit owner, program mapping, instruction buffer, and lexical-scope dependencies visible"
)]
fn lower_conditional(
    owner: &TypedFunction,
    condition: &TypedExpr,
    then_block: &TypedBlock,
    else_block: Option<&TypedBlock>,
    all_functions: &[TypedFunction],
    function_ids: &[(HirFunctionId, FunctionId)],
    instructions: &mut Vec<Instruction>,
    initialized_locals: &[LocalId],
    loops: &mut Vec<LoopContext>,
) -> Result<(), BytecodeLoweringError> {
    expect_expression_type(condition, Type::Bool)?;
    let condition_type = lower_expression(
        owner,
        condition,
        all_functions,
        function_ids,
        instructions,
        initialized_locals,
    )?;
    if condition_type != Type::Bool {
        return Err(BytecodeLoweringError::InconsistentExpressionType {
            expected: Type::Bool,
            found: condition_type,
            span: condition.span,
        });
    }

    let false_jump = instructions.len();
    instructions.push(Instruction::JumpIfFalse {
        target: usize::MAX,
        span: condition.span,
    });

    let mut then_locals = initialized_locals.to_vec();
    lower_statements(
        owner,
        &then_block.statements,
        all_functions,
        function_ids,
        instructions,
        &mut then_locals,
        loops,
    )?;

    let then_guarantees_return = statements_guarantee_return(&then_block.statements);
    match else_block {
        Some(else_block) if then_guarantees_return => {
            // A returning then path cannot fall into else, so emitting a Jump
            // would create an unreachable target at the end of a non-Unit
            // function. False conditions enter else directly instead.
            let else_start = instructions.len();
            patch_branch_target(instructions, false_jump, else_start);
            let mut else_locals = initialized_locals.to_vec();
            lower_statements(
                owner,
                &else_block.statements,
                all_functions,
                function_ids,
                instructions,
                &mut else_locals,
                loops,
            )?;
        }
        Some(else_block) => {
            let after_then_jump = instructions.len();
            instructions.push(Instruction::Jump {
                target: usize::MAX,
                span: condition.span,
            });
            let else_start = instructions.len();
            patch_branch_target(instructions, false_jump, else_start);

            let mut else_locals = initialized_locals.to_vec();
            lower_statements(
                owner,
                &else_block.statements,
                all_functions,
                function_ids,
                instructions,
                &mut else_locals,
                loops,
            )?;
            let after_else = instructions.len();
            patch_branch_target(instructions, after_then_jump, after_else);
        }
        None => {
            let after_then = instructions.len();
            patch_branch_target(instructions, false_jump, after_then);
        }
    }
    Ok(())
}

/// Lowers one condition-controlled loop with a backpatched backward jump. The
/// condition sits at `loop_start` so the closing `Jump` re-runs it; the body
/// receives a scope clone so its bindings never leak past the block.
#[allow(
    clippy::too_many_arguments,
    reason = "loop lowering mirrors conditional lowering's explicit dependency shape"
)]
fn lower_loop(
    owner: &TypedFunction,
    condition: &TypedExpr,
    body: &TypedBlock,
    all_functions: &[TypedFunction],
    function_ids: &[(HirFunctionId, FunctionId)],
    instructions: &mut Vec<Instruction>,
    initialized_locals: &[LocalId],
    loops: &mut Vec<LoopContext>,
) -> Result<(), BytecodeLoweringError> {
    expect_expression_type(condition, Type::Bool)?;
    let loop_start = instructions.len();
    let condition_type = lower_expression(
        owner,
        condition,
        all_functions,
        function_ids,
        instructions,
        initialized_locals,
    )?;
    if condition_type != Type::Bool {
        return Err(BytecodeLoweringError::InconsistentExpressionType {
            expected: Type::Bool,
            found: condition_type,
            span: condition.span,
        });
    }

    let false_jump = if matches!(condition.kind, TypedExprKind::Bool(true))
        && !statements_contain_break(&body.statements)
        && statements_guarantee_return(&body.statements)
    {
        // Constant-true loop with guaranteed return and no break never exits
        // past the loop; omitting the unreachable `JumpIfFalse` prevents an
        // out-of-bounds target when the loop terminates the function.
        instructions.pop();
        None
    } else {
        let idx = instructions.len();
        instructions.push(Instruction::JumpIfFalse {
            target: usize::MAX,
            span: condition.span,
        });
        Some(idx)
    };

    let mut body_locals = initialized_locals.to_vec();
    loops.push(LoopContext {
        continue_target: loop_start,
        break_patches: Vec::new(),
    });
    lower_statements(
        owner,
        &body.statements,
        all_functions,
        function_ids,
        instructions,
        &mut body_locals,
        loops,
    )?;

    // Backward re-evaluation jump: this is the only instruction shape that
    // requires the shared v9 backward-branch allowance.
    instructions.push(Instruction::Jump {
        target: loop_start,
        span: body.span,
    });
    let after_loop = instructions.len();
    // Every Break recorded inside the body now learns the real exit target.
    let context = loops
        .pop()
        .expect("the loop context pushed above is still on the stack");
    if let Some(fj) = false_jump {
        patch_branch_target(instructions, fj, after_loop);
    }
    for break_jump in context.break_patches {
        patch_branch_target(instructions, break_jump, after_loop);
    }
    Ok(())
}

/// Rewrites one placeholder branch target once its real index is known.
fn patch_branch_target(instructions: &mut [Instruction], index: usize, target: usize) {
    match &mut instructions[index] {
        Instruction::JumpIfFalse {
            target: placeholder,
            ..
        }
        | Instruction::Jump {
            target: placeholder,
            ..
        } if *placeholder == usize::MAX => *placeholder = target,
        _ => unreachable!("only compiler-emitted branch instructions are backpatched"),
    }
}

/// Lowers one typed expression, leaving its value (when any) on the stack.
fn lower_expression(
    owner: &TypedFunction,
    expression: &TypedExpr,
    all_functions: &[TypedFunction],
    function_ids: &[(HirFunctionId, FunctionId)],
    instructions: &mut Vec<Instruction>,
    initialized_locals: &[LocalId],
) -> Result<Type, BytecodeLoweringError> {
    match &expression.kind {
        TypedExprKind::ListFindKey { .. }
        | TypedExprKind::Closure { .. }
        | TypedExprKind::CallIndirect { .. }
        | TypedExprKind::ListSet { .. }
        | TypedExprKind::ListRemove { .. }
        | TypedExprKind::ListNew { .. }
        | TypedExprKind::ListLength { .. }
        | TypedExprKind::ListGet { .. }
        | TypedExprKind::ListAppend { .. }
        | TypedExprKind::SystemCall { .. }
        | TypedExprKind::StructConstruct { .. }
        | TypedExprKind::FieldRead { .. }
        | TypedExprKind::EnumConstruct { .. }
        | TypedExprKind::ViewLen { .. }
        | TypedExprKind::LoadViewU8 { .. }
        | TypedExprKind::LoadRodataU32 { .. }
        | TypedExprKind::ScanRodataAc { .. } => Err(BytecodeLoweringError::UnsupportedNamedType {
            function: owner.id,
            span: expression.span,
        }),
        TypedExprKind::String(value) => {
            instructions.push(Instruction::ConstString {
                value: value.clone(),
                span: expression.span,
            });
            Ok(Type::String)
        }
        TypedExprKind::Bool(value) => {
            instructions.push(Instruction::ConstBool {
                value: *value,
                span: expression.span,
            });
            Ok(Type::Bool)
        }
        TypedExprKind::Float(value) => {
            instructions.push(Instruction::ConstFloat {
                value: *value,
                span: expression.span,
            });
            Ok(Type::Float)
        }
        TypedExprKind::Int(value) => {
            instructions.push(Instruction::ConstInt {
                value: *value,
                span: expression.span,
            });
            Ok(Type::Int)
        }
        TypedExprKind::Parameter(id) => {
            let Some(index) = owner
                .parameters
                .iter()
                .enumerate()
                .find(|(_, parameter)| parameter.id == *id)
                .map(|(index, _)| index)
            else {
                return Err(BytecodeLoweringError::UnknownParameter {
                    function: owner.id,
                    parameter: *id,
                    span: expression.span,
                });
            };
            instructions.push(Instruction::LoadParam {
                index,
                span: expression.span,
            });
            Ok(expression.ty.clone())
        }
        TypedExprKind::Local(id) => {
            let Some(index) = owner
                .locals
                .iter()
                .enumerate()
                .find(|(_, local)| local.id == *id)
                .map(|(index, _)| index)
            else {
                return Err(BytecodeLoweringError::MissingLocal {
                    function: owner.id,
                    local: *id,
                    span: expression.span,
                });
            };
            instructions.push(Instruction::LoadLocal {
                index,
                span: expression.span,
            });
            Ok(expression.ty.clone())
        }
        TypedExprKind::Call { target, arguments } => match target {
            CallTarget::Function(hir_id) => {
                let bytecode_id = bytecode_function_id(function_ids, *hir_id).ok_or(
                    BytecodeLoweringError::UnknownCallTarget {
                        caller: owner.id,
                        target: *hir_id,
                        span: expression.span,
                    },
                )?;
                let target_function = all_functions
                    .iter()
                    .find(|function| function.id == *hir_id)
                    .ok_or(BytecodeLoweringError::UnknownCallTarget {
                        caller: owner.id,
                        target: *hir_id,
                        span: expression.span,
                    })?;
                if arguments.len() != target_function.parameters.len() {
                    return Err(BytecodeLoweringError::CallArity {
                        caller: owner.id,
                        target: *hir_id,
                        expected: target_function.parameters.len(),
                        found: arguments.len(),
                        span: expression.span,
                    });
                }
                for (index, argument) in arguments.iter().enumerate() {
                    let argument_type = lower_expression(
                        owner,
                        argument,
                        all_functions,
                        function_ids,
                        instructions,
                        initialized_locals,
                    )?;
                    let declared = &target_function.parameters[index].ty;
                    if &argument_type != declared {
                        return Err(BytecodeLoweringError::ParameterTypeMismatch {
                            caller: owner.id,
                            target: *hir_id,
                            parameter: index,
                            expected: declared.clone(),
                            found: argument_type,
                            span: argument.span,
                        });
                    }
                }
                instructions.push(Instruction::Call {
                    target: bytecode_id,
                    argc: arguments.len(),
                    span: expression.span,
                });
                Ok(target_function.return_type.clone())
            }
            CallTarget::Builtin(builtin) => {
                expect_expression_type(expression, Type::Unit)?;
                if arguments.len() != builtin.arity() {
                    return Err(BytecodeLoweringError::BuiltinArity {
                        builtin: *builtin,
                        expected: builtin.arity(),
                        found: arguments.len(),
                        span: expression.span,
                    });
                }
                let argument_type = lower_expression(
                    owner,
                    &arguments[0],
                    all_functions,
                    function_ids,
                    instructions,
                    initialized_locals,
                )?;
                if !builtin.accepts_argument_type(&argument_type) {
                    return Err(BytecodeLoweringError::BuiltinValueType {
                        builtin: *builtin,
                        found: argument_type,
                        span: arguments[0].span,
                    });
                }
                instructions.push(match builtin {
                    Builtin::Print => Instruction::Print {
                        span: expression.span,
                    },
                    Builtin::Println => Instruction::Println {
                        span: expression.span,
                    },
                    // Keep the call-site span: the VM reports it if the
                    // asserted condition is false or malformed bytecode
                    // supplies a non-boolean value.
                    Builtin::Assert => Instruction::Assert {
                        span: expression.span,
                    },
                });
                Ok(Type::Unit)
            }
            CallTarget::Stdlib(stdlib) => {
                expect_expression_type(expression, stdlib.return_type())?;
                if arguments.len() != stdlib.arity() {
                    return Err(BytecodeLoweringError::StdlibArity {
                        function: *stdlib,
                        expected: stdlib.arity(),
                        found: arguments.len(),
                        span: expression.span,
                    });
                }
                // Lower all prelude arguments in source order before emitting
                // the explicit operation. This keeps multi-argument String
                // calls stack-correct and makes each malformed argument point
                // at its own source span instead of the whole call.
                for (index, argument) in arguments.iter().enumerate() {
                    let argument_type = lower_expression(
                        owner,
                        argument,
                        all_functions,
                        function_ids,
                        instructions,
                        initialized_locals,
                    )?;
                    if !stdlib.accepts_argument_at(index, &argument_type) {
                        return Err(BytecodeLoweringError::StdlibValueType {
                            function: *stdlib,
                            found: argument_type,
                            span: argument.span,
                        });
                    }
                }
                instructions.push(match stdlib {
                    // Keep each prelude operation as an explicit bytecode
                    // path. The VM then delegates the pure behavior to
                    // `lyi_stdlib`, never to a host path API.
                    StdlibFunction::FloatFromString => Instruction::FloatFromString {
                        span: expression.span,
                    },
                    StdlibFunction::FloatToString => Instruction::FloatToString {
                        span: expression.span,
                    },
                    StdlibFunction::IntToFloat => Instruction::IntToFloat {
                        span: expression.span,
                    },
                    StdlibFunction::FloatToInt => Instruction::FloatToInt {
                        span: expression.span,
                    },
                    StdlibFunction::StringIsEmpty => Instruction::StringIsEmpty {
                        span: expression.span,
                    },
                    StdlibFunction::PathIsAbsolute => Instruction::PathIsAbsolute {
                        span: expression.span,
                    },
                    StdlibFunction::StringConcat => Instruction::StringConcat {
                        span: expression.span,
                    },
                    StdlibFunction::StringContains => Instruction::StringContains {
                        span: expression.span,
                    },
                    StdlibFunction::OptionSomeInt => Instruction::OptionSomeInt {
                        span: expression.span,
                    },
                    StdlibFunction::OptionNoneInt => Instruction::OptionNoneInt {
                        span: expression.span,
                    },
                    StdlibFunction::OptionUnwrapOrInt => Instruction::OptionUnwrapOrInt {
                        span: expression.span,
                    },
                    StdlibFunction::OptionIsSomeInt => Instruction::OptionIsSomeInt {
                        span: expression.span,
                    },
                    StdlibFunction::ResultOkInt => Instruction::ResultOkInt {
                        span: expression.span,
                    },
                    // The call source range becomes the error construction
                    // origin stored by the VM inside ResultInt::Err.
                    StdlibFunction::ResultErrInt => Instruction::ResultErrInt {
                        span: expression.span,
                    },
                    StdlibFunction::ResultUnwrapOrInt => Instruction::ResultUnwrapOrInt {
                        span: expression.span,
                    },
                    StdlibFunction::ResultIsOkInt => Instruction::ResultIsOkInt {
                        span: expression.span,
                    },
                    StdlibFunction::ResultErrorOrInt => Instruction::ResultErrorOrInt {
                        span: expression.span,
                    },
                    StdlibFunction::IntCheckedDivide => Instruction::IntCheckedDivide {
                        span: expression.span,
                    },
                    // Shared v9 additions: loop-support string/parse family
                    // and the single host-input instruction.
                    StdlibFunction::StringLength => Instruction::StringLength {
                        span: expression.span,
                    },
                    StdlibFunction::StringCharAt => Instruction::StringCharAt {
                        span: expression.span,
                    },
                    StdlibFunction::StringFromChar => Instruction::StringFromChar {
                        span: expression.span,
                    },
                    StdlibFunction::StringWithCharAt => Instruction::StringWithCharAt {
                        span: expression.span,
                    },
                    StdlibFunction::IntFromString => Instruction::IntFromString {
                        span: expression.span,
                    },
                    // Shared v10 additions.
                    StdlibFunction::StringEquals => Instruction::StringEquals {
                        span: expression.span,
                    },
                    StdlibFunction::IntToString => Instruction::IntToString {
                        span: expression.span,
                    },
                    StdlibFunction::InputLine => Instruction::InputLine {
                        span: expression.span,
                    },
                    // Shared v14 additions: checked zero-unsafe crypto primitives.
                    StdlibFunction::CryptoSha256 => Instruction::CryptoSha256 {
                        span: expression.span,
                    },
                    StdlibFunction::CryptoHmacSha256 => Instruction::CryptoHmacSha256 {
                        span: expression.span,
                    },
                    StdlibFunction::CryptoConstantTimeEq => Instruction::CryptoConstantTimeEq {
                        span: expression.span,
                    },
                    // Shared v15 additions: checked fast text & Base64URL primitives.
                    StdlibFunction::StringSliceChars => Instruction::StringSliceChars {
                        span: expression.span,
                    },
                    StdlibFunction::StringIndexOf => Instruction::StringIndexOf {
                        span: expression.span,
                    },
                    StdlibFunction::CodecBase64UrlEncode => Instruction::CodecBase64UrlEncode {
                        span: expression.span,
                    },
                    StdlibFunction::CodecBase64UrlDecode => Instruction::CodecBase64UrlDecode {
                        span: expression.span,
                    },
                    StdlibFunction::CodecHexToBase64Url => Instruction::CodecHexToBase64Url {
                        span: expression.span,
                    },
                    // Shared v16 additions: fast ASCII case/trim, Thompson NFA regex, strict JSON query, URL/SSRF.
                    StdlibFunction::StringToLowerAscii => Instruction::StringToLowerAscii {
                        span: expression.span,
                    },
                    StdlibFunction::StringToUpperAscii => Instruction::StringToUpperAscii {
                        span: expression.span,
                    },
                    StdlibFunction::StringTrimAscii => Instruction::StringTrimAscii {
                        span: expression.span,
                    },
                    StdlibFunction::PatternExecNative => Instruction::PatternExecNative {
                        span: expression.span,
                    },
                    StdlibFunction::JsonQueryNative => Instruction::JsonQueryNative {
                        span: expression.span,
                    },
                    StdlibFunction::NetInspectNative => Instruction::NetInspectNative {
                        span: expression.span,
                    },
                });
                Ok(stdlib.return_type())
            }
        },
        TypedExprKind::Unary { operator, operand } => {
            let operand_type = lower_expression(
                owner,
                operand,
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
            )?;
            if operand_type != operator.operand_type() {
                return Err(BytecodeLoweringError::InconsistentExpressionType {
                    expected: operator.operand_type(),
                    found: operand_type,
                    span: operand.span,
                });
            }
            match operator {
                UnaryOperator::FloatNegate => instructions.push(Instruction::FloatNeg {
                    span: expression.span,
                }),
                UnaryOperator::Negate => instructions.push(Instruction::IntNeg {
                    span: expression.span,
                }),
            }
            Ok(operator.result_type())
        }
        TypedExprKind::Binary {
            operator,
            left,
            right,
        } => {
            let left_type = lower_expression(
                owner,
                left,
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
            )?;
            let right_type = lower_expression(
                owner,
                right,
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
            )?;
            if left_type != operator.operand_type() || right_type != operator.operand_type() {
                return Err(BytecodeLoweringError::InconsistentExpressionType {
                    expected: operator.operand_type(),
                    found: if left_type != operator.operand_type() {
                        left_type
                    } else {
                        right_type
                    },
                    span: expression.span,
                });
            }
            let instruction = match operator {
                BinaryOperator::FloatMultiply => Instruction::FloatMultiply {
                    span: expression.span,
                },
                BinaryOperator::Multiply => Instruction::IntMultiply {
                    span: expression.span,
                },
                BinaryOperator::FloatDivide => Instruction::FloatDivide {
                    span: expression.span,
                },
                BinaryOperator::Divide => Instruction::IntDivide {
                    span: expression.span,
                },
                BinaryOperator::FloatAdd => Instruction::FloatAdd {
                    span: expression.span,
                },
                BinaryOperator::Add => Instruction::IntAdd {
                    span: expression.span,
                },
                BinaryOperator::FloatSubtract => Instruction::FloatSubtract {
                    span: expression.span,
                },
                BinaryOperator::Subtract => Instruction::IntSubtract {
                    span: expression.span,
                },
                BinaryOperator::BitAnd => Instruction::IntBitAnd {
                    span: expression.span,
                },
                BinaryOperator::BitOr => Instruction::IntBitOr {
                    span: expression.span,
                },
                BinaryOperator::BitXor => Instruction::IntBitXor {
                    span: expression.span,
                },
                BinaryOperator::ShiftLeft => Instruction::IntShiftLeft {
                    span: expression.span,
                },
                BinaryOperator::ShiftRight => Instruction::IntShiftRight {
                    span: expression.span,
                },
                BinaryOperator::FloatLessThan => Instruction::FloatLess {
                    span: expression.span,
                },
                BinaryOperator::LessThan => Instruction::IntLess {
                    span: expression.span,
                },
                BinaryOperator::FloatLessOrEqual => Instruction::FloatLessOrEqual {
                    span: expression.span,
                },
                BinaryOperator::LessOrEqual => Instruction::IntLessOrEqual {
                    span: expression.span,
                },
                BinaryOperator::FloatGreaterThan => Instruction::FloatGreater {
                    span: expression.span,
                },
                BinaryOperator::GreaterThan => Instruction::IntGreater {
                    span: expression.span,
                },
                BinaryOperator::FloatGreaterOrEqual => Instruction::FloatGreaterOrEqual {
                    span: expression.span,
                },
                BinaryOperator::GreaterOrEqual => Instruction::IntGreaterOrEqual {
                    span: expression.span,
                },
                BinaryOperator::FloatEqual => Instruction::FloatEqual {
                    span: expression.span,
                },
                BinaryOperator::Equal => Instruction::IntEqual {
                    span: expression.span,
                },
                BinaryOperator::FloatNotEqual => Instruction::FloatNotEqual {
                    span: expression.span,
                },
                BinaryOperator::NotEqual => Instruction::IntNotEqual {
                    span: expression.span,
                },
            };
            instructions.push(instruction);
            Ok(operator.result_type())
        }
        TypedExprKind::Try { container } => {
            let container_type = lower_expression(
                owner,
                container,
                all_functions,
                function_ids,
                instructions,
                initialized_locals,
            )?;
            let instruction = match container_type {
                Type::OptionInt => Instruction::TryOptionInt {
                    span: expression.span,
                },
                Type::ResultInt => Instruction::TryResultInt {
                    span: expression.span,
                },
                found => {
                    return Err(BytecodeLoweringError::TryContainerType {
                        found,
                        span: expression.span,
                    });
                }
            };
            if owner.return_type != container_type {
                return Err(BytecodeLoweringError::TryReturnType {
                    function: owner.id,
                    expected: container_type,
                    found: owner.return_type.clone(),
                    span: expression.span,
                });
            }
            instructions.push(instruction);
            Ok(Type::Int)
        }
    }
}

fn expect_expression_type(
    expression: &TypedExpr,
    expected: Type,
) -> Result<(), BytecodeLoweringError> {
    if expression.ty == expected {
        Ok(())
    } else {
        Err(BytecodeLoweringError::InconsistentExpressionType {
            expected,
            found: expression.ty.clone(),
            span: expression.span,
        })
    }
}

fn bytecode_function_id(
    function_ids: &[(HirFunctionId, FunctionId)],
    typed_id: HirFunctionId,
) -> Option<FunctionId> {
    function_ids
        .iter()
        .find_map(|(candidate, bytecode)| (*candidate == typed_id).then_some(*bytecode))
}

/// Typed-IR states rejected before they can become malformed bytecode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BytecodeLoweringError {
    /// A bounded preparation lowering error. No constants or owned types are
    /// copied into this diagnostic.
    Typed {
        kind: TypedLoweringErrorKind,
        function: Option<HirFunctionId>,
        span: Option<Span>,
    },
    /// The legacy bytecode model cannot preserve an attached schema.
    UnsupportedSchema,
    /// A schema-free program still carries a nominal type annotation.
    UnsupportedNamedType {
        function: HirFunctionId,
        span: Span,
    },
    InvalidTypedProgram {
        error: TypedProgramValidationError,
    },
    TooManyFunctions {
        count: usize,
    },
    DuplicateFunctionId {
        function: HirFunctionId,
        span: Span,
    },
    MissingEntry {
        entry: HirFunctionId,
    },
    MissingLocal {
        function: HirFunctionId,
        local: LocalId,
        span: Span,
    },
    DuplicateLocal {
        function: HirFunctionId,
        local: LocalId,
        span: Span,
    },
    UnsupportedLocalType {
        function: HirFunctionId,
        local: LocalId,
        found: Type,
        span: Span,
    },
    LocalInitializerType {
        function: HirFunctionId,
        local: LocalId,
        expected: Type,
        found: Type,
        span: Span,
    },
    UnknownParameter {
        function: HirFunctionId,
        parameter: lyi_hir::ParameterId,
        span: Span,
    },
    UnknownCallTarget {
        caller: HirFunctionId,
        target: HirFunctionId,
        span: Span,
    },
    CallArity {
        caller: HirFunctionId,
        target: HirFunctionId,
        expected: usize,
        found: usize,
        span: Span,
    },
    ParameterTypeMismatch {
        caller: HirFunctionId,
        target: HirFunctionId,
        parameter: usize,
        expected: Type,
        found: Type,
        span: Span,
    },
    BuiltinArity {
        builtin: Builtin,
        expected: usize,
        found: usize,
        span: Span,
    },
    BuiltinValueType {
        builtin: Builtin,
        found: Type,
        span: Span,
    },
    StdlibArity {
        function: StdlibFunction,
        expected: usize,
        found: usize,
        span: Span,
    },
    StdlibValueType {
        function: StdlibFunction,
        found: Type,
        span: Span,
    },
    /// A hand-built Typed IR `try` expression did not name a fixed container.
    TryContainerType {
        found: Type,
        span: Span,
    },
    /// A hand-built Typed IR `try` expression did not return the same container
    /// type from its enclosing function.
    TryReturnType {
        function: HirFunctionId,
        expected: Type,
        found: Type,
        span: Span,
    },
    /// A hand-built Typed IR `break` appeared with no enclosing loop.
    BreakOutsideLoop {
        span: Span,
    },
    /// A hand-built Typed IR `continue` appeared with no enclosing loop.
    ContinueOutsideLoop {
        span: Span,
    },
    InconsistentExpressionType {
        expected: Type,
        found: Type,
        span: Span,
    },
    MissingReturnValue {
        function: HirFunctionId,
        span: Span,
    },
}

impl fmt::Display for BytecodeLoweringError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Typed { kind, function, .. } => {
                write!(formatter, "typed preparation lowering {kind:?}")?;
                if let Some(function) = function {
                    write!(formatter, " in function {function}")?;
                }
                Ok(())
            }
            Self::UnsupportedSchema => {
                formatter.write_str("legacy bytecode lowering does not support an attached schema")
            }
            Self::UnsupportedNamedType { function, .. } => write!(
                formatter,
                "legacy bytecode lowering does not support a named type in function {function}"
            ),
            Self::InvalidTypedProgram { error } => {
                write!(formatter, "invalid typed program: {error}")
            }
            Self::TooManyFunctions { count } => write!(
                formatter,
                "typed program has {count} functions, exceeding the bytecode function ID range"
            ),
            Self::DuplicateFunctionId { function, .. } => {
                write!(formatter, "typed program duplicates function identity {function}")
            }
            Self::MissingEntry { entry } => {
                write!(formatter, "typed entry function {entry} is missing from the program")
            }
            Self::MissingLocal { function, local, .. } => {
                write!(formatter, "function {function} references missing local {local}")
            }
            Self::DuplicateLocal { function, local, .. } => {
                write!(formatter, "function {function} declares local {local} twice")
            }
            Self::UnsupportedLocalType {
                function,
                found,
                ..
            } => write!(
                formatter,
                "function {function} declares a local of unsupported type {found}"
            ),
            Self::LocalInitializerType {
                function,
                local,
                expected,
                found,
                ..
            } => write!(
                formatter,
                "function {function} initializes local {local} with {found}, expected {expected}"
            ),
            Self::UnknownParameter {
                function,
                parameter,
                ..
            } => write!(
                formatter,
                "function {function} references missing parameter {parameter}"
            ),
            Self::UnknownCallTarget {
                caller,
                target,
                ..
            } => write!(
                formatter,
                "function {caller} calls missing function {target}"
            ),
            Self::CallArity {
                caller,
                target,
                expected,
                found,
                ..
            } => write!(
                formatter,
                "function {caller} calls {target} with {found} argument(s), expected {expected}"
            ),
            Self::ParameterTypeMismatch {
                caller,
                target,
                parameter,
                expected,
                found,
                ..
            } => write!(
                formatter,
                "function {caller} passes {found} for parameter {parameter} of {target}, expected {expected}"
            ),
            Self::BuiltinArity {
                builtin,
                expected,
                found,
                ..
            } => write!(
                formatter,
                "builtin {} expects {expected} argument(s), found {found}",
                builtin.name()
            ),
            Self::BuiltinValueType { builtin, found, .. } => write!(
                formatter,
                "builtin {} requires {} input, found {found}",
                builtin.name(),
                builtin.expected_argument_types()
            ),
            Self::StdlibArity {
                function,
                expected,
                found,
                ..
            } => write!(
                formatter,
                "standard-library function {} expects {expected} argument(s), found {found}",
                function.name()
            ),
            Self::StdlibValueType {
                function,
                found,
                ..
            } => write!(
                formatter,
                "standard-library function {} received unsupported operand type {found}",
                function.name()
            ),
            Self::TryContainerType { found, .. } => write!(
                formatter,
                "try expects OptionInt or ResultInt, found {found}"
            ),
            Self::TryReturnType {
                function,
                expected,
                found,
                ..
            } => write!(
                formatter,
                "function {function} uses try for {expected} but returns {found}"
            ),
            Self::BreakOutsideLoop { .. } => write!(
                formatter,
                "break appears outside of any enclosing loop"
            ),
            Self::ContinueOutsideLoop { .. } => write!(
                formatter,
                "continue appears outside of any enclosing loop"
            ),
            Self::InconsistentExpressionType {
                expected,
                found,
                ..
            } => write!(
                formatter,
                "expression produces {found}, expected {expected}"
            ),
            Self::MissingReturnValue { function, .. } => write!(
                formatter,
                "function {function} must return a value on every path"
            ),
        }
    }
}

impl std::error::Error for BytecodeLoweringError {}

/// This pipeline deliberately does not call the legacy recursive lowerer or
/// `TypedProgram::validate`: its structural prepass is not work-metered. Each
/// loop, lookup, owned copy and buffer growth below belongs to this call.
mod controlled_lowering {
    use super::*;
    use std::mem::size_of;

    use crate::FunctionSignature;
    use lyi_hir::schema::{
        ListTypeId, RawDecl, RawDeclKind, RawListElement, RawType, SchemaTypeId,
    };
    use lyi_hir::{ModuleId, ParameterId};

    /// Explicit bounds for one lowering call; there is no default policy.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TypedLoweringOptions {
        pub max_functions: usize,
        /// Counts emitted instructions before CFG pruning, including fallbacks.
        pub max_instructions: usize,
        /// Parameters, locals and one return slot for every function.
        pub max_type_slots: usize,
        /// Copied function names and emitted constants, before CFG pruning.
        pub max_text_bytes: usize,
        pub max_pending_nodes: usize,
        /// Cumulative requested buffer capacity bytes, never refunded.
        pub max_workspace_bytes: u64,
        pub max_work: u64,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum TypedLoweringLimitKind {
        Functions,
        Instructions,
        TypeSlots,
        TextBytes,
        PendingNodes,
        WorkspaceBytes,
        Work,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum TypedLoweringErrorKind {
        InvalidStructure { error: TypedProgramValidationError },
        TypeBinding { error: TypeBindingError },
        InvalidModuleExport,
        DuplicateParameter,
        DuplicateLocal,
        UnitValueSlot,
        InvalidEntryArity,
        UnknownParameter,
        UnknownLocal,
        UnknownCallTarget,
        InvalidCallArity,
        OperandTypeMismatch,
        AnnotationMismatch,
        InvalidReturn,
        InvalidTryContainer,
        InvalidTryReturn,
        InvalidAggregate,
        InvalidMatch,
        InvalidPatternBinding,
        PatternOutsideArm,
        ReadOnlyPattern,
        InvalidList,
        InvalidRodataTable,
        SystemOperationNotAllowed,
        InvalidSystemPrelude,
        ControlAborted,
        BreakOutsideLoop,
        ContinueOutsideLoop,
        Fallthrough,
        LimitExceeded { kind: TypedLoweringLimitKind },
        ArithmeticOverflow,
    }

    struct Meter<'a> {
        options: &'a TypedLoweringOptions,
        work: u64,
        workspace_bytes: u64,
        instructions: usize,
        type_slots: usize,
        text_bytes: usize,
        function: Option<HirFunctionId>,
        span: Option<Span>,
        application: bool,
        observe: Option<&'a dyn Fn() -> bool>,
    }

    impl<'a> Meter<'a> {
        fn new(options: &'a TypedLoweringOptions) -> Self {
            Self {
                options,
                work: 0,
                workspace_bytes: 0,
                instructions: 0,
                type_slots: 0,
                text_bytes: 0,
                function: None,
                span: None,
                application: false,
                observe: None,
            }
        }

        fn error(&self, kind: TypedLoweringErrorKind) -> BytecodeLoweringError {
            BytecodeLoweringError::Typed {
                kind,
                function: self.function,
                span: self.span,
            }
        }

        fn limit(&self, kind: TypedLoweringLimitKind) -> BytecodeLoweringError {
            self.error(TypedLoweringErrorKind::LimitExceeded { kind })
        }

        fn overflow(&self) -> BytecodeLoweringError {
            self.error(TypedLoweringErrorKind::ArithmeticOverflow)
        }

        fn charge(&mut self, amount: u64) -> Result<(), BytecodeLoweringError> {
            if self.observe.is_some_and(|observe| !observe()) {
                return Err(self.error(TypedLoweringErrorKind::ControlAborted));
            }
            let next = self
                .work
                .checked_add(amount)
                .ok_or_else(|| self.overflow())?;
            if next > self.options.max_work {
                return Err(self.limit(TypedLoweringLimitKind::Work));
            }
            self.work = next;
            Ok(())
        }

        fn charge_len(&mut self, amount: usize) -> Result<(), BytecodeLoweringError> {
            let amount = u64::try_from(amount).map_err(|_| self.overflow())?;
            self.charge(amount)
        }

        fn locate(&mut self, function: Option<HirFunctionId>, span: Option<Span>) {
            self.function = function;
            self.span = span;
        }

        fn workspace<T>(&mut self, count: usize) -> Result<(), BytecodeLoweringError> {
            let bytes = count
                .checked_mul(size_of::<T>())
                .ok_or_else(|| self.overflow())?;
            if bytes > isize::MAX as usize {
                return Err(self.overflow());
            }
            let bytes = u64::try_from(bytes).map_err(|_| self.overflow())?;
            let next = self
                .workspace_bytes
                .checked_add(bytes)
                .ok_or_else(|| self.overflow())?;
            if next > self.options.max_workspace_bytes {
                return Err(self.limit(TypedLoweringLimitKind::WorkspaceBytes));
            }
            self.workspace_bytes = next;
            Ok(())
        }

        fn reserve<T>(
            &mut self,
            values: &mut Vec<T>,
            additional: usize,
        ) -> Result<(), BytecodeLoweringError> {
            let next = values
                .len()
                .checked_add(additional)
                .ok_or_else(|| self.overflow())?;
            if next > values.capacity() {
                // Deterministic 2x geometric growth (matching verifier::Budget::grow)
                // avoids O(N^2) reallocation churn and quadratic workspace inflation
                // on large multi-module programs while keeping exact boundary accounting.
                let doubled = values.capacity().saturating_mul(2);
                let target_cap = if values.capacity() == 0 {
                    next.max(1)
                } else {
                    doubled.max(next)
                };
                // Charge the complete requested capacity and movement of existing
                // elements before requesting any allocation.
                self.workspace::<T>(target_cap)?;
                self.charge_len(values.len())?;
                self.charge(1)?;
                let grow = target_cap
                    .checked_sub(values.len())
                    .ok_or_else(|| self.overflow())?;
                values.reserve_exact(grow);
            }
            Ok(())
        }

        fn push<T>(&mut self, values: &mut Vec<T>, value: T) -> Result<(), BytecodeLoweringError> {
            self.charge(1)?;
            self.reserve(values, 1)?;
            values.push(value);
            Ok(())
        }

        fn pending<T>(
            &mut self,
            values: &mut Vec<T>,
            value: T,
        ) -> Result<(), BytecodeLoweringError> {
            let next = values.len().checked_add(1).ok_or_else(|| self.overflow())?;
            if next > self.options.max_pending_nodes {
                return Err(self.limit(TypedLoweringLimitKind::PendingNodes));
            }
            self.push(values, value)
        }

        fn pop<T>(&mut self, values: &mut Vec<T>) -> Result<Option<T>, BytecodeLoweringError> {
            self.charge(1)?;
            Ok(values.pop())
        }

        fn same(&mut self, left: &Type, right: &Type) -> Result<bool, BytecodeLoweringError> {
            self.charge(1)?;
            Ok(left == right)
        }

        fn require_type(
            &mut self,
            actual: &Type,
            expected: &Type,
            kind: TypedLoweringErrorKind,
        ) -> Result<(), BytecodeLoweringError> {
            if self.same(actual, expected)? {
                Ok(())
            } else {
                Err(self.error(kind))
            }
        }

        fn binding(
            &mut self,
            program: &TypedProgram,
            ty: &Type,
        ) -> Result<(), BytecodeLoweringError> {
            self.charge(1)?;
            program
                .type_name(ty)
                .map(|_| ())
                .map_err(|error| self.error(TypedLoweringErrorKind::TypeBinding { error }))
        }

        fn clone_type(&mut self, ty: &Type) -> Result<Type, BytecodeLoweringError> {
            self.charge(1)?;
            Ok(ty.clone())
        }

        fn string(&mut self, value: &str) -> Result<String, BytecodeLoweringError> {
            let next = self
                .text_bytes
                .checked_add(value.len())
                .ok_or_else(|| self.overflow())?;
            if next > self.options.max_text_bytes {
                return Err(self.limit(TypedLoweringLimitKind::TextBytes));
            }
            self.workspace::<u8>(value.len())?;
            self.charge_len(value.len())?;
            self.charge(1)?;
            self.text_bytes = next;
            let mut copied = String::with_capacity(value.len());
            copied.push_str(value);
            Ok(copied)
        }

        fn emit(
            &mut self,
            instructions: &mut Vec<Instruction>,
            instruction: Instruction,
        ) -> Result<(), BytecodeLoweringError> {
            let next = self
                .instructions
                .checked_add(1)
                .ok_or_else(|| self.overflow())?;
            if next > self.options.max_instructions {
                return Err(self.limit(TypedLoweringLimitKind::Instructions));
            }
            self.push(instructions, instruction)?;
            self.instructions = next;
            Ok(())
        }

        fn signature_slots(
            &mut self,
            function: &TypedFunction,
        ) -> Result<(), BytecodeLoweringError> {
            let slots = function
                .parameters
                .len()
                .checked_add(function.locals.len())
                .and_then(|n| n.checked_add(1))
                .ok_or_else(|| self.overflow())?;
            let next = self
                .type_slots
                .checked_add(slots)
                .ok_or_else(|| self.overflow())?;
            if next > self.options.max_type_slots {
                return Err(self.limit(TypedLoweringLimitKind::TypeSlots));
            }
            self.type_slots = next;
            Ok(())
        }

        fn temporary(
            &mut self,
            locals: &mut Vec<Type>,
            ty: &Type,
        ) -> Result<usize, BytecodeLoweringError> {
            let next = self
                .type_slots
                .checked_add(1)
                .ok_or_else(|| self.overflow())?;
            if next > self.options.max_type_slots {
                return Err(self.limit(TypedLoweringLimitKind::TypeSlots));
            }
            let copied = self.clone_type(ty)?;
            let index = locals.len();
            self.push(locals, copied)?;
            self.type_slots = next;
            Ok(index)
        }

        fn clone_id(&mut self, ty: &SchemaTypeId) -> Result<SchemaTypeId, BytecodeLoweringError> {
            self.charge(1)?;
            Ok(ty.clone())
        }
    }

    fn declaration<'a>(
        program: &'a TypedProgram,
        ty: &SchemaTypeId,
        meter: &mut Meter<'_>,
    ) -> Result<&'a RawDecl, BytecodeLoweringError> {
        meter.charge(1)?;
        let schema = program.schema().ok_or_else(|| {
            meter.error(TypedLoweringErrorKind::TypeBinding {
                error: TypeBindingError::MissingSchema,
            })
        })?;
        schema.declaration(ty).map_err(|_| {
            meter.error(TypedLoweringErrorKind::TypeBinding {
                error: TypeBindingError::ForeignSchema,
            })
        })
    }

    fn list_element(
        program: &TypedProgram,
        id: &ListTypeId,
        meter: &mut Meter<'_>,
    ) -> Result<RawListElement, BytecodeLoweringError> {
        meter.charge(1)?;
        program
            .schema()
            .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidList))?
            .list_element(id)
            .map_err(|_| meter.error(TypedLoweringErrorKind::InvalidList))
    }

    fn element_type(
        program: &TypedProgram,
        id: &ListTypeId,
        meter: &mut Meter<'_>,
    ) -> Result<Type, BytecodeLoweringError> {
        Ok(match list_element(program, id, meter)? {
            RawListElement::String => Type::String,
            RawListElement::Bool => Type::Bool,
            RawListElement::Int => Type::Int,
            RawListElement::Float => Type::Float,
            RawListElement::OptionInt => Type::OptionInt,
            RawListElement::ResultInt => Type::ResultInt,
            RawListElement::Function(raw) => {
                let schema = program
                    .schema()
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidList))?;
                meter.charge_len(schema.declaration_count())?;
                Type::Function(
                    schema
                        .type_id(raw)
                        .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidList))?,
                )
            }
            RawListElement::Named(raw) => {
                let schema = program
                    .schema()
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidList))?;
                meter.charge_len(schema.declaration_count())?;
                Type::Named(
                    schema
                        .type_id(raw)
                        .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidList))?,
                )
            }
        })
    }

    fn application_types(
        program: &TypedProgram,
        meter: &mut Meter<'_>,
        service_required: bool,
    ) -> Result<crate::model::SystemTypes, BytecodeLoweringError> {
        let invalid = meter.error(TypedLoweringErrorKind::InvalidSystemPrelude);
        let schema = program.schema().ok_or_else(|| invalid.clone())?;
        meter.workspace::<SchemaTypeId>(if service_required { 12 } else { 6 })?;
        crate::model::system_types(schema, |n| meter.charge_len(n), invalid, service_required)
    }

    fn require_raw(
        program: &TypedProgram,
        actual: &Type,
        expected: RawType,
        kind: TypedLoweringErrorKind,
        meter: &mut Meter<'_>,
    ) -> Result<(), BytecodeLoweringError> {
        meter.charge(1)?;
        let matches = match (actual, expected) {
            (Type::String, RawType::String)
            | (Type::Bool, RawType::Bool)
            | (Type::Int, RawType::Int)
            | (Type::Float, RawType::Float)
            | (Type::OptionInt, RawType::OptionInt)
            | (Type::ResultInt, RawType::ResultInt) => true,
            (Type::Function(id), RawType::Function(raw)) => {
                declaration(program, id, meter)?.id == raw
            }
            (Type::Named(id), RawType::Named(raw)) => declaration(program, id, meter)?.id == raw,
            (Type::List(id), RawType::List(element)) => {
                list_element(program, id, meter)? == element
            }
            _ => false,
        };
        if matches {
            Ok(())
        } else {
            Err(meter.error(kind))
        }
    }

    fn require_named(
        actual: &Type,
        expected: &SchemaTypeId,
        meter: &mut Meter<'_>,
    ) -> Result<(), BytecodeLoweringError> {
        meter.charge(1)?;
        if matches!(actual, Type::Named(id) if id == expected) {
            Ok(())
        } else {
            Err(meter.error(TypedLoweringErrorKind::AnnotationMismatch))
        }
    }

    fn function_index(
        program: &TypedProgram,
        id: HirFunctionId,
        meter: &mut Meter<'_>,
    ) -> Result<Option<usize>, BytecodeLoweringError> {
        for (index, function) in program.functions.iter().enumerate() {
            meter.charge(1)?;
            if function.id == id {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    fn module_index(
        program: &TypedProgram,
        id: ModuleId,
        meter: &mut Meter<'_>,
    ) -> Result<Option<usize>, BytecodeLoweringError> {
        for (index, module) in program.modules.iter().enumerate() {
            meter.charge(1)?;
            if module.id == id {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    fn has_function(
        ids: &[HirFunctionId],
        id: HirFunctionId,
        meter: &mut Meter<'_>,
    ) -> Result<bool, BytecodeLoweringError> {
        for candidate in ids {
            meter.charge(1)?;
            if *candidate == id {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn parameter_index(
        function: &TypedFunction,
        id: ParameterId,
        meter: &mut Meter<'_>,
    ) -> Result<usize, BytecodeLoweringError> {
        for (index, parameter) in function.parameters.iter().enumerate() {
            meter.charge(1)?;
            if parameter.id == id {
                return Ok(index);
            }
        }
        Err(meter.error(TypedLoweringErrorKind::UnknownParameter))
    }

    fn local_index(
        function: &TypedFunction,
        id: LocalId,
        meter: &mut Meter<'_>,
    ) -> Result<usize, BytecodeLoweringError> {
        for (index, local) in function.locals.iter().enumerate() {
            meter.charge(1)?;
            if local.id == id {
                return Ok(index);
            }
        }
        Err(meter.error(TypedLoweringErrorKind::UnknownLocal))
    }

    fn invalid_structure(
        meter: &Meter<'_>,
        error: TypedProgramValidationError,
    ) -> BytecodeLoweringError {
        meter.error(TypedLoweringErrorKind::InvalidStructure { error })
    }

    fn validate_structure(
        program: &TypedProgram,
        meter: &mut Meter<'_>,
    ) -> Result<usize, BytecodeLoweringError> {
        meter.charge(1)?;
        if program.functions.len() > meter.options.max_functions {
            return Err(meter.limit(TypedLoweringLimitKind::Functions));
        }
        for (index, module) in program.modules.iter().enumerate() {
            meter.charge(1)?;
            for candidate in &program.modules[..index] {
                meter.charge(1)?;
                if candidate.id == module.id {
                    return Err(invalid_structure(
                        meter,
                        TypedProgramValidationError::DuplicateModuleId { module: module.id },
                    ));
                }
            }
        }
        for (index, function) in program.functions.iter().enumerate() {
            meter.locate(Some(function.id), Some(function.span));
            meter.charge(1)?;
            u32::try_from(index).map_err(|_| meter.overflow())?;
            for candidate in &program.functions[..index] {
                meter.charge(1)?;
                if candidate.id == function.id {
                    return Err(invalid_structure(
                        meter,
                        TypedProgramValidationError::DuplicateFunctionId {
                            function: function.id,
                        },
                    ));
                }
            }
        }
        meter.locate(None, None);
        let entry = function_index(program, program.entry, meter)?.ok_or_else(|| {
            invalid_structure(
                meter,
                TypedProgramValidationError::MissingEntry {
                    entry: program.entry,
                },
            )
        })?;
        if program.functions[entry].parameters.len() != usize::from(meter.application) {
            return Err(meter.error(TypedLoweringErrorKind::InvalidEntryArity));
        }
        if meter.application {
            let types = application_types(program, meter, false)?;
            let entry = &program.functions[entry];
            meter.charge_len(entry.name.len())?;
            if entry.name != "app_main"
                || entry.parameters[0].ty != Type::List(types.strings)
                || entry.return_type != Type::Named(types.app_result)
            {
                return Err(meter.error(TypedLoweringErrorKind::InvalidSystemPrelude));
            }
        }
        for module in &program.modules {
            meter.charge(1)?;
            for (index, id) in module.functions.iter().enumerate() {
                meter.charge(1)?;
                if has_function(&module.functions[..index], *id, meter)? {
                    return Err(invalid_structure(
                        meter,
                        TypedProgramValidationError::DuplicateModuleFunctionId {
                            module: module.id,
                            function: *id,
                        },
                    ));
                }
                let index = function_index(program, *id, meter)?.ok_or_else(|| {
                    invalid_structure(
                        meter,
                        TypedProgramValidationError::MissingModuleFunction {
                            module: module.id,
                            function: *id,
                        },
                    )
                })?;
                let function = &program.functions[index];
                if function.module != module.id {
                    return Err(invalid_structure(
                        meter,
                        TypedProgramValidationError::ModuleFunctionMismatch {
                            module: module.id,
                            function: *id,
                            declared_module: function.module,
                        },
                    ));
                }
            }
            meter.charge(1)?;
            if let Some(export) = module.default_export {
                if !has_function(&module.functions, export, meter)? {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidModuleExport));
                }
            }
        }
        for function in &program.functions {
            meter.locate(Some(function.id), Some(function.span));
            meter.charge(1)?;
            let index = module_index(program, function.module, meter)?.ok_or_else(|| {
                invalid_structure(
                    meter,
                    TypedProgramValidationError::MissingFunctionModule {
                        function: function.id,
                        module: function.module,
                    },
                )
            })?;
            if !has_function(&program.modules[index].functions, function.id, meter)? {
                return Err(invalid_structure(
                    meter,
                    TypedProgramValidationError::FunctionMissingFromModule {
                        function: function.id,
                        module: function.module,
                    },
                ));
            }
        }
        Ok(entry)
    }

    #[derive(Clone, Copy)]
    enum Check<'a> {
        Statements(&'a [TypedStmt], usize, usize),
        Statement(&'a TypedStmt, usize),
        Expressions(&'a [TypedExpr], usize),
        Expression(&'a TypedExpr),
        Fields(&'a [lyi_hir::TypedFieldInitializer], usize),
        MatchArms(&'a [TypedMatchArm], usize, usize),
        ExitArm(&'a TypedMatchArm),
    }

    fn validate_match(
        program: &TypedProgram,
        function: &TypedFunction,
        scrutinee: &TypedExpr,
        arms: &[TypedMatchArm],
        meter: &mut Meter<'_>,
    ) -> Result<(), BytecodeLoweringError> {
        let Type::Named(ty) = &scrutinee.ty else {
            return Err(meter.error(TypedLoweringErrorKind::InvalidMatch));
        };
        let RawDeclKind::Enum(variants) = &declaration(program, ty, meter)?.kind else {
            return Err(meter.error(TypedLoweringErrorKind::InvalidMatch));
        };
        if arms.is_empty() {
            return Err(meter.error(TypedLoweringErrorKind::InvalidMatch));
        }
        let mut explicit = 0usize;
        let mut wildcard = false;
        for (index, arm) in arms.iter().enumerate() {
            meter.locate(Some(function.id), Some(arm.span));
            meter.charge(1)?;
            match &arm.pattern {
                TypedMatchPattern::Wildcard => {
                    if index.checked_add(1).ok_or_else(|| meter.overflow())? != arms.len()
                        || explicit >= variants.len()
                    {
                        return Err(meter.error(TypedLoweringErrorKind::InvalidMatch));
                    }
                    wildcard = true;
                }
                TypedMatchPattern::Variant { variant, bindings } => {
                    let variant_decl = variants
                        .get(*variant)
                        .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidMatch))?;
                    for previous in &arms[..index] {
                        meter.charge(1)?;
                        if matches!(&previous.pattern, TypedMatchPattern::Wildcard)
                            || matches!(&previous.pattern, TypedMatchPattern::Variant { variant: previous, .. } if previous == variant)
                        {
                            return Err(meter.error(TypedLoweringErrorKind::InvalidMatch));
                        }
                    }
                    if bindings.len() != variant_decl.payloads.len() {
                        return Err(meter.error(TypedLoweringErrorKind::InvalidPatternBinding));
                    }
                    explicit = explicit.checked_add(1).ok_or_else(|| meter.overflow())?;
                    for (payload, binding) in bindings.iter().enumerate() {
                        meter.charge(1)?;
                        if let Some(id) = binding {
                            let local = &function.locals[local_index(function, *id, meter)?];
                            meter.charge(1)?;
                            if !matches!(&local.kind, LocalBindingKind::Pattern { ty: owner, variant: tag, payload: slot } if owner == ty && tag == variant && *slot == payload)
                            {
                                return Err(
                                    meter.error(TypedLoweringErrorKind::InvalidPatternBinding)
                                );
                            }
                            require_raw(
                                program,
                                &local.ty,
                                variant_decl.payloads[payload],
                                TypedLoweringErrorKind::InvalidPatternBinding,
                                meter,
                            )?;
                        }
                    }
                }
            }
        }
        if !wildcard && explicit != variants.len() {
            return Err(meter.error(TypedLoweringErrorKind::InvalidMatch));
        }
        Ok(())
    }

    fn validate_function(
        program: &TypedProgram,
        function: &TypedFunction,
        meter: &mut Meter<'_>,
    ) -> Result<(), BytecodeLoweringError> {
        meter.locate(Some(function.id), Some(function.span));
        meter.charge(1)?;
        meter.signature_slots(function)?;
        meter.binding(program, &function.return_type)?;
        for (index, parameter) in function.parameters.iter().enumerate() {
            meter.locate(Some(function.id), Some(parameter.span));
            meter.charge(1)?;
            meter.binding(program, &parameter.ty)?;
            if meter.same(&parameter.ty, &Type::Unit)? {
                return Err(meter.error(TypedLoweringErrorKind::UnitValueSlot));
            }
            for previous in &function.parameters[..index] {
                meter.charge(1)?;
                if previous.id == parameter.id {
                    return Err(meter.error(TypedLoweringErrorKind::DuplicateParameter));
                }
            }
        }
        let mut active_patterns = Vec::new();
        let mut used_patterns = Vec::new();
        for (index, local) in function.locals.iter().enumerate() {
            meter.locate(Some(function.id), Some(local.span));
            meter.charge(1)?;
            meter.binding(program, &local.ty)?;
            if meter.same(&local.ty, &Type::Unit)? {
                return Err(meter.error(TypedLoweringErrorKind::UnitValueSlot));
            }
            if let LocalBindingKind::Pattern {
                ty,
                variant,
                payload,
            } = &local.kind
            {
                let RawDeclKind::Enum(variants) = &declaration(program, ty, meter)?.kind else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidPatternBinding));
                };
                let raw = variants
                    .get(*variant)
                    .and_then(|variant| variant.payloads.get(*payload))
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidPatternBinding))?;
                require_raw(
                    program,
                    &local.ty,
                    *raw,
                    TypedLoweringErrorKind::InvalidPatternBinding,
                    meter,
                )?;
            }
            meter.push(&mut active_patterns, false)?;
            meter.push(&mut used_patterns, false)?;
            for previous in &function.locals[..index] {
                meter.charge(1)?;
                if previous.id == local.id {
                    return Err(meter.error(TypedLoweringErrorKind::DuplicateLocal));
                }
            }
        }
        let mut pending = Vec::new();
        meter.pending(&mut pending, Check::Statements(&function.body, 0, 0))?;
        while let Some(node) = meter.pop(&mut pending)? {
            meter.charge(1)?;
            match node {
                Check::Statements(statements, index, depth) => {
                    if let Some(statement) = statements.get(index) {
                        let next = index.checked_add(1).ok_or_else(|| meter.overflow())?;
                        meter.pending(&mut pending, Check::Statements(statements, next, depth))?;
                        meter.pending(&mut pending, Check::Statement(statement, depth))?;
                    }
                }
                Check::Statement(statement, depth) => {
                    meter.locate(Some(function.id), Some(statement.span));
                    match &statement.kind {
                        TypedStmtKind::Expression(expression) => {
                            meter.pending(&mut pending, Check::Expression(expression))?
                        }
                        TypedStmtKind::Return(expression) => {
                            meter.require_type(
                                &expression.ty,
                                &function.return_type,
                                TypedLoweringErrorKind::InvalidReturn,
                            )?;
                            meter.pending(&mut pending, Check::Expression(expression))?;
                        }
                        TypedStmtKind::ReturnUnit => {
                            meter.require_type(
                                &Type::Unit,
                                &function.return_type,
                                TypedLoweringErrorKind::InvalidReturn,
                            )?;
                        }
                        TypedStmtKind::Let { local, initializer } => {
                            let index = local_index(function, *local, meter)?;
                            meter.charge(1)?;
                            if matches!(
                                function.locals[index].kind,
                                LocalBindingKind::Pattern { .. }
                            ) {
                                return Err(meter.error(TypedLoweringErrorKind::ReadOnlyPattern));
                            }
                            meter.require_type(
                                &initializer.ty,
                                &function.locals[index].ty,
                                TypedLoweringErrorKind::OperandTypeMismatch,
                            )?;
                            meter.pending(&mut pending, Check::Expression(initializer))?;
                        }
                        TypedStmtKind::Conditional {
                            condition,
                            then_block,
                            else_block,
                        } => {
                            meter.require_type(
                                &condition.ty,
                                &Type::Bool,
                                TypedLoweringErrorKind::OperandTypeMismatch,
                            )?;
                            if let Some(block) = else_block {
                                meter.pending(
                                    &mut pending,
                                    Check::Statements(&block.statements, 0, depth),
                                )?;
                            }
                            meter.pending(
                                &mut pending,
                                Check::Statements(&then_block.statements, 0, depth),
                            )?;
                            meter.pending(&mut pending, Check::Expression(condition))?;
                        }
                        TypedStmtKind::Loop { condition, body } => {
                            meter.require_type(
                                &condition.ty,
                                &Type::Bool,
                                TypedLoweringErrorKind::OperandTypeMismatch,
                            )?;
                            let depth = depth.checked_add(1).ok_or_else(|| meter.overflow())?;
                            meter.pending(
                                &mut pending,
                                Check::Statements(&body.statements, 0, depth),
                            )?;
                            meter.pending(&mut pending, Check::Expression(condition))?;
                        }
                        TypedStmtKind::Match { scrutinee, arms } => {
                            validate_match(program, function, scrutinee, arms, meter)?;
                            meter.pending(&mut pending, Check::MatchArms(arms, 0, depth))?;
                            meter.pending(&mut pending, Check::Expression(scrutinee))?;
                        }
                        TypedStmtKind::Break if depth == 0 => {
                            return Err(meter.error(TypedLoweringErrorKind::BreakOutsideLoop))
                        }
                        TypedStmtKind::Continue if depth == 0 => {
                            return Err(meter.error(TypedLoweringErrorKind::ContinueOutsideLoop))
                        }
                        TypedStmtKind::Break | TypedStmtKind::Continue => {}
                    }
                }
                Check::Expressions(expressions, index) => {
                    if let Some(expression) = expressions.get(index) {
                        let next = index.checked_add(1).ok_or_else(|| meter.overflow())?;
                        meter.pending(&mut pending, Check::Expressions(expressions, next))?;
                        meter.pending(&mut pending, Check::Expression(expression))?;
                    }
                }
                Check::Expression(expression) => {
                    meter.locate(Some(function.id), Some(expression.span));
                    meter.binding(program, &expression.ty)?;
                    if let TypedExprKind::Local(id) = &expression.kind {
                        let index = local_index(function, *id, meter)?;
                        meter.charge(1)?;
                        if matches!(
                            function.locals[index].kind,
                            LocalBindingKind::Pattern { .. }
                        ) && !active_patterns[index]
                        {
                            return Err(meter.error(TypedLoweringErrorKind::PatternOutsideArm));
                        }
                    }
                    validate_expression(program, function, expression, meter)?;
                    match &expression.kind {
                        TypedExprKind::ListFindKey { value, key, .. } => {
                            meter.pending(&mut pending, Check::Expression(key))?;
                            meter.pending(&mut pending, Check::Expression(value))?;
                        }
                        TypedExprKind::Closure { captures, .. } => {
                            for capture in captures.iter().rev() {
                                meter.pending(&mut pending, Check::Expression(capture))?;
                            }
                        }
                        TypedExprKind::CallIndirect { callee, arguments } => {
                            for argument in arguments.iter().rev() {
                                meter.pending(&mut pending, Check::Expression(argument))?;
                            }
                            meter.pending(&mut pending, Check::Expression(callee))?;
                        }
                        TypedExprKind::ListSet {
                            value, index, item, ..
                        } => {
                            meter.pending(&mut pending, Check::Expression(item))?;
                            meter.pending(&mut pending, Check::Expression(index))?;
                            meter.pending(&mut pending, Check::Expression(value))?;
                        }
                        TypedExprKind::ListRemove { value, index, .. } => {
                            meter.pending(&mut pending, Check::Expression(index))?;
                            meter.pending(&mut pending, Check::Expression(value))?;
                        }
                        TypedExprKind::SystemCall { arguments, .. }
                        | TypedExprKind::Call { arguments, .. } => {
                            meter.pending(&mut pending, Check::Expressions(arguments, 0))?
                        }
                        TypedExprKind::Unary { operand, .. } => {
                            meter.pending(&mut pending, Check::Expression(operand))?
                        }
                        TypedExprKind::Binary { left, right, .. } => {
                            meter.pending(&mut pending, Check::Expression(right))?;
                            meter.pending(&mut pending, Check::Expression(left))?;
                        }
                        TypedExprKind::Try { container } => {
                            meter.pending(&mut pending, Check::Expression(container))?
                        }
                        TypedExprKind::StructConstruct { fields, .. } => {
                            meter.pending(&mut pending, Check::Fields(fields, 0))?;
                        }
                        TypedExprKind::EnumConstruct { payloads, .. } => {
                            meter.pending(&mut pending, Check::Expressions(payloads, 0))?;
                        }
                        TypedExprKind::FieldRead { value, .. } => {
                            meter.pending(&mut pending, Check::Expression(value))?;
                        }
                        TypedExprKind::ListLength { value, .. } => {
                            meter.pending(&mut pending, Check::Expression(value))?;
                        }
                        TypedExprKind::ListGet { value, index, .. } => {
                            meter.pending(&mut pending, Check::Expression(index))?;
                            meter.pending(&mut pending, Check::Expression(value))?;
                        }
                        TypedExprKind::ListAppend { value, item, .. } => {
                            meter.pending(&mut pending, Check::Expression(item))?;
                            meter.pending(&mut pending, Check::Expression(value))?;
                        }
                        TypedExprKind::ListNew { .. } => {}
                        TypedExprKind::ViewLen { view }
                        | TypedExprKind::ScanRodataAc { view, .. } => {
                            meter.pending(&mut pending, Check::Expression(view))?;
                        }
                        TypedExprKind::LoadViewU8 { view, index } => {
                            meter.pending(&mut pending, Check::Expression(index))?;
                            meter.pending(&mut pending, Check::Expression(view))?;
                        }
                        TypedExprKind::LoadRodataU32 { index, .. } => {
                            meter.pending(&mut pending, Check::Expression(index))?;
                        }
                        TypedExprKind::String(_)
                        | TypedExprKind::Bool(_)
                        | TypedExprKind::Int(_)
                        | TypedExprKind::Float(_)
                        | TypedExprKind::Parameter(_)
                        | TypedExprKind::Local(_) => {}
                    }
                }
                Check::Fields(fields, index) => {
                    if let Some(field) = fields.get(index) {
                        let next = index.checked_add(1).ok_or_else(|| meter.overflow())?;
                        meter.pending(&mut pending, Check::Fields(fields, next))?;
                        meter.pending(&mut pending, Check::Expression(&field.value))?;
                    }
                }
                Check::MatchArms(arms, index, depth) => {
                    if let Some(arm) = arms.get(index) {
                        meter.locate(Some(function.id), Some(arm.span));
                        if let TypedMatchPattern::Variant { bindings, .. } = &arm.pattern {
                            for binding in bindings {
                                meter.charge(1)?;
                                if let Some(id) = binding {
                                    let index = local_index(function, *id, meter)?;
                                    meter.charge(2)?;
                                    if used_patterns[index] {
                                        return Err(meter
                                            .error(TypedLoweringErrorKind::InvalidPatternBinding));
                                    }
                                    active_patterns[index] = true;
                                    used_patterns[index] = true;
                                }
                            }
                        }
                        let next = index.checked_add(1).ok_or_else(|| meter.overflow())?;
                        meter.pending(&mut pending, Check::MatchArms(arms, next, depth))?;
                        meter.pending(&mut pending, Check::ExitArm(arm))?;
                        meter.pending(
                            &mut pending,
                            Check::Statements(&arm.body.statements, 0, depth),
                        )?;
                    }
                }
                Check::ExitArm(arm) => {
                    if let TypedMatchPattern::Variant { bindings, .. } = &arm.pattern {
                        for binding in bindings {
                            meter.charge(1)?;
                            if let Some(id) = binding {
                                let index = local_index(function, *id, meter)?;
                                meter.charge(1)?;
                                active_patterns[index] = false;
                            }
                        }
                    }
                }
            }
        }
        for (index, local) in function.locals.iter().enumerate() {
            meter.charge(1)?;
            if matches!(local.kind, LocalBindingKind::Pattern { .. }) && !used_patterns[index] {
                return Err(meter.error(TypedLoweringErrorKind::InvalidPatternBinding));
            }
        }
        Ok(())
    }

    fn validate_expression(
        program: &TypedProgram,
        function: &TypedFunction,
        expression: &TypedExpr,
        meter: &mut Meter<'_>,
    ) -> Result<(), BytecodeLoweringError> {
        let annotation = TypedLoweringErrorKind::AnnotationMismatch;
        let operand = TypedLoweringErrorKind::OperandTypeMismatch;
        match &expression.kind {
            TypedExprKind::ListFindKey {
                ty,
                field,
                value,
                key,
            } => {
                let RawListElement::Named(raw) = list_element(program, ty, meter)? else {
                    return Err(meter.error(operand));
                };
                let schema = program
                    .schema()
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidList))?;
                meter.charge_len(schema.declaration_count())?;
                let entry = schema
                    .type_id(raw)
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidList))?;
                let RawDeclKind::Struct(fields) = &declaration(program, &entry, meter)?.kind else {
                    return Err(meter.error(operand));
                };
                let expected = fields
                    .get(*field)
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidAggregate))?
                    .ty;
                if !matches!(
                    expected,
                    RawType::Int | RawType::Float | RawType::Bool | RawType::String
                ) {
                    return Err(meter.error(operand));
                }
                meter.require_type(&value.ty, &Type::List(ty.clone()), operand)?;
                require_raw(program, &key.ty, expected, operand, meter)?;
                meter.require_type(&expression.ty, &Type::Int, annotation)
            }

            TypedExprKind::Closure {
                ty,
                target,
                captures,
            } => {
                let RawDeclKind::Function {
                    parameters,
                    return_type,
                } = &declaration(program, ty, meter)?.kind
                else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                };
                meter.require_type(&expression.ty, &Type::Function(ty.clone()), annotation)?;
                let index = function_index(program, *target, meter)?
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::UnknownCallTarget))?;
                let target = &program.functions[index];
                if captures.len().checked_add(parameters.len()) != Some(target.parameters.len()) {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidCallArity));
                }
                for (capture, parameter) in captures.iter().zip(&target.parameters) {
                    meter.require_type(&capture.ty, &parameter.ty, operand)?;
                }
                for (raw, parameter) in parameters.iter().zip(&target.parameters[captures.len()..])
                {
                    require_raw(program, &parameter.ty, *raw, operand, meter)?;
                }
                match return_type {
                    Some(raw) => require_raw(program, &target.return_type, *raw, annotation, meter),
                    None => meter.require_type(&target.return_type, &Type::Unit, annotation),
                }
            }
            TypedExprKind::CallIndirect { callee, arguments } => {
                let Type::Function(ty) = &callee.ty else {
                    return Err(meter.error(operand));
                };
                let RawDeclKind::Function {
                    parameters,
                    return_type,
                } = &declaration(program, ty, meter)?.kind
                else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                };
                if arguments.len() != parameters.len() {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidCallArity));
                }
                for (argument, raw) in arguments.iter().zip(parameters) {
                    require_raw(program, &argument.ty, *raw, operand, meter)?;
                }
                match return_type {
                    Some(raw) => require_raw(program, &expression.ty, *raw, annotation, meter),
                    None => meter.require_type(&expression.ty, &Type::Unit, annotation),
                }
            }
            TypedExprKind::ListSet {
                ty,
                value,
                index,
                item,
            } => {
                let element = element_type(program, ty, meter)?;
                let list = Type::List(ty.clone());
                meter.require_type(&value.ty, &list, operand)?;
                meter.require_type(&index.ty, &Type::Int, operand)?;
                meter.require_type(&item.ty, &element, operand)?;
                meter.require_type(&expression.ty, &list, annotation)
            }
            TypedExprKind::ListRemove { ty, value, index } => {
                list_element(program, ty, meter)?;
                let list = Type::List(ty.clone());
                meter.require_type(&value.ty, &list, operand)?;
                meter.require_type(&index.ty, &Type::Int, operand)?;
                meter.require_type(&expression.ty, &list, annotation)
            }
            TypedExprKind::ListNew { ty } => {
                list_element(program, ty, meter)?;
                meter.charge(1)?;
                meter.require_type(&expression.ty, &Type::List(ty.clone()), annotation)
            }
            TypedExprKind::ListLength { ty, value } => {
                list_element(program, ty, meter)?;
                meter.charge(1)?;
                meter.require_type(&value.ty, &Type::List(ty.clone()), operand)?;
                meter.require_type(&expression.ty, &Type::Int, annotation)
            }
            TypedExprKind::ListGet { ty, value, index } => {
                let element = element_type(program, ty, meter)?;
                meter.charge(1)?;
                meter.require_type(&value.ty, &Type::List(ty.clone()), operand)?;
                meter.require_type(&index.ty, &Type::Int, operand)?;
                meter.require_type(&expression.ty, &element, annotation)
            }
            TypedExprKind::ListAppend { ty, value, item } => {
                let element = element_type(program, ty, meter)?;
                meter.charge(1)?;
                let list = Type::List(ty.clone());
                meter.require_type(&value.ty, &list, operand)?;
                meter.require_type(&item.ty, &element, operand)?;
                meter.require_type(&expression.ty, &list, annotation)
            }
            TypedExprKind::SystemCall {
                operation,
                arguments,
                result_type,
            } => {
                if !meter.application {
                    return Err(meter.error(TypedLoweringErrorKind::SystemOperationNotAllowed));
                }
                meter.binding(program, result_type)?;
                let types = application_types(program, meter, operation.requires_v12())?;
                meter.charge(2)?;
                if !types.supports(*operation) {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                }
                let expected = types.result(*operation);
                meter.require_type(result_type, &expected, annotation)?;
                meter.require_type(&expression.ty, &expected, annotation)?;
                let count = crate::model::SystemTypes::arity(*operation);
                meter.workspace::<Type>(count)?;
                let parameters = types.arguments(*operation);
                if arguments.len() != parameters.len() {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidCallArity));
                }
                for (argument, parameter) in arguments.iter().zip(parameters) {
                    meter.require_type(&argument.ty, &parameter, operand)?;
                }
                Ok(())
            }
            TypedExprKind::StructConstruct { ty, fields } => {
                let RawDeclKind::Struct(declared) = &declaration(program, ty, meter)?.kind else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                };
                require_named(&expression.ty, ty, meter)?;
                if fields.len() != declared.len() {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                }
                for (index, field) in fields.iter().enumerate() {
                    meter.span = Some(field.span);
                    meter.charge(1)?;
                    let expected = declared
                        .get(field.field)
                        .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidAggregate))?;
                    for previous in &fields[..index] {
                        meter.charge(1)?;
                        if previous.field == field.field {
                            return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                        }
                    }
                    require_raw(program, &field.value.ty, expected.ty, operand, meter)?;
                }
                Ok(())
            }
            TypedExprKind::EnumConstruct {
                ty,
                variant,
                payloads,
                variant_span,
            } => {
                meter.span = Some(*variant_span);
                let RawDeclKind::Enum(variants) = &declaration(program, ty, meter)?.kind else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                };
                require_named(&expression.ty, ty, meter)?;
                let expected = variants
                    .get(*variant)
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidAggregate))?;
                if payloads.len() != expected.payloads.len() {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                }
                for (payload, raw) in payloads.iter().zip(&expected.payloads) {
                    meter.charge(1)?;
                    require_raw(program, &payload.ty, *raw, operand, meter)?;
                }
                Ok(())
            }
            TypedExprKind::FieldRead {
                value,
                field,
                field_span,
            } => {
                meter.span = Some(*field_span);
                let Type::Named(ty) = &value.ty else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                };
                let RawDeclKind::Struct(fields) = &declaration(program, ty, meter)?.kind else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                };
                let expected = fields
                    .get(*field)
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::InvalidAggregate))?;
                require_raw(program, &expression.ty, expected.ty, annotation, meter)
            }
            TypedExprKind::String(_) => {
                meter.require_type(&expression.ty, &Type::String, annotation)
            }
            TypedExprKind::Bool(_) => meter.require_type(&expression.ty, &Type::Bool, annotation),
            TypedExprKind::Int(_) => meter.require_type(&expression.ty, &Type::Int, annotation),
            TypedExprKind::Float(_) => meter.require_type(&expression.ty, &Type::Float, annotation),
            TypedExprKind::Parameter(id) => {
                let index = parameter_index(function, *id, meter)?;
                meter.require_type(&expression.ty, &function.parameters[index].ty, annotation)
            }
            TypedExprKind::Local(id) => {
                let index = local_index(function, *id, meter)?;
                meter.require_type(&expression.ty, &function.locals[index].ty, annotation)
            }
            TypedExprKind::Call { target, arguments } => {
                match target {
                    CallTarget::Function(id) => {
                        let index = function_index(program, *id, meter)?.ok_or_else(|| {
                            meter.error(TypedLoweringErrorKind::UnknownCallTarget)
                        })?;
                        let target = &program.functions[index];
                        if arguments.len() != target.parameters.len() {
                            return Err(meter.error(TypedLoweringErrorKind::InvalidCallArity));
                        }
                        meter.require_type(&expression.ty, &target.return_type, annotation)?;
                        for (argument, parameter) in arguments.iter().zip(&target.parameters) {
                            meter.charge(1)?;
                            meter.require_type(&argument.ty, &parameter.ty, operand)?;
                        }
                    }
                    CallTarget::Builtin(builtin) => {
                        if meter.application && *builtin != Builtin::Assert {
                            return Err(
                                meter.error(TypedLoweringErrorKind::SystemOperationNotAllowed)
                            );
                        }
                        if arguments.len() != builtin.arity() {
                            return Err(meter.error(TypedLoweringErrorKind::InvalidCallArity));
                        }
                        meter.require_type(&expression.ty, &Type::Unit, annotation)?;
                        for argument in arguments {
                            meter.charge(1)?;
                            if !builtin.accepts_argument_type(&argument.ty) {
                                return Err(meter.error(operand));
                            }
                        }
                    }
                    CallTarget::Stdlib(stdlib) => {
                        if meter.application && *stdlib == StdlibFunction::InputLine {
                            return Err(
                                meter.error(TypedLoweringErrorKind::SystemOperationNotAllowed)
                            );
                        }
                        if arguments.len() != stdlib.arity() {
                            return Err(meter.error(TypedLoweringErrorKind::InvalidCallArity));
                        }
                        meter.require_type(&expression.ty, &stdlib.return_type(), annotation)?;
                        for (index, argument) in arguments.iter().enumerate() {
                            meter.charge(1)?;
                            if !stdlib.accepts_argument_at(index, &argument.ty) {
                                return Err(meter.error(operand));
                            }
                        }
                    }
                }
                Ok(())
            }
            TypedExprKind::Unary {
                operator,
                operand: value,
            } => {
                meter.require_type(&expression.ty, &operator.result_type(), annotation)?;
                meter.require_type(&value.ty, &operator.operand_type(), operand)
            }
            TypedExprKind::Binary {
                operator,
                left,
                right,
            } => {
                meter.require_type(&expression.ty, &operator.result_type(), annotation)?;
                meter.require_type(&left.ty, &operator.operand_type(), operand)?;
                meter.require_type(&right.ty, &operator.operand_type(), operand)
            }
            TypedExprKind::Try { container } => {
                meter.require_type(&expression.ty, &Type::Int, annotation)?;
                meter.charge(1)?;
                if !matches!(container.ty, Type::OptionInt | Type::ResultInt) {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidTryContainer));
                }
                meter.require_type(
                    &function.return_type,
                    &container.ty,
                    TypedLoweringErrorKind::InvalidTryReturn,
                )
            }
            TypedExprKind::ViewLen { view } => {
                if !matches!(view.ty, Type::BytesView | Type::String) {
                    return Err(meter.error(operand));
                }
                meter.require_type(&expression.ty, &Type::Int, annotation)
            }
            TypedExprKind::LoadViewU8 { view, index } => {
                if !matches!(view.ty, Type::BytesView | Type::String) {
                    return Err(meter.error(operand));
                }
                meter.require_type(&index.ty, &Type::Int, operand)?;
                meter.require_type(&expression.ty, &Type::Int, annotation)
            }
            TypedExprKind::LoadRodataU32 { table_id, index } => {
                if (*table_id as usize) >= program.rodata_tables().len() {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidRodataTable));
                }
                meter.require_type(&index.ty, &Type::Int, operand)?;
                meter.require_type(&expression.ty, &Type::Int, annotation)
            }
            TypedExprKind::ScanRodataAc { table_id, view } => {
                let Some(tbl) = program.rodata_tables().get(*table_id as usize) else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidRodataTable));
                };
                if tbl.kind != lyi_hir::RodataTableKind::AcDfaV1 {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidRodataTable));
                }
                if !matches!(view.ty, Type::BytesView | Type::String) {
                    return Err(meter.error(operand));
                }
                meter.require_type(&expression.ty, &Type::Bool, annotation)
            }
        }
    }

    #[derive(Clone, Copy)]
    struct LoopTargets {
        start: usize,
        end: usize,
    }

    enum Emit<'a> {
        Statements(&'a [TypedStmt], usize, Option<LoopTargets>),
        Statement(&'a TypedStmt, Option<LoopTargets>),
        Expressions(&'a [TypedExpr], usize),
        Expression(&'a TypedExpr),
        AfterExpression(&'a TypedExpr),
        Instruction(Instruction),
        Bind(usize),
    }

    fn label(
        labels: &mut Vec<usize>,
        meter: &mut Meter<'_>,
    ) -> Result<usize, BytecodeLoweringError> {
        let index = labels.len();
        meter.push(labels, usize::MAX)?;
        Ok(index)
    }

    fn binary_instruction(operator: BinaryOperator, span: Span) -> Instruction {
        match operator {
            BinaryOperator::FloatMultiply => Instruction::FloatMultiply { span },
            BinaryOperator::Multiply => Instruction::IntMultiply { span },
            BinaryOperator::FloatDivide => Instruction::FloatDivide { span },
            BinaryOperator::Divide => Instruction::IntDivide { span },
            BinaryOperator::FloatAdd => Instruction::FloatAdd { span },
            BinaryOperator::Add => Instruction::IntAdd { span },
            BinaryOperator::FloatSubtract => Instruction::FloatSubtract { span },
            BinaryOperator::Subtract => Instruction::IntSubtract { span },
            BinaryOperator::BitAnd => Instruction::IntBitAnd { span },
            BinaryOperator::BitOr => Instruction::IntBitOr { span },
            BinaryOperator::BitXor => Instruction::IntBitXor { span },
            BinaryOperator::ShiftLeft => Instruction::IntShiftLeft { span },
            BinaryOperator::ShiftRight => Instruction::IntShiftRight { span },
            BinaryOperator::FloatLessThan => Instruction::FloatLess { span },
            BinaryOperator::LessThan => Instruction::IntLess { span },
            BinaryOperator::FloatLessOrEqual => Instruction::FloatLessOrEqual { span },
            BinaryOperator::LessOrEqual => Instruction::IntLessOrEqual { span },
            BinaryOperator::FloatGreaterThan => Instruction::FloatGreater { span },
            BinaryOperator::GreaterThan => Instruction::IntGreater { span },
            BinaryOperator::FloatGreaterOrEqual => Instruction::FloatGreaterOrEqual { span },
            BinaryOperator::GreaterOrEqual => Instruction::IntGreaterOrEqual { span },
            BinaryOperator::FloatEqual => Instruction::FloatEqual { span },
            BinaryOperator::Equal => Instruction::IntEqual { span },
            BinaryOperator::FloatNotEqual => Instruction::FloatNotEqual { span },
            BinaryOperator::NotEqual => Instruction::IntNotEqual { span },
        }
    }

    fn builtin_instruction(builtin: Builtin, span: Span) -> Instruction {
        match builtin {
            Builtin::Print => Instruction::Print { span },
            Builtin::Println => Instruction::Println { span },
            Builtin::Assert => Instruction::Assert { span },
        }
    }

    fn stdlib_instruction(function: StdlibFunction, span: Span) -> Instruction {
        match function {
            StdlibFunction::FloatFromString => Instruction::FloatFromString { span },
            StdlibFunction::FloatToString => Instruction::FloatToString { span },
            StdlibFunction::IntToFloat => Instruction::IntToFloat { span },
            StdlibFunction::FloatToInt => Instruction::FloatToInt { span },
            StdlibFunction::StringIsEmpty => Instruction::StringIsEmpty { span },
            StdlibFunction::PathIsAbsolute => Instruction::PathIsAbsolute { span },
            StdlibFunction::StringConcat => Instruction::StringConcat { span },
            StdlibFunction::StringContains => Instruction::StringContains { span },
            StdlibFunction::OptionSomeInt => Instruction::OptionSomeInt { span },
            StdlibFunction::OptionNoneInt => Instruction::OptionNoneInt { span },
            StdlibFunction::OptionUnwrapOrInt => Instruction::OptionUnwrapOrInt { span },
            StdlibFunction::OptionIsSomeInt => Instruction::OptionIsSomeInt { span },
            StdlibFunction::ResultOkInt => Instruction::ResultOkInt { span },
            StdlibFunction::ResultErrInt => Instruction::ResultErrInt { span },
            StdlibFunction::ResultUnwrapOrInt => Instruction::ResultUnwrapOrInt { span },
            StdlibFunction::ResultIsOkInt => Instruction::ResultIsOkInt { span },
            StdlibFunction::ResultErrorOrInt => Instruction::ResultErrorOrInt { span },
            StdlibFunction::IntCheckedDivide => Instruction::IntCheckedDivide { span },
            StdlibFunction::StringLength => Instruction::StringLength { span },
            StdlibFunction::StringCharAt => Instruction::StringCharAt { span },
            StdlibFunction::StringFromChar => Instruction::StringFromChar { span },
            StdlibFunction::StringWithCharAt => Instruction::StringWithCharAt { span },
            StdlibFunction::IntFromString => Instruction::IntFromString { span },
            StdlibFunction::StringEquals => Instruction::StringEquals { span },
            StdlibFunction::IntToString => Instruction::IntToString { span },
            StdlibFunction::InputLine => Instruction::InputLine { span },
            StdlibFunction::CryptoSha256 => Instruction::CryptoSha256 { span },
            StdlibFunction::CryptoHmacSha256 => Instruction::CryptoHmacSha256 { span },
            StdlibFunction::CryptoConstantTimeEq => Instruction::CryptoConstantTimeEq { span },
            StdlibFunction::StringSliceChars => Instruction::StringSliceChars { span },
            StdlibFunction::StringIndexOf => Instruction::StringIndexOf { span },
            StdlibFunction::CodecBase64UrlEncode => Instruction::CodecBase64UrlEncode { span },
            StdlibFunction::CodecBase64UrlDecode => Instruction::CodecBase64UrlDecode { span },
            StdlibFunction::CodecHexToBase64Url => Instruction::CodecHexToBase64Url { span },
            StdlibFunction::StringToLowerAscii => Instruction::StringToLowerAscii { span },
            StdlibFunction::StringToUpperAscii => Instruction::StringToUpperAscii { span },
            StdlibFunction::StringTrimAscii => Instruction::StringTrimAscii { span },
            StdlibFunction::PatternExecNative => Instruction::PatternExecNative { span },
            StdlibFunction::JsonQueryNative => Instruction::JsonQueryNative { span },
            StdlibFunction::NetInspectNative => Instruction::NetInspectNative { span },
        }
    }

    fn after_expression(
        program: &TypedProgram,
        expression: &TypedExpr,
        meter: &mut Meter<'_>,
    ) -> Result<Instruction, BytecodeLoweringError> {
        let span = expression.span;
        meter.charge(1)?;
        Ok(match &expression.kind {
            TypedExprKind::ListFindKey { ty, field, .. } => Instruction::ListFindKey {
                ty: ty.clone(),
                field: *field,
                span,
            },

            TypedExprKind::Closure {
                ty,
                target,
                captures,
            } => {
                let index = function_index(program, *target, meter)?
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::UnknownCallTarget))?;
                Instruction::MakeClosure {
                    ty: meter.clone_id(ty)?,
                    target: FunctionId::new(u32::try_from(index).map_err(|_| meter.overflow())?),
                    capture_count: captures.len(),
                    span,
                }
            }
            TypedExprKind::CallIndirect { callee, arguments } => {
                let Type::Function(ty) = &callee.ty else {
                    return Err(meter.error(TypedLoweringErrorKind::OperandTypeMismatch));
                };
                Instruction::CallIndirect {
                    ty: meter.clone_id(ty)?,
                    argc: arguments.len(),
                    span,
                }
            }
            TypedExprKind::ListSet { ty, .. } => Instruction::ListSet {
                ty: ty.clone(),
                span,
            },
            TypedExprKind::ListRemove { ty, .. } => Instruction::ListRemove {
                ty: ty.clone(),
                span,
            },
            TypedExprKind::ListNew { ty } => {
                meter.charge(1)?;
                Instruction::ListNew {
                    ty: ty.clone(),
                    span,
                }
            }
            TypedExprKind::ListLength { ty, .. } => {
                meter.charge(1)?;
                Instruction::ListLength {
                    ty: ty.clone(),
                    span,
                }
            }
            TypedExprKind::ListGet { ty, .. } => {
                meter.charge(1)?;
                Instruction::ListGet {
                    ty: ty.clone(),
                    span,
                }
            }
            TypedExprKind::ListAppend { ty, .. } => {
                meter.charge(1)?;
                Instruction::ListAppend {
                    ty: ty.clone(),
                    span,
                }
            }
            TypedExprKind::SystemCall {
                operation,
                result_type,
                ..
            } => Instruction::SystemCall {
                operation: *operation,
                result_type: meter.clone_type(result_type)?,
                span,
            },
            TypedExprKind::EnumConstruct {
                ty,
                variant,
                variant_span,
                ..
            } => Instruction::ConstructEnum {
                ty: meter.clone_id(ty)?,
                variant: *variant,
                span: *variant_span,
            },
            TypedExprKind::FieldRead {
                value,
                field,
                field_span,
            } => {
                let Type::Named(ty) = &value.ty else {
                    return Err(meter.error(TypedLoweringErrorKind::InvalidAggregate));
                };
                Instruction::ReadField {
                    ty: meter.clone_id(ty)?,
                    index: *field,
                    span: *field_span,
                }
            }
            TypedExprKind::Call {
                target: CallTarget::Function(id),
                arguments,
            } => {
                let index = function_index(program, *id, meter)?
                    .ok_or_else(|| meter.error(TypedLoweringErrorKind::UnknownCallTarget))?;
                let index = u32::try_from(index).map_err(|_| meter.overflow())?;
                Instruction::Call {
                    target: FunctionId::new(index),
                    argc: arguments.len(),
                    span,
                }
            }
            TypedExprKind::Call {
                target: CallTarget::Builtin(builtin),
                ..
            } => builtin_instruction(*builtin, span),
            TypedExprKind::Call {
                target: CallTarget::Stdlib(function),
                ..
            } => stdlib_instruction(*function, span),
            TypedExprKind::Unary {
                operator: UnaryOperator::Negate,
                ..
            } => Instruction::IntNeg { span },
            TypedExprKind::Unary {
                operator: UnaryOperator::FloatNegate,
                ..
            } => Instruction::FloatNeg { span },
            TypedExprKind::Binary { operator, .. } => binary_instruction(*operator, span),
            TypedExprKind::Try { container } => match container.ty {
                Type::OptionInt => Instruction::TryOptionInt { span },
                Type::ResultInt => Instruction::TryResultInt { span },
                _ => return Err(meter.error(TypedLoweringErrorKind::InvalidTryContainer)),
            },
            TypedExprKind::ViewLen { .. } => Instruction::ViewLen { span },
            TypedExprKind::LoadViewU8 { .. } => Instruction::LoadViewU8 { span },
            TypedExprKind::LoadRodataU32 { table_id, .. } => Instruction::LoadRodataU32 {
                table_id: *table_id,
                span,
            },
            TypedExprKind::ScanRodataAc { table_id, .. } => Instruction::ScanRodataAc {
                table_id: *table_id,
                span,
            },
            // Only compound expressions are scheduled as AfterExpression.
            TypedExprKind::String(_)
            | TypedExprKind::Bool(_)
            | TypedExprKind::Int(_)
            | TypedExprKind::Float(_)
            | TypedExprKind::Parameter(_)
            | TypedExprKind::Local(_)
            | TypedExprKind::StructConstruct { .. } => return Err(meter.overflow()),
        })
    }

    fn emit_function(
        program: &TypedProgram,
        function: &TypedFunction,
        locals: &mut Vec<Type>,
        meter: &mut Meter<'_>,
    ) -> Result<Vec<Instruction>, BytecodeLoweringError> {
        meter.locate(Some(function.id), Some(function.span));
        let mut instructions = Vec::new();
        let mut labels = Vec::new();
        let mut pending = Vec::new();
        meter.pending(&mut pending, Emit::Statements(&function.body, 0, None))?;
        while let Some(node) = meter.pop(&mut pending)? {
            meter.charge(1)?;
            match node {
                Emit::Statements(statements, index, targets) => {
                    if let Some(statement) = statements.get(index) {
                        let next = index.checked_add(1).ok_or_else(|| meter.overflow())?;
                        meter.pending(&mut pending, Emit::Statements(statements, next, targets))?;
                        meter.pending(&mut pending, Emit::Statement(statement, targets))?;
                    }
                }
                Emit::Statement(statement, targets) => {
                    meter.locate(Some(function.id), Some(statement.span));
                    match &statement.kind {
                        TypedStmtKind::Expression(expression) => {
                            if !meter.same(&expression.ty, &Type::Unit)? {
                                meter.pending(
                                    &mut pending,
                                    Emit::Instruction(Instruction::Pop {
                                        span: statement.span,
                                    }),
                                )?;
                            }
                            meter.pending(&mut pending, Emit::Expression(expression))?;
                        }
                        TypedStmtKind::Return(expression) => {
                            let instruction = if meter.same(&function.return_type, &Type::Unit)? {
                                Instruction::Return {
                                    span: statement.span,
                                }
                            } else {
                                Instruction::ReturnValue {
                                    span: statement.span,
                                }
                            };
                            meter.pending(&mut pending, Emit::Instruction(instruction))?;
                            meter.pending(&mut pending, Emit::Expression(expression))?;
                        }
                        TypedStmtKind::ReturnUnit => {
                            meter.pending(
                                &mut pending,
                                Emit::Instruction(Instruction::Return {
                                    span: statement.span,
                                }),
                            )?;
                        }
                        TypedStmtKind::Let { local, initializer } => {
                            let index = local_index(function, *local, meter)?;
                            meter.pending(
                                &mut pending,
                                Emit::Instruction(Instruction::StoreLocal {
                                    index,
                                    span: statement.span,
                                }),
                            )?;
                            meter.pending(&mut pending, Emit::Expression(initializer))?;
                        }
                        TypedStmtKind::Conditional {
                            condition,
                            then_block,
                            else_block,
                        } => {
                            let otherwise = label(&mut labels, meter)?;
                            let end = label(&mut labels, meter)?;
                            meter.pending(&mut pending, Emit::Bind(end))?;
                            if let Some(block) = else_block {
                                meter.pending(
                                    &mut pending,
                                    Emit::Statements(&block.statements, 0, targets),
                                )?;
                            }
                            meter.pending(&mut pending, Emit::Bind(otherwise))?;
                            meter.pending(
                                &mut pending,
                                Emit::Instruction(Instruction::Jump {
                                    target: end,
                                    span: statement.span,
                                }),
                            )?;
                            meter.pending(
                                &mut pending,
                                Emit::Statements(&then_block.statements, 0, targets),
                            )?;
                            meter.pending(
                                &mut pending,
                                Emit::Instruction(Instruction::JumpIfFalse {
                                    target: otherwise,
                                    span: condition.span,
                                }),
                            )?;
                            meter.pending(&mut pending, Emit::Expression(condition))?;
                        }
                        TypedStmtKind::Loop { condition, body } => {
                            let start = label(&mut labels, meter)?;
                            let end = label(&mut labels, meter)?;
                            let inner = Some(LoopTargets { start, end });
                            meter.pending(&mut pending, Emit::Bind(end))?;
                            meter.pending(
                                &mut pending,
                                Emit::Instruction(Instruction::Jump {
                                    target: start,
                                    span: statement.span,
                                }),
                            )?;
                            meter.pending(
                                &mut pending,
                                Emit::Statements(&body.statements, 0, inner),
                            )?;
                            // This single pure HIR literal can be omitted without
                            // introducing a false CFG edge or skipping validation.
                            if !matches!(condition.kind, TypedExprKind::Bool(true)) {
                                meter.pending(
                                    &mut pending,
                                    Emit::Instruction(Instruction::JumpIfFalse {
                                        target: end,
                                        span: condition.span,
                                    }),
                                )?;
                                meter.pending(&mut pending, Emit::Expression(condition))?;
                            }
                            meter.pending(&mut pending, Emit::Bind(start))?;
                        }
                        TypedStmtKind::Match { scrutinee, arms } => {
                            let Type::Named(ty) = &scrutinee.ty else {
                                return Err(meter.error(TypedLoweringErrorKind::InvalidMatch));
                            };
                            let temporary = meter.temporary(locals, &scrutinee.ty)?;
                            let end = label(&mut labels, meter)?;
                            let mut starts = Vec::new();
                            for _ in arms {
                                meter.charge(1)?;
                                let start = label(&mut labels, meter)?;
                                meter.push(&mut starts, start)?;
                            }
                            meter.pending(&mut pending, Emit::Bind(end))?;
                            for (index, arm) in arms.iter().enumerate().rev() {
                                meter.charge(1)?;
                                meter.pending(
                                    &mut pending,
                                    Emit::Instruction(Instruction::Jump {
                                        target: end,
                                        span: arm.span,
                                    }),
                                )?;
                                meter.pending(
                                    &mut pending,
                                    Emit::Statements(&arm.body.statements, 0, targets),
                                )?;
                                if let TypedMatchPattern::Variant { variant, bindings } =
                                    &arm.pattern
                                {
                                    // Decomposition pushes declaration-order payloads, so
                                    // stores execute in reverse order from the stack top.
                                    for binding in bindings {
                                        meter.charge(1)?;
                                        let instruction = if let Some(id) = binding {
                                            Instruction::StoreLocal {
                                                index: local_index(function, *id, meter)?,
                                                span: arm.span,
                                            }
                                        } else {
                                            Instruction::Pop { span: arm.span }
                                        };
                                        meter.pending(
                                            &mut pending,
                                            Emit::Instruction(instruction),
                                        )?;
                                    }
                                    let decompose = Instruction::DecomposeVariant {
                                        ty: meter.clone_id(ty)?,
                                        variant: *variant,
                                        span: arm.span,
                                    };
                                    meter.pending(&mut pending, Emit::Instruction(decompose))?;
                                    meter.pending(
                                        &mut pending,
                                        Emit::Instruction(Instruction::LoadLocal {
                                            index: temporary,
                                            span: arm.span,
                                        }),
                                    )?;
                                    let next =
                                        index.checked_add(1).ok_or_else(|| meter.overflow())?;
                                    if next < arms.len() {
                                        meter.charge(1)?;
                                        meter.pending(
                                            &mut pending,
                                            Emit::Instruction(Instruction::JumpIfFalse {
                                                target: starts[next],
                                                span: arm.span,
                                            }),
                                        )?;
                                        let test = Instruction::TestVariant {
                                            ty: meter.clone_id(ty)?,
                                            variant: *variant,
                                            span: arm.span,
                                        };
                                        meter.pending(&mut pending, Emit::Instruction(test))?;
                                        meter.pending(
                                            &mut pending,
                                            Emit::Instruction(Instruction::LoadLocal {
                                                index: temporary,
                                                span: arm.span,
                                            }),
                                        )?;
                                    }
                                }
                                meter.charge(1)?;
                                meter.pending(&mut pending, Emit::Bind(starts[index]))?;
                            }
                            meter.pending(
                                &mut pending,
                                Emit::Instruction(Instruction::StoreLocal {
                                    index: temporary,
                                    span: scrutinee.span,
                                }),
                            )?;
                            meter.pending(&mut pending, Emit::Expression(scrutinee))?;
                        }
                        TypedStmtKind::Break => {
                            let targets = targets.ok_or_else(|| {
                                meter.error(TypedLoweringErrorKind::BreakOutsideLoop)
                            })?;
                            meter.emit(
                                &mut instructions,
                                Instruction::Jump {
                                    target: targets.end,
                                    span: statement.span,
                                },
                            )?;
                        }
                        TypedStmtKind::Continue => {
                            let targets = targets.ok_or_else(|| {
                                meter.error(TypedLoweringErrorKind::ContinueOutsideLoop)
                            })?;
                            meter.emit(
                                &mut instructions,
                                Instruction::Jump {
                                    target: targets.start,
                                    span: statement.span,
                                },
                            )?;
                        }
                    }
                }
                Emit::Expressions(expressions, index) => {
                    if let Some(expression) = expressions.get(index) {
                        let next = index.checked_add(1).ok_or_else(|| meter.overflow())?;
                        meter.pending(&mut pending, Emit::Expressions(expressions, next))?;
                        meter.pending(&mut pending, Emit::Expression(expression))?;
                    }
                }
                Emit::Expression(expression) => {
                    meter.locate(Some(function.id), Some(expression.span));
                    let span = expression.span;
                    match &expression.kind {
                        TypedExprKind::ListFindKey { value, key, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(key))?;
                            meter.pending(&mut pending, Emit::Expression(value))?;
                        }

                        TypedExprKind::Closure { captures, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expressions(captures, 0))?;
                        }
                        TypedExprKind::CallIndirect { callee, arguments } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expressions(arguments, 0))?;
                            meter.pending(&mut pending, Emit::Expression(callee))?;
                        }
                        TypedExprKind::ListSet {
                            value, index, item, ..
                        } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(item))?;
                            meter.pending(&mut pending, Emit::Expression(index))?;
                            meter.pending(&mut pending, Emit::Expression(value))?;
                        }
                        TypedExprKind::ListRemove { value, index, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(index))?;
                            meter.pending(&mut pending, Emit::Expression(value))?;
                        }
                        TypedExprKind::ListNew { .. } => {
                            let instruction = after_expression(program, expression, meter)?;
                            meter.emit(&mut instructions, instruction)?;
                        }
                        TypedExprKind::ListLength { value, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(value))?;
                        }
                        TypedExprKind::ListGet { value, index, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(index))?;
                            meter.pending(&mut pending, Emit::Expression(value))?;
                        }
                        TypedExprKind::ListAppend { value, item, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(item))?;
                            meter.pending(&mut pending, Emit::Expression(value))?;
                        }
                        TypedExprKind::SystemCall { arguments, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expressions(arguments, 0))?;
                        }
                        TypedExprKind::String(value) => {
                            let value = meter.string(value)?;
                            meter.emit(
                                &mut instructions,
                                Instruction::ConstString { value, span },
                            )?;
                        }
                        TypedExprKind::Bool(value) => meter.emit(
                            &mut instructions,
                            Instruction::ConstBool {
                                value: *value,
                                span,
                            },
                        )?,
                        TypedExprKind::Float(value) => meter.emit(
                            &mut instructions,
                            Instruction::ConstFloat {
                                value: *value,
                                span,
                            },
                        )?,
                        TypedExprKind::Int(value) => meter.emit(
                            &mut instructions,
                            Instruction::ConstInt {
                                value: *value,
                                span,
                            },
                        )?,
                        TypedExprKind::Parameter(id) => {
                            let index = parameter_index(function, *id, meter)?;
                            meter
                                .emit(&mut instructions, Instruction::LoadParam { index, span })?;
                        }
                        TypedExprKind::Local(id) => {
                            let index = local_index(function, *id, meter)?;
                            meter
                                .emit(&mut instructions, Instruction::LoadLocal { index, span })?;
                        }
                        TypedExprKind::Call { arguments, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expressions(arguments, 0))?;
                        }
                        TypedExprKind::Unary { operand, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(operand))?;
                        }
                        TypedExprKind::Binary { left, right, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(right))?;
                            meter.pending(&mut pending, Emit::Expression(left))?;
                        }
                        TypedExprKind::Try { container } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(container))?;
                        }
                        TypedExprKind::StructConstruct { ty, fields } => {
                            let mut slots = Vec::new();
                            for field in fields {
                                meter.charge(1)?;
                                let slot = meter.temporary(locals, &field.value.ty)?;
                                meter.push(&mut slots, slot)?;
                            }
                            let instruction = Instruction::ConstructStruct {
                                ty: meter.clone_id(ty)?,
                                span,
                            };
                            meter.pending(&mut pending, Emit::Instruction(instruction))?;
                            // Validated field indexes are a complete permutation.
                            for declared in (0..fields.len()).rev() {
                                meter.charge(1)?;
                                let mut slot = None;
                                for (index, field) in fields.iter().enumerate() {
                                    meter.charge(1)?;
                                    if field.field == declared {
                                        meter.charge(1)?;
                                        slot = Some(slots[index]);
                                        break;
                                    }
                                }
                                let index = slot.ok_or_else(|| {
                                    meter.error(TypedLoweringErrorKind::InvalidAggregate)
                                })?;
                                meter.pending(
                                    &mut pending,
                                    Emit::Instruction(Instruction::LoadLocal { index, span }),
                                )?;
                            }
                            for (index, field) in fields.iter().enumerate().rev() {
                                meter.charge(2)?;
                                meter.pending(
                                    &mut pending,
                                    Emit::Instruction(Instruction::StoreLocal {
                                        index: slots[index],
                                        span: field.span,
                                    }),
                                )?;
                                meter.pending(&mut pending, Emit::Expression(&field.value))?;
                            }
                        }
                        TypedExprKind::EnumConstruct { payloads, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expressions(payloads, 0))?;
                        }
                        TypedExprKind::FieldRead { value, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(value))?;
                        }
                        TypedExprKind::ViewLen { view }
                        | TypedExprKind::ScanRodataAc { view, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(view))?;
                        }
                        TypedExprKind::LoadViewU8 { view, index } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(index))?;
                            meter.pending(&mut pending, Emit::Expression(view))?;
                        }
                        TypedExprKind::LoadRodataU32 { index, .. } => {
                            meter.pending(&mut pending, Emit::AfterExpression(expression))?;
                            meter.pending(&mut pending, Emit::Expression(index))?;
                        }
                    }
                }
                Emit::AfterExpression(expression) => {
                    meter.locate(Some(function.id), Some(expression.span));
                    let instruction = after_expression(program, expression, meter)?;
                    meter.emit(&mut instructions, instruction)?;
                }
                Emit::Instruction(instruction) => {
                    meter.locate(Some(function.id), Some(instruction.span()));
                    meter.emit(&mut instructions, instruction)?;
                }
                Emit::Bind(label) => {
                    meter.charge(1)?;
                    let target = labels.get_mut(label).ok_or_else(|| meter.overflow())?;
                    *target = instructions.len();
                }
            }
        }
        meter.locate(Some(function.id), Some(function.span));
        if meter.same(&function.return_type, &Type::Unit)? {
            // Any branch to the old end now names a real return instruction.
            // This fallback is counted even when subsequently unreachable.
            meter.emit(
                &mut instructions,
                Instruction::Return {
                    span: function.span,
                },
            )?;
        }
        for instruction in &mut instructions {
            meter.charge(1)?;
            match instruction {
                Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. } => {
                    meter.charge(2)?;
                    *target = *labels.get(*target).ok_or_else(|| meter.overflow())?;
                }
                // This is a generated-instruction relocation, not an opcode
                // acceptance gate. The exhaustive CFG transfer is below.
                _ => {}
            }
        }
        compact_cfg(instructions, meter)
    }

    fn queue_successor(
        index: usize,
        reached: &mut [bool],
        pending: &mut Vec<usize>,
        meter: &mut Meter<'_>,
    ) -> Result<(), BytecodeLoweringError> {
        meter.charge(1)?;
        let Some(seen) = reached.get_mut(index) else {
            return Err(meter.error(TypedLoweringErrorKind::Fallthrough));
        };
        if !*seen {
            meter.pending(pending, index)?;
            *seen = true;
        }
        Ok(())
    }

    fn compact_cfg(
        instructions: Vec<Instruction>,
        meter: &mut Meter<'_>,
    ) -> Result<Vec<Instruction>, BytecodeLoweringError> {
        let mut reached = Vec::new();
        let mut mapping = Vec::new();
        for _ in &instructions {
            meter.charge(1)?;
            meter.push(&mut reached, false)?;
            meter.push(&mut mapping, usize::MAX)?;
        }
        let mut pending = Vec::new();
        queue_successor(0, &mut reached, &mut pending, meter)?;
        while let Some(index) = meter.pop(&mut pending)? {
            meter.charge(1)?;
            let instruction = &instructions[index];
            meter.span = Some(instruction.span());
            match instruction {
                Instruction::Return { .. } | Instruction::ReturnValue { .. } => {}
                Instruction::Jump { target, .. } => {
                    queue_successor(*target, &mut reached, &mut pending, meter)?
                }
                Instruction::JumpIfFalse { target, .. } => {
                    queue_successor(*target, &mut reached, &mut pending, meter)?;
                    let next = index.checked_add(1).ok_or_else(|| meter.overflow())?;
                    queue_successor(next, &mut reached, &mut pending, meter)?;
                }
                Instruction::ListNew { .. }
                | Instruction::ListLength { .. }
                | Instruction::ListGet { .. }
                | Instruction::ListAppend { .. }
                | Instruction::ListFindKey { .. }
                | Instruction::ListSet { .. }
                | Instruction::ListRemove { .. }
                | Instruction::MakeClosure { .. }
                | Instruction::CallIndirect { .. }
                | Instruction::SystemCall { .. }
                | Instruction::ConstString { .. }
                | Instruction::ConstBool { .. }
                | Instruction::ConstInt { .. }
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
                | Instruction::StringIsEmpty { .. }
                | Instruction::PathIsAbsolute { .. }
                | Instruction::StringConcat { .. }
                | Instruction::StringContains { .. }
                | Instruction::IntNeg { .. }
                | Instruction::IntMultiply { .. }
                | Instruction::IntDivide { .. }
                | Instruction::IntAdd { .. }
                | Instruction::IntSubtract { .. }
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
                | Instruction::LoadViewU8 { .. }
                | Instruction::LoadRodataU32 { .. }
                | Instruction::ViewLen { .. }
                | Instruction::ScanRodataAc { .. }
                | Instruction::IntLess { .. }
                | Instruction::IntLessOrEqual { .. }
                | Instruction::IntGreater { .. }
                | Instruction::IntGreaterOrEqual { .. }
                | Instruction::IntEqual { .. }
                | Instruction::IntNotEqual { .. }
                | Instruction::OptionSomeInt { .. }
                | Instruction::OptionNoneInt { .. }
                | Instruction::OptionUnwrapOrInt { .. }
                | Instruction::OptionIsSomeInt { .. }
                | Instruction::ResultOkInt { .. }
                | Instruction::ResultErrInt { .. }
                | Instruction::ResultUnwrapOrInt { .. }
                | Instruction::ResultIsOkInt { .. }
                | Instruction::ResultErrorOrInt { .. }
                | Instruction::IntCheckedDivide { .. }
                | Instruction::TryOptionInt { .. }
                | Instruction::TryResultInt { .. }
                | Instruction::StringLength { .. }
                | Instruction::StringCharAt { .. }
                | Instruction::StringFromChar { .. }
                | Instruction::StringWithCharAt { .. }
                | Instruction::IntFromString { .. }
                | Instruction::StringEquals { .. }
                | Instruction::IntToString { .. }
                | Instruction::InputLine { .. }
                | Instruction::LoadParam { .. }
                | Instruction::StoreLocal { .. }
                | Instruction::LoadLocal { .. }
                | Instruction::Call { .. }
                | Instruction::Print { .. }
                | Instruction::Println { .. }
                | Instruction::Assert { .. }
                | Instruction::ConstructStruct { .. }
                | Instruction::ReadField { .. }
                | Instruction::ConstructEnum { .. }
                | Instruction::TestVariant { .. }
                | Instruction::DecomposeVariant { .. }
                | Instruction::Pop { .. } => {
                    let next = index.checked_add(1).ok_or_else(|| meter.overflow())?;
                    queue_successor(next, &mut reached, &mut pending, meter)?;
                }
            }
        }
        let mut count = 0usize;
        for (index, seen) in reached.iter().enumerate() {
            meter.charge(1)?;
            if *seen {
                mapping[index] = count;
                meter.charge(1)?;
                count = count.checked_add(1).ok_or_else(|| meter.overflow())?;
            }
        }
        let mut compacted = Vec::new();
        for (index, mut instruction) in instructions.into_iter().enumerate() {
            meter.charge(1)?;
            if reached[index] {
                match &mut instruction {
                    Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. } => {
                        meter.charge(2)?;
                        *target = *mapping.get(*target).ok_or_else(|| meter.overflow())?;
                        if *target == usize::MAX {
                            return Err(meter.overflow());
                        }
                    }
                    _ => {}
                }
                meter.push(&mut compacted, instruction)?;
            }
        }
        Ok(compacted)
    }

    /// Validates all raw HIR annotations before any code is discarded, then
    /// produces a bounded Typed raw program. Call `prepare_program` separately
    /// to obtain a proof; this result is not a `VerifiedProgram`.
    pub fn lower_typed_program_for_preparation(
        program: &TypedProgram,
        options: &TypedLoweringOptions,
    ) -> Result<BytecodeProgram, BytecodeLoweringError> {
        lower_for_preparation(program, options, false, None)
    }

    /// Explicit application lowering; ordinary Typed lowering rejects services.
    pub fn lower_application_for_preparation(
        program: &TypedProgram,
        options: &TypedLoweringOptions,
    ) -> Result<BytecodeProgram, BytecodeLoweringError> {
        lower_for_preparation(program, options, true, None)
    }

    /// Observes caller control before every metered visit. Prepaid host copies,
    /// allocation and destruction remain outside hard preemption guarantees.
    pub fn lower_application_for_preparation_controlled(
        program: &TypedProgram,
        options: &TypedLoweringOptions,
        observe: &dyn Fn() -> bool,
    ) -> Result<BytecodeProgram, BytecodeLoweringError> {
        lower_for_preparation(program, options, true, Some(observe))
    }

    fn lower_for_preparation(
        program: &TypedProgram,
        options: &TypedLoweringOptions,
        application: bool,
        observe: Option<&dyn Fn() -> bool>,
    ) -> Result<BytecodeProgram, BytecodeLoweringError> {
        let mut meter = Meter::new(options);
        meter.application = application;
        meter.observe = observe;
        let entry = validate_structure(program, &mut meter)?;
        for function in &program.functions {
            meter.charge(1)?;
            if function.return_type == Type::BytesView {
                meter.locate(Some(function.id), Some(function.span));
                return Err(meter.error(TypedLoweringErrorKind::InvalidReturn));
            }
            validate_function(program, function, &mut meter)?;
        }
        let mut rodata_tables = Vec::new();
        for table in program.rodata_tables() {
            meter.charge(1 + (table.data.len() as u64) / 64)?;
            table
                .validate()
                .map_err(|_| meter.error(TypedLoweringErrorKind::InvalidRodataTable))?;
            meter.workspace_bytes = meter
                .workspace_bytes
                .checked_add(table.data.len() as u64)
                .ok_or_else(|| meter.overflow())?;
            if meter.workspace_bytes > meter.options.max_workspace_bytes {
                return Err(meter.error(TypedLoweringErrorKind::LimitExceeded {
                    kind: TypedLoweringLimitKind::WorkspaceBytes,
                }));
            }
            meter.push(&mut rodata_tables, table.clone())?;
        }
        let mut functions = Vec::new();
        let mut signatures = Vec::new();
        for function in &program.functions {
            meter.locate(Some(function.id), Some(function.span));
            meter.charge(1)?;
            let name = meter.string(&function.name)?;
            let mut parameters = Vec::new();
            for parameter in &function.parameters {
                meter.charge(1)?;
                let ty = meter.clone_type(&parameter.ty)?;
                meter.push(&mut parameters, ty)?;
            }
            let return_type = meter.clone_type(&function.return_type)?;
            let mut locals = Vec::new();
            for local in &function.locals {
                meter.charge(1)?;
                let ty = meter.clone_type(&local.ty)?;
                meter.push(&mut locals, ty)?;
            }
            let instructions = emit_function(program, function, &mut locals, &mut meter)?;
            let lowered = BytecodeFunction::with_arity_and_locals(
                name,
                function.span,
                parameters.len(),
                locals.len(),
                instructions,
            );
            meter.push(&mut functions, lowered)?;
            meter.push(
                &mut signatures,
                FunctionSignature::new(parameters, return_type, locals),
            )?;
        }
        meter.locate(None, None);
        meter.charge(2)?;
        let entry = u32::try_from(entry).map_err(|_| meter.overflow())?;
        let schema = program.schema().cloned();
        Ok(BytecodeProgram::with_metadata(
            crate::BYTECODE_VERSION,
            FunctionId::new(entry),
            functions,
            if application {
                crate::BytecodeProfile::Application
            } else {
                crate::BytecodeProfile::Typed
            },
            schema,
            Some(signatures),
        )
        .with_rodata_tables(rodata_tables))
    }

    #[cfg(test)]
    mod bounded_tests {
        use super::*;
        use crate::{prepare_program, BytecodeProfile, PreparationLimits};
        use lyi_diagnostics::SourceId;
        use lyi_hir::{
            schema::{RawDecl, RawDeclKind, Schema, SchemaLimits},
            TypedLocal, TypedModule, TypedParameter,
        };

        fn span() -> Span {
            Span::empty(SourceId::new(0), 7)
        }

        fn options() -> TypedLoweringOptions {
            TypedLoweringOptions {
                max_functions: 32,
                max_instructions: 4_096,
                max_type_slots: 256,
                max_text_bytes: 16_384,
                max_pending_nodes: 512,
                max_workspace_bytes: 32_000_000,
                max_work: 2_000_000,
            }
        }

        fn preparation_limits() -> PreparationLimits {
            PreparationLimits {
                max_functions: 32,
                max_instructions: 4_096,
                max_type_slots: 256,
                max_stack_depth: 256,
                max_pending_nodes: 4_096,
                max_input_text_bytes: 16_384,
                max_saved_state_slots: 1_000_000,
                max_workspace_bytes: 32_000_000,
                max_work: 2_000_000,
            }
        }

        fn function(
            id: u32,
            parameters: Vec<TypedParameter>,
            locals: Vec<TypedLocal>,
            return_type: Type,
            body: Vec<TypedStmt>,
        ) -> TypedFunction {
            TypedFunction::with_locals(
                HirFunctionId::new(id),
                ModuleId::new(0),
                if id == 0 { "main" } else { "worker" },
                span(),
                parameters,
                locals,
                return_type,
                body,
            )
        }

        fn program(functions: Vec<TypedFunction>, schema: Option<Schema>) -> TypedProgram {
            let ids = functions.iter().map(|function| function.id).collect();
            let modules = vec![TypedModule::new(
                ModuleId::new(0),
                "main",
                "src/main.lyi",
                ids,
                None,
            )];
            match schema {
                Some(schema) => {
                    TypedProgram::with_schema(HirFunctionId::new(0), modules, functions, schema)
                }
                None => TypedProgram::new(HirFunctionId::new(0), modules, functions),
            }
        }

        fn unit(body: Vec<TypedStmt>) -> TypedProgram {
            program(vec![function(0, vec![], vec![], Type::Unit, body)], None)
        }
        fn parameter(id: u32, ty: Type) -> TypedParameter {
            TypedParameter::new(ParameterId::new(id), "value", span(), ty)
        }
        fn local(id: u32, ty: Type) -> TypedLocal {
            TypedLocal::new(LocalId::new(id), "saved", span(), ty)
        }
        fn expression(value: TypedExpr) -> TypedStmt {
            TypedStmt::expression(value)
        }
        fn ret(value: TypedExpr) -> TypedStmt {
            TypedStmt::return_value(span(), value)
        }
        fn block(statements: Vec<TypedStmt>) -> TypedBlock {
            TypedBlock::new(span(), statements)
        }
        fn builtin(builtin: Builtin, arguments: Vec<TypedExpr>) -> TypedExpr {
            TypedExpr::call(span(), CallTarget::Builtin(builtin), arguments)
        }
        fn stdlib(function: StdlibFunction, arguments: Vec<TypedExpr>) -> TypedExpr {
            TypedExpr::call_with_type(
                span(),
                function.return_type(),
                CallTarget::Stdlib(function),
                arguments,
            )
        }
        fn literal(ty: Type) -> TypedExpr {
            match ty {
                Type::String => TypedExpr::string(span(), "é"),
                Type::Bool => TypedExpr::boolean(span(), true),
                Type::Int => TypedExpr::integer(span(), 3),
                Type::Float => TypedExpr::float(span(), lyi_hir::FiniteFloat::new(3.5).unwrap()),
                Type::OptionInt => stdlib(
                    StdlibFunction::OptionSomeInt,
                    vec![TypedExpr::integer(span(), 3)],
                ),
                Type::ResultInt => stdlib(
                    StdlibFunction::ResultOkInt,
                    vec![TypedExpr::integer(span(), 3)],
                ),
                Type::Unit
                | Type::Named(_)
                | Type::Function(_)
                | Type::List(_)
                | Type::BytesView => {
                    panic!("test needs a scalar literal")
                }
            }
        }

        fn schema() -> Schema {
            Schema::validate(
                &[RawDecl {
                    id: 41,
                    name: "Record".into(),
                    kind: RawDeclKind::Struct(vec![]),
                }],
                &SchemaLimits {
                    max_declarations: 1,
                    max_fields_per_struct: 0,
                    max_variants_per_enum: 0,
                    max_payloads_per_variant: 0,
                    max_total_members: 0,
                    max_name_bytes: 6,
                    max_total_name_bytes: 6,
                    max_depth: 1,
                    max_validation_work: 1_000,
                },
            )
            .unwrap()
        }

        fn lower(program: &TypedProgram) -> BytecodeProgram {
            lower_typed_program_for_preparation(program, &options()).unwrap()
        }
        fn prepared(program: &TypedProgram) -> BytecodeProgram {
            let raw = lower(program);
            prepare_program(raw.clone(), &preparation_limits()).unwrap();
            raw
        }
        fn assert_kind(program: &TypedProgram, expected: TypedLoweringErrorKind) {
            assert!(
                matches!(lower_typed_program_for_preparation(program, &options()), Err(BytecodeLoweringError::Typed { kind, .. }) if kind == expected)
            );
        }
        fn assert_limit(
            program: &TypedProgram,
            options: &TypedLoweringOptions,
            expected: TypedLoweringLimitKind,
        ) {
            assert!(
                matches!(lower_typed_program_for_preparation(program, options), Err(BytecodeLoweringError::Typed { kind: TypedLoweringErrorKind::LimitExceeded { kind }, .. }) if kind == expected)
            );
        }

        #[test]
        fn scalar_output_has_complete_metadata_and_prepares() {
            let raw = prepared(&unit(vec![
                expression(literal(Type::String)),
                expression(literal(Type::Bool)),
                expression(literal(Type::Int)),
            ]));
            assert_eq!(raw.profile(), BytecodeProfile::Typed);
            assert!(raw.schema().is_none());
            assert_eq!(
                raw.signatures().unwrap(),
                &[FunctionSignature::new(vec![], Type::Unit, vec![])]
            );
            assert_eq!(
                raw.functions[0].instructions,
                vec![
                    Instruction::ConstString {
                        value: "é".into(),
                        span: span()
                    },
                    Instruction::Pop { span: span() },
                    Instruction::ConstBool {
                        value: true,
                        span: span()
                    },
                    Instruction::Pop { span: span() },
                    Instruction::ConstInt {
                        value: 3,
                        span: span()
                    },
                    Instruction::Pop { span: span() },
                    Instruction::Return { span: span() },
                ]
            );
        }

        #[test]
        fn nominal_parameter_local_and_return_keep_the_same_schema() {
            let schema = schema();
            let ty = Type::Named(schema.type_id(41).unwrap());
            let worker = function(
                90,
                vec![parameter(55, ty.clone())],
                vec![local(99, ty.clone())],
                ty.clone(),
                vec![
                    TypedStmt::let_binding(
                        span(),
                        LocalId::new(99),
                        TypedExpr::parameter(span(), ParameterId::new(55), ty.clone()),
                    ),
                    ret(TypedExpr::local(span(), LocalId::new(99), ty.clone())),
                ],
            );
            let input = program(
                vec![function(0, vec![], vec![], Type::Unit, vec![]), worker],
                Some(schema.clone()),
            );
            let raw = prepared(&input);
            assert_eq!(raw.schema(), Some(&schema));
            assert_eq!(
                raw.signatures().unwrap()[1],
                FunctionSignature::new(vec![ty.clone()], ty.clone(), vec![ty])
            );
            assert_eq!(raw.functions[1].arity, 1);
            assert_eq!(raw.functions[1].local_count, 1);
            assert!(matches!(
                super::super::lower_typed_program(&input),
                Err(BytecodeLoweringError::UnsupportedSchema)
            ));
        }

        #[test]
        fn foreign_nominal_types_in_unused_declarations_are_rejected() {
            let bound = schema();
            let foreign = schema();
            let input = program(
                vec![
                    function(0, vec![], vec![], Type::Unit, vec![]),
                    function(
                        1,
                        vec![],
                        vec![local(3, Type::Named(foreign.type_id(41).unwrap()))],
                        Type::Unit,
                        vec![],
                    ),
                ],
                Some(bound),
            );
            assert_kind(
                &input,
                TypedLoweringErrorKind::TypeBinding {
                    error: TypeBindingError::ForeignSchema,
                },
            );
        }

        #[test]
        fn nominal_annotation_without_schema_is_rejected() {
            let schema = schema();
            let mut value = literal(Type::Int);
            value.ty = Type::Named(schema.type_id(41).unwrap());
            assert_kind(
                &unit(vec![expression(value)]),
                TypedLoweringErrorKind::TypeBinding {
                    error: TypeBindingError::MissingSchema,
                },
            );
        }

        #[test]
        fn all_literal_kinds_check_their_annotations_even_when_popped() {
            for mut value in [
                literal(Type::String),
                literal(Type::Bool),
                literal(Type::Int),
            ] {
                value.ty = if value.ty == Type::Bool {
                    Type::Int
                } else {
                    Type::Bool
                };
                assert_kind(
                    &unit(vec![expression(value)]),
                    TypedLoweringErrorKind::AnnotationMismatch,
                );
            }
            let schema = schema();
            let mut value = literal(Type::Int);
            value.ty = Type::Named(schema.type_id(41).unwrap());
            assert_kind(
                &program(
                    vec![function(
                        0,
                        vec![],
                        vec![],
                        Type::Unit,
                        vec![expression(value)],
                    )],
                    Some(schema),
                ),
                TypedLoweringErrorKind::AnnotationMismatch,
            );
        }

        #[test]
        fn parameter_and_local_annotations_match_the_declarations() {
            for value in [
                TypedExpr::parameter(span(), ParameterId::new(7), Type::Bool),
                TypedExpr::local(span(), LocalId::new(9), Type::Bool),
            ] {
                let worker = function(
                    1,
                    vec![parameter(7, Type::Int)],
                    vec![local(9, Type::Int)],
                    Type::Unit,
                    vec![expression(value)],
                );
                assert_kind(
                    &program(
                        vec![function(0, vec![], vec![], Type::Unit, vec![]), worker],
                        None,
                    ),
                    TypedLoweringErrorKind::AnnotationMismatch,
                );
            }
        }

        #[test]
        fn unknown_parameter_and_local_references_are_checked() {
            assert_kind(
                &unit(vec![expression(TypedExpr::parameter(
                    span(),
                    ParameterId::new(7),
                    Type::Int,
                ))]),
                TypedLoweringErrorKind::UnknownParameter,
            );
            assert_kind(
                &unit(vec![expression(TypedExpr::local(
                    span(),
                    LocalId::new(9),
                    Type::Int,
                ))]),
                TypedLoweringErrorKind::UnknownLocal,
            );
        }

        #[test]
        fn user_calls_check_target_arity_arguments_and_result_annotation() {
            let target = function(
                8,
                vec![parameter(4, Type::Int)],
                vec![],
                Type::Int,
                vec![ret(TypedExpr::parameter(
                    span(),
                    ParameterId::new(4),
                    Type::Int,
                ))],
            );
            for (id, arguments, ty, expected) in [
                (
                    99,
                    vec![],
                    Type::Int,
                    TypedLoweringErrorKind::UnknownCallTarget,
                ),
                (
                    8,
                    vec![],
                    Type::Int,
                    TypedLoweringErrorKind::InvalidCallArity,
                ),
                (
                    8,
                    vec![literal(Type::Bool)],
                    Type::Int,
                    TypedLoweringErrorKind::OperandTypeMismatch,
                ),
                (
                    8,
                    vec![literal(Type::Int)],
                    Type::Bool,
                    TypedLoweringErrorKind::AnnotationMismatch,
                ),
            ] {
                let call = TypedExpr::call_with_type(
                    span(),
                    ty,
                    CallTarget::Function(HirFunctionId::new(id)),
                    arguments,
                );
                assert_kind(
                    &program(
                        vec![
                            function(0, vec![], vec![], Type::Unit, vec![expression(call)]),
                            target.clone(),
                        ],
                        None,
                    ),
                    expected,
                );
            }
        }

        #[test]
        fn builtin_calls_check_arity_input_and_unit_annotation() {
            assert_kind(
                &unit(vec![expression(builtin(Builtin::Assert, vec![]))]),
                TypedLoweringErrorKind::InvalidCallArity,
            );
            assert_kind(
                &unit(vec![expression(builtin(
                    Builtin::Assert,
                    vec![literal(Type::Int)],
                ))]),
                TypedLoweringErrorKind::OperandTypeMismatch,
            );
            let mut call = builtin(Builtin::Print, vec![literal(Type::String)]);
            call.ty = Type::String;
            assert_kind(
                &unit(vec![expression(call)]),
                TypedLoweringErrorKind::AnnotationMismatch,
            );
            assert_kind(
                &unit(vec![expression(builtin(
                    Builtin::Println,
                    vec![literal(Type::OptionInt)],
                ))]),
                TypedLoweringErrorKind::OperandTypeMismatch,
            );
        }

        #[test]
        fn stdlib_calls_check_arity_each_input_and_result_annotation() {
            assert_kind(
                &unit(vec![expression(stdlib(
                    StdlibFunction::StringConcat,
                    vec![],
                ))]),
                TypedLoweringErrorKind::InvalidCallArity,
            );
            for arguments in [
                vec![literal(Type::Bool), literal(Type::String)],
                vec![literal(Type::String), literal(Type::Int)],
            ] {
                assert_kind(
                    &unit(vec![expression(stdlib(
                        StdlibFunction::StringConcat,
                        arguments,
                    ))]),
                    TypedLoweringErrorKind::OperandTypeMismatch,
                );
            }
            let mut call = stdlib(StdlibFunction::StringLength, vec![literal(Type::String)]);
            call.ty = Type::Bool;
            assert_kind(
                &unit(vec![expression(call)]),
                TypedLoweringErrorKind::AnnotationMismatch,
            );
        }

        #[test]
        fn unary_and_binary_check_both_annotations_and_operands() {
            let mut negate = TypedExpr::unary(span(), UnaryOperator::Negate, literal(Type::Int));
            negate.ty = Type::Bool;
            assert_kind(
                &unit(vec![expression(negate)]),
                TypedLoweringErrorKind::AnnotationMismatch,
            );
            assert_kind(
                &unit(vec![expression(TypedExpr::unary(
                    span(),
                    UnaryOperator::Negate,
                    literal(Type::Bool),
                ))]),
                TypedLoweringErrorKind::OperandTypeMismatch,
            );
            let mut add = TypedExpr::binary(
                span(),
                BinaryOperator::Add,
                literal(Type::Int),
                literal(Type::Int),
            );
            add.ty = Type::Bool;
            assert_kind(
                &unit(vec![expression(add)]),
                TypedLoweringErrorKind::AnnotationMismatch,
            );
            for (left, right) in [(Type::Bool, Type::Int), (Type::Int, Type::String)] {
                assert_kind(
                    &unit(vec![expression(TypedExpr::binary(
                        span(),
                        BinaryOperator::Add,
                        literal(left),
                        literal(right),
                    ))]),
                    TypedLoweringErrorKind::OperandTypeMismatch,
                );
            }
        }

        #[test]
        fn try_checks_annotation_container_and_enclosing_return() {
            let mut bad_annotation = TypedExpr::try_unwrap(span(), literal(Type::OptionInt));
            bad_annotation.ty = Type::Bool;
            let worker = function(
                1,
                vec![],
                vec![],
                Type::OptionInt,
                vec![expression(bad_annotation)],
            );
            assert_kind(
                &program(
                    vec![function(0, vec![], vec![], Type::Unit, vec![]), worker],
                    None,
                ),
                TypedLoweringErrorKind::AnnotationMismatch,
            );
            assert_kind(
                &unit(vec![expression(TypedExpr::try_unwrap(
                    span(),
                    literal(Type::Int),
                ))]),
                TypedLoweringErrorKind::InvalidTryContainer,
            );
            assert_kind(
                &unit(vec![expression(TypedExpr::try_unwrap(
                    span(),
                    literal(Type::ResultInt),
                ))]),
                TypedLoweringErrorKind::InvalidTryReturn,
            );
        }

        #[test]
        fn return_after_hir_is_checked_before_dead_code_removal() {
            let mut bad = literal(Type::Int);
            bad.ty = Type::String;
            let input = unit(vec![
                ret(builtin(Builtin::Assert, vec![literal(Type::Bool)])),
                expression(bad),
            ]);
            assert_kind(&input, TypedLoweringErrorKind::AnnotationMismatch);
        }

        #[test]
        fn unused_function_and_false_branch_hir_are_both_checked() {
            let mut bad = literal(Type::Int);
            bad.ty = Type::String;
            let worker = function(1, vec![], vec![], Type::Unit, vec![expression(bad.clone())]);
            assert_kind(
                &program(
                    vec![function(0, vec![], vec![], Type::Unit, vec![]), worker],
                    None,
                ),
                TypedLoweringErrorKind::AnnotationMismatch,
            );
            let input = unit(vec![TypedStmt::conditional(
                span(),
                TypedExpr::boolean(span(), false),
                block(vec![expression(bad)]),
                None,
            )]);
            assert_kind(&input, TypedLoweringErrorKind::AnnotationMismatch);
        }

        #[test]
        fn loop_body_and_conditions_are_checked_without_reachability_shortcuts() {
            assert_kind(
                &unit(vec![TypedStmt::loop_stmt(
                    span(),
                    literal(Type::Int),
                    block(vec![]),
                )]),
                TypedLoweringErrorKind::OperandTypeMismatch,
            );
            let mut bad = literal(Type::Int);
            bad.ty = Type::Bool;
            assert_kind(
                &unit(vec![TypedStmt::loop_stmt(
                    span(),
                    TypedExpr::boolean(span(), false),
                    block(vec![expression(bad)]),
                )]),
                TypedLoweringErrorKind::AnnotationMismatch,
            );
        }

        #[test]
        fn duplicate_parameter_and_local_ids_are_rejected() {
            let worker = function(
                1,
                vec![parameter(5, Type::Int), parameter(5, Type::Int)],
                vec![],
                Type::Unit,
                vec![],
            );
            assert_kind(
                &program(
                    vec![function(0, vec![], vec![], Type::Unit, vec![]), worker],
                    None,
                ),
                TypedLoweringErrorKind::DuplicateParameter,
            );
            let main = function(
                0,
                vec![],
                vec![local(5, Type::Int), local(5, Type::Int)],
                Type::Unit,
                vec![],
            );
            assert_kind(
                &program(vec![main], None),
                TypedLoweringErrorKind::DuplicateLocal,
            );
        }

        #[test]
        fn unit_is_forbidden_in_unused_parameter_and_local_slots() {
            for (parameters, locals) in [
                (vec![parameter(2, Type::Unit)], vec![]),
                (vec![], vec![local(2, Type::Unit)]),
            ] {
                let worker = function(1, parameters, locals, Type::Unit, vec![]);
                assert_kind(
                    &program(
                        vec![function(0, vec![], vec![], Type::Unit, vec![]), worker],
                        None,
                    ),
                    TypedLoweringErrorKind::UnitValueSlot,
                );
            }
        }

        #[test]
        fn entry_arity_and_default_export_references_are_checked() {
            assert_kind(
                &program(
                    vec![function(
                        0,
                        vec![parameter(1, Type::Int)],
                        vec![],
                        Type::Unit,
                        vec![],
                    )],
                    None,
                ),
                TypedLoweringErrorKind::InvalidEntryArity,
            );
            let mut input = unit(vec![]);
            input.modules[0].default_export = Some(HirFunctionId::new(99));
            assert_kind(&input, TypedLoweringErrorKind::InvalidModuleExport);
        }

        #[test]
        fn let_references_and_return_types_are_checked() {
            assert_kind(
                &unit(vec![TypedStmt::let_binding(
                    span(),
                    LocalId::new(1),
                    literal(Type::Int),
                )]),
                TypedLoweringErrorKind::UnknownLocal,
            );
            let main = function(
                0,
                vec![],
                vec![local(1, Type::String)],
                Type::Unit,
                vec![TypedStmt::let_binding(
                    span(),
                    LocalId::new(1),
                    literal(Type::Int),
                )],
            );
            assert_kind(
                &program(vec![main], None),
                TypedLoweringErrorKind::OperandTypeMismatch,
            );
            assert_kind(
                &unit(vec![ret(literal(Type::Int))]),
                TypedLoweringErrorKind::InvalidReturn,
            );
        }

        #[test]
        fn stray_break_and_continue_are_rejected_even_after_return() {
            for (statement, expected) in [
                (
                    TypedStmt::break_stmt(span()),
                    TypedLoweringErrorKind::BreakOutsideLoop,
                ),
                (
                    TypedStmt::continue_stmt(span()),
                    TypedLoweringErrorKind::ContinueOutsideLoop,
                ),
            ] {
                assert_kind(
                    &unit(vec![
                        ret(builtin(Builtin::Assert, vec![literal(Type::Bool)])),
                        statement,
                    ]),
                    expected,
                );
            }
        }

        #[test]
        fn structural_validation_checks_all_module_function_relationships() {
            let base = unit(vec![]);
            let mut cases = Vec::new();
            let mut value = base.clone();
            value.modules.push(value.modules[0].clone());
            cases.push((
                value,
                TypedProgramValidationError::DuplicateModuleId {
                    module: ModuleId::new(0),
                },
            ));
            let mut value = base.clone();
            value.functions.push(value.functions[0].clone());
            cases.push((
                value,
                TypedProgramValidationError::DuplicateFunctionId {
                    function: HirFunctionId::new(0),
                },
            ));
            let mut value = base.clone();
            value.entry = HirFunctionId::new(50);
            cases.push((
                value,
                TypedProgramValidationError::MissingEntry {
                    entry: HirFunctionId::new(50),
                },
            ));
            let mut value = base.clone();
            value.modules[0].functions.push(HirFunctionId::new(0));
            cases.push((
                value,
                TypedProgramValidationError::DuplicateModuleFunctionId {
                    module: ModuleId::new(0),
                    function: HirFunctionId::new(0),
                },
            ));
            let mut value = base.clone();
            value.modules[0].functions.push(HirFunctionId::new(50));
            cases.push((
                value,
                TypedProgramValidationError::MissingModuleFunction {
                    module: ModuleId::new(0),
                    function: HirFunctionId::new(50),
                },
            ));
            let mut value = base.clone();
            value.functions[0].module = ModuleId::new(1);
            cases.push((
                value,
                TypedProgramValidationError::ModuleFunctionMismatch {
                    module: ModuleId::new(0),
                    function: HirFunctionId::new(0),
                    declared_module: ModuleId::new(1),
                },
            ));
            let mut value = base.clone();
            value.modules[0].functions.clear();
            value.functions[0].module = ModuleId::new(50);
            cases.push((
                value,
                TypedProgramValidationError::MissingFunctionModule {
                    function: HirFunctionId::new(0),
                    module: ModuleId::new(50),
                },
            ));
            let mut value = base;
            value.modules[0].functions.clear();
            cases.push((
                value,
                TypedProgramValidationError::FunctionMissingFromModule {
                    function: HirFunctionId::new(0),
                    module: ModuleId::new(0),
                },
            ));
            for (input, error) in cases {
                assert_kind(&input, TypedLoweringErrorKind::InvalidStructure { error });
            }
        }

        #[test]
        fn sparse_function_and_parameter_ids_are_remapped_by_declaration_order() {
            let call = TypedExpr::call_with_type(
                span(),
                Type::Int,
                CallTarget::Function(HirFunctionId::new(90)),
                vec![literal(Type::Int)],
            );
            let worker = function(
                90,
                vec![parameter(77, Type::Int)],
                vec![],
                Type::Int,
                vec![ret(TypedExpr::parameter(
                    span(),
                    ParameterId::new(77),
                    Type::Int,
                ))],
            );
            let raw = prepared(&program(
                vec![
                    function(0, vec![], vec![], Type::Unit, vec![expression(call)]),
                    worker,
                ],
                None,
            ));
            assert!(
                matches!(raw.functions[0].instructions[1], Instruction::Call { target, argc: 1, .. } if target == FunctionId::new(1))
            );
            assert!(matches!(
                raw.functions[1].instructions[0],
                Instruction::LoadParam { index: 0, .. }
            ));
        }

        #[test]
        fn empty_bound_schema_is_preserved_for_scalar_programs() {
            let schema = Schema::validate(
                &[],
                &SchemaLimits {
                    max_declarations: 0,
                    max_fields_per_struct: 0,
                    max_variants_per_enum: 0,
                    max_payloads_per_variant: 0,
                    max_total_members: 0,
                    max_name_bytes: 0,
                    max_total_name_bytes: 0,
                    max_depth: 0,
                    max_validation_work: 100,
                },
            )
            .unwrap();
            let raw = prepared(&program(
                vec![function(0, vec![], vec![], Type::Unit, vec![])],
                Some(schema.clone()),
            ));
            assert_eq!(raw.schema(), Some(&schema));
        }

        #[test]
        fn pruning_relocates_the_conditional_target_after_a_return() {
            let input = unit(vec![
                TypedStmt::conditional(
                    span(),
                    literal(Type::Bool),
                    block(vec![ret(builtin(
                        Builtin::Assert,
                        vec![literal(Type::Bool)],
                    ))]),
                    Some(block(vec![expression(literal(Type::Int))])),
                ),
                expression(literal(Type::Bool)),
            ]);
            let raw = prepared(&input);
            let instructions = &raw.functions[0].instructions;
            assert_eq!(instructions.len(), 10);
            assert!(matches!(
                instructions[1],
                Instruction::JumpIfFalse { target: 5, .. }
            ));
            assert!(!instructions
                .iter()
                .any(|instruction| matches!(instruction, Instruction::Jump { .. })));
            assert!(matches!(instructions[4], Instruction::Return { .. }));
            assert!(matches!(
                instructions[5],
                Instruction::ConstInt { value: 3, .. }
            ));
        }

        #[test]
        fn return_after_code_is_removed_after_its_annotations_were_checked() {
            let input = unit(vec![
                ret(builtin(Builtin::Assert, vec![literal(Type::Bool)])),
                expression(TypedExpr::string(span(), "discarded")),
            ]);
            let raw = prepared(&input);
            assert_eq!(raw.functions[0].instructions.len(), 3);
            assert!(!raw.functions[0]
                .instructions
                .iter()
                .any(|instruction| matches!(instruction, Instruction::ConstString { .. })));
        }

        #[test]
        fn nested_break_continue_tails_and_loop_jumps_are_compacted() {
            let input = unit(vec![
                TypedStmt::loop_stmt(
                    span(),
                    TypedExpr::boolean(span(), true),
                    block(vec![
                        TypedStmt::conditional(
                            span(),
                            literal(Type::Bool),
                            block(vec![TypedStmt::break_stmt(span())]),
                            Some(block(vec![TypedStmt::continue_stmt(span())])),
                        ),
                        expression(TypedExpr::string(span(), "discarded")),
                    ]),
                ),
                expression(literal(Type::Int)),
            ]);
            let raw = prepared(&input);
            let instructions = &raw.functions[0].instructions;
            assert_eq!(instructions.len(), 7);
            assert!(matches!(
                instructions[1],
                Instruction::JumpIfFalse { target: 3, .. }
            ));
            assert!(matches!(
                instructions[2],
                Instruction::Jump { target: 4, .. }
            ));
            assert!(matches!(
                instructions[3],
                Instruction::Jump { target: 0, .. }
            ));
        }

        #[test]
        fn literal_true_loop_with_return_has_no_false_edge_or_dead_back_jump() {
            let input = program(
                vec![function(
                    0,
                    vec![],
                    vec![],
                    Type::Int,
                    vec![TypedStmt::loop_stmt(
                        span(),
                        TypedExpr::boolean(span(), true),
                        block(vec![ret(literal(Type::Int))]),
                    )],
                )],
                None,
            );
            let raw = prepared(&input);
            assert_eq!(
                raw.functions[0].instructions,
                vec![
                    Instruction::ConstInt {
                        value: 3,
                        span: span()
                    },
                    Instruction::ReturnValue { span: span() }
                ]
            );
        }

        #[test]
        fn nonconstant_and_false_loop_exits_cannot_fall_out_of_value_functions() {
            for condition in [
                TypedExpr::boolean(span(), false),
                TypedExpr::binary(
                    span(),
                    BinaryOperator::Equal,
                    literal(Type::Int),
                    literal(Type::Int),
                ),
            ] {
                let input = program(
                    vec![function(
                        0,
                        vec![],
                        vec![],
                        Type::Int,
                        vec![TypedStmt::loop_stmt(
                            span(),
                            condition,
                            block(vec![ret(literal(Type::Int))]),
                        )],
                    )],
                    None,
                );
                assert_kind(&input, TypedLoweringErrorKind::Fallthrough);
            }
        }

        #[test]
        fn stable_infinite_loop_is_preparable_without_a_return_or_termination_claim() {
            let input = program(
                vec![function(
                    0,
                    vec![],
                    vec![],
                    Type::Int,
                    vec![TypedStmt::loop_stmt(
                        span(),
                        TypedExpr::boolean(span(), true),
                        block(vec![]),
                    )],
                )],
                None,
            );
            let raw = prepared(&input);
            assert_eq!(
                raw.functions[0].instructions,
                vec![Instruction::Jump {
                    target: 0,
                    span: span()
                }]
            );
        }

        #[test]
        fn both_value_return_branches_prepare_and_tail_fallthrough_is_rejected() {
            let conditional = TypedStmt::conditional(
                span(),
                literal(Type::Bool),
                block(vec![ret(literal(Type::Int))]),
                Some(block(vec![ret(literal(Type::Int))])),
            );
            prepared(&program(
                vec![function(0, vec![], vec![], Type::Int, vec![conditional])],
                None,
            ));
            assert_kind(
                &program(
                    vec![function(
                        0,
                        vec![],
                        vec![],
                        Type::Int,
                        vec![expression(literal(Type::Int))],
                    )],
                    None,
                ),
                TypedLoweringErrorKind::Fallthrough,
            );
        }

        #[test]
        fn fixed_container_try_preserves_a_nonempty_success_prefix() {
            for (container_type, constructor) in [
                (Type::OptionInt, StdlibFunction::OptionSomeInt),
                (Type::ResultInt, StdlibFunction::ResultOkInt),
            ] {
                let sum = TypedExpr::binary(
                    span(),
                    BinaryOperator::Add,
                    literal(Type::Int),
                    TypedExpr::try_unwrap(
                        span(),
                        TypedExpr::parameter(span(), ParameterId::new(5), container_type.clone()),
                    ),
                );
                let worker = function(
                    1,
                    vec![parameter(5, container_type.clone())],
                    vec![],
                    container_type,
                    vec![ret(stdlib(constructor, vec![sum]))],
                );
                let raw = prepared(&program(
                    vec![function(0, vec![], vec![], Type::Unit, vec![]), worker],
                    None,
                ));
                assert!(matches!(
                    raw.functions[1].instructions[2],
                    Instruction::TryOptionInt { .. } | Instruction::TryResultInt { .. }
                ));
            }
        }

        #[test]
        fn every_existing_stdlib_family_lowers_to_preparable_instructions() {
            let functions = [
                StdlibFunction::StringIsEmpty,
                StdlibFunction::PathIsAbsolute,
                StdlibFunction::StringConcat,
                StdlibFunction::StringContains,
                StdlibFunction::OptionSomeInt,
                StdlibFunction::OptionNoneInt,
                StdlibFunction::OptionUnwrapOrInt,
                StdlibFunction::OptionIsSomeInt,
                StdlibFunction::ResultOkInt,
                StdlibFunction::ResultErrInt,
                StdlibFunction::ResultUnwrapOrInt,
                StdlibFunction::ResultIsOkInt,
                StdlibFunction::ResultErrorOrInt,
                StdlibFunction::IntCheckedDivide,
                StdlibFunction::StringLength,
                StdlibFunction::StringCharAt,
                StdlibFunction::StringFromChar,
                StdlibFunction::StringWithCharAt,
                StdlibFunction::IntFromString,
                StdlibFunction::StringEquals,
                StdlibFunction::IntToString,
                StdlibFunction::InputLine,
            ];
            let mut body = Vec::new();
            for function in functions {
                let arguments = (0..function.arity())
                    .map(|index| literal(function.argument_type(index).unwrap()))
                    .collect();
                body.push(expression(stdlib(function, arguments)));
            }
            prepared(&unit(body));
        }

        #[test]
        fn all_arithmetic_comparison_and_builtin_operations_prepare() {
            let mut body = vec![expression(TypedExpr::unary(
                span(),
                UnaryOperator::Negate,
                literal(Type::Int),
            ))];
            for operator in [
                BinaryOperator::Multiply,
                BinaryOperator::Divide,
                BinaryOperator::Add,
                BinaryOperator::Subtract,
                BinaryOperator::LessThan,
                BinaryOperator::LessOrEqual,
                BinaryOperator::GreaterThan,
                BinaryOperator::GreaterOrEqual,
                BinaryOperator::Equal,
                BinaryOperator::NotEqual,
            ] {
                body.push(expression(TypedExpr::binary(
                    span(),
                    operator,
                    literal(Type::Int),
                    literal(Type::Int),
                )));
            }
            body.extend([
                expression(builtin(Builtin::Print, vec![literal(Type::String)])),
                expression(builtin(Builtin::Println, vec![literal(Type::Int)])),
                expression(builtin(Builtin::Assert, vec![literal(Type::Bool)])),
            ]);
            prepared(&unit(body));
        }

        #[test]
        fn function_limit_is_exact_and_counts_unused_functions() {
            let input = program(
                vec![
                    function(0, vec![], vec![], Type::Unit, vec![]),
                    function(1, vec![], vec![], Type::Unit, vec![]),
                ],
                None,
            );
            let mut limits = options();
            limits.max_functions = 2;
            lower_typed_program_for_preparation(&input, &limits).unwrap();
            limits.max_functions = 1;
            assert_limit(&input, &limits, TypedLoweringLimitKind::Functions);
        }

        #[test]
        fn instruction_limit_counts_pruned_instructions_and_fallback_return() {
            let input = unit(vec![
                ret(builtin(Builtin::Assert, vec![literal(Type::Bool)])),
                expression(literal(Type::String)),
            ]);
            let mut limits = options();
            limits.max_instructions = 6;
            assert_eq!(
                lower_typed_program_for_preparation(&input, &limits)
                    .unwrap()
                    .functions[0]
                    .instructions
                    .len(),
                3
            );
            limits.max_instructions = 5;
            assert_limit(&input, &limits, TypedLoweringLimitKind::Instructions);
        }

        #[test]
        fn type_slot_limit_includes_every_return_parameter_and_unused_local() {
            let input = program(
                vec![
                    function(0, vec![], vec![], Type::Unit, vec![]),
                    function(
                        1,
                        vec![parameter(1, Type::String), parameter(2, Type::Bool)],
                        vec![local(5, Type::Int)],
                        Type::Unit,
                        vec![],
                    ),
                ],
                None,
            );
            let mut limits = options();
            limits.max_type_slots = 5;
            lower_typed_program_for_preparation(&input, &limits).unwrap();
            limits.max_type_slots = 4;
            assert_limit(&input, &limits, TypedLoweringLimitKind::TypeSlots);
        }

        #[test]
        fn text_limit_counts_utf8_bytes_names_and_pruned_literals() {
            let input = unit(vec![
                ret(builtin(Builtin::Assert, vec![literal(Type::Bool)])),
                expression(literal(Type::String)),
            ]);
            let mut limits = options();
            limits.max_text_bytes = 6; // four-byte name plus two-byte literal
            lower_typed_program_for_preparation(&input, &limits).unwrap();
            limits.max_text_bytes = 5;
            assert_limit(&input, &limits, TypedLoweringLimitKind::TextBytes);
        }

        fn minimum_budget(input: &TypedProgram, kind: TypedLoweringLimitKind) -> u64 {
            let base = options();
            let mut high = match kind {
                TypedLoweringLimitKind::PendingNodes => base.max_pending_nodes as u64,
                TypedLoweringLimitKind::WorkspaceBytes => base.max_workspace_bytes,
                TypedLoweringLimitKind::Work => base.max_work,
                _ => panic!("not a measured budget"),
            };
            let mut low = 0;
            lower_typed_program_for_preparation(input, &base).unwrap();
            while low < high {
                let middle = low + (high - low) / 2;
                let mut limits = base;
                match kind {
                    TypedLoweringLimitKind::PendingNodes => {
                        limits.max_pending_nodes = middle as usize
                    }
                    TypedLoweringLimitKind::WorkspaceBytes => limits.max_workspace_bytes = middle,
                    TypedLoweringLimitKind::Work => limits.max_work = middle,
                    _ => unreachable!(),
                }
                match lower_typed_program_for_preparation(input, &limits) {
                    Ok(_) => high = middle,
                    Err(BytecodeLoweringError::Typed {
                        kind: TypedLoweringErrorKind::LimitExceeded { kind: found },
                        ..
                    }) if found == kind => low = middle + 1,
                    error => panic!("unexpected boundary outcome: {error:?}"),
                }
            }
            low
        }

        fn nested_input(depth: usize) -> TypedProgram {
            let mut value = literal(Type::Int);
            for _ in 0..depth {
                value = TypedExpr::unary(span(), UnaryOperator::Negate, value);
            }
            unit(vec![expression(value)])
        }

        #[test]
        fn pending_limit_is_measured_at_its_exact_required_boundary() {
            let input = nested_input(12);
            let required = minimum_budget(&input, TypedLoweringLimitKind::PendingNodes);
            assert!(required > 1);
            let mut limits = options();
            limits.max_pending_nodes = required as usize;
            lower_typed_program_for_preparation(&input, &limits).unwrap();
            limits.max_pending_nodes -= 1;
            assert_limit(&input, &limits, TypedLoweringLimitKind::PendingNodes);
        }

        #[test]
        fn workspace_limit_is_measured_at_its_exact_cumulative_boundary() {
            let input = nested_input(4);
            let required = minimum_budget(&input, TypedLoweringLimitKind::WorkspaceBytes);
            assert!(required > 0);
            let mut limits = options();
            limits.max_workspace_bytes = required;
            lower_typed_program_for_preparation(&input, &limits).unwrap();
            limits.max_workspace_bytes -= 1;
            assert_limit(&input, &limits, TypedLoweringLimitKind::WorkspaceBytes);
        }

        #[test]
        fn work_limit_is_exact_and_failed_calls_do_not_mutate_input() {
            let input = nested_input(4);
            let before = input.clone();
            let required = minimum_budget(&input, TypedLoweringLimitKind::Work);
            let mut limits = options();
            limits.max_work = required;
            lower_typed_program_for_preparation(&input, &limits).unwrap();
            limits.max_work -= 1;
            assert_limit(&input, &limits, TypedLoweringLimitKind::Work);
            assert_eq!(input, before);
            lower_typed_program_for_preparation(&input, &options()).unwrap();
        }

        #[test]
        fn text_copy_work_grows_with_bytes_for_identical_hir_node_counts() {
            let short = unit(vec![expression(TypedExpr::string(span(), "a"))]);
            let long = unit(vec![expression(TypedExpr::string(span(), "界界界"))]);
            assert!(
                minimum_budget(&long, TypedLoweringLimitKind::Work)
                    > minimum_budget(&short, TypedLoweringLimitKind::Work)
            );
        }

        #[test]
        fn lookups_are_charged_for_actual_search_distance() {
            let parameters = vec![
                parameter(10, Type::Int),
                parameter(20, Type::Int),
                parameter(30, Type::Int),
            ];
            let make = |id| {
                program(
                    vec![
                        function(0, vec![], vec![], Type::Unit, vec![]),
                        function(
                            1,
                            parameters.clone(),
                            vec![],
                            Type::Int,
                            vec![ret(TypedExpr::parameter(
                                span(),
                                ParameterId::new(id),
                                Type::Int,
                            ))],
                        ),
                    ],
                    None,
                )
            };
            assert!(
                minimum_budget(&make(30), TypedLoweringLimitKind::Work)
                    > minimum_budget(&make(10), TypedLoweringLimitKind::Work)
            );
        }

        #[test]
        fn explicit_tasks_handle_nested_hir_without_recursive_helpers() {
            let raw = prepared(&nested_input(96));
            assert_eq!(raw.functions[0].instructions.len(), 99);
        }

        #[test]
        fn checked_counter_and_allocation_arithmetic_reject_overflow() {
            let mut limits = options();
            limits.max_work = u64::MAX;
            limits.max_workspace_bytes = u64::MAX;
            let mut meter = Meter::new(&limits);
            meter.work = u64::MAX;
            assert!(matches!(
                meter.charge(1),
                Err(BytecodeLoweringError::Typed {
                    kind: TypedLoweringErrorKind::ArithmeticOverflow,
                    ..
                })
            ));
            meter.work = 0;
            meter.workspace_bytes = u64::MAX;
            assert!(matches!(
                meter.workspace::<u8>(1),
                Err(BytecodeLoweringError::Typed {
                    kind: TypedLoweringErrorKind::ArithmeticOverflow,
                    ..
                })
            ));
            meter.workspace_bytes = 0;
            let too_many_words = (isize::MAX as usize / size_of::<u64>()) + 1;
            assert!(matches!(
                meter.workspace::<u64>(too_many_words),
                Err(BytecodeLoweringError::Typed {
                    kind: TypedLoweringErrorKind::ArithmeticOverflow,
                    ..
                })
            ));
            assert!(matches!(
                meter.workspace::<u64>(usize::MAX),
                Err(BytecodeLoweringError::Typed {
                    kind: TypedLoweringErrorKind::ArithmeticOverflow,
                    ..
                })
            ));
            meter.instructions = usize::MAX;
            assert!(matches!(
                meter.emit(&mut Vec::new(), Instruction::Return { span: span() }),
                Err(BytecodeLoweringError::Typed {
                    kind: TypedLoweringErrorKind::ArithmeticOverflow,
                    ..
                })
            ));
            meter.type_slots = usize::MAX;
            assert!(matches!(
                meter.signature_slots(&function(0, vec![], vec![], Type::Unit, vec![])),
                Err(BytecodeLoweringError::Typed {
                    kind: TypedLoweringErrorKind::ArithmeticOverflow,
                    ..
                })
            ));
            meter.text_bytes = usize::MAX;
            assert!(matches!(
                meter.string("x"),
                Err(BytecodeLoweringError::Typed {
                    kind: TypedLoweringErrorKind::ArithmeticOverflow,
                    ..
                })
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyi_diagnostics::SourceId;
    use lyi_hir::FunctionId as HirFunctionId;
    use lyi_hir::{ModuleId, ParameterId, TypedModule, TypedParameter};

    fn span() -> Span {
        Span::empty(SourceId::new(0), 0)
    }

    fn unit_main(body: Vec<TypedStmt>) -> TypedProgram {
        let module = TypedModule::new(
            ModuleId::new(0),
            "main",
            "src/main.lyi",
            vec![HirFunctionId::new(0)],
            None,
        );
        let function = TypedFunction::new(
            HirFunctionId::new(0),
            ModuleId::new(0),
            "main",
            span(),
            Vec::new(),
            Type::Unit,
            body,
        );
        TypedProgram::new(HirFunctionId::new(0), vec![module], vec![function])
    }

    #[test]
    fn simple_print_program_lowers_to_expected_instructions() {
        let program = unit_main(vec![TypedStmt::expression(TypedExpr::call(
            span(),
            CallTarget::Builtin(Builtin::Println),
            vec![TypedExpr::string(span(), "hi")],
        ))]);
        let bytecode = lower_typed_program(&program).expect("lowering succeeds");
        assert_eq!(bytecode.functions.len(), 1);
        assert!(matches!(
            bytecode.functions[0].instructions.as_slice(),
            [
                Instruction::ConstString { .. },
                Instruction::Println { .. },
                Instruction::Return { .. }
            ]
        ));
        assert!(bytecode.validate().is_ok());
    }

    #[test]
    fn loop_lowers_condition_twice_with_backward_jump_and_break_exit() {
        // while true { break }
        let body = vec![TypedStmt::break_stmt(span())];
        let program = unit_main(vec![TypedStmt::loop_stmt(
            span(),
            TypedExpr::boolean(span(), true),
            lyi_hir::TypedBlock::new(span(), body),
        )]);
        let bytecode = lower_typed_program(&program).expect("lowering succeeds");
        assert!(matches!(
            bytecode.functions[0].instructions.as_slice(),
            [
                Instruction::ConstBool { value: true, .. },
                Instruction::JumpIfFalse { target: 4, .. },
                Instruction::Jump { target: 4, .. }, // break exit (backpatched)
                Instruction::Jump { target: 0, .. }, // backward re-evaluation
                Instruction::Return { .. }
            ]
        ));
        assert!(bytecode.validate().is_ok());
    }

    #[test]
    fn break_outside_loop_is_rejected() {
        let program = unit_main(vec![TypedStmt::break_stmt(span())]);
        assert!(matches!(
            lower_typed_program(&program),
            Err(BytecodeLoweringError::BreakOutsideLoop { .. })
        ));
    }

    #[test]
    fn value_returning_function_requires_guaranteed_return() {
        let module = TypedModule::new(
            ModuleId::new(0),
            "main",
            "src/main.lyi",
            vec![HirFunctionId::new(0)],
            None,
        );
        let function = TypedFunction::new(
            HirFunctionId::new(0),
            ModuleId::new(0),
            "main",
            span(),
            Vec::new(),
            Type::Unit,
            vec![],
        );
        // Unit main falls through fine.
        assert!(lower_typed_program(&TypedProgram::new(
            HirFunctionId::new(0),
            vec![module],
            vec![function]
        ))
        .is_ok());

        let module = TypedModule::new(
            ModuleId::new(0),
            "m",
            "src/m.lyi",
            vec![HirFunctionId::new(0)],
            None,
        );
        let string_function = TypedFunction::new(
            HirFunctionId::new(0),
            ModuleId::new(0),
            "f",
            span(),
            Vec::new(),
            Type::String,
            vec![],
        );
        assert!(matches!(
            lower_typed_program(&TypedProgram::new(
                HirFunctionId::new(0),
                vec![module],
                vec![string_function]
            )),
            Err(BytecodeLoweringError::MissingReturnValue { .. })
        ));
    }

    #[test]
    fn try_requires_matching_function_return_container() {
        let module = TypedModule::new(
            ModuleId::new(0),
            "m",
            "src/m.lyi",
            vec![HirFunctionId::new(0)],
            None,
        );
        let parameter = TypedParameter::new(ParameterId::new(0), "value", span(), Type::OptionInt);
        let function = TypedFunction::with_locals(
            HirFunctionId::new(0),
            ModuleId::new(0),
            "f",
            span(),
            vec![parameter],
            vec![lyi_hir::TypedLocal::new(
                LocalId::new(0),
                "unwrapped",
                span(),
                Type::Int,
            )],
            Type::OptionInt,
            vec![
                TypedStmt::let_binding(
                    span(),
                    LocalId::new(0),
                    TypedExpr::try_unwrap(
                        span(),
                        TypedExpr::parameter(span(), ParameterId::new(0), Type::OptionInt),
                    ),
                ),
                TypedStmt::return_value(
                    span(),
                    TypedExpr::call_with_type(
                        span(),
                        Type::OptionInt,
                        CallTarget::Stdlib(StdlibFunction::OptionSomeInt),
                        vec![TypedExpr::integer(span(), 0)],
                    ),
                ),
            ],
        );
        let bytecode = lower_typed_program(&TypedProgram::new(
            HirFunctionId::new(0),
            vec![module],
            vec![function],
        ))
        .expect("matching container lowers");
        assert!(matches!(
            bytecode.functions[0].instructions.as_slice(),
            [
                Instruction::LoadParam { .. },
                Instruction::TryOptionInt { .. },
                Instruction::StoreLocal { .. },
                Instruction::ConstInt { .. },
                Instruction::OptionSomeInt { .. },
                Instruction::ReturnValue { .. },
            ]
        ));

        let module = TypedModule::new(
            ModuleId::new(0),
            "m",
            "src/m.lyi",
            vec![HirFunctionId::new(0)],
            None,
        );
        let mismatched = TypedFunction::new(
            HirFunctionId::new(0),
            ModuleId::new(0),
            "f",
            span(),
            vec![TypedParameter::new(
                ParameterId::new(0),
                "value",
                span(),
                Type::OptionInt,
            )],
            Type::Int,
            vec![TypedStmt::return_value(
                span(),
                TypedExpr::try_unwrap(
                    span(),
                    TypedExpr::parameter(span(), ParameterId::new(0), Type::OptionInt),
                ),
            )],
        );
        assert!(matches!(
            lower_typed_program(&TypedProgram::new(
                HirFunctionId::new(0),
                vec![module],
                vec![mismatched]
            )),
            Err(BytecodeLoweringError::TryReturnType { .. })
        ));
    }

    #[test]
    fn while_true_guaranteed_return_has_valid_targets_and_break_stays_reachable() {
        // Case 1: while true { return 1 } — no out-of-bounds JumpIfFalse past end of function.
        let module1 = TypedModule::new(
            ModuleId::new(0),
            "m",
            "src/m.lyi",
            vec![HirFunctionId::new(0)],
            None,
        );
        let fn1 = TypedFunction::new(
            HirFunctionId::new(0),
            ModuleId::new(0),
            "always_ret",
            span(),
            vec![],
            Type::Int,
            vec![TypedStmt::loop_stmt(
                span(),
                TypedExpr::boolean(span(), true),
                TypedBlock::new(
                    span(),
                    vec![TypedStmt::return_value(span(), TypedExpr::integer(span(), 1))],
                ),
            )],
        );
        let bc1 = lower_typed_program(&TypedProgram::new(
            HirFunctionId::new(0),
            vec![module1],
            vec![fn1],
        ))
        .expect("while true { return 1 } must lower cleanly");
        let len1 = bc1.functions[0].instructions.len();
        for inst in &bc1.functions[0].instructions {
            match *inst {
                Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. } => {
                    assert!(target < len1, "jump target {target} out of bounds {len1}");
                }
                _ => {}
            }
        }

        // Case 2: while true { if cond { break } return 1 } + return 2 — break exit MUST be preserved.
        let module2 = TypedModule::new(
            ModuleId::new(0),
            "m",
            "src/m.lyi",
            vec![HirFunctionId::new(0)],
            None,
        );
        let fn2 = TypedFunction::new(
            HirFunctionId::new(0),
            ModuleId::new(0),
            "break_or_ret",
            span(),
            vec![TypedParameter::new(
                ParameterId::new(0),
                "cond",
                span(),
                Type::Bool,
            )],
            Type::Int,
            vec![
                TypedStmt::loop_stmt(
                    span(),
                    TypedExpr::boolean(span(), true),
                    TypedBlock::new(
                        span(),
                        vec![
                            TypedStmt::conditional(
                                span(),
                                TypedExpr::parameter(span(), ParameterId::new(0), Type::Bool),
                                TypedBlock::new(span(), vec![TypedStmt::break_stmt(span())]),
                                None,
                            ),
                            TypedStmt::return_value(span(), TypedExpr::integer(span(), 1)),
                        ],
                    ),
                ),
                TypedStmt::return_value(span(), TypedExpr::integer(span(), 2)),
            ],
        );
        let bc2 = lower_typed_program(&TypedProgram::new(
            HirFunctionId::new(0),
            vec![module2],
            vec![fn2],
        ))
        .expect("while true with conditional break followed by return must lower cleanly");
        let len2 = bc2.functions[0].instructions.len();
        assert!(
            bc2.functions[0]
                .instructions
                .iter()
                .any(|i| matches!(i, Instruction::ConstInt { value: 2, .. })),
            "post-loop return 2 must remain reachable via break"
        );
        for inst in &bc2.functions[0].instructions {
            match *inst {
                Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. } => {
                    assert!(target < len2, "jump target {target} out of bounds {len2}");
                }
                _ => {}
            }
        }
    }
}
