#![forbid(unsafe_code)]

//! Qi semantic analysis and lowering to the shared typed IR.
//!
//! Pipeline: collect nominal declarations across all `src/*.qi` modules into
//! one validated schema -> collect function signatures in the same top-level
//! namespace -> type bodies on demand with memoized return-type inference ->
//! build `lyi_hir::TypedProgram`. The CLI routes schema-bearing programs through
//! bounded typed lowering, preparation, and checked execution; scalar programs
//! retain their existing shared bytecode and VM path.

use std::collections::{HashMap, VecDeque};

use lyi_diagnostics::Span;
use lyi_hir::schema::{
    ListSchemaLimits, RawDecl, RawDeclKind, RawField, RawList, RawListElement, RawType, RawVariant,
    Schema, SchemaError, SchemaLimits, SchemaTypeId,
};
use lyi_hir::{
    BinaryOperator, Builtin, CallTarget, FiniteFloat, FunctionId, LocalId, ModuleId, ParameterId,
    StdlibFunction, SystemOperation, Type, TypedBlock, TypedExpr, TypedExprKind,
    TypedFieldInitializer, TypedFunction, TypedLocal, TypedMatchArm, TypedMatchPattern,
    TypedModule, TypedParameter, TypedProgram, TypedStmt, TypedStmtKind, UnaryOperator,
};

use crate::ast::*;

#[path = "application_extensions.rs"]
mod application_extensions;
#[path = "arrays.rs"]
mod arrays;
#[path = "auto_ac.rs"]
mod auto_ac;
#[path = "closures.rs"]
mod closures;
#[path = "consts.rs"]
mod consts;
#[path = "function_values.rs"]
mod function_values;
#[path = "generics.rs"]
mod generics;
#[path = "modules.rs"]
mod modules;
#[path = "navigation.rs"]
mod navigation;
#[path = "operators.rs"]
mod operators;
#[path = "policy_table.rs"]
mod policy_table;
#[path = "traits.rs"]
mod traits;
pub(crate) use navigation::DefinitionIndex;
pub use navigation::{SourceBindingType, SourceDefinition, SourceImportAlias, SourceNavigation};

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
#[derive(Debug, Clone, PartialEq, Eq)]
enum TypedState {
    /// Not visited yet.
    Pending,
    /// Currently being typed; re-entry means a return-type inference cycle.
    InProgress,
    /// Body fully typed; return type recorded.
    Done(Type),
}

/// Semantic analyzer for one whole program.
struct Analyzer<'u, 'o> {
    application: bool,
    dce: crate::dce::DcePolicy,
    observe: Option<&'o dyn Fn(u64) -> bool>,
    definitions: Option<&'o DefinitionIndex>,
    recursion_depth: usize,
    schema: Option<Schema>,
    type_names: HashMap<String, u32>,
    /// All parsed units, in CLI-provided (sorted path) order.
    units: &'u [SourceUnit],
    /// Lowered interface & method dispatch metadata.
    traits: &'u traits::TraitRegistry,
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
    /// Per-operation internal functions, never entered in source name lookup
    /// or recursive source-return inference. Appended after all source IDs.
    comparison_helpers: Vec<TypedFunction>,
    /// Shared v17 compile-time read-only constant tables (`.rodata_tbl`).
    rodata_tables: Vec<lyi_hir::RodataTable>,
    /// Deduplication map from packed `\x1F`-delimited AC pattern key to `table_id`.
    rodata_ac_dedup: HashMap<String, u32>,
    /// When `true` (default v17), `String` Auto-AC chains emit Section 5 `.rodata_tbl`
    /// `ScanRodataAc`. When `false` (`--artifact-version 16`), `String` Auto-AC falls back
    /// cleanly to v16 `PatternExecNative (mode 10)` so Jin v36.5 (`ver <= 16, sec == 4`) loads it.
    emit_rodata_ac: bool,
}

/// Existing typed control flow implements these without shared IR changes.
#[derive(Clone, Copy)]
enum ComparisonHelper {
    Equal,
    Not,
}

/// One resolved name inside a function scope.
#[derive(Debug, Clone, Copy)]
enum Binding {
    /// Function parameter slot.
    Param(ParameterId),
    /// Immutable `let` slot, allocated from the function-flat local table.
    Local(LocalId),
    /// Read-only payload slot, scoped to its match arm.
    Pattern(LocalId),
}

/// Per-function typing context.
struct FnContext {
    /// Source module that owns this body and its generated helpers.
    module: ModuleId,
    /// Resolved parameters in declaration order.
    params: Vec<TypedParameter>,
    /// Source declarations of generated closure capture parameters.
    capture_definitions: HashMap<ParameterId, Span>,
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
    /// Statements hoisted by sub-expressions (e.g. postfix `?`, value-returning
    /// `if`/`match` blocks, or short-circuit expressions containing `?`) that must
    /// execute right before the enclosing statement.
    pending_stmts: Vec<TypedStmt>,
    /// Stack of active value-returning `if`/`match` expression result targets
    /// (`(result_local, unified_type)`), populated by `Stmt::Yield` inline in
    /// the enclosing function without an isolated IIFE closure.
    yield_targets: Vec<(LocalId, Option<Type>)>,
}

/// Runs the full semantic pass and lowers to the shared typed program.
pub fn analyze_units(units: &[SourceUnit]) -> Result<TypedProgram, Vec<SemanticError>> {
    analyze_units_profile(units, false, None, None, crate::dce::DcePolicy::PruneQiStd, true)
}

pub(crate) fn analyze_units_indexed_compat(
    units: &[SourceUnit],
    observe: Option<&dyn Fn(u64) -> bool>,
    definitions: Option<&DefinitionIndex>,
    dce: crate::dce::DcePolicy,
    emit_rodata_ac: bool,
) -> Result<TypedProgram, Vec<SemanticError>> {
    analyze_units_profile(units, false, observe, definitions, dce, emit_rodata_ac)
}

/// Explicit system/application analysis; no implicit changes to ordinary main.
pub fn analyze_application_units(units: &[SourceUnit]) -> Result<TypedProgram, Vec<SemanticError>> {
    analyze_units_profile(units, true, None, None, crate::dce::DcePolicy::PruneQiStd, true)
}

pub(crate) fn analyze_application_units_observed(
    units: &[SourceUnit],
    observe: Option<&dyn Fn(u64) -> bool>,
    dce: crate::dce::DcePolicy,
) -> Result<TypedProgram, Vec<SemanticError>> {
    analyze_units_profile(units, true, observe, None, dce, true)
}

fn is_qi_std_dep(path: &str) -> bool {
    path.starts_with("deps/qi_std/") || path.starts_with("deps\\qi_std\\")
}

fn is_qi_test_unit(path: &str) -> bool {
    path.starts_with("src/__qi_test_") || path.starts_with("src\\__qi_test_")
}

fn analyze_units_profile(
    units: &[SourceUnit],
    application: bool,
    observe: Option<&dyn Fn(u64) -> bool>,
    definitions: Option<&DefinitionIndex>,
    dce: crate::dce::DcePolicy,
    emit_rodata_ac: bool,
) -> Result<TypedProgram, Vec<SemanticError>> {
    let normalized =
        modules::resolve_units(units, observe, definitions).map_err(|error| vec![error])?;
    let units = normalized.as_deref().unwrap_or(units);
    let folded_consts =
        consts::lower_units(units, observe).map_err(|error| vec![error])?;
    let units = folded_consts.as_deref().unwrap_or(units);
    let lowered_tables =
        policy_table::lower_units(units, observe).map_err(|error| vec![error])?;
    let units = lowered_tables.as_deref().unwrap_or(units);
    let lowered_arrays =
        arrays::lower_units(units, observe).map_err(|error| vec![error])?;
    let units = lowered_arrays.as_deref().unwrap_or(units);
    let (lowered_traits, trait_registry) =
        traits::lower_units(units, observe).map_err(|error| vec![error])?;
    let units = lowered_traits.as_deref().unwrap_or(units);
    let specialized =
        generics::specialize_units(units, &trait_registry, observe).map_err(|error| vec![error])?;
    let units = specialized.as_deref().unwrap_or(units);
    let effective_dce = if definitions.is_some() {
        crate::dce::DcePolicy::None
    } else {
        dce
    };
    match Analyzer::new(
        units,
        &trait_registry,
        application,
        effective_dce,
        observe,
        definitions,
        emit_rodata_ac,
    )
    .and_then(|analyzer| analyzer.run())
    {
        Ok(program) => Ok(program),
        Err(error) => Err(vec![error]),
    }
}

impl<'u, 'o> Analyzer<'u, 'o> {
    fn observe(&self) -> Result<(), SemanticError> {
        observe_semantic(self.observe, control_span())
    }

    fn with_depth<T>(
        &mut self,
        visit: impl FnOnce(&mut Self) -> Result<T, SemanticError>,
    ) -> Result<T, SemanticError> {
        self.observe()?;
        if self.recursion_depth >= 128 {
            return Err(semantic(
                "QI4102",
                "controlled semantic recursion exceeds 128",
                control_span(),
            ));
        }
        self.recursion_depth += 1;
        let result = visit(self);
        self.recursion_depth -= 1;
        result
    }

    fn new(
        units: &'u [SourceUnit],
        traits: &'u traits::TraitRegistry,
        application: bool,
        dce: crate::dce::DcePolicy,
        observe: Option<&'o dyn Fn(u64) -> bool>,
        definitions: Option<&'o DefinitionIndex>,
        emit_rodata_ac: bool,
    ) -> Result<Self, SemanticError> {
        let (schema, type_names) = collect_schema(units, application, observe)?;
        let mut signatures = Vec::new();
        let mut decl_order = Vec::new();
        let mut by_name = HashMap::new();

        for (unit_index, unit) in units.iter().enumerate() {
            for (fn_index, decl) in unit.functions.iter().enumerate() {
                observe_semantic(observe, decl.span)?;
                if is_reserved_name(&decl.name) || is_scalar_type_name(&decl.name) {
                    return Err(SemanticError {
                        code: "QI4005",
                        message: format!(
                            "function name `{}` collides with a reserved builtin or standard-library name",
                            decl.name
                        ),
                        span: decl.name_span,
                    });
                }
                if by_name.contains_key(&decl.name) || type_names.contains_key(&decl.name) {
                    return Err(SemanticError {
                        code: "QI4003",
                        message: format!("duplicate function name `{}`", decl.name),
                        span: decl.name_span,
                    });
                }
                let index = signatures.len();
                checked_function_id(index, decl.name_span)?;
                by_name.insert(decl.name.clone(), index);
                decl_order.push((unit_index, fn_index));
                signatures.push(FnSig {
                    name: decl.name.clone(),
                    params: decl
                        .params
                        .iter()
                        .map(|param| {
                            observe_semantic(observe, param.span)?;
                            let ty = resolve_type(&param.ty, schema.as_ref(), &type_names)?;
                            if ty == Type::Unit {
                                return Err(semantic(
                                    "QI4102",
                                    "Unit cannot be a function parameter",
                                    param.span,
                                ));
                            }
                            Ok(ty)
                        })
                        .collect::<Result<_, _>>()?,
                    declared_return: {
                        let ret = decl
                            .declared_return
                            .as_ref()
                            .map(|ty| resolve_type(ty, schema.as_ref(), &type_names))
                            .transpose()?;
                        if ret == Some(Type::BytesView) {
                            return Err(semantic(
                                "QI4603",
                                "read-only `BytesView` cannot be returned from a function",
                                decl.name_span,
                            ));
                        }
                        ret
                    },
                });
            }
        }

        let count = signatures.len();
        Ok(Self {
            application,
            dce,
            observe,
            definitions,
            recursion_depth: 0,
            schema,
            type_names,
            units,
            traits,
            signatures,
            decl_order,
            by_name,
            states: vec![TypedState::Pending; count],
            typed: vec![None; count],
            comparison_helpers: Vec::new(),
            rodata_tables: Vec::new(),
            rodata_ac_dedup: HashMap::new(),
            emit_rodata_ac,
        })
    }

    fn run(mut self) -> Result<TypedProgram, SemanticError> {
        self.observe()?;
        let entry_name = if self.application { "app_main" } else { "main" };

        let use_lazy_dce = match self.dce {
            crate::dce::DcePolicy::None => false,
            crate::dce::DcePolicy::PruneQiStd => {
                self.units.iter().any(|unit| is_qi_std_dep(&unit.path))
            }
            crate::dce::DcePolicy::EntryOnly => true,
        };

        let mut reachable_src: Option<Vec<bool>> = None;
        if !use_lazy_dce {
            // Type every body (recursion types callees on demand), then require
            // the zero-parameter unit `main` entry.
            for index in 0..self.signatures.len() {
                self.ensure_typed(index)?;
            }
        } else {
            let fn_count = self.signatures.len();
            let mut reachable = vec![false; fn_count];
            let mut worklist = VecDeque::new();
            match self.dce {
                crate::dce::DcePolicy::PruneQiStd => {
                    for index in 0..fn_count {
                        let unit_path = &self.units[self.decl_order[index].0].path;
                        if !is_qi_std_dep(unit_path) {
                            reachable[index] = true;
                            worklist.push_back(index);
                        }
                    }
                    if let Some(&entry_idx) = self.by_name.get(entry_name) {
                        if !reachable[entry_idx] {
                            reachable[entry_idx] = true;
                            worklist.push_back(entry_idx);
                        }
                    }
                }
                crate::dce::DcePolicy::EntryOnly => {
                    for index in 0..fn_count {
                        let unit_path = &self.units[self.decl_order[index].0].path;
                        if is_qi_test_unit(unit_path) {
                            reachable[index] = true;
                            worklist.push_back(index);
                        }
                    }
                    if let Some(&entry_idx) = self.by_name.get(entry_name) {
                        if !reachable[entry_idx] {
                            reachable[entry_idx] = true;
                            worklist.push_back(entry_idx);
                        }
                    }
                }
                crate::dce::DcePolicy::None => unreachable!(),
            }

            let mut refs = Vec::new();
            let mut checked_helpers = 0usize;
            while let Some(index) = worklist.pop_front() {
                self.ensure_typed(index)?;
                refs.clear();
                if let Some(typed_fn) = self.typed[index].as_ref() {
                    crate::dce::collect_function_refs(typed_fn, &mut refs);
                }
                for fid in &refs {
                    let target = fid.raw() as usize;
                    if target < fn_count && !reachable[target] {
                        reachable[target] = true;
                        worklist.push_back(target);
                    }
                }
                while checked_helpers < self.comparison_helpers.len() {
                    refs.clear();
                    crate::dce::collect_function_refs(
                        &self.comparison_helpers[checked_helpers],
                        &mut refs,
                    );
                    checked_helpers += 1;
                    for fid in &refs {
                        let target = fid.raw() as usize;
                        if target < fn_count && !reachable[target] {
                            reachable[target] = true;
                            worklist.push_back(target);
                        }
                    }
                }
            }
            reachable_src = Some(reachable);
        }

        let entry = *self.by_name.get(entry_name).ok_or(SemanticError {
            code: "QI4001",
            message: if self.application {
                "the application has no `app_main` function".into()
            } else {
                "the project has no `main` function; add `fun main() { ... }`".into()
            },
            span: Span::empty(lyi_diagnostics::SourceId::new(0), 0),
        })?;
        {
            let entry_sig = &self.signatures[entry];
            let entry_decl_span = self
                .decl_of(entry)
                .map(|decl| decl.span)
                .unwrap_or_else(|| Span::empty(lyi_diagnostics::SourceId::new(0), 0));
            let return_type = &self.typed[entry].as_ref().unwrap().return_type;
            let valid = if self.application {
                let schema = self.schema.as_ref().unwrap();
                let args = Type::List(schema.list_type(RawListElement::String).unwrap());
                let result = Type::Named(schema.type_id(self.type_names["AppResult"]).unwrap());
                entry_sig.params == [args] && *return_type == result
            } else {
                entry_sig.params.is_empty() && *return_type == Type::Unit
            };
            if !valid {
                return Err(SemanticError {
                    code: "QI4002",
                    message: if self.application {
                        "`app_main` must take List<String> and return AppResult".into()
                    } else {
                        "`main` must take zero parameters and return Unit".into()
                    },
                    span: entry_decl_span,
                });
            }
        }

        let needs_compact = reachable_src
            .as_ref()
            .is_some_and(|flags| flags.iter().any(|&kept| !kept));

        if !needs_compact {
            // Assemble modules and functions in declaration order.
            let mut modules = Vec::new();
            let mut functions = Vec::with_capacity(self.typed.len());
            for (unit_index, unit) in self.units.iter().enumerate() {
                self.observe()?;
                let module_id = ModuleId::new(unit_index as u32);
                let mut module_functions = Vec::new();
                for (global_index, (decl_unit, _)) in self.decl_order.iter().enumerate() {
                    self.observe()?;
                    if *decl_unit == unit_index {
                        module_functions.push(FunctionId::new(global_index as u32));
                    }
                }
                // Keep the original module-member prefix stable. Helpers belong
                // to the comparison's actual source module, even when inference
                // typed a callee in another module before its caller finished.
                module_functions.extend(
                    self.comparison_helpers
                        .iter()
                        .filter(|helper| helper.module == module_id)
                        .map(|helper| helper.id),
                );
                let name = unit
                    .module
                    .as_ref()
                    .map(|module| module.name.clone())
                    .unwrap_or_else(|| module_stem(&unit.path));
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
            functions.extend(self.comparison_helpers);

            let built = match self.schema {
                Some(schema) => TypedProgram::with_schema(
                    FunctionId::new(entry as u32),
                    modules,
                    functions,
                    schema,
                ),
                None => TypedProgram::new(FunctionId::new(entry as u32), modules, functions),
            };
            return Ok(built.with_rodata_tables(self.rodata_tables));
        }

        // Compact surviving reachable functions densely (0..K) while keeping
        // module identities and schema intact.
        let reachable = reachable_src.expect("compact requires reachability flags");
        let kept_src = reachable.iter().filter(|&&r| r).count();
        let total_kept = kept_src + self.comparison_helpers.len();
        let mut remap: HashMap<u32, FunctionId> = HashMap::with_capacity(total_kept);
        let mut next_id = 0u32;
        for (index, &kept) in reachable.iter().enumerate() {
            if kept {
                remap.insert(index as u32, FunctionId::new(next_id));
                next_id += 1;
            }
        }
        for helper in &self.comparison_helpers {
            remap.insert(helper.id.raw(), FunctionId::new(next_id));
            next_id += 1;
        }

        let mut modules = Vec::with_capacity(self.units.len());
        for (unit_index, unit) in self.units.iter().enumerate() {
            self.observe()?;
            let module_id = ModuleId::new(unit_index as u32);
            let mut module_functions = Vec::new();
            for (global_index, (decl_unit, _)) in self.decl_order.iter().enumerate() {
                if *decl_unit == unit_index && reachable[global_index] {
                    module_functions.push(remap[&(global_index as u32)]);
                }
            }
            module_functions.extend(
                self.comparison_helpers
                    .iter()
                    .filter(|helper| helper.module == module_id)
                    .map(|helper| remap[&helper.id.raw()]),
            );
            let name = unit
                .module
                .as_ref()
                .map(|module| module.name.clone())
                .unwrap_or_else(|| module_stem(&unit.path));
            modules.push(TypedModule::new(
                module_id,
                name,
                unit.path.clone(),
                module_functions,
                None,
            ));
        }

        let mut functions = Vec::with_capacity(total_kept);
        for (index, typed_opt) in self.typed.into_iter().enumerate() {
            if reachable[index] {
                let mut typed = typed_opt.expect("reachable function must be typed");
                crate::dce::remap_function_refs(&mut typed, &remap);
                functions.push(typed);
            }
        }
        for mut helper in self.comparison_helpers {
            crate::dce::remap_function_refs(&mut helper, &remap);
            functions.push(helper);
        }

        let new_entry = remap[&(entry as u32)];
        let built = match self.schema {
            Some(schema) => TypedProgram::with_schema(new_entry, modules, functions, schema),
            None => TypedProgram::new(new_entry, modules, functions),
        };
        Ok(built.with_rodata_tables(self.rodata_tables))
    }

    /// Compiles and deduplicates a compile-time `AcDfaV1` `.rodata_tbl` entry.
    pub(super) fn intern_rodata_ac_table(
        &mut self,
        patterns: &[&str],
        span: Span,
    ) -> Result<u32, SemanticError> {
        let key = patterns.join("\x1F");
        if let Some(&existing) = self.rodata_ac_dedup.get(&key) {
            return Ok(existing);
        }
        let table = lyi_hir::RodataTable::compile_ac_dfa(patterns, false).map_err(|err| {
            semantic(
                "QI4604",
                format!("failed to compile .rodata_tbl Auto-AC DFA: {err}"),
                span,
            )
        })?;
        let id = u32::try_from(self.rodata_tables.len()).map_err(|_| {
            semantic("QI4604", ".rodata_tbl count overflow", span)
        })?;
        self.rodata_tables.push(table);
        self.rodata_ac_dedup.insert(key, id);
        Ok(id)
    }

    /// Coerces a concrete nominal value `T` into an interface vtable `I`
    /// whenever `impl I for T` is registered; otherwise returns `value` unchanged.
    pub(super) fn coerce_to_expected(
        &mut self,
        value: TypedExpr,
        expected: &Type,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        if value.ty == *expected || self.traits.iface_boxers.is_empty() {
            return Ok(value);
        }
        let (Type::Named(exp_id), Type::Named(val_id)) = (expected, &value.ty) else {
            return Ok(value);
        };
        let Some(schema) = self.schema.as_ref() else {
            return Ok(value);
        };
        let (Ok(exp_decl), Ok(val_decl)) = (schema.declaration(exp_id), schema.declaration(val_id))
        else {
            return Ok(value);
        };
        let Some(boxer_name) = self
            .traits
            .iface_boxers
            .get(&(exp_decl.name.clone(), val_decl.name.clone()))
            .cloned()
        else {
            return Ok(value);
        };
        let Some(&boxer_idx) = self.by_name.get(&boxer_name) else {
            return Ok(value);
        };
        let ret_ty = match self.signatures[boxer_idx].declared_return.clone() {
            Some(declared) => declared,
            None => self.ensure_typed(boxer_idx)?,
        };
        Ok(TypedExpr::call_with_type(
            span,
            ret_ty,
            CallTarget::Function(FunctionId::new(boxer_idx as u32)),
            vec![value],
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
        self.with_depth(|analyzer| analyzer.ensure_typed_inner(index))
    }

    fn ensure_typed_inner(&mut self, index: usize) -> Result<Type, SemanticError> {
        self.observe()?;
        match &self.states[index] {
            TypedState::Done(return_type) => Ok(return_type.clone()),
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
                let return_type = typed.return_type.clone();
                self.typed[index] = Some(typed);
                self.states[index] = TypedState::Done(return_type.clone());
                Ok(return_type)
            }
        }
    }

    /// Types one function body and builds its shared-IR record.
    fn type_body(&mut self, index: usize) -> Result<TypedFunction, SemanticError> {
        self.observe()?;
        let span = self.decl_of(index).map(|decl| decl.span).unwrap();
        let module_id = ModuleId::new(self.decl_order[index].0 as u32);

        let mut context = FnContext {
            module: module_id,
            params: Vec::new(),
            capture_definitions: HashMap::new(),
            locals: Vec::new(),
            next_local: 0,
            scopes: vec![HashMap::new()],
            return_type: self.signatures[index].declared_return.clone(),
            loop_depth: 0,
            pending_stmts: Vec::new(),
            yield_targets: Vec::new(),
        };

        // Bind parameters first; they live in scope 0 for the whole body.
        let param_decls: Vec<Param> = self
            .decl_of(index)
            .map(|decl| decl.params.clone())
            .unwrap_or_default();
        for param in param_decls {
            self.observe()?;
            let ty = resolve_type(&param.ty, self.schema.as_ref(), &self.type_names)?;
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
                .insert(param.name.clone(), (Binding::Param(id), ty.clone()))
                .is_some()
            {
                return Err(SemanticError {
                    code: "QI4104",
                    message: format!("duplicate parameter name `{}`", param.name),
                    span: param.span,
                });
            }
            self.record_binding_type(param.span, &ty, false);
            context
                .params
                .push(TypedParameter::new(id, param.name, param.span, ty));
            self.record_definition(param.span, param.span);
        }

        let body_decls: Vec<Stmt> = self
            .decl_of(index)
            .map(|decl| decl.body.stmts.clone())
            .unwrap_or_default();
        let body = self.type_stmts(&mut context, &body_decls)?;

        // A value-returning function must return on every reachable path.
        let return_type = context.return_type.unwrap_or(Type::Unit);
        if return_type == Type::BytesView {
            return Err(semantic(
                "QI4603",
                "read-only `BytesView` cannot be returned from a function",
                self.decl_of(index).map(|decl| decl.name_span).unwrap(),
            ));
        }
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
        self.with_depth(|analyzer| analyzer.type_stmts_inner(context, stmts))
    }

    fn type_stmts_inner(
        &mut self,
        context: &mut FnContext,
        stmts: &[Stmt],
    ) -> Result<Vec<TypedStmt>, SemanticError> {
        self.observe()?;
        let mut typed = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            self.observe()?;
            let prev_pending = context.pending_stmts.len();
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
                } => {
                    let emitted = self.type_for(context, *span, var, *var_span, start, end, body)?;
                    if context.pending_stmts.len() > prev_pending {
                        typed.extend(context.pending_stmts.drain(prev_pending..));
                    }
                    typed.extend(emitted);
                }
                Stmt::ForEach {
                    span,
                    var,
                    var_span,
                    iterable,
                    body,
                } => {
                    let emitted =
                        self.type_foreach(context, *span, var, *var_span, iterable, body)?;
                    if context.pending_stmts.len() > prev_pending {
                        typed.extend(context.pending_stmts.drain(prev_pending..));
                    }
                    typed.extend(emitted);
                }
                Stmt::Match {
                    span,
                    scrutinee,
                    arms,
                } => {
                    let emitted = self.type_match_stmts(context, *span, scrutinee, arms)?;
                    if context.pending_stmts.len() > prev_pending {
                        typed.extend(context.pending_stmts.drain(prev_pending..));
                    }
                    typed.extend(emitted);
                }
                other => {
                    let emitted = self.type_stmt(context, other)?;
                    if context.pending_stmts.len() > prev_pending {
                        typed.extend(context.pending_stmts.drain(prev_pending..));
                    }
                    typed.push(emitted);
                }
            }
        }
        Ok(typed)
    }

    fn type_stmt(
        &mut self,
        context: &mut FnContext,
        stmt: &Stmt,
    ) -> Result<TypedStmt, SemanticError> {
        self.observe()?;
        match stmt {
            Stmt::Match { span, .. } => Err(SemanticError {
                code: "QI4112",
                message: "`match` reached per-statement typing un-desugared".into(),
                span: *span,
            }),
            Stmt::Let {
                name,
                name_span,
                ty,
                span,
                value,
            } => {
                let mut typed_value = self.type_expr(context, value)?;
                if typed_value.ty == Type::Unit {
                    return Err(SemanticError {
                        code: "QI4102",
                        message:
                            "`let` bindings cannot hold Unit; this expression produces no value"
                                .into(),
                        span: value.span,
                    });
                }
                if let Some(ann) = ty {
                    let expected = resolve_type(ann, self.schema.as_ref(), &self.type_names)?;
                    if expected == Type::Unit {
                        return Err(SemanticError {
                            code: "QI4102",
                            message: "`let` bindings cannot have type Unit".into(),
                            span: value.span,
                        });
                    }
                    typed_value = self.coerce_to_expected(typed_value, &expected, value.span)?;
                    if typed_value.ty != expected {
                        return Err(SemanticError {
                            code: "QI4102",
                            message: format!(
                                "`let` binding `{name}` declared as {}, found {}",
                                expected.name(),
                                typed_value.ty.name()
                            ),
                            span: value.span,
                        });
                    }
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
                    typed_value.ty.clone(),
                ));
                let scope = context.scopes.last_mut().unwrap();
                scope.insert(name.clone(), (Binding::Local(id), typed_value.ty.clone()));
                self.record_definition(*name_span, *name_span);
                self.record_binding_type(*name_span, &typed_value.ty, true);
                Ok(TypedStmt::let_binding(*span, id, typed_value))
            }
            Stmt::Return { span, value } => {
                let expected = context.return_type.clone();
                match (value, expected) {
                    (None, None) | (None, Some(Type::Unit)) => {
                        context.return_type = Some(Type::Unit);
                        Ok(TypedStmt::return_unit(*span))
                    }
                    (None, Some(expected)) => Err(SemanticError {
                        code: "QI4107",
                        message: format!(
                            "bare `return` requires a Unit function; this function returns {}",
                            expected.name()
                        ),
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
                        if typed.ty == Type::Unit {
                            return Err(SemanticError {
                                code: "QI4102",
                                message:
                                    "cannot return a Unit expression; use bare `return` instead"
                                        .into(),
                                span: expr.span,
                            });
                        }
                        context.return_type = Some(typed.ty.clone());
                        Ok(TypedStmt::return_value(*span, typed))
                    }
                    (Some(expr), Some(expected)) => {
                        let typed = self.type_expr(context, expr)?;
                        let typed = self.coerce_to_expected(typed, &expected, expr.span)?;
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
            Stmt::Yield { span, value } => {
                let typed = self.type_expr(context, value)?;
                if typed.ty == Type::Unit {
                    return Err(SemanticError {
                        code: "QI4102",
                        message: "value-returning `if`/`match` branch cannot produce Unit".into(),
                        span: value.span,
                    });
                }
                let Some((res_id, expected_slot)) = context.yield_targets.last_mut() else {
                    return Err(SemanticError {
                        code: "QI4102",
                        message: "internal yield statement outside value-returning block".into(),
                        span: *span,
                    });
                };
                let res_id = *res_id;
                match expected_slot {
                    None => {
                        *expected_slot = Some(typed.ty.clone());
                    }
                    Some(expected) if *expected != typed.ty => {
                        return Err(SemanticError {
                            code: "QI4102",
                            message: format!(
                                "value-returning `if`/`match` branch produces {}, expected {}",
                                typed.ty.name(),
                                expected.name()
                            ),
                            span: value.span,
                        });
                    }
                    Some(_) => {}
                }
                Ok(TypedStmt::let_binding(*span, res_id, typed))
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
                Ok(TypedStmt::conditional(
                    *span, typed_cond, typed_then, typed_else,
                ))
            }
            Stmt::While { span, cond, body } => {
                let cond_pending_start = context.pending_stmts.len();
                let typed_cond = self.type_expr(context, cond)?;
                let cond_hoisted: Vec<TypedStmt> =
                    context.pending_stmts.drain(cond_pending_start..).collect();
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
                let mut typed_body = self.type_block(context, body)?;
                context.loop_depth -= 1;
                context.scopes.pop();
                if cond_hoisted.is_empty() {
                    Ok(TypedStmt::loop_stmt(*span, typed_cond, typed_body))
                } else {
                    let mut stmts = cond_hoisted;
                    let break_cond = self.comparison_helper_call(
                        context.module,
                        cond.span,
                        ComparisonHelper::Not,
                        vec![typed_cond],
                    )?;
                    stmts.push(TypedStmt::conditional(
                        cond.span,
                        break_cond,
                        TypedBlock::new(cond.span, vec![TypedStmt::break_stmt(cond.span)]),
                        None,
                    ));
                    stmts.extend(typed_body.statements);
                    typed_body.statements = stmts;
                    Ok(TypedStmt::loop_stmt(
                        *span,
                        TypedExpr::boolean(*span, true),
                        typed_body,
                    ))
                }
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
                let (binding, expected) =
                    self.lookup(context, name).ok_or_else(|| {
                        let suggestion = self.suggest_name_in_context(context, name);
                        SemanticError {
                            code: "QI4101",
                            message: format!("cannot assign to unknown name `{name}`{suggestion}"),
                            span: *name_span,
                        }
                    })?;
                let local = match binding {
                    Binding::Local(local) => local,
                    Binding::Param(_) | Binding::Pattern(_) => {
                        let kind = if matches!(binding, Binding::Param(_)) {
                            "parameter"
                        } else {
                            "pattern binding"
                        };
                        return Err(SemanticError {
                            code: "QI4110",
                            message: format!(
                                "{kind} `{name}` is immutable; introduce a `let` binding instead"
                            ),
                            span: *name_span,
                        });
                    }
                };
                self.record_binding(context, binding, *name_span);
                let typed_value = self.type_expr(context, value)?;
                let typed_value = self.coerce_to_expected(typed_value, &expected, value.span)?;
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
            Stmt::For { span, .. } | Stmt::ForEach { span, .. } => Err(SemanticError {
                code: "QI4112",
                message: "`for` reached per-statement typing un-desugared".into(),
                span: *span,
            }),
        }
    }

    fn named_declaration(
        &self,
        name: &str,
        span: Span,
    ) -> Result<(SchemaTypeId, RawDecl), SemanticError> {
        self.observe()?;
        let raw = self
            .type_names
            .get(name)
            .ok_or_else(|| semantic("QI4101", format!("unknown type `{name}`"), span))?;
        let schema = self.schema.as_ref().unwrap();
        let id = schema.type_id(*raw).unwrap();
        let declaration = schema.declaration(&id).unwrap().clone();
        Ok((id, declaration))
    }

    fn type_structure(
        &mut self,
        context: &mut FnContext,
        name: &str,
        name_span: Span,
        fields: &[(String, Span, Expr)],
        base: Option<&Expr>,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        let (id, declaration) = self.named_declaration(name, name_span)?;
        let RawDeclKind::Struct(members) = declaration.kind else {
            return Err(semantic(
                "QI4102",
                "struct construction requires a struct type, found enum",
                name_span,
            ));
        };
        let mut seen = vec![false; members.len()];
        let mut typed_fields: Vec<TypedFieldInitializer> = Vec::new();
        for (field_name, field_span, value) in fields {
            let (index, member) = members
                .iter()
                .enumerate()
                .find(|(_, f)| f.name == *field_name)
                .ok_or_else(|| {
                    let suggestion = format_suggestion(suggest_closest(
                        field_name,
                        members.iter().map(|m| m.name.as_str()),
                    ));
                    semantic(
                        "QI4101",
                        format!("unknown field `{field_name}`{suggestion}"),
                        *field_span,
                    )
                })?;
            if seen[index] {
                return Err(semantic(
                    "QI4104",
                    format!("duplicate field argument `{field_name}`"),
                    *field_span,
                ));
            }
            seen[index] = true;
            self.record_field(&declaration.name, field_name, *field_span);
            let before = context.pending_stmts.len();
            let typed = self.type_expr(context, value)?;
            if context.pending_stmts.len() > before {
                let mut insert_at = before;
                for prev in &mut typed_fields {
                    self.spill_expr_at(context, &mut insert_at, &mut prev.value);
                }
            }
            let expected = member_type(member.ty, self.schema.as_ref().unwrap());
            let typed = self.coerce_to_expected(typed, &expected, value.span)?;
            if typed.ty != expected {
                return Err(semantic(
                    "QI4102",
                    format!(
                        "field `{field_name}` requires {}, found {}",
                        expected.name(),
                        typed.ty.name()
                    ),
                    value.span,
                ));
            }
            typed_fields.push(TypedFieldInitializer {
                field: index,
                span: *field_span,
                value: typed,
            });
        }
        if let Some(base_expr) = base {
            let before = context.pending_stmts.len();
            let typed_base = self.type_expr(context, base_expr)?;
            if context.pending_stmts.len() > before {
                let mut insert_at = before;
                for prev in &mut typed_fields {
                    self.spill_expr_at(context, &mut insert_at, &mut prev.value);
                }
            }
            let struct_ty = Type::Named(id.clone());
            if typed_base.ty != struct_ty {
                let found_name = match &typed_base.ty {
                    Type::Named(other_id) => self
                        .schema
                        .as_ref()
                        .and_then(|s| s.declaration(other_id).ok())
                        .map(|d| d.name.as_str())
                        .unwrap_or("Named"),
                    other => other.name(),
                };
                return Err(semantic(
                    "QI4102",
                    format!(
                        "struct update base must be {}, found {}",
                        declaration.name, found_name
                    ),
                    base_expr.span,
                ));
            }
            let mut override_param_by_member: Vec<Option<(usize, Span)>> = vec![None; members.len()];
            let mut helper_params = Vec::with_capacity(typed_fields.len() + 1);
            let mut call_args = Vec::with_capacity(typed_fields.len() + 1);
            for (ov_idx, tf) in typed_fields.into_iter().enumerate() {
                override_param_by_member[tf.field] = Some((ov_idx, tf.span));
                helper_params.push(TypedParameter::new(
                    ParameterId::new(ov_idx as u32),
                    format!("__ov_{}", tf.field),
                    tf.span,
                    tf.value.ty.clone(),
                ));
                call_args.push(tf.value);
            }
            let base_param_id = ParameterId::new(helper_params.len() as u32);
            helper_params.push(TypedParameter::new(
                base_param_id,
                "__base",
                base_expr.span,
                struct_ty.clone(),
            ));
            call_args.push(typed_base);

            let mut helper_fields = Vec::with_capacity(members.len());
            for (member_idx, member) in members.iter().enumerate() {
                let field_ty = member_type(member.ty, self.schema.as_ref().unwrap());
                let (field_span, field_value) = match override_param_by_member[member_idx] {
                    Some((ov_idx, fspan)) => (
                        fspan,
                        TypedExpr::parameter(fspan, ParameterId::new(ov_idx as u32), field_ty),
                    ),
                    None => (
                        span,
                        TypedExpr {
                            span,
                            ty: field_ty,
                            kind: TypedExprKind::FieldRead {
                                value: Box::new(TypedExpr::parameter(
                                    span,
                                    base_param_id,
                                    struct_ty.clone(),
                                )),
                                field: member_idx,
                                field_span: span,
                            },
                        },
                    ),
                };
                helper_fields.push(TypedFieldInitializer {
                    field: member_idx,
                    span: field_span,
                    value: field_value,
                });
            }

            let fn_index = self
                .signatures
                .len()
                .checked_add(self.comparison_helpers.len())
                .ok_or_else(|| function_id_limit_error(span))?;
            let fn_id = checked_function_id(fn_index, span)?;
            self.comparison_helpers.push(TypedFunction::new(
                fn_id,
                context.module,
                format!("$qi$struct_update${}", fn_id.raw()),
                span,
                helper_params,
                struct_ty.clone(),
                vec![TypedStmt::return_value(
                    span,
                    TypedExpr {
                        span,
                        ty: struct_ty.clone(),
                        kind: TypedExprKind::StructConstruct {
                            ty: id,
                            fields: helper_fields,
                        },
                    },
                )],
            ));
            return Ok(TypedExpr::call_with_type(
                span,
                struct_ty,
                CallTarget::Function(fn_id),
                call_args,
            ));
        }
        if let Some(index) = seen.iter().position(|seen| !seen) {
            return Err(semantic(
                "QI4006",
                format!("missing field argument `{}`", members[index].name),
                name_span,
            ));
        }
        Ok(TypedExpr {
            span,
            ty: Type::Named(id.clone()),
            kind: TypedExprKind::StructConstruct {
                ty: id,
                fields: typed_fields,
            },
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn type_enumeration(
        &mut self,
        context: &mut FnContext,
        name: &str,
        name_span: Span,
        variant: &str,
        variant_span: Span,
        payloads: Option<&[Expr]>,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        let (id, declaration) = self.named_declaration(name, name_span)?;
        // Support `Interface::from(concrete_val)` explicit boxing and `Type::static_fn(args)`.
        if self.traits.interfaces.contains(&declaration.name) && variant == "from" {
            let Some(args) = payloads else {
                return Err(semantic(
                    "QI4006",
                    format!(
                        "`{}::from` requires a concrete value argument in parentheses",
                        traits::display_type_name(&declaration.name)
                    ),
                    variant_span,
                ));
            };
            if args.len() != 1 {
                return Err(semantic(
                    "QI4006",
                    format!(
                        "`{}::from` takes 1 argument, found {}",
                        traits::display_type_name(&declaration.name),
                        args.len()
                    ),
                    span,
                ));
            }
            let typed_val = self.type_expr(context, &args[0])?;
            let target_iface = Type::Named(id.clone());
            if typed_val.ty == target_iface {
                return Ok(typed_val);
            }
            let coerced = self.coerce_to_expected(typed_val, &target_iface, args[0].span)?;
            if coerced.ty != target_iface {
                return Err(semantic(
                    "QI4704",
                    format!(
                        "type {} does not implement interface `{}`",
                        coerced.ty.name(),
                        traits::display_type_name(&declaration.name)
                    ),
                    args[0].span,
                ));
            }
            return Ok(coerced);
        }
        let is_enum_variant = matches!(&declaration.kind, RawDeclKind::Enum(vs) if vs.iter().any(|v| v.name == variant));
        if !is_enum_variant {
            if let Some(mangled) = self
                .traits
                .static_methods
                .get(&(declaration.name.clone(), variant.to_owned()))
                .cloned()
            {
                let Some(args) = payloads else {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "associated function `{}::{variant}` requires parentheses `(...)`",
                            traits::display_type_name(&declaration.name)
                        ),
                        variant_span,
                    ));
                };
                return self.type_call(context, &mangled, variant_span, args, span);
            }
        }
        let RawDeclKind::Enum(variants) = declaration.kind else {
            return Err(semantic(
                "QI4102",
                "variant construction requires an enum type, found struct",
                name_span,
            ));
        };
        let (index, member) = variants
            .iter()
            .enumerate()
            .find(|(_, v)| v.name == variant)
            .ok_or_else(|| {
                semantic(
                    "QI4101",
                    format!("unknown variant `{variant}`"),
                    variant_span,
                )
            })?;
        self.record_variant(&declaration.name, variant, variant_span);
        if member.payloads.is_empty() != payloads.is_none()
            || member.payloads.len() != payloads.map_or(0, <[Expr]>::len)
        {
            return Err(semantic(
                "QI4006",
                "variant payload count or parentheses do not match its declaration",
                variant_span,
            ));
        }
        let mut typed_payloads = Vec::new();
        for (value, raw) in payloads.unwrap_or(&[]).iter().zip(&member.payloads) {
            let before = context.pending_stmts.len();
            let typed = self.type_expr(context, value)?;
            if context.pending_stmts.len() > before {
                self.spill_earlier_exprs(context, before, &mut typed_payloads);
            }
            let expected = member_type(*raw, self.schema.as_ref().unwrap());
            let typed = self.coerce_to_expected(typed, &expected, value.span)?;
            if typed.ty != expected {
                return Err(semantic(
                    "QI4102",
                    format!(
                        "variant payload requires {}, found {}",
                        expected.name(),
                        typed.ty.name()
                    ),
                    value.span,
                ));
            }
            typed_payloads.push(typed);
        }
        Ok(TypedExpr {
            span,
            ty: Type::Named(id.clone()),
            kind: TypedExprKind::EnumConstruct {
                ty: id,
                variant: index,
                payloads: typed_payloads,
                variant_span,
            },
        })
    }

    fn type_match_stmts(
        &mut self,
        context: &mut FnContext,
        span: Span,
        scrutinee: &Expr,
        arms: &[MatchArm],
    ) -> Result<Vec<TypedStmt>, SemanticError> {
        self.observe()?;
        let value = self.type_expr(context, scrutinee)?;
        match &value.ty {
            Type::Int | Type::String | Type::Bool => {
                self.type_scalar_match(context, span, scrutinee.span, value, arms)
            }
            Type::Named(_) => {
                let stmt = if arms.iter().any(|arm| arm.guard.is_some()) {
                    self.type_guarded_match(context, span, scrutinee.span, value, arms)?
                } else {
                    self.type_match(context, span, scrutinee.span, value, arms)?
                };
                Ok(vec![stmt])
            }
            other => Err(semantic(
                "QI4102",
                format!(
                    "match requires an enum, Int, String, or Bool value, found {}",
                    other.name()
                ),
                scrutinee.span,
            )),
        }
    }

    #[inline(never)]
    fn type_scalar_match(
        &mut self,
        context: &mut FnContext,
        span: Span,
        scrutinee_span: Span,
        value: TypedExpr,
        arms: &[MatchArm],
    ) -> Result<Vec<TypedStmt>, SemanticError> {
        self.observe()?;
        let scrutinee_ty = value.ty.clone();
        let mut wildcard_covered = false;
        let mut seen_ints: std::collections::HashSet<i64> = std::collections::HashSet::new();
        let mut seen_strs: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut seen_bools = [false; 2];
        let mut active_count = 0usize;

        for (arm_index, arm) in arms.iter().enumerate() {
            let complete = match scrutinee_ty {
                Type::Bool => wildcard_covered || (seen_bools[0] && seen_bools[1]),
                _ => wildcard_covered,
            };
            if complete {
                if arm.synthetic_fallback && arm.body.stmts.is_empty() {
                    break;
                }
                return Err(semantic(
                    "QI4104",
                    "unreachable match arm after complete coverage",
                    arm.span,
                ));
            }
            match &arm.pattern {
                MatchPattern::Wildcard => {
                    if arm.guard.is_none() {
                        let trailing_only_synthetic = arms[arm_index + 1..]
                            .iter()
                            .all(|a| a.synthetic_fallback && a.body.stmts.is_empty());
                        if arm_index + 1 != arms.len() && !trailing_only_synthetic {
                            return Err(semantic(
                                "QI4104",
                                "wildcard match arm must be last",
                                arm.span,
                            ));
                        }
                        wildcard_covered = true;
                    }
                }
                MatchPattern::Int(v) => {
                    if scrutinee_ty != Type::Int {
                        return Err(semantic(
                            "QI4102",
                            format!("integer pattern cannot match {}", scrutinee_ty.name()),
                            arm.span,
                        ));
                    }
                    if seen_ints.contains(v) {
                        return Err(semantic("QI4104", "duplicate match pattern", arm.span));
                    }
                    if arm.guard.is_none() {
                        seen_ints.insert(*v);
                    }
                }
                MatchPattern::Str(s) => {
                    if scrutinee_ty != Type::String {
                        return Err(semantic(
                            "QI4102",
                            format!("string pattern cannot match {}", scrutinee_ty.name()),
                            arm.span,
                        ));
                    }
                    if seen_strs.contains(s) {
                        return Err(semantic("QI4104", "duplicate match pattern", arm.span));
                    }
                    if arm.guard.is_none() {
                        seen_strs.insert(s.clone());
                    }
                }
                MatchPattern::Bool(b) => {
                    if scrutinee_ty != Type::Bool {
                        return Err(semantic(
                            "QI4102",
                            format!("boolean pattern cannot match {}", scrutinee_ty.name()),
                            arm.span,
                        ));
                    }
                    let idx = usize::from(*b);
                    if seen_bools[idx] {
                        return Err(semantic("QI4104", "duplicate match pattern", arm.span));
                    }
                    if arm.guard.is_none() {
                        seen_bools[idx] = true;
                    }
                }
                MatchPattern::Variant { ty_span, .. } => {
                    return Err(semantic(
                        "QI4102",
                        format!("enum variant pattern cannot match {}", scrutinee_ty.name()),
                        *ty_span,
                    ));
                }
            }
            active_count = arm_index + 1;
        }

        let complete = match scrutinee_ty {
            Type::Bool => wildcard_covered || (seen_bools[0] && seen_bools[1]),
            _ => wildcard_covered,
        };
        if !complete {
            let msg = match scrutinee_ty {
                Type::Bool => "match on Bool must cover both `true` and `false` (or `_`)",
                _ => "match on scalar value requires a `_` wildcard arm",
            };
            return Err(semantic("QI4108", msg, span));
        }

        let scrut_id = LocalId::new(context.next_local);
        context.next_local += 1;
        context.locals.push(TypedLocal::new(
            scrut_id,
            format!("$qi$match${}", scrut_id.raw()),
            scrutinee_span,
            scrutinee_ty.clone(),
        ));

        let active_arms = &arms[..active_count];
        let root_block = self.type_scalar_match_chain(context, scrut_id, &scrutinee_ty, active_arms)?;
        let mut out = Vec::with_capacity(1 + root_block.statements.len());
        out.push(TypedStmt::let_binding(span, scrut_id, value));
        out.extend(root_block.statements);
        Ok(out)
    }

    fn type_scalar_match_chain(
        &mut self,
        context: &mut FnContext,
        scrut_id: LocalId,
        scrutinee_ty: &Type,
        chain: &[MatchArm],
    ) -> Result<TypedBlock, SemanticError> {
        self.observe()?;
        let (head, tail) = chain.split_first().expect("non-empty scalar match chain");
        if tail.is_empty() {
            // Exhaustive final arm (unguarded wildcard or remaining Bool literal).
            context.scopes.push(HashMap::new());
            let body = self.type_block(context, &head.body)?;
            context.scopes.pop();
            return Ok(body);
        }

        let scrut_ref = TypedExpr::local(head.span, scrut_id, scrutinee_ty.clone());
        let lit_cond = match &head.pattern {
            MatchPattern::Wildcard => None,
            MatchPattern::Int(v) => Some(TypedExpr::binary(
                head.span,
                BinaryOperator::Equal,
                scrut_ref,
                TypedExpr::integer(head.span, *v),
            )),
            MatchPattern::Str(s) => Some(TypedExpr::call_with_type(
                head.span,
                Type::Bool,
                CallTarget::Stdlib(StdlibFunction::StringEquals),
                vec![scrut_ref, TypedExpr::string(head.span, s.clone())],
            )),
            MatchPattern::Bool(true) => Some(scrut_ref),
            MatchPattern::Bool(false) => Some(self.comparison_helper_call(
                context.module,
                head.span,
                ComparisonHelper::Not,
                vec![scrut_ref],
            )?),
            MatchPattern::Variant { .. } => unreachable!("validated above"),
        };

        context.scopes.push(HashMap::new());
        let guard_pending_start = context.pending_stmts.len();
        let typed_guard = match &head.guard {
            Some(guard_expr) => {
                let typed = self.type_expr(context, guard_expr)?;
                if typed.ty != Type::Bool {
                    context.pending_stmts.truncate(guard_pending_start);
                    context.scopes.pop();
                    return Err(semantic(
                        "QI4103",
                        format!("match guard must be Bool, found {}", typed.ty.name()),
                        guard_expr.span,
                    ));
                }
                Some(typed)
            }
            None => None,
        };
        let guard_hoisted: Vec<TypedStmt> =
            context.pending_stmts.drain(guard_pending_start..).collect();
        let then_block = self.type_block(context, &head.body)?;
        context.scopes.pop();

        let else_block = self.type_scalar_match_chain(context, scrut_id, scrutinee_ty, tail)?;

        match (lit_cond, typed_guard) {
            (Some(cond), None) => Ok(TypedBlock::new(
                head.span,
                vec![TypedStmt::conditional(
                    head.span,
                    cond,
                    then_block,
                    Some(else_block),
                )],
            )),
            (None, Some(cond)) => {
                let mut stmts = guard_hoisted;
                stmts.push(TypedStmt::conditional(
                    head.span,
                    cond,
                    then_block,
                    Some(else_block),
                ));
                Ok(TypedBlock::new(head.span, stmts))
            }
            (Some(lit), Some(guard)) => {
                let cond_id = LocalId::new(context.next_local);
                context.next_local += 1;
                context.locals.push(TypedLocal::new(
                    cond_id,
                    format!("$qi$match_cond${}", cond_id.raw()),
                    head.span,
                    Type::Bool,
                ));
                let init = TypedStmt::let_binding(
                    head.span,
                    cond_id,
                    TypedExpr::boolean(head.span, false),
                );
                let mut guard_body = guard_hoisted;
                guard_body.push(TypedStmt::let_binding(head.span, cond_id, guard));
                let eval_guard = TypedStmt::conditional(
                    head.span,
                    lit,
                    TypedBlock::new(head.span, guard_body),
                    None,
                );
                let branch = TypedStmt::conditional(
                    head.span,
                    TypedExpr::local(head.span, cond_id, Type::Bool),
                    then_block,
                    Some(else_block),
                );
                Ok(TypedBlock::new(head.span, vec![init, eval_guard, branch]))
            }
            (None, None) => Ok(then_block),
        }
    }

    fn type_match(
        &mut self,
        context: &mut FnContext,
        span: Span,
        scrutinee_span: Span,
        value: TypedExpr,
        arms: &[MatchArm],
    ) -> Result<TypedStmt, SemanticError> {
        self.observe()?;
        let Type::Named(enum_ty) = &value.ty else {
            return Err(semantic(
                "QI4102",
                "match requires an enum, Int, String, or Bool value",
                scrutinee_span,
            ));
        };
        let declaration = self
            .schema
            .as_ref()
            .unwrap()
            .declaration(enum_ty)
            .unwrap()
            .clone();
        let RawDeclKind::Enum(variants) = declaration.kind else {
            return Err(semantic(
                "QI4102",
                "match requires an enum, Int, String, or Bool value, found struct",
                scrutinee_span,
            ));
        };
        let mut covered = vec![false; variants.len()];
        let mut typed_arms = Vec::new();
        for (arm_index, arm) in arms.iter().enumerate() {
            if covered.iter().all(|covered| *covered) {
                if arm.synthetic_fallback && arm.body.stmts.is_empty() {
                    continue;
                }
                return Err(semantic(
                    "QI4104",
                    "unreachable match arm after complete coverage",
                    arm.span,
                ));
            }
            context.scopes.push(HashMap::new());
            let pattern = match &arm.pattern {
                MatchPattern::Wildcard => {
                    let only_empty_synthetic_after = arms[arm_index + 1..]
                        .iter()
                        .all(|a| a.synthetic_fallback && a.body.stmts.is_empty());
                    if !only_empty_synthetic_after {
                        return Err(semantic(
                            "QI4104",
                            "wildcard match arm must be last",
                            arm.span,
                        ));
                    }
                    covered.fill(true);
                    TypedMatchPattern::Wildcard
                }
                MatchPattern::Variant {
                    ty,
                    ty_span,
                    variant,
                    variant_span,
                    bindings,
                    ..
                } => {
                    let (pattern_ty, _) = self.named_declaration(ty, *ty_span)?;
                    if &pattern_ty != enum_ty {
                        return Err(semantic(
                            "QI4102",
                            "pattern enum type does not match the scrutinee",
                            *ty_span,
                        ));
                    }
                    let (index, member) = variants
                        .iter()
                        .enumerate()
                        .find(|(_, v)| v.name == *variant)
                        .ok_or_else(|| {
                            semantic(
                                "QI4101",
                                format!("unknown variant `{variant}`"),
                                *variant_span,
                            )
                        })?;
                    self.record_variant(&declaration.name, variant, *variant_span);
                    if covered[index] {
                        return Err(semantic("QI4104", "duplicate match variant", *variant_span));
                    }
                    covered[index] = true;
                    if member.payloads.is_empty() != bindings.is_none()
                        || member.payloads.len() != bindings.as_ref().map_or(0, Vec::len)
                    {
                        return Err(semantic(
                            "QI4006",
                            "pattern payload count or parentheses do not match its variant",
                            *variant_span,
                        ));
                    }
                    let mut slots = Vec::new();
                    for (payload, (name, name_span)) in
                        bindings.as_deref().unwrap_or(&[]).iter().enumerate()
                    {
                        if name == "_" {
                            slots.push(None);
                            continue;
                        }
                        if is_reserved_name(name) {
                            return Err(semantic(
                                "QI4005",
                                format!("pattern binding `{name}` collides with a reserved name"),
                                *name_span,
                            ));
                        }
                        if self.lookup(context, name).is_some() {
                            return Err(semantic(
                                "QI4104",
                                format!("duplicate binding name `{name}` in this function"),
                                *name_span,
                            ));
                        }
                        let ty =
                            member_type(member.payloads[payload], self.schema.as_ref().unwrap());
                        let id = LocalId::new(context.next_local);
                        context.next_local += 1;
                        context.locals.push(TypedLocal::pattern(
                            id,
                            name.clone(),
                            *name_span,
                            ty.clone(),
                            enum_ty.clone(),
                            index,
                            payload,
                        ));
                        self.record_binding_type(*name_span, &ty, true);
                        context
                            .scopes
                            .last_mut()
                            .unwrap()
                            .insert(name.clone(), (Binding::Pattern(id), ty));
                        slots.push(Some(id));
                        self.record_definition(*name_span, *name_span);
                    }
                    TypedMatchPattern::Variant {
                        variant: index,
                        bindings: slots,
                    }
                }
                MatchPattern::Int(_) | MatchPattern::Str(_) | MatchPattern::Bool(_) => {
                    return Err(semantic(
                        "QI4102",
                        "scalar pattern cannot match an enum value",
                        arm.span,
                    ));
                }
            };
            let body = self.type_block(context, &arm.body)?;
            context.scopes.pop();
            typed_arms.push(TypedMatchArm {
                span: arm.span,
                pattern,
                body,
            });
        }
        if covered.iter().any(|covered| !covered) {
            return Err(semantic(
                "QI4108",
                "match does not cover every enum variant",
                span,
            ));
        }
        Ok(TypedStmt {
            span,
            kind: TypedStmtKind::Match {
                scrutinee: value,
                arms: typed_arms,
            },
        })
    }

    #[inline(never)]
    fn type_guarded_match(
        &mut self,
        context: &mut FnContext,
        span: Span,
        scrutinee_span: Span,
        value: TypedExpr,
        arms: &[MatchArm],
    ) -> Result<TypedStmt, SemanticError> {
        self.observe()?;
        let Type::Named(enum_ty) = value.ty.clone() else {
            return Err(semantic(
                "QI4102",
                "match requires an enum, Int, String, or Bool value",
                scrutinee_span,
            ));
        };
        let declaration = self
            .schema
            .as_ref()
            .unwrap()
            .declaration(&enum_ty)
            .unwrap()
            .clone();
        let RawDeclKind::Enum(variants) = declaration.kind else {
            return Err(semantic(
                "QI4102",
                "match requires an enum, Int, String, or Bool value, found struct",
                scrutinee_span,
            ));
        };

        // Pass 1: validate every arm pattern, variant arity, duplicate/unreachable
        // coverage, and unguarded exhaustiveness.
        let mut covered = vec![false; variants.len()];
        let mut arm_targets: Vec<Option<usize>> = Vec::with_capacity(arms.len());
        let mut explicit_order: Vec<usize> = Vec::new();
        for (arm_index, arm) in arms.iter().enumerate() {
            if covered.iter().all(|c| *c) {
                if arm.synthetic_fallback && arm.body.stmts.is_empty() {
                    continue;
                }
                return Err(semantic(
                    "QI4104",
                    "unreachable match arm after complete coverage",
                    arm.span,
                ));
            }
            match &arm.pattern {
                MatchPattern::Wildcard => {
                    if arm.guard.is_none() {
                        let only_empty_synthetic_after = arms[arm_index + 1..]
                            .iter()
                            .all(|a| a.synthetic_fallback && a.body.stmts.is_empty());
                        if !only_empty_synthetic_after {
                            return Err(semantic(
                                "QI4104",
                                "wildcard match arm must be last",
                                arm.span,
                            ));
                        }
                        covered.fill(true);
                    }
                    arm_targets.push(None);
                }
                MatchPattern::Variant {
                    ty,
                    ty_span,
                    variant,
                    variant_span,
                    bindings,
                    ..
                } => {
                    let (pattern_ty, _) = self.named_declaration(ty, *ty_span)?;
                    if pattern_ty != enum_ty {
                        return Err(semantic(
                            "QI4102",
                            "pattern enum type does not match the scrutinee",
                            *ty_span,
                        ));
                    }
                    let (index, member) = variants
                        .iter()
                        .enumerate()
                        .find(|(_, v)| v.name == *variant)
                        .ok_or_else(|| {
                            semantic(
                                "QI4101",
                                format!("unknown variant `{variant}`"),
                                *variant_span,
                            )
                        })?;
                    self.record_variant(&declaration.name, variant, *variant_span);
                    if covered[index] {
                        return Err(semantic("QI4104", "duplicate match variant", *variant_span));
                    }
                    if arm.guard.is_none() {
                        covered[index] = true;
                    }
                    if member.payloads.is_empty() != bindings.is_none()
                        || member.payloads.len() != bindings.as_ref().map_or(0, Vec::len)
                    {
                        return Err(semantic(
                            "QI4006",
                            "pattern payload count or parentheses do not match its variant",
                            *variant_span,
                        ));
                    }
                    if !explicit_order.contains(&index) {
                        explicit_order.push(index);
                    }
                    arm_targets.push(Some(index));
                }
                MatchPattern::Int(_) | MatchPattern::Str(_) | MatchPattern::Bool(_) => {
                    return Err(semantic(
                        "QI4102",
                        "scalar pattern cannot match an enum value",
                        arm.span,
                    ));
                }
            }
        }
        if covered.iter().any(|c| !*c) {
            return Err(semantic(
                "QI4108",
                "match does not cover every enum variant",
                span,
            ));
        }

        let active_arms = &arms[..arm_targets.len()];
        let mut typed_arms = Vec::with_capacity(explicit_order.len() + 1);

        // Pass 2: emit ONE TypedMatchArm per explicitly mentioned variant, nesting
        // its applicable guarded arms into an `if guard { ... } else { ... }` chain.
        for &variant_index in &explicit_order {
            let member = &variants[variant_index];
            let mut chain: Vec<&MatchArm> = Vec::new();
            for (arm, target) in active_arms.iter().zip(arm_targets.iter()) {
                if *target == Some(variant_index) || target.is_none() {
                    chain.push(arm);
                    if arm.guard.is_none() {
                        break;
                    }
                }
            }

            // Allocate canonical payload LocalIds for any payload position bound by
            // at least one arm in this variant's chain.
            let mut slots: Vec<Option<LocalId>> = vec![None; member.payloads.len()];
            let mut slot_types: Vec<Type> = Vec::with_capacity(member.payloads.len());
            for payload_idx in 0..member.payloads.len() {
                let ty = member_type(member.payloads[payload_idx], self.schema.as_ref().unwrap());
                slot_types.push(ty.clone());
                let first_bind = chain.iter().find_map(|arm| match &arm.pattern {
                    MatchPattern::Variant {
                        bindings: Some(names),
                        ..
                    } => names
                        .get(payload_idx)
                        .filter(|(name, _)| name != "_")
                        .cloned(),
                    _ => None,
                });
                if let Some((first_name, first_span)) = first_bind {
                    let id = LocalId::new(context.next_local);
                    context.next_local += 1;
                    context.locals.push(TypedLocal::pattern(
                        id,
                        first_name,
                        first_span,
                        ty,
                        enum_ty.clone(),
                        variant_index,
                        payload_idx,
                    ));
                    slots[payload_idx] = Some(id);
                }
            }

            let arm_span = chain[0].span;
            let body = self.type_guarded_chain(
                context,
                &chain,
                Some((&slots, &slot_types)),
                arm_span,
            )?;
            typed_arms.push(TypedMatchArm {
                span: arm_span,
                pattern: TypedMatchPattern::Variant {
                    variant: variant_index,
                    bindings: slots,
                },
                body,
            });
        }

        // Pass 3: if any variants were not explicitly listed, collapse all remaining
        // variants into ONE `Wildcard` arm containing the wildcard chain.
        if explicit_order.len() < variants.len() {
            let wildcard_chain: Vec<&MatchArm> = active_arms
                .iter()
                .zip(arm_targets.iter())
                .filter(|(_, target)| target.is_none())
                .map(|(arm, _)| arm)
                .collect();
            let wc_span = wildcard_chain
                .first()
                .map(|a| a.span)
                .unwrap_or(span);
            let body = self.type_guarded_chain(context, &wildcard_chain, None, wc_span)?;
            typed_arms.push(TypedMatchArm {
                span: wc_span,
                pattern: TypedMatchPattern::Wildcard,
                body,
            });
        }

        Ok(TypedStmt {
            span,
            kind: TypedStmtKind::Match {
                scrutinee: value,
                arms: typed_arms,
            },
        })
    }

    fn type_guarded_chain(
        &mut self,
        context: &mut FnContext,
        chain: &[&MatchArm],
        variant_slots: Option<(&[Option<LocalId>], &[Type])>,
        fallback_span: Span,
    ) -> Result<TypedBlock, SemanticError> {
        let Some((&head, tail)) = chain.split_first() else {
            return Ok(TypedBlock::new(fallback_span, Vec::new()));
        };
        context.scopes.push(HashMap::new());
        if let (
            Some((slots, slot_types)),
            MatchPattern::Variant {
                bindings: Some(names),
                ..
            },
        ) = (variant_slots, &head.pattern)
        {
            for (payload_idx, (name, name_span)) in names.iter().enumerate() {
                if name == "_" {
                    continue;
                }
                if is_reserved_name(name) {
                    return Err(semantic(
                        "QI4005",
                        format!("pattern binding `{name}` collides with a reserved name"),
                        *name_span,
                    ));
                }
                if self.lookup(context, name).is_some() {
                    return Err(semantic(
                        "QI4104",
                        format!("duplicate binding name `{name}` in this function"),
                        *name_span,
                    ));
                }
                let id = slots[payload_idx].expect("canonical payload slot");
                context
                    .scopes
                    .last_mut()
                    .unwrap()
                    .insert(name.clone(), (Binding::Pattern(id), slot_types[payload_idx].clone()));
                self.record_definition(*name_span, *name_span);
                self.record_binding_type(*name_span, &slot_types[payload_idx], true);
            }
        }

        let guard_pending_start = context.pending_stmts.len();
        let typed_guard = match &head.guard {
            Some(guard_expr) => {
                let typed = self.type_expr(context, guard_expr)?;
                if typed.ty != Type::Bool {
                    context.pending_stmts.truncate(guard_pending_start);
                    context.scopes.pop();
                    return Err(semantic(
                        "QI4103",
                        format!("match guard must be Bool, found {}", typed.ty.name()),
                        guard_expr.span,
                    ));
                }
                Some(typed)
            }
            None => None,
        };
        let guard_hoisted: Vec<TypedStmt> =
            context.pending_stmts.drain(guard_pending_start..).collect();
        let then_block = self.type_block(context, &head.body)?;
        context.scopes.pop();

        match typed_guard {
            None => Ok(then_block),
            Some(guard_cond) => {
                let else_block =
                    self.type_guarded_chain(context, tail, variant_slots, fallback_span)?;
                let mut stmts = guard_hoisted;
                stmts.push(TypedStmt::conditional(
                    head.span,
                    guard_cond,
                    then_block,
                    Some(else_block),
                ));
                Ok(TypedBlock::new(head.span, stmts))
            }
        }
    }

    fn type_block(
        &mut self,
        context: &mut FnContext,
        block: &Block,
    ) -> Result<TypedBlock, SemanticError> {
        self.observe()?;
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
        self.observe()?;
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
        // Type `end` BEFORE pushing `var` into scope (consistent with modules/generics/closures)
        // and isolate any hoisted `?` statements so they re-evaluate on every iteration.
        let end_pending_start = context.pending_stmts.len();
        let typed_end = self.type_expr(context, end)?;
        let end_hoisted: Vec<TypedStmt> =
            context.pending_stmts.drain(end_pending_start..).collect();
        if typed_end.ty != Type::Int {
            return Err(SemanticError {
                code: "QI4102",
                message: format!("`for` range end must be Int, found {}", typed_end.ty.name()),
                span: end.span,
            });
        }

        let local = LocalId::new(context.next_local);
        context.next_local += 1;
        context
            .locals
            .push(TypedLocal::new(local, var, var_span, Type::Int));

        context.scopes.push(HashMap::new());
        let scope = context.scopes.last_mut().unwrap();
        scope.insert(var.to_string(), (Binding::Local(local), Type::Int));
        self.record_definition(var_span, var_span);
        self.record_binding_type(var_span, &Type::Int, false);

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
        if end_hoisted.is_empty() {
            Ok(vec![
                TypedStmt::let_binding(span, local, typed_start),
                TypedStmt::loop_stmt(span, condition, TypedBlock::new(body.span, typed_body)),
            ])
        } else {
            let mut loop_stmts = end_hoisted;
            let not_cond = self.comparison_helper_call(
                context.module,
                end.span,
                ComparisonHelper::Not,
                vec![condition],
            )?;
            loop_stmts.push(TypedStmt::conditional(
                end.span,
                not_cond,
                TypedBlock::new(end.span, vec![TypedStmt::break_stmt(end.span)]),
                None,
            ));
            loop_stmts.extend(typed_body);
            Ok(vec![
                TypedStmt::let_binding(span, local, typed_start),
                TypedStmt::loop_stmt(
                    span,
                    TypedExpr::boolean(span, true),
                    TypedBlock::new(body.span, loop_stmts),
                ),
            ])
        }
    }

    /// Desugars `for var in iterable { ... }` into an index-driven loop over
    /// a `List<T>` evaluated exactly once before iteration.
    #[inline(never)]
    fn type_foreach(
        &mut self,
        context: &mut FnContext,
        span: Span,
        var: &str,
        var_span: Span,
        iterable: &Expr,
        body: &Block,
    ) -> Result<Vec<TypedStmt>, SemanticError> {
        self.observe()?;
        let typed_iter = self.type_expr(context, iterable)?;
        let mut fixed_arr_info = None;
        let mut map_iter_info = None;
        if let Type::Named(struct_id) = &typed_iter.ty {
            let schema = self.schema.as_ref().unwrap();
            let decl = schema.declaration(struct_id).unwrap();
            if let Some((elem_name, arr_len)) = crate::decode_fixed_array_struct_name(&decl.name) {
                let elem_ty = match elem_name {
                    "Int" => Type::Int,
                    "Float" => Type::Float,
                    "Bool" => Type::Bool,
                    _ => unreachable!(),
                };
                fixed_arr_info = Some((struct_id.clone(), elem_ty, arr_len));
            } else if decl.name.starts_with("_qi_generic_type_map_") {
                if let RawDeclKind::Struct(fields) = &decl.kind {
                    if let Some(entries_field) = fields.first() {
                        if let Type::List(entries_list_id) = member_type(entries_field.ty, schema) {
                            if let Ok(RawListElement::Named(entry_raw_id)) =
                                schema.list_element(&entries_list_id)
                            {
                                if let Some(entry_struct_id) = schema.type_id(entry_raw_id) {
                                    if let Ok(entry_decl) = schema.declaration(&entry_struct_id) {
                                        if let RawDeclKind::Struct(entry_fields) = &entry_decl.kind
                                        {
                                            if let Some(key_field) = entry_fields.first() {
                                                let key_ty = member_type(key_field.ty, schema);
                                                map_iter_info = Some((
                                                    entries_list_id,
                                                    entry_struct_id,
                                                    key_ty,
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let list_id_opt = match &typed_iter.ty {
            Type::List(list_id) => Some(list_id.clone()),
            _ => None,
        };
        if list_id_opt.is_none() && fixed_arr_info.is_none() && map_iter_info.is_none() {
            return Err(SemanticError {
                code: "QI4102",
                message: format!(
                    "`for ... in` collection must be a List, Map, or fixed-size array, found {}",
                    typed_iter.ty.name()
                ),
                span: iterable.span,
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
        let elem_ty = if let Some(ref list_id) = list_id_opt {
            let schema = self.schema.as_ref().unwrap();
            list_element_type(schema.list_element(list_id).unwrap(), schema)
        } else if let Some((_, _, ref key_ty)) = map_iter_info {
            key_ty.clone()
        } else {
            fixed_arr_info.as_ref().unwrap().1.clone()
        };

        let iter_local = LocalId::new(context.next_local);
        context.next_local += 1;
        context.locals.push(TypedLocal::new(
            iter_local,
            format!("$qi$iter${}", iter_local.raw()),
            iterable.span,
            typed_iter.ty.clone(),
        ));

        let idx_local = LocalId::new(context.next_local);
        context.next_local += 1;
        context.locals.push(TypedLocal::new(
            idx_local,
            format!("$qi$idx${}", idx_local.raw()),
            span,
            Type::Int,
        ));

        let var_local = LocalId::new(context.next_local);
        context.next_local += 1;
        context
            .locals
            .push(TypedLocal::new(var_local, var, var_span, elem_ty.clone()));

        context.scopes.push(HashMap::new());
        context
            .scopes
            .last_mut()
            .unwrap()
            .insert(var.to_string(), (Binding::Local(var_local), elem_ty.clone()));
        self.record_definition(var_span, var_span);
        self.record_binding_type(var_span, &elem_ty, true);

        context.loop_depth += 1;
        let typed_body = self.type_stmts(context, &body.stmts)?;
        context.loop_depth -= 1;
        context.scopes.pop();

        let idx_ref = TypedExpr::local(span, idx_local, Type::Int);
        let (condition, bind_elem_stmt) = if let Some(list_id) = list_id_opt {
            let list_ref = TypedExpr::local(span, iter_local, Type::List(list_id.clone()));
            let get_elem = TypedExpr {
                span: var_span,
                ty: elem_ty,
                kind: TypedExprKind::ListGet {
                    ty: list_id.clone(),
                    value: Box::new(list_ref.clone()),
                    index: Box::new(idx_ref.clone()),
                },
            };
            let len_expr = TypedExpr {
                span,
                ty: Type::Int,
                kind: TypedExprKind::ListLength {
                    ty: list_id,
                    value: Box::new(list_ref),
                },
            };
            (
                TypedExpr::binary(span, BinaryOperator::LessThan, idx_ref, len_expr),
                TypedStmt::let_binding(var_span, var_local, get_elem),
            )
        } else if let Some((entries_list_id, entry_struct_id, key_ty)) = map_iter_info {
            let map_ref = TypedExpr::local(span, iter_local, typed_iter.ty.clone());
            let entries_expr = TypedExpr {
                span,
                ty: Type::List(entries_list_id.clone()),
                kind: TypedExprKind::FieldRead {
                    value: Box::new(map_ref),
                    field: 0,
                    field_span: span,
                },
            };
            let get_entry = TypedExpr {
                span: var_span,
                ty: Type::Named(entry_struct_id),
                kind: TypedExprKind::ListGet {
                    ty: entries_list_id.clone(),
                    value: Box::new(entries_expr.clone()),
                    index: Box::new(idx_ref.clone()),
                },
            };
            let get_key = TypedExpr {
                span: var_span,
                ty: key_ty,
                kind: TypedExprKind::FieldRead {
                    value: Box::new(get_entry),
                    field: 0,
                    field_span: var_span,
                },
            };
            let len_expr = TypedExpr {
                span,
                ty: Type::Int,
                kind: TypedExprKind::ListLength {
                    ty: entries_list_id,
                    value: Box::new(entries_expr),
                },
            };
            (
                TypedExpr::binary(span, BinaryOperator::LessThan, idx_ref, len_expr),
                TypedStmt::let_binding(var_span, var_local, get_key),
            )
        } else {
            let (struct_id, elem_ty, arr_len) = fixed_arr_info.unwrap();
            let len_expr = TypedExpr::integer(span, arr_len as i64);
            let assign_elem = build_fixed_array_get_tree(
                iter_local,
                Type::Named(struct_id),
                idx_local,
                var_local,
                &elem_ty,
                0,
                arr_len,
                var_span,
            );
            (
                TypedExpr::binary(span, BinaryOperator::LessThan, idx_ref, len_expr),
                assign_elem,
            )
        };

        // Bind element and advance index BEFORE user body so `continue` always
        // progresses cleanly without skipping the index increment.
        let mut loop_stmts = Vec::with_capacity(typed_body.len() + 2);
        loop_stmts.push(bind_elem_stmt);
        loop_stmts.push(TypedStmt::let_binding(
            span,
            idx_local,
            self.bump_expression(span, idx_local),
        ));
        loop_stmts.extend(typed_body);

        Ok(vec![
            TypedStmt::let_binding(span, iter_local, typed_iter),
            TypedStmt::let_binding(span, idx_local, TypedExpr::integer(span, 0)),
            TypedStmt::loop_stmt(span, condition, TypedBlock::new(body.span, loop_stmts)),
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

    /// Calls an internal Boolean helper owned by this operation's source
    /// module. Every generated node uses the comparison span, while argument
    /// expressions keep their original spans and left-to-right evaluation.
    fn comparison_helper_call(
        &mut self,
        module: ModuleId,
        span: Span,
        helper: ComparisonHelper,
        args: Vec<TypedExpr>,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        let index = self
            .signatures
            .len()
            .checked_add(self.comparison_helpers.len())
            .ok_or_else(|| function_id_limit_error(span))?;
        let id = checked_function_id(index, span)?;
        let parameter = |raw| TypedExpr::parameter(span, ParameterId::new(raw), Type::Bool);
        let boolean = |value| TypedExpr::boolean(span, value);
        let branch = |condition, value| {
            TypedStmt::conditional(
                span,
                condition,
                TypedBlock::new(span, vec![TypedStmt::return_value(span, value)]),
                None,
            )
        };
        let (name, arity, body) = match helper {
            ComparisonHelper::Equal => (
                "eq",
                2,
                vec![
                    branch(parameter(0), parameter(1)),
                    branch(parameter(1), boolean(false)),
                    TypedStmt::return_value(span, boolean(true)),
                ],
            ),
            ComparisonHelper::Not => (
                "not",
                1,
                vec![
                    branch(parameter(0), boolean(false)),
                    TypedStmt::return_value(span, boolean(true)),
                ],
            ),
        };
        let parameters = (0..arity)
            .map(|raw| {
                TypedParameter::new(ParameterId::new(raw), format!("p{raw}"), span, Type::Bool)
            })
            .collect();
        // '$' is not a Qi identifier character. Keep this name out of the
        // source lookup map; VM host reflection is a separate public API.
        self.comparison_helpers.push(TypedFunction::new(
            id,
            module,
            format!("$qi${name}${}", id.raw()),
            span,
            parameters,
            Type::Bool,
            body,
        ));
        Ok(TypedExpr::call_with_type(
            span,
            Type::Bool,
            CallTarget::Function(id),
            args,
        ))
    }

    /// Emits a checked signed remainder helper `$qi$int_rem$<id>(a, b) -> a - (a / b) * b`
    /// so both operands are evaluated exactly once and `% 0` / `i64::MIN % -1`
    /// trigger checked shared-VM runtime errors.
    #[inline(never)]
    fn int_rem_helper_call(
        &mut self,
        module: ModuleId,
        span: Span,
        left: TypedExpr,
        right: TypedExpr,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        let index = self
            .signatures
            .len()
            .checked_add(self.comparison_helpers.len())
            .ok_or_else(|| function_id_limit_error(span))?;
        let id = checked_function_id(index, span)?;
        let a = TypedExpr::parameter(span, ParameterId::new(0), Type::Int);
        let b = TypedExpr::parameter(span, ParameterId::new(1), Type::Int);
        let quotient = TypedExpr::binary(span, BinaryOperator::Divide, a.clone(), b.clone());
        let product = TypedExpr::binary(span, BinaryOperator::Multiply, quotient, b);
        let remainder = TypedExpr::binary(span, BinaryOperator::Subtract, a, product);
        let parameters = vec![
            TypedParameter::new(ParameterId::new(0), "a", span, Type::Int),
            TypedParameter::new(ParameterId::new(1), "b", span, Type::Int),
        ];
        self.comparison_helpers.push(TypedFunction::new(
            id,
            module,
            format!("$qi$int_rem${}", id.raw()),
            span,
            parameters,
            Type::Int,
            vec![TypedStmt::return_value(span, remainder)],
        ));
        Ok(TypedExpr::call_with_type(
            span,
            Type::Int,
            CallTarget::Function(id),
            vec![left, right],
        ))
    }

    /// Emits a tiny `$qi$bool_to_string$<id>(v: Bool) -> String` helper for `f"..."`.
    #[inline(never)]
    fn bool_to_string_helper_call(
        &mut self,
        module: ModuleId,
        span: Span,
        value: TypedExpr,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        let index = self
            .signatures
            .len()
            .checked_add(self.comparison_helpers.len())
            .ok_or_else(|| function_id_limit_error(span))?;
        let id = checked_function_id(index, span)?;
        let p0 = TypedExpr::parameter(span, ParameterId::new(0), Type::Bool);
        let body = vec![
            TypedStmt::conditional(
                span,
                p0,
                TypedBlock::new(
                    span,
                    vec![TypedStmt::return_value(
                        span,
                        TypedExpr::string(span, "true"),
                    )],
                ),
                None,
            ),
            TypedStmt::return_value(span, TypedExpr::string(span, "false")),
        ];
        let parameters = vec![TypedParameter::new(
            ParameterId::new(0),
            "v",
            span,
            Type::Bool,
        )];
        self.comparison_helpers.push(TypedFunction::new(
            id,
            module,
            format!("$qi$bool_to_string${}", id.raw()),
            span,
            parameters,
            Type::String,
            body,
        ));
        Ok(TypedExpr::call_with_type(
            span,
            Type::String,
            CallTarget::Function(id),
            vec![value],
        ))
    }

    /// Types one expression, expressing string and Boolean comparison sugar
    /// entirely through existing shared calls and typed control flow.
    fn type_expr(
        &mut self,
        context: &mut FnContext,
        expr: &Expr,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        if self.recursion_depth >= 128 {
            return Err(semantic(
                "QI4102",
                "controlled semantic recursion exceeds 128",
                control_span(),
            ));
        }
        self.recursion_depth += 1;
        let result = self.type_expr_inner(context, expr);
        self.recursion_depth -= 1;
        result
    }

    fn type_expr_inner(
        &mut self,
        context: &mut FnContext,
        expr: &Expr,
    ) -> Result<TypedExpr, SemanticError> {
        match &expr.kind {
            ExprKind::Invoke { callee, args } => {
                self.type_indirect_call(context, callee, args, expr.span)
            }
            ExprKind::Specialize { .. }
            | ExprKind::ListLiteral { .. }
            | ExprKind::MapLiteral { .. }
            | ExprKind::FixedArrayRepeat { .. } => Err(semantic(
                "QI4401",
                "generic application or collection literal was not instantiated",
                expr.span,
            )),
            ExprKind::Closure { .. } => self.type_closure_value(context, expr),
            ExprKind::ListNew { ty } => self.type_list_new(ty, expr.span),
            ExprKind::ListInit { ty, elements } => {
                self.type_list_init(context, ty, elements, expr.span)
            }
            ExprKind::MapInit(init) => {
                self.type_map_init(context, &init.map_new, &init.map_put, &init.entries, expr.span)
            }
            ExprKind::Str(value) => Ok(TypedExpr::string(expr.span, value.clone())),
            ExprKind::FormatString { parts } => self.type_format_string(context, parts, expr.span),
            ExprKind::Int(value) => Ok(TypedExpr::integer(expr.span, *value)),
            ExprKind::Bool(value) => Ok(TypedExpr::boolean(expr.span, *value)),
            ExprKind::Float(value) => self.type_float_literal(value, expr.span),
            ExprKind::Ident(name) => self.type_ident(context, name, expr.span),
            ExprKind::Call {
                callee,
                callee_span,
                args,
            } => self.type_call(context, callee, *callee_span, args, expr.span),
            ExprKind::StructConstruct {
                name,
                name_span,
                fields,
                base,
            } => self.type_structure(
                context,
                name,
                *name_span,
                fields,
                base.as_deref(),
                expr.span,
            ),
            ExprKind::EnumConstruct {
                name,
                name_span,
                variant,
                variant_span,
                payloads,
            } => self.type_enumeration(
                context,
                name,
                *name_span,
                variant,
                *variant_span,
                payloads.as_deref(),
                expr.span,
            ),
            ExprKind::FieldRead {
                value,
                field,
                field_span,
            } => self.type_field_read(context, value, field, *field_span, expr.span),
            ExprKind::Unary { op, expr: operand } => {
                self.type_unary(context, *op, operand, expr.span)
            }
            ExprKind::Binary { op, left, right } => {
                self.type_binary(context, *op, left, right, expr.span)
            }
            ExprKind::Try { expr: inner } => self.type_try(context, inner, expr.span),
            ExprKind::ValueBlock { block } => self.type_value_block(context, block, expr.span),
        }
    }

    pub(super) fn spill_expr_at(
        &self,
        context: &mut FnContext,
        insert_at: &mut usize,
        expr: &mut TypedExpr,
    ) {
        if matches!(
            expr.kind,
            TypedExprKind::Bool(_)
                | TypedExprKind::Int(_)
                | TypedExprKind::Float(_)
                | TypedExprKind::String(_)
                | TypedExprKind::Parameter(_)
        ) || expr.ty == Type::Unit
        {
            return;
        }
        let span = expr.span;
        let ty = expr.ty.clone();
        let tmp_id = LocalId::new(context.next_local);
        context.next_local += 1;
        context.locals.push(TypedLocal::new(
            tmp_id,
            format!("$qi$ord${}", tmp_id.raw()),
            span,
            ty.clone(),
        ));
        let original = std::mem::replace(expr, TypedExpr::local(span, tmp_id, ty));
        context
            .pending_stmts
            .insert(*insert_at, TypedStmt::let_binding(span, tmp_id, original));
        *insert_at += 1;
    }

    pub(super) fn spill_earlier_expr(
        &self,
        context: &mut FnContext,
        before: usize,
        expr: &mut TypedExpr,
    ) {
        let mut insert_at = before;
        self.spill_expr_at(context, &mut insert_at, expr);
    }

    pub(super) fn spill_earlier_exprs(
        &self,
        context: &mut FnContext,
        before: usize,
        exprs: &mut [TypedExpr],
    ) {
        let mut insert_at = before;
        for expr in exprs {
            self.spill_expr_at(context, &mut insert_at, expr);
        }
    }

    fn type_value_block(
        &mut self,
        context: &mut FnContext,
        block: &Block,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        if !value_block_guarantees_yield_or_diverge(&block.stmts) {
            return Err(semantic(
                "QI4107",
                "every branch of a value-returning `if`/`match` expression must produce a value or diverge",
                span,
            ));
        }
        let res_id = LocalId::new(context.next_local);
        context.next_local += 1;
        context.yield_targets.push((res_id, None));
        let pending_before = context.pending_stmts.len();
        let typed_res = self.type_block(context, block);
        let (_, yielded_ty) = context.yield_targets.pop().unwrap();
        let typed_block = match typed_res {
            Ok(b) => b,
            Err(err) => {
                context.pending_stmts.truncate(pending_before);
                return Err(err);
            }
        };
        let Some(ty) = yielded_ty else {
            return Err(semantic(
                "QI4102",
                "value-returning `if`/`match` expression has no branch producing a value",
                span,
            ));
        };
        context.locals.push(TypedLocal::new(
            res_id,
            format!("$qi$val${}", res_id.raw()),
            span,
            ty.clone(),
        ));
        context.pending_stmts.extend(typed_block.statements);
        Ok(TypedExpr::local(span, res_id, ty))
    }

    #[inline(never)]
    fn type_list_new(&self, ty: &TypeName, span: Span) -> Result<TypedExpr, SemanticError> {
        let Type::List(id) = resolve_type(ty, self.schema.as_ref(), &self.type_names)? else {
            return Err(semantic(
                "QI4102",
                "List constructor requires an explicit element type",
                span,
            ));
        };
        Ok(TypedExpr {
            span,
            ty: Type::List(id.clone()),
            kind: TypedExprKind::ListNew { ty: id },
        })
    }

    #[inline(never)]
    fn type_list_init(
        &mut self,
        context: &mut FnContext,
        ty: &TypeName,
        elements: &[Expr],
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let Type::List(id) = resolve_type(ty, self.schema.as_ref(), &self.type_names)? else {
            return Err(semantic(
                "QI4102",
                "List literal requires an explicit element type",
                span,
            ));
        };
        let expected_elem = {
            let schema = self.schema.as_ref().unwrap();
            list_element_type(schema.list_element(&id).unwrap(), schema)
        };
        let mut acc = TypedExpr {
            span,
            ty: Type::List(id.clone()),
            kind: TypedExprKind::ListNew { ty: id.clone() },
        };
        for elem in elements {
            let before = context.pending_stmts.len();
            let typed_elem = self.type_expr(context, elem)?;
            if context.pending_stmts.len() > before {
                self.spill_earlier_expr(context, before, &mut acc);
            }
            let typed_elem = self.coerce_to_expected(typed_elem, &expected_elem, elem.span)?;
            if typed_elem.ty != expected_elem {
                return Err(semantic(
                    "QI4102",
                    "list_append item must exactly match the List element type",
                    elem.span,
                ));
            }
            acc = TypedExpr {
                span,
                ty: Type::List(id.clone()),
                kind: TypedExprKind::ListAppend {
                    ty: id.clone(),
                    value: Box::new(acc),
                    item: Box::new(typed_elem),
                },
            };
        }
        Ok(acc)
    }

    #[inline(never)]
    fn type_map_init(
        &mut self,
        context: &mut FnContext,
        map_new: &str,
        map_put: &str,
        entries: &[(Expr, Expr)],
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let new_idx = *self.by_name.get(map_new).ok_or_else(|| SemanticError {
            code: "QI4004",
            message: format!("unknown function `{map_new}`"),
            span,
        })?;
        let put_idx = *self.by_name.get(map_put).ok_or_else(|| SemanticError {
            code: "QI4004",
            message: format!("unknown function `{map_put}`"),
            span,
        })?;
        let new_sig = self.signatures[new_idx].clone();
        let put_sig = self.signatures[put_idx].clone();
        if !new_sig.params.is_empty() || put_sig.params.len() != 3 {
            return Err(semantic(
                "QI4006",
                "internal Map literal helper arity mismatch",
                span,
            ));
        }
        let map_ty = match new_sig.declared_return {
            Some(declared) => declared,
            None => self.ensure_typed(new_idx)?,
        };
        let put_ret_ty = match put_sig.declared_return {
            Some(declared) => declared,
            None => self.ensure_typed(put_idx)?,
        };
        let mut acc = TypedExpr::call_with_type(
            span,
            map_ty,
            CallTarget::Function(FunctionId::new(new_idx as u32)),
            Vec::new(),
        );
        for (key_expr, val_expr) in entries {
            let before_k = context.pending_stmts.len();
            let mut typed_k = self.type_expr(context, key_expr)?;
            if context.pending_stmts.len() > before_k {
                self.spill_earlier_expr(context, before_k, &mut acc);
            }
            if typed_k.ty != put_sig.params[1] {
                return Err(SemanticError {
                    code: "QI4102",
                    message: format!(
                        "argument 2 of `{map_put}` must be {}, found {}",
                        put_sig.params[1].name(),
                        typed_k.ty.name()
                    ),
                    span: key_expr.span,
                });
            }
            let before_v = context.pending_stmts.len();
            let typed_v = self.type_expr(context, val_expr)?;
            if context.pending_stmts.len() > before_v {
                let mut insert_at = before_v;
                self.spill_expr_at(context, &mut insert_at, &mut acc);
                self.spill_expr_at(context, &mut insert_at, &mut typed_k);
            }
            if typed_v.ty != put_sig.params[2] {
                return Err(SemanticError {
                    code: "QI4102",
                    message: format!(
                        "argument 3 of `{map_put}` must be {}, found {}",
                        put_sig.params[2].name(),
                        typed_v.ty.name()
                    ),
                    span: val_expr.span,
                });
            }
            acc = TypedExpr::call_with_type(
                span,
                put_ret_ty.clone(),
                CallTarget::Function(FunctionId::new(put_idx as u32)),
                vec![acc, typed_k, typed_v],
            );
        }
        Ok(acc)
    }

    #[inline(never)]
    fn type_format_string(
        &mut self,
        context: &mut FnContext,
        parts: &[crate::ast::FormatPart],
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let mut acc: Option<TypedExpr> = None;
        for part in parts {
            let piece = match part {
                crate::ast::FormatPart::Literal(text) => {
                    if text.is_empty() {
                        continue;
                    }
                    TypedExpr::string(span, text.clone())
                }
                crate::ast::FormatPart::Expr(inner) => {
                    let before = context.pending_stmts.len();
                    let typed = self.type_expr(context, inner)?;
                    if context.pending_stmts.len() > before {
                        if let Some(prev) = acc.as_mut() {
                            self.spill_earlier_expr(context, before, prev);
                        }
                    }
                    let inner_span = inner.span;
                    match typed.ty {
                        Type::String => typed,
                        Type::Int => TypedExpr::call_with_type(
                            inner_span,
                            Type::String,
                            CallTarget::Stdlib(StdlibFunction::IntToString),
                            vec![typed],
                        ),
                        Type::Float => TypedExpr::call_with_type(
                            inner_span,
                            Type::String,
                            CallTarget::Stdlib(StdlibFunction::FloatToString),
                            vec![typed],
                        ),
                        Type::Bool => {
                            self.bool_to_string_helper_call(context.module, inner_span, typed)?
                        }
                        other => {
                            return Err(SemanticError {
                                code: "QI4102",
                                message: format!(
                                    "format string interpolation supports String, Int, Float, and Bool, found {}",
                                    other.name()
                                ),
                                span: inner_span,
                            });
                        }
                    }
                }
            };
            acc = Some(match acc {
                None => piece,
                Some(prev) => TypedExpr::call_with_type(
                    span,
                    Type::String,
                    CallTarget::Stdlib(StdlibFunction::StringConcat),
                    vec![prev, piece],
                ),
            });
        }
        Ok(acc.unwrap_or_else(|| TypedExpr::string(span, String::new())))
    }

    #[inline(never)]
    fn type_float_literal(&self, value: &str, span: Span) -> Result<TypedExpr, SemanticError> {
        let value = FiniteFloat::parse(value).map_err(|error| {
            semantic(
                "QI4202",
                format!("invalid finite Float literal: {error}"),
                span,
            )
        })?;
        Ok(TypedExpr::float(span, value))
    }

    #[inline(never)]
    fn type_ident(
        &mut self,
        context: &mut FnContext,
        name: &str,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let Some((binding, ty)) = self.lookup(context, name) else {
            if self.by_name.contains_key(name)
                || StdlibFunction::from_name(name).is_some()
                || builtin_by_name(name).is_some()
            {
                return self.type_function_reference(context, name, span);
            }
            let suggestion = self.suggest_name_in_context(context, name);
            return Err(semantic(
                "QI4101",
                format!("unknown name `{name}`{suggestion}"),
                span,
            ));
        };
        self.record_binding(context, binding, span);
        Ok(match binding {
            Binding::Param(id) => TypedExpr::parameter(span, id, ty),
            Binding::Local(id) | Binding::Pattern(id) => TypedExpr::local(span, id, ty),
        })
    }

    #[inline(never)]
    fn type_field_read(
        &mut self,
        context: &mut FnContext,
        value: &Expr,
        field: &str,
        field_span: Span,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let typed = self.type_expr(context, value)?;
        let Type::Named(id) = &typed.ty else {
            return Err(semantic(
                "QI4102",
                "field access requires a struct value",
                field_span,
            ));
        };
        let schema = self.schema.as_ref().unwrap();
        let declaration = schema.declaration(id).unwrap();
        let RawDeclKind::Struct(fields) = &declaration.kind else {
            return Err(semantic(
                "QI4102",
                "field access requires a struct, found enum",
                field_span,
            ));
        };
        let (index, member) = fields
            .iter()
            .enumerate()
            .find(|(_, f)| f.name == field)
            .ok_or_else(|| {
                let candidates = fields.iter().map(|f| f.name.as_str());
                let suggestion = format_suggestion(suggest_closest(field, candidates));
                semantic("QI4101", format!("unknown field `{field}`{suggestion}"), field_span)
            })?;
        let ty = member_type(member.ty, schema);
        self.record_field(&declaration.name, field, field_span);
        Ok(TypedExpr {
            span,
            ty,
            kind: TypedExprKind::FieldRead {
                value: Box::new(typed),
                field: index,
                field_span,
            },
        })
    }

    #[inline(never)]
    fn type_unary(
        &mut self,
        context: &mut FnContext,
        op: UnOp,
        operand: &Expr,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let typed = self.type_expr(context, operand)?;
        if op == UnOp::Not {
            if typed.ty != Type::Bool {
                return Err(semantic(
                    "QI4201",
                    "unary `!` needs a Bool operand",
                    operand.span,
                ));
            }
            return self.comparison_helper_call(
                context.module,
                span,
                ComparisonHelper::Not,
                vec![typed],
            );
        }
        if op == UnOp::BitNot {
            if typed.ty != Type::Int {
                return Err(SemanticError {
                    code: "QI4201",
                    message: format!(
                        "unary `~` needs an Int operand, found {}",
                        typed.ty.name()
                    ),
                    span: operand.span,
                });
            }
            return Ok(TypedExpr::binary(
                span,
                BinaryOperator::BitXor,
                typed,
                TypedExpr::integer(span, -1),
            ));
        }
        if typed.ty == Type::Float {
            return Ok(TypedExpr::unary(span, UnaryOperator::FloatNegate, typed));
        }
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
        Ok(TypedExpr::unary(span, UnaryOperator::Negate, typed))
    }

    #[inline(never)]
    fn type_binary(
        &mut self,
        context: &mut FnContext,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        if op == BinOp::Or {
            if let Some(fused) = self.try_fuse_or_contains_chain(context, left, right, span)? {
                return Ok(fused);
            }
        }
        let mut typed_left = self.type_expr(context, left)?;
        if matches!(op, BinOp::And | BinOp::Or) {
            let right_pending_start = context.pending_stmts.len();
            let typed_right = self.type_expr(context, right)?;
            let right_hoisted: Vec<TypedStmt> =
                context.pending_stmts.drain(right_pending_start..).collect();
            if typed_left.ty != Type::Bool || typed_right.ty != Type::Bool {
                return Err(semantic(
                    "QI4201",
                    "logical operators require two Bool operands",
                    span,
                ));
            }
            if right_hoisted.is_empty() && !typed_expr_contains_try(&typed_right) {
                return self.short_circuit_call(context.module, span, op, typed_left, typed_right);
            }
            // Preserve strict short-circuit semantics when RHS contains `?` (including direct
            // `ResultInt?`/`OptionInt?` which must remain in the enclosing function's return type).
            let res_id = LocalId::new(context.next_local);
            context.next_local += 1;
            context.locals.push(TypedLocal::new(
                res_id,
                format!("$qi$sc_{}", res_id.raw()),
                span,
                Type::Bool,
            ));
            let initial = op == BinOp::Or;
            context.pending_stmts.push(TypedStmt::let_binding(
                span,
                res_id,
                TypedExpr::boolean(span, initial),
            ));
            let mut branch_stmts = right_hoisted;
            branch_stmts.push(TypedStmt::let_binding(span, res_id, typed_right));
            let cond = if op == BinOp::And {
                typed_left
            } else {
                self.comparison_helper_call(
                    context.module,
                    left.span,
                    ComparisonHelper::Not,
                    vec![typed_left],
                )?
            };
            context.pending_stmts.push(TypedStmt::conditional(
                span,
                cond,
                TypedBlock::new(right.span, branch_stmts),
                None,
            ));
            return Ok(TypedExpr::local(span, res_id, Type::Bool));
        }
        let before_right = context.pending_stmts.len();
        let typed_right = self.type_expr(context, right)?;
        if context.pending_stmts.len() > before_right {
            self.spill_earlier_expr(context, before_right, &mut typed_left);
        }
        self.finish_binary(context, op, typed_left, typed_right, span)
    }

    #[inline(never)]
    fn type_try(
        &mut self,
        context: &mut FnContext,
        inner: &Expr,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let typed_inner = self.type_expr(context, inner)?;
        let expected_ret = context.return_type.clone().ok_or_else(|| {
            semantic(
                "QI4115",
                "`?` requires an explicit Option or Result return type on the enclosing function",
                span,
            )
        })?;

        // 1. Built-in `ResultInt` (`int_from_string`, `int_checked_divide`, etc.)
        if typed_inner.ty == Type::ResultInt {
            if expected_ret == Type::ResultInt {
                return Ok(TypedExpr::try_unwrap(span, typed_inner));
            }
            let Type::Named(ret_id) = &expected_ret else {
                return Err(semantic(
                    "QI4115",
                    "`?` on ResultInt requires enclosing function to return ResultInt or a Result<_, String> enum",
                    span,
                ));
            };
            let ret_err_idx = self.find_enum_variant(ret_id, "Err", Some(&Type::String), span)?;
            let tmp_id = LocalId::new(context.next_local);
            context.next_local += 1;
            context.locals.push(TypedLocal::new(
                tmp_id,
                format!("$qi$try_resint_{}", tmp_id.raw()),
                span,
                Type::ResultInt,
            ));
            context
                .pending_stmts
                .push(TypedStmt::let_binding(span, tmp_id, typed_inner));
            let is_ok = TypedExpr::call_with_type(
                span,
                Type::Bool,
                CallTarget::Stdlib(StdlibFunction::ResultIsOkInt),
                vec![TypedExpr::local(span, tmp_id, Type::ResultInt)],
            );
            let not_ok = self.comparison_helper_call(
                context.module,
                span,
                ComparisonHelper::Not,
                vec![is_ok],
            )?;
            let err_msg = TypedExpr::call_with_type(
                span,
                Type::String,
                CallTarget::Stdlib(StdlibFunction::ResultErrorOrInt),
                vec![
                    TypedExpr::local(span, tmp_id, Type::ResultInt),
                    TypedExpr::string(span, String::new()),
                ],
            );
            let ret_err = TypedExpr {
                span,
                ty: expected_ret.clone(),
                kind: TypedExprKind::EnumConstruct {
                    ty: ret_id.clone(),
                    variant: ret_err_idx,
                    payloads: vec![err_msg],
                    variant_span: span,
                },
            };
            context.pending_stmts.push(TypedStmt::conditional(
                span,
                not_ok,
                TypedBlock::new(span, vec![TypedStmt::return_value(span, ret_err)]),
                None,
            ));
            return Ok(TypedExpr::call_with_type(
                span,
                Type::Int,
                CallTarget::Stdlib(StdlibFunction::ResultUnwrapOrInt),
                vec![
                    TypedExpr::local(span, tmp_id, Type::ResultInt),
                    TypedExpr::integer(span, 0),
                ],
            ));
        }

        // 2. Built-in `OptionInt`
        if typed_inner.ty == Type::OptionInt {
            if expected_ret == Type::OptionInt {
                return Ok(TypedExpr::try_unwrap(span, typed_inner));
            }
            let Type::Named(ret_id) = &expected_ret else {
                return Err(semantic(
                    "QI4115",
                    "`?` on OptionInt requires enclosing function to return OptionInt or an Option<_> enum",
                    span,
                ));
            };
            let ret_none_idx = self.find_enum_variant(ret_id, "None", None, span)?;
            let tmp_id = LocalId::new(context.next_local);
            context.next_local += 1;
            context.locals.push(TypedLocal::new(
                tmp_id,
                format!("$qi$try_optint_{}", tmp_id.raw()),
                span,
                Type::OptionInt,
            ));
            context
                .pending_stmts
                .push(TypedStmt::let_binding(span, tmp_id, typed_inner));
            let is_some = TypedExpr::call_with_type(
                span,
                Type::Bool,
                CallTarget::Stdlib(StdlibFunction::OptionIsSomeInt),
                vec![TypedExpr::local(span, tmp_id, Type::OptionInt)],
            );
            let not_some = self.comparison_helper_call(
                context.module,
                span,
                ComparisonHelper::Not,
                vec![is_some],
            )?;
            let ret_none = TypedExpr {
                span,
                ty: expected_ret.clone(),
                kind: TypedExprKind::EnumConstruct {
                    ty: ret_id.clone(),
                    variant: ret_none_idx,
                    payloads: Vec::new(),
                    variant_span: span,
                },
            };
            context.pending_stmts.push(TypedStmt::conditional(
                span,
                not_some,
                TypedBlock::new(span, vec![TypedStmt::return_value(span, ret_none)]),
                None,
            ));
            return Ok(TypedExpr::call_with_type(
                span,
                Type::Int,
                CallTarget::Stdlib(StdlibFunction::OptionUnwrapOrInt),
                vec![
                    TypedExpr::local(span, tmp_id, Type::OptionInt),
                    TypedExpr::integer(span, 0),
                ],
            ));
        }

        // 3. Generic or nominal `Ok(T)/Err(E)` or `Some(T)/None` enums (including all `qi_std` result enums!)
        let Type::Named(src_id) = typed_inner.ty.clone() else {
            return Err(semantic(
                "QI4115",
                format!(
                    "`?` requires a Result or Option enum (found `{}`)",
                    typed_inner.ty.name()
                ),
                span,
            ));
        };
        let (ok_idx, ok_ty, err_idx, err_ty_opt, is_option) = {
            let schema = self.schema.as_ref().unwrap();
            let decl = schema.declaration(&src_id).unwrap();
            let RawDeclKind::Enum(variants) = &decl.kind else {
                return Err(semantic(
                    "QI4115",
                    format!("`?` requires an enum value, found struct `{}`", decl.name),
                    span,
                ));
            };
            if variants.len() != 2 {
                return Err(semantic(
                    "QI4115",
                    format!(
                        "`?` requires a 2-variant Ok/Err or Some/None enum (found `{}` with {} variants)",
                        decl.name,
                        variants.len()
                    ),
                    span,
                ));
            }
            let ok_pos = variants
                .iter()
                .position(|v| v.name == "Ok" && v.payloads.len() == 1);
            let err_pos = variants
                .iter()
                .position(|v| v.name == "Err" && v.payloads.len() == 1);
            let some_pos = variants
                .iter()
                .position(|v| v.name == "Some" && v.payloads.len() == 1);
            let none_pos = variants
                .iter()
                .position(|v| v.name == "None" && v.payloads.is_empty());
            if let (Some(oi), Some(ei)) = (ok_pos, err_pos) {
                let ok_t = member_type(variants[oi].payloads[0], schema);
                let err_t = member_type(variants[ei].payloads[0], schema);
                (oi, ok_t, ei, Some(err_t), false)
            } else if let (Some(si), Some(ni)) = (some_pos, none_pos) {
                let some_t = member_type(variants[si].payloads[0], schema);
                (si, some_t, ni, None, true)
            } else {
                return Err(semantic(
                    "QI4115",
                    format!(
                        "`?` requires enum `{}` to have variants `Ok(T)`/`Err(E)` or `Some(T)`/`None`",
                        decl.name
                    ),
                    span,
                ));
            }
        };

        let unwrapped_id = LocalId::new(context.next_local);
        context.next_local += 1;
        context.locals.push(TypedLocal::new(
            unwrapped_id,
            format!("$qi$try_val_{}", unwrapped_id.raw()),
            span,
            ok_ty.clone(),
        ));
        let ok_bind_id = LocalId::new(context.next_local);
        context.next_local += 1;
        context.locals.push(TypedLocal::pattern(
            ok_bind_id,
            format!("$qi$try_ok_{}", ok_bind_id.raw()),
            span,
            ok_ty.clone(),
            src_id.clone(),
            ok_idx,
            0,
        ));

        let err_arm = if is_option {
            let ret_none_expr = if expected_ret == Type::OptionInt {
                TypedExpr::call_with_type(
                    span,
                    Type::OptionInt,
                    CallTarget::Stdlib(StdlibFunction::OptionNoneInt),
                    Vec::new(),
                )
            } else if let Type::Named(ret_id) = &expected_ret {
                let ret_none_idx = self.find_enum_variant(ret_id, "None", None, span)?;
                TypedExpr {
                    span,
                    ty: expected_ret.clone(),
                    kind: TypedExprKind::EnumConstruct {
                        ty: ret_id.clone(),
                        variant: ret_none_idx,
                        payloads: Vec::new(),
                        variant_span: span,
                    },
                }
            } else {
                return Err(semantic(
                    "QI4115",
                    "`?` on Option requires enclosing function to return an Option enum",
                    span,
                ));
            };
            TypedMatchArm {
                span,
                pattern: TypedMatchPattern::Variant {
                    variant: err_idx,
                    bindings: Vec::new(),
                },
                body: TypedBlock::new(span, vec![TypedStmt::return_value(span, ret_none_expr)]),
            }
        } else {
            let err_ty = err_ty_opt.unwrap();
            let err_bind_id = LocalId::new(context.next_local);
            context.next_local += 1;
            context.locals.push(TypedLocal::pattern(
                err_bind_id,
                format!("$qi$try_err_{}", err_bind_id.raw()),
                span,
                err_ty.clone(),
                src_id.clone(),
                err_idx,
                0,
            ));
            let err_val = TypedExpr::local(span, err_bind_id, err_ty.clone());
            let ret_err_expr = if expected_ret == Type::ResultInt && err_ty == Type::String {
                TypedExpr::call_with_type(
                    span,
                    Type::ResultInt,
                    CallTarget::Stdlib(StdlibFunction::ResultErrInt),
                    vec![err_val],
                )
            } else if let Type::Named(ret_id) = &expected_ret {
                let ret_err_idx = self.find_enum_variant(ret_id, "Err", Some(&err_ty), span)?;
                TypedExpr {
                    span,
                    ty: expected_ret.clone(),
                    kind: TypedExprKind::EnumConstruct {
                        ty: ret_id.clone(),
                        variant: ret_err_idx,
                        payloads: vec![err_val],
                        variant_span: span,
                    },
                }
            } else {
                return Err(semantic(
                    "QI4115",
                    format!(
                        "`?` cannot propagate error type `{}` into function returning `{}`",
                        err_ty.name(),
                        expected_ret.name()
                    ),
                    span,
                ));
            };
            TypedMatchArm {
                span,
                pattern: TypedMatchPattern::Variant {
                    variant: err_idx,
                    bindings: vec![Some(err_bind_id)],
                },
                body: TypedBlock::new(span, vec![TypedStmt::return_value(span, ret_err_expr)]),
            }
        };

        let ok_arm = TypedMatchArm {
            span,
            pattern: TypedMatchPattern::Variant {
                variant: ok_idx,
                bindings: vec![Some(ok_bind_id)],
            },
            body: TypedBlock::new(
                span,
                vec![TypedStmt::let_binding(
                    span,
                    unwrapped_id,
                    TypedExpr::local(span, ok_bind_id, ok_ty.clone()),
                )],
            ),
        };
        let arms = if ok_idx < err_idx {
            vec![ok_arm, err_arm]
        } else {
            vec![err_arm, ok_arm]
        };
        context.pending_stmts.push(TypedStmt {
            span,
            kind: TypedStmtKind::Match {
                scrutinee: typed_inner,
                arms,
            },
        });
        Ok(TypedExpr::local(span, unwrapped_id, ok_ty))
    }

    fn find_enum_variant(
        &self,
        enum_id: &SchemaTypeId,
        variant_name: &str,
        expected_payload: Option<&Type>,
        span: Span,
    ) -> Result<usize, SemanticError> {
        let schema = self.schema.as_ref().unwrap();
        let decl = schema.declaration(enum_id).unwrap();
        let RawDeclKind::Enum(variants) = &decl.kind else {
            return Err(semantic(
                "QI4115",
                format!(
                    "`?` requires enclosing function to return an enum with `{variant_name}`, found struct `{}`",
                    decl.name
                ),
                span,
            ));
        };
        let complementary_ok = match variant_name {
            "None" => "Some",
            "Err" => "Ok",
            _ => "",
        };
        let is_two_variant_result_or_option = variants.len() == 2
            && variants
                .iter()
                .any(|v| v.name == complementary_ok && v.payloads.len() == 1);
        if !is_two_variant_result_or_option {
            return Err(semantic(
                "QI4115",
                format!(
                    "`?` requires enclosing function to return a 2-variant `{complementary_ok}(T)`/`{variant_name}` enum, found `{}`",
                    decl.name
                ),
                span,
            ));
        }
        let Some((idx, variant)) = variants
            .iter()
            .enumerate()
            .find(|(_, v)| v.name == variant_name)
        else {
            return Err(semantic(
                "QI4115",
                format!(
                    "`?` requires enclosing function return enum `{}` to have variant `{variant_name}`",
                    decl.name
                ),
                span,
            ));
        };
        match expected_payload {
            None if variant.payloads.is_empty() => Ok(idx),
            Some(expected_ty) if variant.payloads.len() == 1 => {
                let actual = member_type(variant.payloads[0], schema);
                if &actual == expected_ty {
                    Ok(idx)
                } else {
                    Err(semantic(
                        "QI4115",
                        format!(
                            "`?` error type mismatch: operand produces `Err({})`, but enclosing function returns `Err({})`",
                            expected_ty.name(),
                            actual.name()
                        ),
                        span,
                    ))
                }
            }
            _ => Err(semantic(
                "QI4115",
                format!(
                    "`?` return enum variant `{}::{variant_name}` has incompatible payload arity",
                    decl.name
                ),
                span,
            )),
        }
    }

    #[inline(never)]
    fn finish_binary(
        &mut self,
        context: &mut FnContext,
        op: BinOp,
        typed_left: TypedExpr,
        typed_right: TypedExpr,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        if typed_left.ty == Type::Float && typed_right.ty == Type::Float {
            let operator = match op {
                BinOp::Add => Some(BinaryOperator::FloatAdd),
                BinOp::Sub => Some(BinaryOperator::FloatSubtract),
                BinOp::Mul => Some(BinaryOperator::FloatMultiply),
                BinOp::Div => Some(BinaryOperator::FloatDivide),
                BinOp::Lt => Some(BinaryOperator::FloatLessThan),
                BinOp::Le => Some(BinaryOperator::FloatLessOrEqual),
                BinOp::Gt => Some(BinaryOperator::FloatGreaterThan),
                BinOp::Ge => Some(BinaryOperator::FloatGreaterOrEqual),
                BinOp::Eq => Some(BinaryOperator::FloatEqual),
                BinOp::Ne => Some(BinaryOperator::FloatNotEqual),
                BinOp::And
                | BinOp::Or
                | BinOp::Rem
                | BinOp::BitAnd
                | BinOp::BitOr
                | BinOp::BitXor
                | BinOp::Shl
                | BinOp::Shr => None,
            };
            if let Some(operator) = operator {
                return Ok(TypedExpr::binary(span, operator, typed_left, typed_right));
            }
        }

        if matches!(op, BinOp::And | BinOp::Or) {
            if typed_left.ty != Type::Bool || typed_right.ty != Type::Bool {
                return Err(semantic(
                    "QI4201",
                    "logical operators require two Bool operands",
                    span,
                ));
            }
            return self.short_circuit_call(context.module, span, op, typed_left, typed_right);
        }
        if matches!(op, BinOp::Eq | BinOp::Ne)
            && typed_left.ty == typed_right.ty
            && matches!(typed_left.ty, Type::Named(_) | Type::List(_))
        {
            let equal =
                self.aggregate_equality_call(context.module, span, typed_left, typed_right)?;
            return if op == BinOp::Eq {
                Ok(equal)
            } else {
                self.comparison_helper_call(
                    context.module,
                    span,
                    ComparisonHelper::Not,
                    vec![equal],
                )
            };
        }

        // qi sugar: String + String concatenates through the shared
        // stdlib, so no extra bytecode is required.
        if op == BinOp::Add && typed_left.ty == Type::String && typed_right.ty == Type::String {
            return Ok(TypedExpr::call_with_type(
                span,
                Type::String,
                CallTarget::Stdlib(StdlibFunction::StringConcat),
                vec![typed_left, typed_right],
            ));
        }
        // Keep String == as its existing direct stdlib call; String
        // != negates that result through one per-location helper.
        if matches!(op, BinOp::Eq | BinOp::Ne)
            && typed_left.ty == Type::String
            && typed_right.ty == Type::String
        {
            let equal = TypedExpr::call_with_type(
                span,
                Type::Bool,
                CallTarget::Stdlib(StdlibFunction::StringEquals),
                vec![typed_left, typed_right],
            );
            return if op == BinOp::Eq {
                Ok(equal)
            } else {
                self.comparison_helper_call(
                    context.module,
                    span,
                    ComparisonHelper::Not,
                    vec![equal],
                )
            };
        }
        if matches!(op, BinOp::Eq | BinOp::Ne)
            && typed_left.ty == Type::Bool
            && typed_right.ty == Type::Bool
        {
            let equal = self.comparison_helper_call(
                context.module,
                span,
                ComparisonHelper::Equal,
                vec![typed_left, typed_right],
            )?;
            return if op == BinOp::Eq {
                Ok(equal)
            } else {
                self.comparison_helper_call(
                    context.module,
                    span,
                    ComparisonHelper::Not,
                    vec![equal],
                )
            };
        }

        if op == BinOp::Rem {
            if typed_left.ty != Type::Int || typed_right.ty != Type::Int {
                return Err(SemanticError {
                    code: "QI4201",
                    message: format!(
                        "operator `%` needs two Int operands, found {} and {}",
                        typed_left.ty.name(),
                        typed_right.ty.name()
                    ),
                    span,
                });
            }
            return self.int_rem_helper_call(context.module, span, typed_left, typed_right);
        }

        let operator = match op {
            BinOp::And | BinOp::Or | BinOp::Rem => {
                unreachable!("logical and remainder operators were handled above")
            }
            BinOp::Add => BinaryOperator::Add,
            BinOp::Sub => BinaryOperator::Subtract,
            BinOp::Mul => BinaryOperator::Multiply,
            BinOp::Div => BinaryOperator::Divide,
            BinOp::BitAnd => BinaryOperator::BitAnd,
            BinOp::BitOr => BinaryOperator::BitOr,
            BinOp::BitXor => BinaryOperator::BitXor,
            BinOp::Shl => BinaryOperator::ShiftLeft,
            BinOp::Shr => BinaryOperator::ShiftRight,
            BinOp::Lt => BinaryOperator::LessThan,
            BinOp::Le => BinaryOperator::LessOrEqual,
            BinOp::Gt => BinaryOperator::GreaterThan,
            BinOp::Ge => BinaryOperator::GreaterOrEqual,
            BinOp::Eq => BinaryOperator::Equal,
            BinOp::Ne => BinaryOperator::NotEqual,
        };
        if typed_left.ty != Type::Int || typed_right.ty != Type::Int {
            let hint = if matches!(op, BinOp::Eq | BinOp::Ne) {
                " (== and != also accept two String operands or two Bool operands)"
            } else {
                ""
            };
            return Err(SemanticError {
                code: "QI4201",
                message: format!(
                    "operator `{}` needs two Int operands, found {} and {}{}",
                    operator.symbol(),
                    typed_left.ty.name(),
                    typed_right.ty.name(),
                    hint
                ),
                span,
            });
        }
        Ok(TypedExpr::binary(span, operator, typed_left, typed_right))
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
        self.observe()?;
        let mut parts = callee.split('.');
        let root = parts.next().unwrap_or(callee);
        if self.lookup(context, root).is_some() {
            let mut value = Expr {
                span: callee_span,
                kind: ExprKind::Ident(root.to_owned()),
            };
            for field in parts {
                value = Expr {
                    span: callee_span,
                    kind: ExprKind::FieldRead {
                        value: Box::new(value),
                        field: field.to_owned(),
                        field_span: callee_span,
                    },
                };
            }
            let first_definition = self.definitions.map(|index| index.len()).unwrap_or(0);
            let result = self.type_indirect_call(context, &value, args, call_span);
            if let Some(index) = self.definitions {
                index.resolve_call_components(callee_span, first_definition);
            }
            return result;
        }
        if matches!(
            callee,
            "list_length"
                | "list_get"
                | "list_append"
                | "list_set"
                | "list_remove"
                | "$qi$map_find_key"
        ) {
            return self.type_list_call(context, callee, args, call_span);
        }
        if matches!(
            callee,
            "sys_read_utf8"
                | "sys_preflight_new_utf8"
                | "string_split"
                | "string_utf8_length"
                | "string_slice"
        ) || application_extensions::is_operation(callee)
        {
            return self.type_system_call(context, callee, args, call_span);
        }
        if self.application && matches!(callee, "print" | "println" | "read_line") {
            return Err(semantic("QI4005", "application output is only delivered through AppResult; print/println/read_line are disabled", callee_span));
        }
        if callee == "List" {
            return Err(semantic(
                "QI4102",
                "empty List construction requires List<T>()",
                call_span,
            ));
        }
        if self.type_names.contains_key(callee) {
            if !args.is_empty() {
                return Err(semantic(
                    "QI4006",
                    "struct constructors require named field arguments",
                    call_span,
                ));
            }
            return self.type_structure(context, callee, callee_span, &[], None, call_span);
        }
        if callee == "view_len" {
            if args.len() != 1 {
                return Err(semantic(
                    "QI4006",
                    format!("`view_len` takes 1 argument(s), found {}", args.len()),
                    call_span,
                ));
            }
            let view = self.type_expr(context, &args[0])?;
            if !matches!(view.ty, Type::BytesView | Type::String) {
                return Err(semantic(
                    "QI4102",
                    format!(
                        "`view_len` expects BytesView or String, found {}",
                        view.ty.name()
                    ),
                    args[0].span,
                ));
            }
            return Ok(TypedExpr::view_len(call_span, view));
        }
        if callee == "load_view_u8" {
            if args.len() != 2 {
                return Err(semantic(
                    "QI4006",
                    format!("`load_view_u8` takes 2 argument(s), found {}", args.len()),
                    call_span,
                ));
            }
            let view = self.type_expr(context, &args[0])?;
            let before = context.pending_stmts.len();
            let idx = self.type_expr(context, &args[1])?;
            let mut prev = vec![view];
            if context.pending_stmts.len() > before {
                self.spill_earlier_exprs(context, before, &mut prev);
            }
            let view = prev.pop().unwrap();
            if !matches!(view.ty, Type::BytesView | Type::String) {
                return Err(semantic(
                    "QI4102",
                    format!(
                        "`load_view_u8` expects BytesView or String as argument 1, found {}",
                        view.ty.name()
                    ),
                    args[0].span,
                ));
            }
            if idx.ty != Type::Int {
                return Err(semantic(
                    "QI4102",
                    format!(
                        "`load_view_u8` expects Int as argument 2, found {}",
                        idx.ty.name()
                    ),
                    args[1].span,
                ));
            }
            return Ok(TypedExpr::load_view_u8(call_span, view, idx));
        }
        if let Some(builtin) = builtin_by_name(callee) {
            return self.type_builtin(context, builtin, args, call_span);
        }
        if let Some(stdlib) = StdlibFunction::from_name(callee) {
            return self.type_stdlib(context, stdlib, args, call_span);
        }
        let index = *self.by_name.get(callee).ok_or_else(|| {
            let suggestion = self.suggest_function_name(callee);
            SemanticError {
                code: "QI4004",
                message: format!("unknown function `{callee}`{suggestion}"),
                span: callee_span,
            }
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
            let before = context.pending_stmts.len();
            let typed = self.type_expr(context, arg)?;
            if context.pending_stmts.len() > before {
                self.spill_earlier_exprs(context, before, &mut typed_args);
            }
            let typed = self.coerce_to_expected(typed, &sig.params[position], arg.span)?;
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

    fn type_list_call(
        &mut self,
        context: &mut FnContext,
        callee: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        let arity = match callee {
            "list_length" => 1,
            "list_set" => 3,
            _ => 2,
        };
        if args.len() != arity {
            return Err(semantic(
                "QI4006",
                format!("`{callee}` takes {arity} argument(s), found {}", args.len()),
                span,
            ));
        }
        let value = self.type_expr(context, &args[0])?;
        if let Type::Named(struct_id) = &value.ty {
            let fixed = {
                let schema = self.schema.as_ref().unwrap();
                let decl = schema.declaration(struct_id).unwrap();
                crate::decode_fixed_array_struct_name(&decl.name).map(|(en, len)| {
                    let ety = match en {
                        "Int" => Type::Int,
                        "Float" => Type::Float,
                        "Bool" => Type::Bool,
                        _ => unreachable!(),
                    };
                    (struct_id.clone(), ety, len)
                })
            };
            if let Some((struct_id, elem_ty, arr_len)) = fixed {
                return self.type_fixed_array_call(
                    context, callee, value, struct_id, elem_ty, arr_len, args, span,
                );
            }
        }
        let Type::List(ty) = &value.ty else {
            return Err(semantic(
                "QI4102",
                format!("`{callee}` requires a List or fixed-size array as its first argument"),
                args[0].span,
            ));
        };
        let ty = ty.clone();
        let (result_type, kind) = match callee {
            "$qi$map_find_key" => {
                let key = self.type_expr(context, &args[1])?;
                let schema = self.schema.as_ref().unwrap();
                let Type::Named(entry) =
                    list_element_type(schema.list_element(&ty).unwrap(), schema)
                else {
                    return Err(semantic(
                        "QI4102",
                        "Map entries must be nominal structs",
                        span,
                    ));
                };
                let declaration = schema.declaration(&entry).unwrap();
                let RawDeclKind::Struct(fields) = &declaration.kind else {
                    return Err(semantic("QI4102", "Map entries must be structs", span));
                };
                let expected = fields.first().map(|field| member_type(field.ty, schema));
                if expected.as_ref() != Some(&key.ty)
                    || !matches!(key.ty, Type::Int | Type::Float | Type::Bool | Type::String)
                {
                    return Err(semantic(
                        "QI4102",
                        "primitive Map lookup requires an exactly matching scalar key",
                        args[1].span,
                    ));
                }
                (
                    Type::Int,
                    TypedExprKind::ListFindKey {
                        ty,
                        field: 0,
                        value: Box::new(value),
                        key: Box::new(key),
                    },
                )
            }
            "list_length" => (
                Type::Int,
                TypedExprKind::ListLength {
                    ty,
                    value: Box::new(value),
                },
            ),
            "list_get" => {
                let index = self.type_expr(context, &args[1])?;
                if index.ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        "list_get index must be Int",
                        args[1].span,
                    ));
                }
                let schema = self.schema.as_ref().unwrap();
                let element = list_element_type(schema.list_element(&ty).unwrap(), schema);
                (
                    element,
                    TypedExprKind::ListGet {
                        ty,
                        value: Box::new(value),
                        index: Box::new(index),
                    },
                )
            }
            "list_set" | "list_remove" => {
                let index = self.type_expr(context, &args[1])?;
                if index.ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        format!("{callee} index must be Int"),
                        args[1].span,
                    ));
                }
                let kind = if callee == "list_remove" {
                    TypedExprKind::ListRemove {
                        ty: ty.clone(),
                        value: Box::new(value),
                        index: Box::new(index),
                    }
                } else {
                    let item = self.type_expr(context, &args[2])?;
                    let element = {
                        let schema = self.schema.as_ref().unwrap();
                        list_element_type(schema.list_element(&ty).unwrap(), schema)
                    };
                    let item = self.coerce_to_expected(item, &element, args[2].span)?;
                    if item.ty != element {
                        return Err(semantic(
                            "QI4102",
                            "list_set item must exactly match the List element type",
                            args[2].span,
                        ));
                    }
                    TypedExprKind::ListSet {
                        ty: ty.clone(),
                        value: Box::new(value),
                        index: Box::new(index),
                        item: Box::new(item),
                    }
                };
                (Type::List(ty), kind)
            }
            _ => {
                let item = self.type_expr(context, &args[1])?;
                let element = {
                    let schema = self.schema.as_ref().unwrap();
                    list_element_type(schema.list_element(&ty).unwrap(), schema)
                };
                let item = self.coerce_to_expected(item, &element, args[1].span)?;
                if item.ty != element {
                    return Err(semantic(
                        "QI4102",
                        "list_append item must exactly match the List element type",
                        args[1].span,
                    ));
                }
                (
                    Type::List(ty.clone()),
                    TypedExprKind::ListAppend {
                        ty,
                        value: Box::new(value),
                        item: Box::new(item),
                    },
                )
            }
        };
        Ok(TypedExpr {
            span,
            ty: result_type,
            kind,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn type_fixed_array_call(
        &mut self,
        context: &mut FnContext,
        callee: &str,
        value: TypedExpr,
        struct_id: SchemaTypeId,
        elem_ty: Type,
        arr_len: usize,
        args: &[Expr],
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let arr_ty = Type::Named(struct_id.clone());
        let spill_arr = |context: &mut FnContext, val: TypedExpr| -> LocalId {
            if let TypedExprKind::Local(id) = val.kind {
                return id;
            }
            let id = LocalId::new(context.next_local);
            context.next_local += 1;
            context.locals.push(TypedLocal::new(
                id,
                format!("$qi$farr${}", id.raw()),
                val.span,
                val.ty.clone(),
            ));
            context
                .pending_stmts
                .push(TypedStmt::let_binding(val.span, id, val));
            id
        };
        let emit_bounds_guard = |context: &mut FnContext, idx_local: LocalId, sp: Span| {
            let trap_local = LocalId::new(context.next_local);
            context.next_local += 1;
            context.locals.push(TypedLocal::new(
                trap_local,
                format!("$qi$oob${}", trap_local.raw()),
                sp,
                Type::Int,
            ));
            let div_zero = TypedExpr::binary(
                sp,
                BinaryOperator::Divide,
                TypedExpr::integer(sp, 1),
                TypedExpr::integer(sp, 0),
            );
            let lt_zero = TypedExpr::binary(
                sp,
                BinaryOperator::LessThan,
                TypedExpr::local(sp, idx_local, Type::Int),
                TypedExpr::integer(sp, 0),
            );
            let ge_len = TypedExpr::binary(
                sp,
                BinaryOperator::GreaterOrEqual,
                TypedExpr::local(sp, idx_local, Type::Int),
                TypedExpr::integer(sp, arr_len as i64),
            );
            context.pending_stmts.push(TypedStmt::conditional(
                sp,
                lt_zero,
                TypedBlock::new(sp, vec![TypedStmt::let_binding(sp, trap_local, div_zero.clone())]),
                None,
            ));
            context.pending_stmts.push(TypedStmt::conditional(
                sp,
                ge_len,
                TypedBlock::new(sp, vec![TypedStmt::let_binding(sp, trap_local, div_zero)]),
                None,
            ));
        };

        match callee {
            "list_length" => {
                let _ = spill_arr(context, value);
                Ok(TypedExpr::integer(span, arr_len as i64))
            }
            "list_get" => {
                let index = self.type_expr(context, &args[1])?;
                if index.ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        "fixed-size array index must be Int",
                        args[1].span,
                    ));
                }
                if let TypedExprKind::Int(k) = index.kind {
                    if k < 0 || k >= arr_len as i64 {
                        return Err(semantic(
                            "QI4603",
                            format!(
                                "fixed-size array index {k} out of bounds for length {arr_len}"
                            ),
                            args[1].span,
                        ));
                    }
                    return Ok(TypedExpr {
                        span,
                        ty: elem_ty,
                        kind: TypedExprKind::FieldRead {
                            value: Box::new(value),
                            field: k as usize,
                            field_span: args[1].span,
                        },
                    });
                }
                let arr_local = spill_arr(context, value);
                let idx_local = if let TypedExprKind::Local(id) = index.kind {
                    id
                } else {
                    let id = LocalId::new(context.next_local);
                    context.next_local += 1;
                    context.locals.push(TypedLocal::new(
                        id,
                        format!("$qi$fidx${}", id.raw()),
                        index.span,
                        Type::Int,
                    ));
                    context
                        .pending_stmts
                        .push(TypedStmt::let_binding(index.span, id, index));
                    id
                };
                emit_bounds_guard(context, idx_local, span);
                let res_local = LocalId::new(context.next_local);
                context.next_local += 1;
                context.locals.push(TypedLocal::new(
                    res_local,
                    format!("$qi$fget${}", res_local.raw()),
                    span,
                    elem_ty.clone(),
                ));
                let default_val = match &elem_ty {
                    Type::Int => TypedExpr::integer(span, 0),
                    Type::Float => TypedExpr::float(span, FiniteFloat::parse("0.0").unwrap()),
                    Type::Bool => TypedExpr::boolean(span, false),
                    _ => unreachable!(),
                };
                context
                    .pending_stmts
                    .push(TypedStmt::let_binding(span, res_local, default_val));
                context.pending_stmts.push(build_fixed_array_get_tree(
                    arr_local,
                    arr_ty,
                    idx_local,
                    res_local,
                    &elem_ty,
                    0,
                    arr_len,
                    span,
                ));
                Ok(TypedExpr::local(span, res_local, elem_ty))
            }
            "list_set" => {
                let index = self.type_expr(context, &args[1])?;
                if index.ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        "list_set index must be Int",
                        args[1].span,
                    ));
                }
                let item = self.type_expr(context, &args[2])?;
                let item = self.coerce_to_expected(item, &elem_ty, args[2].span)?;
                if item.ty != elem_ty {
                    return Err(semantic(
                        "QI4102",
                        "list_set item must exactly match the fixed-size array element type",
                        args[2].span,
                    ));
                }
                let arr_local = spill_arr(context, value);
                if let TypedExprKind::Int(k) = index.kind {
                    if k < 0 || k >= arr_len as i64 {
                        return Err(semantic(
                            "QI4603",
                            format!(
                                "fixed-size array index {k} out of bounds for length {arr_len}"
                            ),
                            args[1].span,
                        ));
                    }
                    let ku = k as usize;
                    let mut fields = Vec::with_capacity(arr_len);
                    let mut item_opt = Some(item);
                    for i in 0..arr_len {
                        let fval = if i == ku {
                            item_opt.take().unwrap()
                        } else {
                            TypedExpr {
                                span,
                                ty: elem_ty.clone(),
                                kind: TypedExprKind::FieldRead {
                                    value: Box::new(TypedExpr::local(
                                        span,
                                        arr_local,
                                        arr_ty.clone(),
                                    )),
                                    field: i,
                                    field_span: span,
                                },
                            }
                        };
                        fields.push(TypedFieldInitializer {
                            field: i,
                            span,
                            value: fval,
                        });
                    }
                    return Ok(TypedExpr {
                        span,
                        ty: arr_ty,
                        kind: TypedExprKind::StructConstruct {
                            ty: struct_id,
                            fields,
                        },
                    });
                }
                let idx_local = if let TypedExprKind::Local(id) = index.kind {
                    id
                } else {
                    let id = LocalId::new(context.next_local);
                    context.next_local += 1;
                    context.locals.push(TypedLocal::new(
                        id,
                        format!("$qi$fidx${}", id.raw()),
                        index.span,
                        Type::Int,
                    ));
                    context
                        .pending_stmts
                        .push(TypedStmt::let_binding(index.span, id, index));
                    id
                };
                let item_local = LocalId::new(context.next_local);
                context.next_local += 1;
                context.locals.push(TypedLocal::new(
                    item_local,
                    format!("$qi$fitem${}", item_local.raw()),
                    item.span,
                    elem_ty.clone(),
                ));
                context
                    .pending_stmts
                    .push(TypedStmt::let_binding(item.span, item_local, item));
                emit_bounds_guard(context, idx_local, span);
                let mut fields = Vec::with_capacity(arr_len);
                for i in 0..arr_len {
                    let f_local = LocalId::new(context.next_local);
                    context.next_local += 1;
                    context.locals.push(TypedLocal::new(
                        f_local,
                        format!("$qi$fset${}_{i}", f_local.raw()),
                        span,
                        elem_ty.clone(),
                    ));
                    let orig = TypedExpr {
                        span,
                        ty: elem_ty.clone(),
                        kind: TypedExprKind::FieldRead {
                            value: Box::new(TypedExpr::local(span, arr_local, arr_ty.clone())),
                            field: i,
                            field_span: span,
                        },
                    };
                    context
                        .pending_stmts
                        .push(TypedStmt::let_binding(span, f_local, orig));
                    let cond = TypedExpr::binary(
                        span,
                        BinaryOperator::Equal,
                        TypedExpr::local(span, idx_local, Type::Int),
                        TypedExpr::integer(span, i as i64),
                    );
                    context.pending_stmts.push(TypedStmt::conditional(
                        span,
                        cond,
                        TypedBlock::new(
                            span,
                            vec![TypedStmt::let_binding(
                                span,
                                f_local,
                                TypedExpr::local(span, item_local, elem_ty.clone()),
                            )],
                        ),
                        None,
                    ));
                    fields.push(TypedFieldInitializer {
                        field: i,
                        span,
                        value: TypedExpr::local(span, f_local, elem_ty.clone()),
                    });
                }
                Ok(TypedExpr {
                    span,
                    ty: arr_ty,
                    kind: TypedExprKind::StructConstruct {
                        ty: struct_id,
                        fields,
                    },
                })
            }
            _ => Err(semantic(
                "QI4603",
                format!("`{callee}` cannot resize fixed-size POD array `[T; {arr_len}]`"),
                span,
            )),
        }
    }

    fn type_system_call(
        &mut self,
        context: &mut FnContext,
        callee: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        if !self.application {
            return Err(semantic(
                "QI4005",
                "system calls require the explicit application profile",
                span,
            ));
        }
        let schema = self.schema.as_ref().unwrap();
        let strings = Type::List(schema.list_type(RawListElement::String).unwrap());
        let named = |name: &str| Type::Named(schema.type_id(self.type_names[name]).unwrap());
        let (operation, expected, result_type) = match callee {
            "sys_now_millis" => (SystemOperation::NowMillis, vec![], named("SysTimeResult")),
            "sys_json_get" => (
                SystemOperation::JsonGet,
                vec![Type::String, Type::String],
                named("SysJsonResult"),
            ),
            "sys_http_get" => (
                SystemOperation::HttpGet,
                vec![Type::String],
                named("SysHttpResult"),
            ),
            "sys_db_query" => (
                SystemOperation::DbQuery,
                vec![Type::String, Type::String, Type::String],
                named("SysDbResult"),
            ),
            "sys_read_utf8" => (
                SystemOperation::ReadUtf8,
                vec![Type::String],
                named("ReadText"),
            ),
            "sys_preflight_new_utf8" => (
                SystemOperation::PreflightNewUtf8,
                vec![Type::String, strings],
                named("OutputPreflight"),
            ),
            "string_utf8_length" => (
                SystemOperation::StringUtf8Length,
                vec![Type::String],
                Type::Int,
            ),
            "string_slice" => (
                SystemOperation::StringSlice,
                vec![Type::String, Type::Int, Type::Int],
                Type::String,
            ),
            _ => (
                SystemOperation::StringSplit,
                vec![Type::String, Type::String],
                strings,
            ),
        };
        if args.len() != expected.len() {
            return Err(semantic(
                "QI4006",
                format!(
                    "`{callee}` takes {} argument(s), found {}",
                    expected.len(),
                    args.len()
                ),
                span,
            ));
        }
        let mut arguments = Vec::with_capacity(args.len());
        for (arg, ty) in args.iter().zip(expected) {
            let before = context.pending_stmts.len();
            let value = self.type_expr(context, arg)?;
            if context.pending_stmts.len() > before {
                self.spill_earlier_exprs(context, before, &mut arguments);
            }
            if value.ty != ty {
                return Err(semantic(
                    "QI4102",
                    format!("invalid argument type for `{callee}`"),
                    arg.span,
                ));
            }
            arguments.push(value);
        }
        Ok(TypedExpr {
            span,
            ty: result_type.clone(),
            kind: TypedExprKind::SystemCall {
                operation,
                arguments,
                result_type,
            },
        })
    }

    fn type_builtin(
        &mut self,
        context: &mut FnContext,
        builtin: Builtin,
        args: &[Expr],
        call_span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        if args.len() != builtin.arity() {
            return Err(SemanticError {
                code: "QI4006",
                message: format!(
                    "`{}` takes exactly {} argument",
                    builtin.name(),
                    builtin.arity()
                ),
                span: call_span,
            });
        }
        let typed = self.type_expr(context, &args[0])?;
        if !builtin.accepts_argument_type(&typed.ty) {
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
        self.observe()?;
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
            let before = context.pending_stmts.len();
            let typed = self.type_expr(context, arg)?;
            if context.pending_stmts.len() > before {
                self.spill_earlier_exprs(context, before, &mut typed_args);
            }
            if !stdlib.accepts_argument_at(position, &typed.ty) {
                return Err(SemanticError {
                    code: "QI4102",
                    message: format!(
                        "argument {} of `{}` must be {}, found {}",
                        position + 1,
                        stdlib.name(),
                        stdlib
                            .argument_type(position)
                            .map(|ty| ty.name())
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
                return Some((*binding, ty.clone()));
            }
        }
        None
    }

    fn suggest_name_in_context(&self, context: &FnContext, target: &str) -> String {
        let scope_names = context
            .scopes
            .iter()
            .flat_map(|scope| scope.keys().map(String::as_str));
        let fn_names = self.by_name.keys().map(String::as_str);
        format_suggestion(suggest_closest(
            target,
            scope_names
                .chain(fn_names)
                .chain(KNOWN_BUILTIN_NAMES.iter().copied()),
        ))
    }

    fn suggest_function_name(&self, target: &str) -> String {
        let fn_names = self.by_name.keys().map(String::as_str);
        format_suggestion(suggest_closest(
            target,
            fn_names.chain(KNOWN_BUILTIN_NAMES.iter().copied()),
        ))
    }
}

const KNOWN_BUILTIN_NAMES: &[&str] = &[
    "println",
    "assert",
    "list_length",
    "list_get",
    "list_append",
    "list_set",
    "list_remove",
    "map_new",
    "map_length",
    "map_contains",
    "map_get",
    "map_put",
    "map_remove",
    "map_keys",
    "map_values",
    "map_merge",
    "map_filter",
    "map_map_values",
    "string_length",
    "string_char_at",
    "string_from_char",
    "string_concat",
    "string_equals",
    "string_is_empty",
    "string_contains",
    "int_to_string",
    "int_to_float",
    "float_to_int",
    "float_to_string",
    "float_from_string",
];

fn format_suggestion(candidate: Option<&str>) -> String {
    match candidate {
        Some(name) => format!("; did you mean `{name}`?"),
        None => String::new(),
    }
}

fn suggest_closest<'a>(
    target: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    if target.len() < 2 || target.len() > 64 {
        return None;
    }
    let mut best: Option<(usize, &'a str)> = None;
    for candidate in candidates {
        if candidate.is_empty()
            || candidate == target
            || candidate.starts_with("$qi$")
            || candidate.starts_with("_qi_")
            || candidate.len() > 64
        {
            continue;
        }
        let max_len = target.len().max(candidate.len());
        let len_diff = target.len().abs_diff(candidate.len());
        if len_diff > 2 {
            continue;
        }
        let dist = levenshtein_ascii(target.as_bytes(), candidate.as_bytes());
        if dist == 0 || dist > 2 || dist * 2 > max_len {
            continue;
        }
        match best {
            None => best = Some((dist, candidate)),
            Some((best_dist, best_name))
                if dist < best_dist || (dist == best_dist && candidate < best_name) =>
            {
                best = Some((dist, candidate));
            }
            _ => {}
        }
    }
    best.map(|(_, name)| name)
}

fn levenshtein_ascii(a: &[u8], b: &[u8]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1)
                .min(curr[j] + 1)
                .min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Guard the shared u32 identity boundary instead of wrapping source/helper
/// IDs into an existing function. This code is distinct from type errors.
fn checked_function_id(index: usize, span: Span) -> Result<FunctionId, SemanticError> {
    u32::try_from(index)
        .map(FunctionId::new)
        .map_err(|_| function_id_limit_error(span))
}

fn function_id_limit_error(span: Span) -> SemanticError {
    SemanticError {
        code: "QI4007",
        message: "too many source or internal functions for the shared IR function ID space".into(),
        span,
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
            Stmt::Match {
                span,
                scrutinee,
                arms,
            } => rewritten.push(Stmt::Match {
                span: *span,
                scrutinee: scrutinee.clone(),
                arms: arms
                    .iter()
                    .map(|arm| MatchArm {
                        span: arm.span,
                        pattern: arm.pattern.clone(),
                        guard: arm.guard.clone(),
                        body: Block {
                            span: arm.body.span,
                            stmts: rewrite_for_continue(&arm.body.stmts, var, var_span),
                        },
                        synthetic_fallback: arm.synthetic_fallback,
                    })
                    .collect(),
            }),
            other => rewritten.push(other.clone()),
        }
    }
    rewritten
}

/// Possible exits from one statement list. Only normal paths reach the next
/// statement; returns and loop control survive branch merges independently.
#[derive(Clone, Copy, Default)]
struct Flow {
    normal: bool,
    returns: bool,
    breaks: bool,
    continues: bool,
}

impl Flow {
    fn normal() -> Self {
        Self {
            normal: true,
            ..Self::default()
        }
    }

    fn union(self, other: Self) -> Self {
        Self {
            normal: self.normal || other.normal,
            returns: self.returns || other.returns,
            breaks: self.breaks || other.breaks,
            continues: self.continues || other.continues,
        }
    }

    fn only_returns(self) -> bool {
        self.returns && !self.normal && !self.breaks && !self.continues
    }
}

fn typed_expr_contains_try(expr: &TypedExpr) -> bool {
    match &expr.kind {
        TypedExprKind::Try { .. } => true,
        TypedExprKind::Unary { operand: expr, .. }
        | TypedExprKind::FieldRead { value: expr, .. }
        | TypedExprKind::ListLength { value: expr, .. } => typed_expr_contains_try(expr),
        TypedExprKind::Binary { left, right, .. }
        | TypedExprKind::ListGet {
            value: left,
            index: right,
            ..
        }
        | TypedExprKind::ListAppend {
            value: left,
            item: right,
            ..
        }
        | TypedExprKind::ListRemove {
            value: left,
            index: right,
            ..
        }
        | TypedExprKind::ListFindKey {
            value: left,
            key: right,
            ..
        } => typed_expr_contains_try(left) || typed_expr_contains_try(right),
        TypedExprKind::ListSet {
            value, index, item, ..
        } => {
            typed_expr_contains_try(value)
                || typed_expr_contains_try(index)
                || typed_expr_contains_try(item)
        }
        TypedExprKind::Call { arguments, .. }
        | TypedExprKind::SystemCall { arguments, .. } => {
            arguments.iter().any(typed_expr_contains_try)
        }
        TypedExprKind::CallIndirect { callee, arguments } => {
            typed_expr_contains_try(callee) || arguments.iter().any(typed_expr_contains_try)
        }
        TypedExprKind::StructConstruct { fields, .. } => {
            fields.iter().any(|f| typed_expr_contains_try(&f.value))
        }
        TypedExprKind::EnumConstruct { payloads, .. } => {
            payloads.iter().any(typed_expr_contains_try)
        }
        TypedExprKind::Closure { captures, .. } => captures.iter().any(typed_expr_contains_try),
        TypedExprKind::ViewLen { view } | TypedExprKind::ScanRodataAc { view, .. } => {
            typed_expr_contains_try(view)
        }
        TypedExprKind::LoadViewU8 { view, index } => {
            typed_expr_contains_try(view) || typed_expr_contains_try(index)
        }
        TypedExprKind::LoadRodataU32 { index, .. } => typed_expr_contains_try(index),
        TypedExprKind::Bool(_)
        | TypedExprKind::Int(_)
        | TypedExprKind::Float(_)
        | TypedExprKind::String(_)
        | TypedExprKind::Parameter(_)
        | TypedExprKind::Local(_)
        | TypedExprKind::ListNew { .. } => false,
    }
}

fn value_block_guarantees_yield_or_diverge(stmts: &[Stmt]) -> bool {
    for stmt in stmts {
        match stmt {
            Stmt::Yield { .. }
            | Stmt::Return { .. }
            | Stmt::Break { .. }
            | Stmt::Continue { .. } => return true,
            Stmt::If {
                then_block,
                else_block: Some(else_blk),
                ..
            } => {
                if value_block_guarantees_yield_or_diverge(&then_block.stmts)
                    && value_block_guarantees_yield_or_diverge(&else_blk.stmts)
                {
                    return true;
                }
            }
            Stmt::Match { arms, .. } if !arms.is_empty() => {
                if arms
                    .iter()
                    .all(|arm| value_block_guarantees_yield_or_diverge(&arm.body.stmts))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn block_flow(stmts: &[Stmt]) -> Flow {
    let mut flow = Flow::normal();
    for stmt in stmts {
        if !flow.normal {
            break;
        }
        let next = match stmt {
            Stmt::Return { value: Some(_), .. } => Flow {
                returns: true,
                ..Flow::default()
            },
            Stmt::Break { .. } => Flow {
                breaks: true,
                ..Flow::default()
            },
            Stmt::Continue { .. } => Flow {
                continues: true,
                ..Flow::default()
            },
            Stmt::If {
                then_block,
                else_block,
                ..
            } => block_flow(&then_block.stmts).union(
                else_block
                    .as_ref()
                    .map_or_else(Flow::normal, |block| block_flow(&block.stmts)),
            ),
            Stmt::Match { arms, .. } if !arms.is_empty() => {
                arms.iter().fold(Flow::default(), |flow, arm| {
                    flow.union(block_flow(&arm.body.stmts))
                })
            }
            Stmt::While { cond, body, .. } => {
                let body = block_flow(&body.stmts);
                if cond.kind == ExprKind::Bool(true) && body.only_returns() {
                    body
                } else {
                    // Consume control for this loop. Keep the previous conservative
                    // requirement: a loop that does not prove a return needs a
                    // subsequent return, even when it might continue indefinitely.
                    Flow {
                        normal: true,
                        returns: body.returns,
                        ..Flow::default()
                    }
                }
            }
            Stmt::For { body, .. } | Stmt::ForEach { body, .. } => Flow {
                normal: true,
                returns: block_flow(&body.stmts).returns,
                ..Flow::default()
            },
            _ => Flow::normal(),
        };
        flow.normal = false;
        flow = flow.union(next);
    }
    flow
}

fn block_returns(stmts: &[Stmt]) -> bool {
    block_flow(stmts).only_returns()
}

fn resolve_type(
    ty: &TypeName,
    schema: Option<&Schema>,
    names: &HashMap<String, u32>,
) -> Result<Type, SemanticError> {
    Ok(match ty {
        TypeName::Function { span, .. } => {
            let raw = names
                .get(&function_values::signature_key(ty))
                .ok_or_else(|| semantic("QI4102", "function signature was not collected", *span))?;
            Type::Function(
                schema
                    .and_then(|schema| schema.type_id(*raw))
                    .ok_or_else(|| {
                        semantic(
                            "QI4102",
                            "function signature belongs to an unavailable schema",
                            *span,
                        )
                    })?,
            )
        }
        TypeName::Applied { span, .. } | TypeName::FixedArray { span, .. } => {
            return Err(semantic(
                "QI4401",
                "generic or fixed-array type was not instantiated",
                *span,
            ))
        }
        TypeName::List { element, span } => {
            let element = raw_list_element(element, names)?;
            let id = schema
                .and_then(|schema| schema.list_type(element))
                .ok_or_else(|| {
                    semantic(
                        "QI4102",
                        "List type was not collected into this schema",
                        *span,
                    )
                })?;
            Type::List(id)
        }
        TypeName::String => Type::String,
        TypeName::Bool => Type::Bool,
        TypeName::Int => Type::Int,
        TypeName::Float => Type::Float,
        TypeName::Named { name, .. } if name == "Unit" => Type::Unit,
        TypeName::Named { name, .. } if name == "OptionInt" => Type::OptionInt,
        TypeName::Named { name, .. } if name == "ResultInt" => Type::ResultInt,
        TypeName::Named { name, .. } if name == "BytesView" => Type::BytesView,
        TypeName::Named { name, span } => {
            let raw = names
                .get(name)
                .ok_or_else(|| semantic("QI4101", format!("unknown type `{name}`"), *span))?;
            Type::Named(schema.unwrap().type_id(*raw).unwrap())
        }
    })
}

fn member_type(ty: RawType, schema: &Schema) -> Type {
    match ty {
        RawType::String => Type::String,
        RawType::Bool => Type::Bool,
        RawType::Int => Type::Int,
        RawType::Float => Type::Float,
        RawType::OptionInt => Type::OptionInt,
        RawType::ResultInt => Type::ResultInt,
        RawType::Function(raw) => Type::Function(schema.type_id(raw).unwrap()),
        RawType::Named(raw) => Type::Named(schema.type_id(raw).unwrap()),
        RawType::List(element) => Type::List(schema.list_type(element).unwrap()),
    }
}

fn list_element_type(element: RawListElement, schema: &Schema) -> Type {
    match element {
        RawListElement::String => Type::String,
        RawListElement::Bool => Type::Bool,
        RawListElement::Int => Type::Int,
        RawListElement::Float => Type::Float,
        RawListElement::OptionInt => Type::OptionInt,
        RawListElement::ResultInt => Type::ResultInt,
        RawListElement::Function(raw) => Type::Function(schema.type_id(raw).unwrap()),
        RawListElement::Named(raw) => Type::Named(schema.type_id(raw).unwrap()),
    }
}

fn semantic(code: &'static str, message: impl Into<String>, span: Span) -> SemanticError {
    SemanticError {
        code,
        message: message.into(),
        span,
    }
}

fn is_scalar_type_name(name: &str) -> bool {
    matches!(
        name,
        "String" | "Bool" | "Int" | "Float" | "Unit" | "OptionInt" | "ResultInt" | "BytesView"
    )
}

fn raw_type(ty: &TypeName, names: &HashMap<String, u32>) -> Result<RawType, SemanticError> {
    Ok(match ty {
        TypeName::Function { span, .. } => RawType::Function(
            *names
                .get(&function_values::signature_key(ty))
                .ok_or_else(|| semantic("QI4102", "function signature was not collected", *span))?,
        ),
        TypeName::Applied { span, .. } | TypeName::FixedArray { span, .. } => {
            return Err(semantic(
                "QI4401",
                "generic or fixed-array type was not instantiated",
                *span,
            ))
        }
        TypeName::List { element, .. } => RawType::List(raw_list_element(element, names)?),
        TypeName::String => RawType::String,
        TypeName::Bool => RawType::Bool,
        TypeName::Int => RawType::Int,
        TypeName::Float => RawType::Float,
        TypeName::Named { name, .. } if name == "OptionInt" => RawType::OptionInt,
        TypeName::Named { name, .. } if name == "ResultInt" => RawType::ResultInt,
        TypeName::Named { name, span } if name == "Unit" => {
            return Err(semantic("QI4101", "unknown type `Unit`", *span));
        }
        TypeName::Named { name, span } if name == "BytesView" => {
            return Err(semantic(
                "QI4603",
                "read-only `BytesView` cannot escape into structs, enums, lists, maps, or closures",
                *span,
            ));
        }
        TypeName::Named { name, span } => RawType::Named(
            *names
                .get(name)
                .ok_or_else(|| semantic("QI4101", format!("unknown type `{name}`"), *span))?,
        ),
    })
}

fn raw_list_element(
    ty: &TypeName,
    names: &HashMap<String, u32>,
) -> Result<RawListElement, SemanticError> {
    if let TypeName::List { span, .. } = ty {
        return Err(semantic(
            "QI4102",
            "direct List<List<T>> is not supported",
            *span,
        ));
    }
    Ok(match raw_type(ty, names)? {
        RawType::String => RawListElement::String,
        RawType::Bool => RawListElement::Bool,
        RawType::Int => RawListElement::Int,
        RawType::Float => RawListElement::Float,
        RawType::OptionInt | RawType::ResultInt => {
            let TypeName::Named { name, span } = ty else {
                unreachable!()
            };
            return Err(semantic("QI4101", format!("unknown type `{name}`"), *span));
        }
        RawType::Function(raw) => RawListElement::Function(raw),
        RawType::Named(raw) => RawListElement::Named(raw),
        RawType::List(_) => {
            let TypeName::List { span, .. } = ty else {
                unreachable!()
            };
            return Err(semantic(
                "QI4102",
                "direct List<List<T>> is not supported",
                *span,
            ));
        }
    })
}

fn control_span() -> Span {
    Span::empty(lyi_diagnostics::SourceId::new(0), 0)
}

fn observe_semantic(
    observe: Option<&dyn Fn(u64) -> bool>,
    span: Span,
) -> Result<(), SemanticError> {
    if observe.is_some_and(|observe| !observe(1)) {
        return Err(semantic(
            "QI4102",
            "compilation control aborted semantic analysis",
            span,
        ));
    }
    Ok(())
}

fn collect_schema(
    units: &[SourceUnit],
    application: bool,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(Option<Schema>, HashMap<String, u32>), SemanticError> {
    observe_semantic(observe, control_span())?;
    let user_count: usize = units.iter().map(|unit| unit.types.len()).sum();
    let prelude = if application {
        let mut prelude = system_prelude();
        if application_extensions::needed(units, observe)? {
            prelude.extend(application_extensions::prelude());
        }
        prelude
    } else {
        Vec::new()
    };
    let declarations: Vec<_> = units
        .iter()
        .flat_map(|unit| &unit.types)
        .chain(prelude.iter())
        .collect();
    let mut names = HashMap::new();
    for (index, declaration) in declarations.iter().enumerate() {
        observe_semantic(observe, declaration.name_span)?;
        if index < user_count
            && (is_reserved_name(&declaration.name) || is_scalar_type_name(&declaration.name))
        {
            return Err(semantic(
                "QI4005",
                format!(
                    "type name `{}` collides with a reserved name",
                    declaration.name
                ),
                declaration.name_span,
            ));
        }
        if names
            .insert(declaration.name.clone(), index as u32)
            .is_some()
        {
            return Err(semantic(
                "QI4003",
                format!("duplicate type name `{}`", declaration.name),
                declaration.name_span,
            ));
        }
    }
    let (mentions, function_mentions) = collect_schema_mentions(units, &prelude, observe)?;
    let function_declarations = function_values::reserve_signatures(
        &function_mentions,
        declarations.len(),
        &mut names,
        observe,
    )?;
    let mut raw = Vec::new();
    for (index, declaration) in declarations.iter().enumerate() {
        observe_semantic(observe, declaration.name_span)?;
        let kind = match &declaration.kind {
            TypeDeclKind::Struct(fields) => RawDeclKind::Struct(
                fields
                    .iter()
                    .map(|field| {
                        observe_semantic(observe, field.span)?;
                        Ok(RawField {
                            name: field.name.clone(),
                            ty: raw_type(&field.ty, &names)?,
                        })
                    })
                    .collect::<Result<_, SemanticError>>()?,
            ),
            TypeDeclKind::Enum(variants) => RawDeclKind::Enum(
                variants
                    .iter()
                    .map(|variant| {
                        observe_semantic(observe, variant.span)?;
                        Ok(RawVariant {
                            name: variant.name.clone(),
                            payloads: variant
                                .payloads
                                .iter()
                                .map(|ty| {
                                    observe_semantic(observe, variant.span)?;
                                    raw_type(ty, &names)
                                })
                                .collect::<Result<_, _>>()?,
                        })
                    })
                    .collect::<Result<_, SemanticError>>()?,
            ),
        };
        raw.push(RawDecl {
            id: index as u32,
            name: declaration.name.clone(),
            kind,
        });
    }
    function_values::append_signatures(&function_declarations, &mut raw, &names, observe)?;
    let limits = function_values::schema_limits();
    let lists: Vec<_> = mentions
        .iter()
        .map(|ty| {
            observe_semantic(observe, control_span())?;
            let TypeName::List { element, .. } = ty else {
                unreachable!()
            };
            Ok(RawList {
                element: raw_list_element(element, &names)?,
            })
        })
        .collect::<Result<_, SemanticError>>()?;
    if raw.is_empty() && lists.is_empty() {
        return Ok((None, names));
    }
    observe_semantic(observe, control_span())?;
    let validated = if lists.is_empty() {
        Schema::validate(&raw, &limits)
    } else {
        Schema::validate_with_lists(
            &raw,
            &lists,
            &limits,
            &function_values::list_schema_limits(),
        )
    };
    observe_semantic(observe, control_span())?;
    let schema = validated.map_err(|error| {
        let (type_id, member_index) = match &error {
            SchemaError::InvalidName {
                type_id,
                member_index,
            } => (*type_id, *member_index),
            SchemaError::DuplicateField {
                type_id,
                member_index,
            }
            | SchemaError::DuplicateVariant {
                type_id,
                member_index,
            } => (*type_id, Some(*member_index)),
            SchemaError::EmptyEnum { type_id } | SchemaError::RecursiveType { type_id } => {
                (*type_id, None)
            }
            _ => (0, None),
        };
        let list_span = match &error {
            SchemaError::UnknownListElement { list_index, .. } => mentions.get(*list_index),
            SchemaError::ListLimitExceeded { .. } | SchemaError::ListPolicyRequired => {
                mentions.first()
            }
            _ => None,
        }
        .map(|ty| {
            let TypeName::List { span, .. } = ty else {
                unreachable!()
            };
            *span
        });
        let declaration = declarations.get(type_id as usize).copied();
        let span = list_span
            .or_else(|| {
                declaration.and_then(|declaration| {
                    member_index
                        .and_then(|index| match &declaration.kind {
                            TypeDeclKind::Struct(fields) => {
                                fields.get(index).map(|field| field.span)
                            }
                            TypeDeclKind::Enum(variants) => {
                                variants.get(index).map(|variant| variant.span)
                            }
                        })
                        .or(Some(declaration.name_span))
                })
            })
            .or_else(|| {
                mentions.first().map(|ty| {
                    let TypeName::List { span, .. } = ty else {
                        unreachable!()
                    };
                    *span
                })
            })
            .unwrap_or_else(|| Span::empty(lyi_diagnostics::SourceId::new(0), 0));
        semantic("QI4102", format!("invalid aggregate schema: {error}"), span)
    })?;
    validate_repr_c_structs(&declarations, &schema, &names)?;
    Ok((Some(schema), names))
}

fn validate_repr_c_structs(
    declarations: &[&TypeDecl],
    schema: &Schema,
    names: &HashMap<String, u32>,
) -> Result<(), SemanticError> {
    let repr_by_id: HashMap<u32, &TypeDecl> = declarations
        .iter()
        .filter_map(|decl| {
            let repr = decl.repr.as_ref()?;
            let _ = repr;
            let raw_id = *names.get(&decl.name)?;
            Some((raw_id, *decl))
        })
        .collect();

    for decl in declarations {
        let Some(repr) = &decl.repr else {
            continue;
        };
        if !decl.type_params.is_empty() {
            return Err(semantic(
                "QI4601",
                format!("`@repr(c)` struct `{}` cannot have generic type parameters", decl.name),
                repr.span,
            ));
        }
        let raw_id = *names.get(&decl.name).ok_or_else(|| {
            semantic("QI4601", format!("unresolved `@repr(c)` struct `{}`", decl.name), repr.span)
        })?;
        let computed = compute_c_struct_layout(raw_id, decl, schema, &repr_by_id, 0)?;
        if let Some(expected) = repr.expected_size {
            if computed.0 != expected {
                return Err(semantic(
                    "QI4602",
                    format!(
                        "`@repr(c, size = {expected})` struct `{}` has actual C layout size {} bytes (align {})",
                        decl.name, computed.0, computed.1
                    ),
                    repr.span,
                ));
            }
        }
    }
    Ok(())
}

fn align_up(offset: usize, align: usize) -> Option<usize> {
    let rem = offset % align;
    if rem == 0 {
        Some(offset)
    } else {
        offset.checked_add(align - rem)
    }
}

fn compute_c_struct_layout(
    raw_id: u32,
    decl: &TypeDecl,
    schema: &Schema,
    repr_by_id: &HashMap<u32, &TypeDecl>,
    depth: usize,
) -> Result<(usize, usize), SemanticError> {
    if depth > 32 {
        return Err(semantic(
            "QI4601",
            format!("`@repr(c)` struct `{}` exceeds nesting depth 32", decl.name),
            decl.name_span,
        ));
    }
    let tid = schema.type_id(raw_id).ok_or_else(|| {
        semantic("QI4601", format!("unknown schema id for `{}`", decl.name), decl.name_span)
    })?;
    let raw_decl = schema.declaration(&tid).map_err(|_| {
        semantic("QI4601", format!("unknown schema declaration for `{}`", decl.name), decl.name_span)
    })?;
    let RawDeclKind::Struct(raw_fields) = &raw_decl.kind else {
        return Err(semantic(
            "QI4601",
            format!("`@repr(c)` is only valid on struct `{}`", decl.name),
            decl.name_span,
        ));
    };
    let TypeDeclKind::Struct(ast_fields) = &decl.kind else {
        return Err(semantic(
            "QI4601",
            format!("`@repr(c)` is only valid on struct `{}`", decl.name),
            decl.name_span,
        ));
    };
    let mut offset = 0usize;
    let mut max_align = 1usize;
    for (idx, field) in raw_fields.iter().enumerate() {
        let field_span = ast_fields
            .get(idx)
            .map(|f| f.span)
            .unwrap_or(decl.name_span);
        let (f_size, f_align) = match field.ty {
            RawType::Int | RawType::Float => (8usize, 8usize),
            RawType::Bool => (1usize, 1usize),
            RawType::Named(nested_id) => {
                let nested_decl = repr_by_id.get(&nested_id).copied().ok_or_else(|| {
                    semantic(
                        "QI4601",
                        format!(
                            "field `{}` in `@repr(c)` struct `{}` references a non-`@repr(c)` type",
                            field.name, decl.name
                        ),
                        field_span,
                    )
                })?;
                compute_c_struct_layout(nested_id, nested_decl, schema, repr_by_id, depth + 1)?
            }
            _ => {
                return Err(semantic(
                    "QI4601",
                    format!(
                        "field `{}` in `@repr(c)` struct `{}` must be a fixed-layout POD type (`Int`, `Float`, `Bool`, or nested `@repr(c)` struct)",
                        field.name, decl.name
                    ),
                    field_span,
                ));
            }
        };
        offset = align_up(offset, f_align).ok_or_else(|| {
            semantic("QI4602", "C struct layout offset overflow", field_span)
        })?;
        offset = offset.checked_add(f_size).ok_or_else(|| {
            semantic("QI4602", "C struct layout size overflow", field_span)
        })?;
        max_align = max_align.max(f_align);
    }
    let total_size = align_up(offset, max_align).ok_or_else(|| {
        semantic("QI4602", "C struct layout total size overflow", decl.name_span)
    })?;
    Ok((total_size, max_align))
}

/// Includes signatures, dead statements, members, and constructor-only types.
/// Named references are all collected before any List element is resolved.
fn collect_schema_mentions<'a>(
    units: &'a [SourceUnit],
    prelude: &'a [TypeDecl],
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(Vec<&'a TypeName>, Vec<&'a TypeName>), SemanticError> {
    enum Visit<'a> {
        Unit(&'a SourceUnit),
        Declaration(&'a TypeDecl),
        Function(&'a FnDecl),
        Type(&'a TypeName),
        Block(&'a Block),
        Statement(&'a Stmt),
        Expression(&'a Expr),
    }
    let mut out = Vec::new();
    let mut functions = Vec::new();
    let mut pending = Vec::new();
    pending.extend(prelude.iter().rev().map(Visit::Declaration));
    pending.extend(units.iter().rev().map(Visit::Unit));
    while let Some(visit) = pending.pop() {
        observe_semantic(observe, control_span())?;
        match visit {
            Visit::Unit(unit) => {
                pending.extend(unit.functions.iter().rev().map(Visit::Function));
                pending.extend(unit.types.iter().rev().map(Visit::Declaration));
            }
            Visit::Declaration(declaration) => match &declaration.kind {
                TypeDeclKind::Struct(fields) => {
                    pending.extend(fields.iter().rev().map(|field| Visit::Type(&field.ty)));
                }
                TypeDeclKind::Enum(variants) => {
                    for variant in variants.iter().rev() {
                        observe_semantic(observe, variant.span)?;
                        pending.extend(variant.payloads.iter().rev().map(Visit::Type));
                    }
                }
            },
            Visit::Function(function) => {
                pending.push(Visit::Block(&function.body));
                if let Some(ty) = &function.declared_return {
                    pending.push(Visit::Type(ty));
                }
                pending.extend(
                    function
                        .params
                        .iter()
                        .rev()
                        .map(|param| Visit::Type(&param.ty)),
                );
            }
            Visit::Type(ty) => {
                if let TypeName::Function {
                    parameters,
                    return_type,
                    ..
                } = ty
                {
                    functions.push(ty);
                    pending.extend(parameters.iter().rev().map(Visit::Type));
                    if let Some(ty) = return_type {
                        pending.push(Visit::Type(ty));
                    }
                }
                if let TypeName::Applied { args, .. } = ty {
                    pending.extend(args.iter().map(Visit::Type));
                }
                if let TypeName::List { element, .. } = ty {
                    out.push(ty);
                    pending.push(Visit::Type(element));
                }
            }
            Visit::Block(block) => {
                pending.extend(block.stmts.iter().rev().map(Visit::Statement));
            }
            Visit::Statement(statement) => match statement {
                Stmt::Let { ty, value, .. } => {
                    if let Some(ann) = ty {
                        pending.push(Visit::Type(ann));
                    }
                    pending.push(Visit::Expression(value));
                }
                Stmt::Assign { value, .. }
                | Stmt::Yield { value, .. }
                | Stmt::Expr { expr: value, .. } => pending.push(Visit::Expression(value)),
                Stmt::Return { value, .. } => {
                    if let Some(value) = value {
                        pending.push(Visit::Expression(value));
                    }
                }
                Stmt::If {
                    cond,
                    then_block,
                    else_block,
                    ..
                } => {
                    if let Some(block) = else_block {
                        pending.push(Visit::Block(block));
                    }
                    pending.push(Visit::Block(then_block));
                    pending.push(Visit::Expression(cond));
                }
                Stmt::While { cond, body, .. } => {
                    pending.push(Visit::Block(body));
                    pending.push(Visit::Expression(cond));
                }
                Stmt::For {
                    start, end, body, ..
                } => {
                    pending.push(Visit::Block(body));
                    pending.push(Visit::Expression(end));
                    pending.push(Visit::Expression(start));
                }
                Stmt::ForEach { iterable, body, .. } => {
                    pending.push(Visit::Block(body));
                    pending.push(Visit::Expression(iterable));
                }
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    for arm in arms.iter().rev() {
                        pending.push(Visit::Block(&arm.body));
                        if let Some(guard) = &arm.guard {
                            pending.push(Visit::Expression(guard));
                        }
                    }
                    pending.push(Visit::Expression(scrutinee));
                }
                Stmt::Break { .. } | Stmt::Continue { .. } => {}
            },
            Visit::Expression(expression) => match &expression.kind {
                ExprKind::Specialize { value, .. } => pending.push(Visit::Expression(value)),
                ExprKind::Closure {
                    params,
                    declared_return,
                    body,
                } => {
                    pending.push(Visit::Block(body));
                    pending.extend(params.iter().map(|parameter| Visit::Type(&parameter.ty)));
                    if let Some(ty) = declared_return {
                        pending.push(Visit::Type(ty));
                    }
                }
                ExprKind::ValueBlock { block } => {
                    pending.push(Visit::Block(block));
                }
                ExprKind::ListNew { ty } => pending.push(Visit::Type(ty)),
                ExprKind::ListLiteral { elements } => {
                    pending.extend(elements.iter().rev().map(Visit::Expression));
                }
                ExprKind::FixedArrayRepeat { value, .. } => {
                    pending.push(Visit::Expression(value));
                }
                ExprKind::ListInit { ty, elements } => {
                    pending.extend(elements.iter().rev().map(Visit::Expression));
                    pending.push(Visit::Type(ty));
                }
                ExprKind::MapLiteral { entries } => {
                    for (key, value) in entries.iter().rev() {
                        pending.push(Visit::Expression(value));
                        pending.push(Visit::Expression(key));
                    }
                }
                ExprKind::MapInit(init) => {
                    for (key, value) in init.entries.iter().rev() {
                        pending.push(Visit::Expression(value));
                        pending.push(Visit::Expression(key));
                    }
                    pending.push(Visit::Type(&init.ty));
                }
                ExprKind::FormatString { parts } => {
                    for part in parts.iter().rev() {
                        if let crate::ast::FormatPart::Expr(inner) = part {
                            pending.push(Visit::Expression(inner));
                        }
                    }
                }
                ExprKind::Call { args, .. } => {
                    pending.extend(args.iter().rev().map(Visit::Expression));
                }
                ExprKind::Invoke { callee, args } => {
                    pending.push(Visit::Expression(callee));
                    pending.extend(args.iter().rev().map(Visit::Expression));
                }
                ExprKind::StructConstruct { fields, base, .. } => {
                    if let Some(base_expr) = base {
                        pending.push(Visit::Expression(base_expr));
                    }
                    pending.extend(
                        fields
                            .iter()
                            .rev()
                            .map(|(_, _, value)| Visit::Expression(value)),
                    );
                }
                ExprKind::EnumConstruct { payloads, .. } => {
                    pending.extend(payloads.iter().flatten().rev().map(Visit::Expression));
                }
                ExprKind::FieldRead { value, .. }
                | ExprKind::Unary { expr: value, .. }
                | ExprKind::Try { expr: value } => {
                    pending.push(Visit::Expression(value));
                }
                ExprKind::Binary { left, right, .. } => {
                    pending.push(Visit::Expression(right));
                    pending.push(Visit::Expression(left));
                }
                ExprKind::Str(_)
                | ExprKind::Int(_)
                | ExprKind::Float(_)
                | ExprKind::Bool(_)
                | ExprKind::Ident(_) => {}
            },
        }
    }
    Ok((out, functions))
}
/// Trusted declarations participate in the same raw-schema validation as user
/// declarations. They are never imported as values from another schema.
fn system_prelude() -> Vec<TypeDecl> {
    let span = Span::empty(lyi_diagnostics::SourceId::new(0), 0);
    let named = |name: &str| TypeName::Named {
        name: name.into(),
        span,
    };
    let strings = || TypeName::List {
        element: Box::new(TypeName::String),
        span,
    };
    let enumeration = |name: &str, variants: Vec<(&str, Vec<TypeName>)>| TypeDecl {
        name: name.into(),
        name_span: span,
        type_params: Vec::new(),
        kind: TypeDeclKind::Enum(
            variants
                .into_iter()
                .map(|(name, payloads)| VariantDecl {
                    name: name.into(),
                    span,
                    payloads,
                })
                .collect(),
        ),
        is_private: false,
        repr: None,
    };
    let io_errors = [
        "NotFound",
        "Denied",
        "InvalidPath",
        "UnsupportedPath",
        "NotRegularFile",
        "Changed",
        "InvalidUtf8",
        "TooLarge",
        "IoFailure",
    ];
    let output_errors = [
        "ParentNotFound",
        "Denied",
        "InvalidPath",
        "UnsupportedPath",
        "NotDirectory",
        "AlreadyExists",
        "ProtectedPath",
        "Changed",
        "IoFailure",
    ];
    let error_payload = |name: &str| {
        if matches!(name, "InvalidUtf8" | "IoFailure") {
            vec![TypeName::String, TypeName::Int]
        } else {
            vec![TypeName::String]
        }
    };
    vec![
        enumeration(
            "IoError",
            io_errors
                .iter()
                .map(|name| (*name, error_payload(name)))
                .collect(),
        ),
        enumeration(
            "ReadText",
            vec![
                ("Ok", vec![TypeName::String]),
                ("Err", vec![named("IoError")]),
            ],
        ),
        enumeration(
            "OutputError",
            output_errors
                .iter()
                .map(|name| (*name, error_payload(name)))
                .collect(),
        ),
        enumeration(
            "OutputPreflight",
            vec![("Clear", vec![]), ("Err", vec![named("OutputError")])],
        ),
        enumeration(
            "OutputPlan",
            vec![
                ("None", vec![]),
                ("NewUtf8", vec![TypeName::String, strings(), strings()]),
            ],
        ),
        TypeDecl {
            name: "AppResult".into(),
            name_span: span,
            type_params: Vec::new(),
            kind: TypeDeclKind::Struct(vec![
                FieldDecl {
                    name: "exit_code".into(),
                    span,
                    ty: TypeName::Int,
                },
                FieldDecl {
                    name: "stdout".into(),
                    span,
                    ty: TypeName::String,
                },
                FieldDecl {
                    name: "stderr".into(),
                    span,
                    ty: TypeName::String,
                },
                FieldDecl {
                    name: "output".into(),
                    span,
                    ty: named("OutputPlan"),
                },
            ]),
            is_private: false,
            repr: None,
        },
    ]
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
    builtin_by_name(name).is_some()
        || StdlibFunction::from_name(name).is_some()
        || application_extensions::is_symbol(name)
        || matches!(
            name,
            "List"
                | "Map"
                | "MapEntry"
                | "map_new"
                | "map_length"
                | "map_contains"
                | "map_get"
                | "map_put"
                | "map_remove"
                | "map_keys"
                | "map_values"
                | "map_merge"
                | "map_filter"
                | "map_map_values"
                | "list_length"
                | "list_get"
                | "list_append"
                | "list_set"
                | "list_remove"
                | "sys_read_utf8"
                | "sys_preflight_new_utf8"
                | "string_split"
                | "string_utf8_length"
                | "string_slice"
                | "ReadText"
                | "IoError"
                | "OutputError"
                | "OutputPreflight"
                | "OutputPlan"
                | "AppResult"
        )
}

/// Extracts the module name from a `src/<stem>.qi` path.
fn module_stem(path: &str) -> String {
    let after_slash = path.rsplit('/').next().unwrap_or(path);
    after_slash
        .strip_suffix(".qi")
        .unwrap_or(after_slash)
        .to_string()
}

/// Builds a balanced O(log N) binary-search `if` tree selecting `arr_local.e{idx}`
/// into `out_local`, staying 100% within pure checked HIR + unboxed POD JIT opcodes.
#[allow(clippy::too_many_arguments)]
fn build_fixed_array_get_tree(
    arr_local: LocalId,
    arr_ty: Type,
    idx_local: LocalId,
    out_local: LocalId,
    elem_ty: &Type,
    lo: usize,
    hi: usize,
    span: Span,
) -> TypedStmt {
    if hi - lo <= 1 {
        let read = TypedExpr {
            span,
            ty: elem_ty.clone(),
            kind: TypedExprKind::FieldRead {
                value: Box::new(TypedExpr::local(span, arr_local, arr_ty)),
                field: lo,
                field_span: span,
            },
        };
        return TypedStmt::let_binding(span, out_local, read);
    }
    let mid = lo + (hi - lo) / 2;
    let cond = TypedExpr::binary(
        span,
        BinaryOperator::LessThan,
        TypedExpr::local(span, idx_local, Type::Int),
        TypedExpr::integer(span, mid as i64),
    );
    let left_stmt = build_fixed_array_get_tree(
        arr_local,
        arr_ty.clone(),
        idx_local,
        out_local,
        elem_ty,
        lo,
        mid,
        span,
    );
    let right_stmt = build_fixed_array_get_tree(
        arr_local,
        arr_ty,
        idx_local,
        out_local,
        elem_ty,
        mid,
        hi,
        span,
    );
    TypedStmt::conditional(
        span,
        cond,
        TypedBlock::new(span, vec![left_stmt]),
        Some(TypedBlock::new(span, vec![right_stmt])),
    )
}
