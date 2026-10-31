#![forbid(unsafe_code)]

//! Qi semantic analysis and lowering to the shared typed IR.
//!
//! Pipeline: collect function signatures (one global namespace across all
//! `src/*.qi` modules) -> type bodies on demand with memoized return-type
//! inference (this is what admits recursion) -> build `lyi_hir::TypedProgram`.
//! qi owns none of the bytecode work: the CLI feeds the typed program to
//! `lyi_bytecode::lower_typed_program` and `lyi_vm::run` unchanged.

use std::collections::HashMap;

use lyi_diagnostics::Span;
use lyi_hir::{
    BinaryOperator, Builtin, CallTarget, FunctionId, LocalId, ModuleId, ParameterId, StdlibFunction,
    Type, TypedBlock, TypedExpr, TypedFunction, TypedLocal, TypedModule, TypedParameter,
    TypedProgram, TypedStmt, UnaryOperator,
};

use crate::ast::*;

/// Semantic failure converted later into one rendered diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticError {
    /// Stable qi code in the `QI4xxx` band.
    pub code: &'static str,
    /// Human-readable explanation.
    pub message: String,
    /// Offending byte range.
    pub span: Span,
}

/// Resolved signature of one qi function.
#[derive(Debug, Clone)]
struct FnSig {
    /// Function name; unique across the project namespace.
    name: String,
    /// Parameter types in declaration order.
    params: Vec<Type>,
    /// Annotated return type, when the source declared one.
    declared_return: Option<Type>,
}

/// Memo state for on-demand body typing and return-type inference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypedState {
    /// Not visited yet.
    Pending,
    /// Currently being typed; re-entry means a return-type inference cycle.
    InProgress,
    /// Body fully typed; return type recorded.
    Done(Type),
}

/// Semantic analyzer for one whole program.
struct Analyzer<'u> {
    /// All parsed units, in CLI-provided (sorted path) order.
    units: &'u [SourceUnit],
    /// One signature per global function, aligned with `all_decls`.
    signatures: Vec<FnSig>,
    /// Global declaration order: (unit index, function index in unit).
    decl_order: Vec<(usize, usize)>,
    /// Name -> global function index.
    by_name: HashMap<String, usize>,
    /// Memo for [`Analyzer::ensure_typed`].
    states: Vec<TypedState>,
    /// Typed functions in global order; filled as bodies complete.
    typed: Vec<Option<TypedFunction>>,
}

/// One resolved name inside a function scope.
#[derive(Debug, Clone, Copy)]
enum Binding {
    /// Function parameter slot.
    Param(ParameterId),
    /// Immutable `let` slot, allocated from the function-flat local table.
    Local(LocalId),
}

/// Per-function typing context.
struct FnContext {
    /// Resolved parameters in declaration order.
    params: Vec<TypedParameter>,
    /// Function-flat local table in source declaration order.
    locals: Vec<TypedLocal>,
    /// Next `LocalId` raw value.
    next_local: u32,
    /// Lexical scopes; scope 0 holds parameters.
    scopes: Vec<HashMap<String, (Binding, Type)>>,
    /// Inferred or declared return type; set on the first value return.
    return_type: Option<Type>,
    /// Nesting depth of `while`/`for` bodies currently being typed.
    loop_depth: usize,
}

/// Runs the full semantic pass and lowers to the shared typed program.
pub fn analyze_units(units: &[SourceUnit]) -> Result<TypedProgram, Vec<SemanticError>> {
    match Analyzer::new(units).and_then(|analyzer| analyzer.run()) {
        Ok(program) => Ok(program),
        Err(error) => Err(vec![error]),
    }
}

impl<'u> Analyzer<'u> {
    fn new(units: &'u [SourceUnit]) -> Result<Self, SemanticError> {
        let mut signatures = Vec::new();
        let mut decl_order = Vec::new();
        let mut by_name = HashMap::new();

        for (unit_index, unit) in units.iter().enumerate() {
            for (fn_index, decl) in unit.functions.iter().enumerate() {
                if is_reserved_name(&decl.name) {
                    return Err(SemanticError {
                        code: "QI4005",
                        message: format!(
                            "function name `{}` collides with a reserved builtin or standard-library name",
                            decl.name
                        ),
                        span: decl.name_span,
                    });
                }
                if by_name.contains_key(&decl.name) {
                    return Err(SemanticError {
                        code: "QI4003",
                        message: format!("duplicate function name `{}`", decl.name),
                        span: decl.name_span,
                    });
                }
                let index = signatures.len();
                by_name.insert(decl.name.clone(), index);
                decl_order.push((unit_index, fn_index));
                signatures.push(FnSig {
                    name: decl.name.clone(),
                    params: decl.params.iter().map(|param| type_of(param.ty)).collect(),
                    declared_return: decl.declared_return.map(type_of),
                });
            }
        }

        let count = signatures.len();
        Ok(Self {
            units,
            signatures,
            decl_order,
            by_name,
            states: vec![TypedState::Pending; count],
            typed: vec![None; count],
        })
    }

    fn run(mut self) -> Result<TypedProgram, SemanticError> {
        // Type every body (recursion types callees on demand), then require
        // the zero-parameter unit `main` entry.
        for index in 0..self.signatures.len() {
            self.ensure_typed(index)?;
        }

        let entry = *self.by_name.get("main").ok_or(SemanticError {
            code: "QI4001",
            message: "the project has no `main` function; add `fun main() { ... }`".into(),
            span: Span::empty(lyi_diagnostics::SourceId::new(0), 0),
        })?;
        {
            let entry_sig = &self.signatures[entry];
            let entry_decl_span = self
                .decl_of(entry)
                .map(|decl| decl.span)
                .unwrap_or_else(|| Span::empty(lyi_diagnostics::SourceId::new(0), 0));
            if !entry_sig.params.is_empty()
                || self.typed[entry].as_ref().unwrap().return_type != Type::Unit
            {
                return Err(SemanticError {
                    code: "QI4002",
                    message: "`main` must take zero parameters and return Unit".into(),
                    span: entry_decl_span,
                });
            }
        }

        // Assemble modules and functions in declaration order.
        let mut modules = Vec::new();
        let mut functions = Vec::with_capacity(self.typed.len());
        for (unit_index, unit) in self.units.iter().enumerate() {
            let module_id = ModuleId::new(unit_index as u32);
            let mut module_functions = Vec::new();
            for (global_index, (decl_unit, _)) in self.decl_order.iter().enumerate() {
                if *decl_unit == unit_index {
                    module_functions.push(FunctionId::new(global_index as u32));
                }
            }
            let name = module_stem(&unit.path);
            modules.push(TypedModule::new(
                module_id,
                name,
                unit.path.clone(),
                module_functions,
                None,
            ));
        }
        for typed in self.typed.into_iter().flatten() {
            functions.push(typed);
        }

        Ok(TypedProgram::new(
            FunctionId::new(entry as u32),
            modules,
            functions,
        ))
    }

    fn decl_of(&self, index: usize) -> Option<&'u FnDecl> {
        let (unit_index, fn_index) = self.decl_order[index];
        self.units[unit_index].functions.get(fn_index)
    }

    /// Types one body exactly once. Callers reaching a function currently
    /// `InProgress` are resolving its own return type through recursion
    /// without an annotation, which qi rejects with `QI4109`.
    fn ensure_typed(&mut self, index: usize) -> Result<Type, SemanticError> {
        match self.states[index] {
            TypedState::Done(return_type) => Ok(return_type),
            TypedState::InProgress => Err(SemanticError {
                code: "QI4109",
                message: format!(
                    "function `{}` is recursive without an explicit return type; add `-> String`, `-> Bool`, or `-> Int`",
                    self.signatures[index].name
                ),
                span: self
                    .decl_of(index)
                    .map(|decl| decl.name_span)
                    .unwrap_or_else(|| Span::empty(lyi_diagnostics::SourceId::new(0), 0)),
            }),
            TypedState::Pending => {
                self.states[index] = TypedState::InProgress;
                let typed = self.type_body(index)?;
                let return_type = typed.return_type;
                self.typed[index] = Some(typed);
                self.states[index] = TypedState::Done(return_type);
                Ok(return_type)
            }
        }
    }

    /// Types one function body and builds its shared-IR record.
    fn type_body(&mut self, index: usize) -> Result<TypedFunction, SemanticError> {
        let span = self.decl_of(index).map(|decl| decl.span).unwrap();
        let module_id = ModuleId::new(self.decl_order[index].0 as u32);

        let mut context = FnContext {
            params: Vec::new(),
            locals: Vec::new(),
            next_local: 0,
            scopes: vec![HashMap::new()],
            return_type: self.signatures[index].declared_return,
            loop_depth: 0,
        };

        // Bind parameters first; they live in scope 0 for the whole body.
        let param_decls: Vec<Param> = self
            .decl_of(index)
            .map(|decl| decl.params.clone())
            .unwrap_or_default();
        for param in param_decls {
            if is_reserved_name(&param.name) {
                return Err(SemanticError {
                    code: "QI4005",
                    message: format!(
                        "parameter name `{}` collides with a reserved builtin or standard-library name",
                        param.name
                    ),
                    span: param.span,
                });
            }
            let id = ParameterId::new(context.params.len() as u32);
            if context.scopes[0]
                .insert(param.name.clone(), (Binding::Param(id), type_of(param.ty)))
                .is_some()
            {
                return Err(SemanticError {
                    code: "QI4104",
                    message: format!("duplicate parameter name `{}`", param.name),
                    span: param.span,
                });
            }
            context
                .params
                .push(TypedParameter::new(id, param.name, param.span, type_of(param.ty)));
        }

        let body_decls: Vec<Stmt> = self
            .decl_of(index)
            .map(|decl| decl.body.stmts.clone())
            .unwrap_or_default();
        let body = self.type_stmts(&mut context, &body_decls)?;

        // A value-returning function must return on every reachable path.
        let return_type = context.return_type.unwrap_or(Type::Unit);
        if return_type != Type::Unit && !block_returns(&body_decls) {
            return Err(SemanticError {
                code: "QI4108",
                message: format!(
                    "function `{}` returns {} but not every path returns a value",
                    self.signatures[index].name,
                    return_type.name()
                ),
                span: self.decl_of(index).map(|decl| decl.name_span).unwrap(),
            });
        }

        Ok(TypedFunction::with_locals(
            FunctionId::new(index as u32),
            module_id,
            self.signatures[index].name.clone(),
            span,
            context.params,
            context.locals,
            return_type,
            body,
        ))
    }

    /// Types a statement list; a fresh lexical scope is pushed by callers for
    /// conditional branches so branch bindings never escape their block.
    fn type_stmts(
        &mut self,
        context: &mut FnContext,
        stmts: &[Stmt],
    ) -> Result<Vec<TypedStmt>, SemanticError> {
        let mut typed = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            match stmt {
                // `for` desugars into two shared-IR statements: the variable
                // initialization plus a condition-controlled loop whose body
                // ends with the bump assignment.
                Stmt::For {
                    span,
                    var,
                    var_span,
                    start,
                    end,
                    body,
                } => typed.extend(self.type_for(
                    context,
                    *span,
                    var,
                    *var_span,
                    start,
                    end,
                    body,
                )?),
                other => typed.push(self.type_stmt(context, other)?),
            }
        }
        Ok(typed)
    }

    fn type_stmt(
        &mut self,
        context: &mut FnContext,
        stmt: &Stmt,
    ) -> Result<TypedStmt, SemanticError> {
        match stmt {
            Stmt::Let {
                name,
                name_span,
                span,
                value,
            } => {
                let typed_value = self.type_expr(context, value)?;
                if typed_value.ty == Type::Unit {
                    return Err(SemanticError {
                        code: "QI4102",
                        message: "`let` bindings cannot hold Unit; this expression produces no value".into(),
                        span: value.span,
                    });
                }
                if is_reserved_name(name) {
                    return Err(SemanticError {
                        code: "QI4005",
                        message: format!(
                            "binding name `{name}` collides with a reserved builtin or standard-library name"
                        ),
                        span: *name_span,
                    });
                }
                for scope in &context.scopes {
                    if scope.contains_key(name) {
                        return Err(SemanticError {
                            code: "QI4104",
                            message: format!("duplicate binding name `{name}` in this function"),
                            span: *name_span,
                        });
                    }
                }
                let id = LocalId::new(context.next_local);
                context.next_local += 1;
                context.locals.push(TypedLocal::new(
                    id,
                    name.clone(),
                    *name_span,
                    typed_value.ty,
                ));
                let scope = context.scopes.last_mut().unwrap();
                scope.insert(name.clone(), (Binding::Local(id), typed_value.ty));
                Ok(TypedStmt::let_binding(*span, id, typed_value))
            }
            Stmt::Return { span, value } => {
                let expected = context.return_type;
                match (value, expected) {
                    // The shared IR has no unit-return statement (the bounded
                    // Jin subset never had bare returns), so qi rejects them
                    // instead of faking a malformed call.
                    (None, _) => Err(SemanticError {
                        code: "QI4107",
                        message: "bare `return` (without a value) is not available in qi v0; a Unit function ends by reaching its closing brace".into(),
                        span: *span,
                    }),
                    (Some(expr), Some(Type::Unit)) => {
                        let _ = self.type_expr(context, expr)?;
                        Err(SemanticError {
                            code: "QI4102",
                            message: "this function returns Unit; `return` must not carry a value".into(),
                            span: expr.span,
                        })
                    }
                    (Some(expr), None) => {
                        let typed = self.type_expr(context, expr)?;
                        context.return_type = Some(typed.ty);
                        Ok(TypedStmt::return_value(*span, typed))
                    }
                    (Some(expr), Some(expected)) => {
                        let typed = self.type_expr(context, expr)?;
                        if typed.ty != expected {
                            return Err(SemanticError {
                                code: "QI4102",
                                message: format!(
                                    "`return` produces {} but the function returns {}",
                                    typed.ty.name(),
                                    expected.name()
                                ),
                                span: expr.span,
                            });
                        }
                        Ok(TypedStmt::return_value(*span, typed))
                    }
                }
            }
            Stmt::If {
                span,
                cond,
                then_block,
                else_block,
            } => {
                let typed_cond = self.type_expr(context, cond)?;
                if typed_cond.ty != Type::Bool {
                    return Err(SemanticError {
                        code: "QI4103",
                        message: format!(
                            "`if` condition must be Bool, found {}",
                            typed_cond.ty.name()
                        ),
                        span: cond.span,
                    });
                }
                context.scopes.push(HashMap::new());
                let typed_then = self.type_block(context, then_block)?;
                context.scopes.pop();
                let typed_else = match else_block {
                    Some(block) => {
                        context.scopes.push(HashMap::new());
                        let typed = self.type_block(context, block)?;
                        context.scopes.pop();
                        Some(typed)
                    }
                    None => None,
                };
                Ok(TypedStmt::conditional(*span, typed_cond, typed_then, typed_else))
            }
            Stmt::While { span, cond, body } => {
                let typed_cond = self.type_expr(context, cond)?;
                if typed_cond.ty != Type::Bool {
                    return Err(SemanticError {
                        code: "QI4103",
                        message: format!(
                            "`while` condition must be Bool, found {}",
                            typed_cond.ty.name()
                        ),
                        span: cond.span,
                    });
                }
                context.scopes.push(HashMap::new());
                context.loop_depth += 1;
                let typed_body = self.type_block(context, body)?;
                context.loop_depth -= 1;
                context.scopes.pop();
                Ok(TypedStmt::loop_stmt(*span, typed_cond, typed_body))
            }
            Stmt::Break { span } => {
                if context.loop_depth == 0 {
                    return Err(SemanticError {
                        code: "QI4111",
                        message: "`break` must be inside a `while` or `for` loop".into(),
                        span: *span,
                    });
                }
                Ok(TypedStmt::break_stmt(*span))
            }
            Stmt::Continue { span } => {
                if context.loop_depth == 0 {
                    return Err(SemanticError {
                        code: "QI4111",
                        message: "`continue` must be inside a `while` or `for` loop".into(),
                        span: *span,
                    });
                }
                Ok(TypedStmt::continue_stmt(*span))
            }
            Stmt::Assign {
                span,
                name,
                name_span,
                value,
            } => {
                // Only an existing local may be assigned; parameters and
                // undeclared names are rejected. The shared lowering re-checks
                // the value type against the declared slot type.
                let (binding, expected) = self
                    .lookup(context, name)
                    .ok_or_else(|| SemanticError {
                        code: "QI4101",
                        message: format!("cannot assign to unknown name `{name}`"),
                        span: *name_span,
                    })?;
                let local = match binding {
                    Binding::Local(local) => local,
                    Binding::Param(_) => {
                        return Err(SemanticError {
                            code: "QI4110",
                            message: format!(
                                "parameter `{name}` is immutable; introduce a `let` binding instead"
                            ),
                            span: *name_span,
                        });
                    }
                };
                let typed_value = self.type_expr(context, value)?;
                if typed_value.ty != expected {
                    return Err(SemanticError {
                        code: "QI4102",
                        message: format!(
                            "assignment to `{name}` needs {}, found {}",
                            expected.name(),
                            typed_value.ty.name()
                        ),
                        span: value.span,
                    });
                }
                Ok(TypedStmt::let_binding(*span, local, typed_value))
            }
            Stmt::Expr { span, expr } => {
                let typed = self.type_expr(context, expr)?;
                if typed.ty != Type::Unit {
                    return Err(SemanticError {
                        code: "QI4106",
                        message: format!(
                            "expression statements must be calls that produce no value; this produces {} (bind it with `let` instead)",
                            typed.ty.name()
                        ),
                        span: *span,
                    });
                }
                Ok(TypedStmt::expression(typed))
            }
            // Intercepted by `type_stmts`, which desugars `for` into two
            // shared-IR statements before per-statement typing runs.
            Stmt::For { span, .. } => Err(SemanticError {
                code: "QI4112",
                message: "`for` reached per-statement typing un-desugared".into(),
                span: *span,
            }),
        }
    }

    fn type_block(
        &mut self,
        context: &mut FnContext,
        block: &Block,
    ) -> Result<TypedBlock, SemanticError> {
        let statements = self.type_stmts(context, &block.stmts)?;
        Ok(TypedBlock::new(block.span, statements))
    }

    /// Types one `for` loop by desugaring it into shared-IR statements:
    /// `let var = start;` then `while var < end { body; var = var + 1 }`.
    /// The loop variable lives in its own scope and each `continue` inside
    /// the body (and its nested `if`s) bumps the variable first so it can
    /// never skip the increment.
    #[allow(
        clippy::too_many_arguments,
        reason = "for-desugaring mirrors the other statement typing signatures"
    )]
    fn type_for(
        &mut self,
        context: &mut FnContext,
        span: Span,
        var: &str,
        var_span: Span,
        start: &Expr,
        end: &Expr,
        body: &Block,
    ) -> Result<Vec<TypedStmt>, SemanticError> {
        let typed_start = self.type_expr(context, start)?;
        if typed_start.ty != Type::Int {
            return Err(SemanticError {
                code: "QI4102",
                message: format!(
                    "`for` range start must be Int, found {}",
                    typed_start.ty.name()
                ),
                span: start.span,
            });
        }
        if is_reserved_name(var) {
            return Err(SemanticError {
                code: "QI4005",
                message: format!(
                    "loop variable `{var}` collides with a reserved builtin or standard-library name"
                ),
                span: var_span,
            });
        }
        for scope in &context.scopes {
            if scope.contains_key(var) {
                return Err(SemanticError {
                    code: "QI4104",
                    message: format!("duplicate binding name `{var}` in this function"),
                    span: var_span,
                });
            }
        }
        let local = LocalId::new(context.next_local);
        context.next_local += 1;
        context
            .locals
            .push(TypedLocal::new(local, var, var_span, Type::Int));

        context.scopes.push(HashMap::new());
        let scope = context.scopes.last_mut().unwrap();
        scope.insert(var.to_string(), (Binding::Local(local), Type::Int));

        let typed_end = self.type_expr(context, end)?;
        if typed_end.ty != Type::Int {
            return Err(SemanticError {
                code: "QI4102",
                message: format!(
                    "`for` range end must be Int, found {}",
                    typed_end.ty.name()
                ),
                span: end.span,
            });
        }

        let rewritten = rewrite_for_continue(&body.stmts, var, var_span);
        context.loop_depth += 1;
        let mut typed_body = self.type_stmts(context, &rewritten)?;
        context.loop_depth -= 1;
        typed_body.push(TypedStmt::let_binding(
            span,
            local,
            self.bump_expression(span, local),
        ));
        context.scopes.pop();

        let condition = TypedExpr::binary(
            span,
            BinaryOperator::LessThan,
            TypedExpr::local(span, local, Type::Int),
            typed_end,
        );
        Ok(vec![
            TypedStmt::let_binding(span, local, typed_start),
            TypedStmt::loop_stmt(span, condition, TypedBlock::new(body.span, typed_body)),
        ])
    }

    /// `var + 1` as a typed expression, used by for-loop bump assignments.
    fn bump_expression(&self, span: Span, local: LocalId) -> TypedExpr {
        TypedExpr::binary(
            span,
            BinaryOperator::Add,
            TypedExpr::local(span, local, Type::Int),
            TypedExpr::integer(span, 1),
        )
    }

    /// Types one expression. String `+` String and String `==` String are
    /// deliberate qi sugar: they desugar to the shared stdlib calls, so no
    /// extra bytecode is required.
    fn type_expr(
        &mut self,
        context: &mut FnContext,
        expr: &Expr,
    ) -> Result<TypedExpr, SemanticError> {
        match &expr.kind {
            ExprKind::Str(value) => Ok(TypedExpr::string(expr.span, value.clone())),
            ExprKind::Int(value) => Ok(TypedExpr::integer(expr.span, *value)),
            ExprKind::Bool(value) => Ok(TypedExpr::boolean(expr.span, *value)),
            ExprKind::Ident(name) => {
                let (binding, ty) = self
                    .lookup(context, name)
                    .ok_or_else(|| SemanticError {
                        code: "QI4101",
                        message: format!("unknown name `{name}`"),
                        span: expr.span,
                    })?;
                Ok(match binding {
                    Binding::Param(id) => TypedExpr::parameter(expr.span, id, ty),
                    Binding::Local(id) => TypedExpr::local(expr.span, id, ty),
                })
            }
            ExprKind::Call {
                callee,
                callee_span,
                args,
            } => self.type_call(context, callee, *callee_span, args, expr.span),
            ExprKind::Unary { op, expr: operand } => {
                let typed = self.type_expr(context, operand)?;
                if typed.ty != Type::Int {
                    return Err(SemanticError {
                        code: "QI4201",
                        message: format!(
                            "unary `-` needs an Int operand, found {}",
                            typed.ty.name()
                        ),
                        span: operand.span,
                    });
                }
                let operator = match op {
                    UnOp::Neg => UnaryOperator::Negate,
                };
                Ok(TypedExpr::unary(expr.span, operator, typed))
            }
            ExprKind::Binary { op, left, right } => {
                let typed_left = self.type_expr(context, left)?;
                let typed_right = self.type_expr(context, right)?;

                // qi sugar: String + String concatenates through the shared
                // stdlib, so no extra bytecode is required.
                if *op == BinOp::Add
                    && typed_left.ty == Type::String
                    && typed_right.ty == Type::String
                {
                    return Ok(TypedExpr::call_with_type(
                        expr.span,
                        Type::String,
                        CallTarget::Stdlib(StdlibFunction::StringConcat),
                        vec![typed_left, typed_right],
                    ));
                }
                // qi sugar: String == String compares exact text through the
                // shared stdlib. String != String stays unsupported until the
                // language has a Bool negation to desugar it to.
                if *op == BinOp::Eq
                    && typed_left.ty == Type::String
                    && typed_right.ty == Type::String
                {
                    return Ok(TypedExpr::call_with_type(
                        expr.span,
                        Type::Bool,
                        CallTarget::Stdlib(StdlibFunction::StringEquals),
                        vec![typed_left, typed_right],
                    ));
                }

                let operator = match op {
                    BinOp::Add => BinaryOperator::Add,
                    BinOp::Sub => BinaryOperator::Subtract,
                    BinOp::Mul => BinaryOperator::Multiply,
                    BinOp::Div => BinaryOperator::Divide,
                    BinOp::Lt => BinaryOperator::LessThan,
                    BinOp::Le => BinaryOperator::LessOrEqual,
                    BinOp::Gt => BinaryOperator::GreaterThan,
                    BinOp::Ge => BinaryOperator::GreaterOrEqual,
                    BinOp::Eq => BinaryOperator::Equal,
                    BinOp::Ne => BinaryOperator::NotEqual,
                };
                if typed_left.ty != Type::Int || typed_right.ty != Type::Int {
                    let hint = matches!(op, BinOp::Eq | BinOp::Ne)
                        .then(|| {
                            " (String supports == via string_equals; != is not available yet)"
                        })
                        .unwrap_or("");
                    return Err(SemanticError {
                        code: "QI4201",
                        message: format!(
                            "operator `{}` needs two Int operands, found {} and {}{}",
                            operator.symbol(),
                            typed_left.ty.name(),
                            typed_right.ty.name(),
                            hint
                        ),
                        span: expr.span,
                    });
                }
                Ok(TypedExpr::binary(expr.span, operator, typed_left, typed_right))
            }
        }
    }

    /// Resolves and types one call against builtins, the shared stdlib
    /// prelude, and project functions, in that precedence order.
    fn type_call(
        &mut self,
        context: &mut FnContext,
        callee: &str,
        callee_span: Span,
        args: &[Expr],
        call_span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        if let Some(builtin) = builtin_by_name(callee) {
            return self.type_builtin(context, builtin, args, call_span);
        }
        if let Some(stdlib) = StdlibFunction::from_name(callee) {
            return self.type_stdlib(context, stdlib, args, call_span);
        }
        let index = *self.by_name.get(callee).ok_or_else(|| SemanticError {
            code: "QI4004",
            message: format!("unknown function `{callee}`"),
            span: callee_span,
        })?;

        let sig = self.signatures[index].clone();
        if args.len() != sig.params.len() {
            return Err(SemanticError {
                code: "QI4006",
                message: format!(
                    "`{}` takes {} argument(s), found {}",
                    callee,
                    sig.params.len(),
                    args.len()
                ),
                span: call_span,
            });
        }
        let mut typed_args = Vec::with_capacity(args.len());
        for (position, arg) in args.iter().enumerate() {
            let typed = self.type_expr(context, arg)?;
            if typed.ty != sig.params[position] {
                return Err(SemanticError {
                    code: "QI4102",
                    message: format!(
                        "argument {} of `{}` must be {}, found {}",
                        position + 1,
                        callee,
                        sig.params[position].name(),
                        typed.ty.name()
                    ),
                    span: arg.span,
                });
            }
            typed_args.push(typed);
        }
        // An annotated callee needs no body typing; only unannotated ones
        // trigger on-demand inference (which admits recursion but rejects
        // self-referential inference cycles with QI4109).
        let return_type = match sig.declared_return {
            Some(declared) => declared,
            None => self.ensure_typed(index)?,
        };
        Ok(TypedExpr::call_with_type(
            call_span,
            return_type,
            CallTarget::Function(FunctionId::new(index as u32)),
            typed_args,
        ))
    }

    fn type_builtin(
        &mut self,
        context: &mut FnContext,
        builtin: Builtin,
        args: &[Expr],
        call_span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        if args.len() != builtin.arity() {
            return Err(SemanticError {
                code: "QI4006",
                message: format!("`{}` takes exactly {} argument", builtin.name(), builtin.arity()),
                span: call_span,
            });
        }
        let typed = self.type_expr(context, &args[0])?;
        if !builtin.accepts_argument_type(typed.ty) {
            return Err(SemanticError {
                code: "QI4102",
                message: format!(
                    "`{}` accepts {}, found {}",
                    builtin.name(),
                    builtin.expected_argument_types(),
                    typed.ty.name()
                ),
                span: args[0].span,
            });
        }
        // Builtins produce Unit by shared-IR contract.
        Ok(TypedExpr::call(
            call_span,
            CallTarget::Builtin(builtin),
            vec![typed],
        ))
    }

    fn type_stdlib(
        &mut self,
        context: &mut FnContext,
        stdlib: StdlibFunction,
        args: &[Expr],
        call_span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        if args.len() != stdlib.arity() {
            return Err(SemanticError {
                code: "QI4006",
                message: format!(
                    "`{}` takes {} argument(s), found {}",
                    stdlib.name(),
                    stdlib.arity(),
                    args.len()
                ),
                span: call_span,
            });
        }
        let mut typed_args = Vec::with_capacity(args.len());
        for (position, arg) in args.iter().enumerate() {
            let typed = self.type_expr(context, arg)?;
            if !stdlib.accepts_argument_at(position, typed.ty) {
                return Err(SemanticError {
                    code: "QI4102",
                    message: format!(
                        "argument {} of `{}` must be {}, found {}",
                        position + 1,
                        stdlib.name(),
                        stdlib
                            .argument_type(position)
                            .map(Type::name)
                            .unwrap_or("no value"),
                        typed.ty.name()
                    ),
                    span: arg.span,
                });
            }
            typed_args.push(typed);
        }
        Ok(TypedExpr::call_with_type(
            call_span,
            stdlib.return_type(),
            CallTarget::Stdlib(stdlib),
            typed_args,
        ))
    }

    /// Finds a name in the innermost-first scope chain.
    fn lookup(&self, context: &FnContext, name: &str) -> Option<(Binding, Type)> {
        for scope in context.scopes.iter().rev() {
            if let Some((binding, ty)) = scope.get(name) {
                return Some((*binding, *ty));
            }
        }
        None
    }
}

/// Rewrites `continue` statements inside a desugared `for` body so each one
/// bumps the loop variable before jumping: the shared `Continue` targets the
/// loop condition, which would otherwise skip the bump assignment.
///
/// Descends through nested `if` branches (they belong to the same loop) but
/// stops at nested `while`/`for` bodies, whose own `continue` statements
/// bind to that inner loop instead.
fn rewrite_for_continue(stmts: &[Stmt], var: &str, var_span: Span) -> Vec<Stmt> {
    let mut rewritten = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            Stmt::Continue { span } => {
                rewritten.push(Stmt::Assign {
                    span: *span,
                    name: var.to_string(),
                    name_span: var_span,
                    value: Expr {
                        span: *span,
                        kind: ExprKind::Binary {
                            op: BinOp::Add,
                            left: Box::new(Expr {
                                span: *span,
                                kind: ExprKind::Ident(var.to_string()),
                            }),
                            right: Box::new(Expr {
                                span: *span,
                                kind: ExprKind::Int(1),
                            }),
                        },
                    },
                });
                rewritten.push(Stmt::Continue { span: *span });
            }
            Stmt::If {
                span,
                cond,
                then_block,
                else_block,
            } => rewritten.push(Stmt::If {
                span: *span,
                cond: cond.clone(),
                then_block: Block {
                    span: then_block.span,
                    stmts: rewrite_for_continue(&then_block.stmts, var, var_span),
                },
                else_block: else_block.as_ref().map(|block| Block {
                    span: block.span,
                    stmts: rewrite_for_continue(&block.stmts, var, var_span),
                }),
            }),
            other => rewritten.push(other.clone()),
        }
    }
    rewritten
}

/// A statement list guarantees a value on every path when it contains a bare
/// `return <value>`, an `if/else` whose two branches both guarantee one, or a
/// `while true` whose body guarantees one (the constant condition means the
/// body always runs at least once). This mirrors the shared lowering's proof.
fn block_returns(stmts: &[Stmt]) -> bool {
    for stmt in stmts {
        match stmt {
            Stmt::Return { value: Some(_), .. } => return true,
            Stmt::If {
                then_block,
                else_block: Some(else_block),
                ..
            } => {
                if block_returns(&then_block.stmts) && block_returns(&else_block.stmts) {
                    return true;
                }
            }
            Stmt::While { cond, body, .. }
                if cond.kind == ExprKind::Bool(true) && block_returns(&body.stmts) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn type_of(ty: TypeName) -> Type {
    match ty {
        TypeName::String => Type::String,
        TypeName::Bool => Type::Bool,
        TypeName::Int => Type::Int,
    }
}

fn builtin_by_name(name: &str) -> Option<Builtin> {
    match name {
        "print" => Some(Builtin::Print),
        "println" => Some(Builtin::Println),
        "assert" => Some(Builtin::Assert),
        _ => None,
    }
}

/// Reserved names cannot be shadowed by qi declarations, mirroring the
/// shared toolchain's `LYI4005` rule.
fn is_reserved_name(name: &str) -> bool {
    builtin_by_name(name).is_some() || StdlibFunction::from_name(name).is_some()
}

/// Extracts the module name from a `src/<stem>.qi` path.
fn module_stem(path: &str) -> String {
    let after_slash = path.rsplit('/').next().unwrap_or(path);
    after_slash.strip_suffix(".qi").unwrap_or(after_slash).to_string()
}
