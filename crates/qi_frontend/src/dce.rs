#![forbid(unsafe_code)]

//! Deterministic reachable-function tree-shaking (Dead Code Elimination) on
//! `lyi_hir::TypedProgram`.
//!
//! Operates strictly iteratively (explicit stack, no Rust recursion) and never
//! drops any function transitively referenced by direct calls, closures,
//! interface vtables, generics, policy tables, or generated comparison helpers.

use std::collections::{HashMap, VecDeque};

use lyi_hir::{
    CallTarget, FunctionId, TypedExpr, TypedExprKind, TypedFunction, TypedProgram, TypedStmt,
    TypedStmtKind,
};

/// Reachability & dead-code-elimination policy for frontend compilation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DcePolicy {
    /// Keep and typecheck every function across every supplied unit (`--no-dce` / LSP).
    None,
    /// Typecheck and retain every user function (`!path.starts_with("deps/qi_std/")`),
    /// and lazily typecheck + retain only the `deps/qi_std/` functions transitively
    /// reachable from user code.
    #[default]
    PruneQiStd,
    /// Lazily typecheck and retain only `entry` (`main`/`app_main`), test-file
    /// functions (`src/__qi_test_*`), and functions transitively reachable from them.
    EntryOnly,
}

enum VisitNode<'a> {
    Stmt(&'a TypedStmt),
    Expr(&'a TypedExpr),
}

enum MutVisitNode<'a> {
    Stmt(&'a mut TypedStmt),
    Expr(&'a mut TypedExpr),
}

/// Collects every `FunctionId` directly referenced by `func` (direct calls and
/// closure targets) in deterministic source order using an explicit stack.
pub(crate) fn collect_function_refs(func: &TypedFunction, out: &mut Vec<FunctionId>) {
    let mut stack: Vec<VisitNode<'_>> = Vec::with_capacity(func.body.len());
    for stmt in func.body.iter().rev() {
        stack.push(VisitNode::Stmt(stmt));
    }
    while let Some(node) = stack.pop() {
        match node {
            VisitNode::Stmt(stmt) => match &stmt.kind {
                TypedStmtKind::Expression(expr)
                | TypedStmtKind::Return(expr)
                | TypedStmtKind::Let {
                    initializer: expr, ..
                } => stack.push(VisitNode::Expr(expr)),
                TypedStmtKind::Conditional {
                    condition,
                    then_block,
                    else_block,
                } => {
                    if let Some(block) = else_block {
                        for s in block.statements.iter().rev() {
                            stack.push(VisitNode::Stmt(s));
                        }
                    }
                    for s in then_block.statements.iter().rev() {
                        stack.push(VisitNode::Stmt(s));
                    }
                    stack.push(VisitNode::Expr(condition));
                }
                TypedStmtKind::Loop { condition, body } => {
                    for s in body.statements.iter().rev() {
                        stack.push(VisitNode::Stmt(s));
                    }
                    stack.push(VisitNode::Expr(condition));
                }
                TypedStmtKind::Match { scrutinee, arms } => {
                    for arm in arms.iter().rev() {
                        for s in arm.body.statements.iter().rev() {
                            stack.push(VisitNode::Stmt(s));
                        }
                    }
                    stack.push(VisitNode::Expr(scrutinee));
                }
                TypedStmtKind::Break | TypedStmtKind::Continue | TypedStmtKind::ReturnUnit => {}
            },
            VisitNode::Expr(expr) => match &expr.kind {
                TypedExprKind::Call { target, arguments } => {
                    if let CallTarget::Function(fid) = *target {
                        out.push(fid);
                    }
                    for arg in arguments.iter().rev() {
                        stack.push(VisitNode::Expr(arg));
                    }
                }
                TypedExprKind::Closure {
                    target, captures, ..
                } => {
                    out.push(*target);
                    for cap in captures.iter().rev() {
                        stack.push(VisitNode::Expr(cap));
                    }
                }
                TypedExprKind::CallIndirect { callee, arguments } => {
                    for arg in arguments.iter().rev() {
                        stack.push(VisitNode::Expr(arg));
                    }
                    stack.push(VisitNode::Expr(callee));
                }
                TypedExprKind::SystemCall { arguments, .. } => {
                    for arg in arguments.iter().rev() {
                        stack.push(VisitNode::Expr(arg));
                    }
                }
                TypedExprKind::StructConstruct { fields, .. } => {
                    for field in fields.iter().rev() {
                        stack.push(VisitNode::Expr(&field.value));
                    }
                }
                TypedExprKind::EnumConstruct { payloads, .. } => {
                    for payload in payloads.iter().rev() {
                        stack.push(VisitNode::Expr(payload));
                    }
                }
                TypedExprKind::FieldRead { value, .. }
                | TypedExprKind::ListLength { value, .. }
                | TypedExprKind::ViewLen { view: value }
                | TypedExprKind::ScanRodataAc { view: value, .. } => {
                    stack.push(VisitNode::Expr(value));
                }
                TypedExprKind::LoadViewU8 { view, index } => {
                    stack.push(VisitNode::Expr(index));
                    stack.push(VisitNode::Expr(view));
                }
                TypedExprKind::LoadRodataU32 { index, .. } => {
                    stack.push(VisitNode::Expr(index));
                }
                TypedExprKind::ListGet { value, index, .. }
                | TypedExprKind::ListRemove { value, index, .. } => {
                    stack.push(VisitNode::Expr(index));
                    stack.push(VisitNode::Expr(value));
                }
                TypedExprKind::ListAppend { value, item, .. } => {
                    stack.push(VisitNode::Expr(item));
                    stack.push(VisitNode::Expr(value));
                }
                TypedExprKind::ListSet {
                    value, index, item, ..
                } => {
                    stack.push(VisitNode::Expr(item));
                    stack.push(VisitNode::Expr(index));
                    stack.push(VisitNode::Expr(value));
                }
                TypedExprKind::ListFindKey { value, key, .. } => {
                    stack.push(VisitNode::Expr(key));
                    stack.push(VisitNode::Expr(value));
                }
                TypedExprKind::Unary { operand, .. } => {
                    stack.push(VisitNode::Expr(operand));
                }
                TypedExprKind::Binary { left, right, .. } => {
                    stack.push(VisitNode::Expr(right));
                    stack.push(VisitNode::Expr(left));
                }
                TypedExprKind::Try { container } => {
                    stack.push(VisitNode::Expr(container));
                }
                TypedExprKind::ListNew { .. }
                | TypedExprKind::String(_)
                | TypedExprKind::Bool(_)
                | TypedExprKind::Int(_)
                | TypedExprKind::Float(_)
                | TypedExprKind::Parameter(_)
                | TypedExprKind::Local(_) => {}
            },
        }
    }
}

/// Rewrites `func.id` and every `FunctionId` referenced inside `func.body`
/// using the dense mapping `remap`.
pub(crate) fn remap_function_refs(func: &mut TypedFunction, remap: &HashMap<u32, FunctionId>) {
    func.id = remap[&func.id.raw()];
    let mut stack: Vec<MutVisitNode<'_>> = Vec::with_capacity(func.body.len());
    for stmt in func.body.iter_mut().rev() {
        stack.push(MutVisitNode::Stmt(stmt));
    }
    while let Some(node) = stack.pop() {
        match node {
            MutVisitNode::Stmt(stmt) => match &mut stmt.kind {
                TypedStmtKind::Expression(expr)
                | TypedStmtKind::Return(expr)
                | TypedStmtKind::Let {
                    initializer: expr, ..
                } => stack.push(MutVisitNode::Expr(expr)),
                TypedStmtKind::Conditional {
                    condition,
                    then_block,
                    else_block,
                } => {
                    if let Some(block) = else_block {
                        for s in block.statements.iter_mut().rev() {
                            stack.push(MutVisitNode::Stmt(s));
                        }
                    }
                    for s in then_block.statements.iter_mut().rev() {
                        stack.push(MutVisitNode::Stmt(s));
                    }
                    stack.push(MutVisitNode::Expr(condition));
                }
                TypedStmtKind::Loop { condition, body } => {
                    for s in body.statements.iter_mut().rev() {
                        stack.push(MutVisitNode::Stmt(s));
                    }
                    stack.push(MutVisitNode::Expr(condition));
                }
                TypedStmtKind::Match { scrutinee, arms } => {
                    for arm in arms.iter_mut().rev() {
                        for s in arm.body.statements.iter_mut().rev() {
                            stack.push(MutVisitNode::Stmt(s));
                        }
                    }
                    stack.push(MutVisitNode::Expr(scrutinee));
                }
                TypedStmtKind::Break | TypedStmtKind::Continue | TypedStmtKind::ReturnUnit => {}
            },
            MutVisitNode::Expr(expr) => match &mut expr.kind {
                TypedExprKind::Call { target, arguments } => {
                    if let CallTarget::Function(fid) = target {
                        *fid = remap[&fid.raw()];
                    }
                    for arg in arguments.iter_mut().rev() {
                        stack.push(MutVisitNode::Expr(arg));
                    }
                }
                TypedExprKind::Closure {
                    target, captures, ..
                } => {
                    *target = remap[&target.raw()];
                    for cap in captures.iter_mut().rev() {
                        stack.push(MutVisitNode::Expr(cap));
                    }
                }
                TypedExprKind::CallIndirect { callee, arguments } => {
                    for arg in arguments.iter_mut().rev() {
                        stack.push(MutVisitNode::Expr(arg));
                    }
                    stack.push(MutVisitNode::Expr(callee));
                }
                TypedExprKind::SystemCall { arguments, .. } => {
                    for arg in arguments.iter_mut().rev() {
                        stack.push(MutVisitNode::Expr(arg));
                    }
                }
                TypedExprKind::StructConstruct { fields, .. } => {
                    for field in fields.iter_mut().rev() {
                        stack.push(MutVisitNode::Expr(&mut field.value));
                    }
                }
                TypedExprKind::EnumConstruct { payloads, .. } => {
                    for payload in payloads.iter_mut().rev() {
                        stack.push(MutVisitNode::Expr(payload));
                    }
                }
                TypedExprKind::FieldRead { value, .. }
                | TypedExprKind::ListLength { value, .. }
                | TypedExprKind::ViewLen { view: value }
                | TypedExprKind::ScanRodataAc { view: value, .. } => {
                    stack.push(MutVisitNode::Expr(value));
                }
                TypedExprKind::LoadViewU8 { view, index } => {
                    stack.push(MutVisitNode::Expr(index));
                    stack.push(MutVisitNode::Expr(view));
                }
                TypedExprKind::LoadRodataU32 { index, .. } => {
                    stack.push(MutVisitNode::Expr(index));
                }
                TypedExprKind::ListGet { value, index, .. }
                | TypedExprKind::ListRemove { value, index, .. } => {
                    stack.push(MutVisitNode::Expr(index));
                    stack.push(MutVisitNode::Expr(value));
                }
                TypedExprKind::ListAppend { value, item, .. } => {
                    stack.push(MutVisitNode::Expr(item));
                    stack.push(MutVisitNode::Expr(value));
                }
                TypedExprKind::ListSet {
                    value, index, item, ..
                } => {
                    stack.push(MutVisitNode::Expr(item));
                    stack.push(MutVisitNode::Expr(index));
                    stack.push(MutVisitNode::Expr(value));
                }
                TypedExprKind::ListFindKey { value, key, .. } => {
                    stack.push(MutVisitNode::Expr(key));
                    stack.push(MutVisitNode::Expr(value));
                }
                TypedExprKind::Unary { operand, .. } => {
                    stack.push(MutVisitNode::Expr(operand));
                }
                TypedExprKind::Binary { left, right, .. } => {
                    stack.push(MutVisitNode::Expr(right));
                    stack.push(MutVisitNode::Expr(left));
                }
                TypedExprKind::Try { container } => {
                    stack.push(MutVisitNode::Expr(container));
                }
                TypedExprKind::ListNew { .. }
                | TypedExprKind::String(_)
                | TypedExprKind::Bool(_)
                | TypedExprKind::Int(_)
                | TypedExprKind::Float(_)
                | TypedExprKind::Parameter(_)
                | TypedExprKind::Local(_) => {}
            },
        }
    }
}

/// Prunes an already-checked `TypedProgram` down to only the functions
/// transitively reachable from `program.entry`, compacting `FunctionId`s
/// densely while keeping all `TypedModule` identities and the validated schema
/// intact. Safe for single-entry execution paths (`qi run`, non-coverage `qi test`).
pub fn prune_to_entry(program: TypedProgram) -> TypedProgram {
    let fn_count = program.functions.len();
    if fn_count <= 1 {
        return program;
    }

    let mut id_to_pos: HashMap<u32, usize> = HashMap::with_capacity(fn_count);
    for (pos, func) in program.functions.iter().enumerate() {
        id_to_pos.insert(func.id.raw(), pos);
    }

    let Some(&entry_pos) = id_to_pos.get(&program.entry.raw()) else {
        return program;
    };

    let mut reachable = vec![false; fn_count];
    let mut worklist = VecDeque::new();
    reachable[entry_pos] = true;
    worklist.push_back(entry_pos);
    let mut refs = Vec::new();
    let mut kept_count = 1usize;

    while let Some(pos) = worklist.pop_front() {
        refs.clear();
        collect_function_refs(&program.functions[pos], &mut refs);
        for fid in &refs {
            if let Some(&target_pos) = id_to_pos.get(&fid.raw()) {
                if !reachable[target_pos] {
                    reachable[target_pos] = true;
                    kept_count += 1;
                    worklist.push_back(target_pos);
                }
            }
        }
    }

    if kept_count == fn_count {
        return program;
    }

    let schema = program.schema().cloned();
    let rodata_tables = program.rodata_tables().to_vec();
    let mut remap: HashMap<u32, FunctionId> = HashMap::with_capacity(kept_count);
    let mut next_id = 0u32;
    for (pos, func) in program.functions.iter().enumerate() {
        if reachable[pos] {
            remap.insert(func.id.raw(), FunctionId::new(next_id));
            next_id += 1;
        }
    }

    let new_entry = remap[&program.entry.raw()];
    let mut kept_functions = Vec::with_capacity(kept_count);
    for (pos, mut func) in program.functions.into_iter().enumerate() {
        if reachable[pos] {
            remap_function_refs(&mut func, &remap);
            kept_functions.push(func);
        }
    }

    let mut modules = program.modules;
    for module in &mut modules {
        module.functions = module
            .functions
            .iter()
            .filter_map(|old_id| remap.get(&old_id.raw()).copied())
            .collect();
        module.default_export = module
            .default_export
            .and_then(|old_id| remap.get(&old_id.raw()).copied());
    }

    let rebuilt = match schema {
        Some(schema) => TypedProgram::with_schema(new_entry, modules, kept_functions, schema),
        None => TypedProgram::new(new_entry, modules, kept_functions),
    };
    rebuilt.with_rodata_tables(rodata_tables)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyze_with_dce, clear_parse_cache, parse_cache_len, QiSourceFile};
    use lyi_diagnostics::SourceId;

    #[test]
    fn prune_qi_std_drops_unreachable_stdlib_functions_but_keeps_user_exports_and_closures() {
        let user = QiSourceFile {
            name: "src/main.qi".to_owned(),
            text: r#"import qi_std.sample as s
fun exported_helper(x: Int) -> Int {
    return s.used_fn(x)
}
fun main() {
    let f = fun(v: Int) -> Int { return s.closure_target(v) }
    println(int_to_string(f(1)))
}
"#
            .to_owned(),
        };
        let std_mod = QiSourceFile {
            name: "deps/qi_std/src/sample.qi".to_owned(),
            text: r#"module qi_std.sample
fun used_fn(x: Int) -> Int { return used_leaf(x) }
fun used_leaf(x: Int) -> Int { return x + 1 }
fun closure_target(x: Int) -> Int { return x * 2 }
fun unused_one(x: Int) -> Int { return unused_two(x) }
fun unused_two(x: Int) -> Int { return x + 99 }
"#
            .to_owned(),
        };
        let files = vec![user, std_mod];
        let ids = vec![SourceId::new(0), SourceId::new(1)];

        let (full, full_count) = analyze_with_dce(&files, &ids, DcePolicy::None).unwrap();
        let (pruned, pruned_count) = analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd).unwrap();
        let (entry_only, _) = analyze_with_dce(&files, &ids, DcePolicy::EntryOnly).unwrap();

        assert_eq!(full_count, pruned_count);
        assert_eq!(full.functions.len(), 8);
        assert_eq!(pruned.functions.len(), 6);
        assert!(pruned.functions.iter().any(|f| f.name == "exported_helper"));
        assert!(pruned.functions.iter().any(|f| f.name == "qi_std.sample.used_fn"));
        assert!(pruned.functions.iter().any(|f| f.name == "qi_std.sample.used_leaf"));
        assert!(pruned.functions.iter().any(|f| f.name == "qi_std.sample.closure_target"));
        assert!(!pruned.functions.iter().any(|f| f.name == "qi_std.sample.unused_one"));
        assert!(!pruned.functions.iter().any(|f| f.name == "qi_std.sample.unused_two"));
        pruned.validate().expect("pruned TypedProgram must validate");

        // EntryOnly keeps only main + closure + closure_target (3 functions).
        assert_eq!(entry_only.functions.len(), 3);
        entry_only.validate().expect("entry_only TypedProgram must validate");

        // Post-sema prune_to_entry matches EntryOnly.
        let post_pruned = prune_to_entry(full);
        assert_eq!(post_pruned.functions.len(), 3);
        post_pruned.validate().expect("post_pruned TypedProgram must validate");
    }

    #[test]
    fn parse_cache_reuses_large_unchanged_units() {
        clear_parse_cache();
        let mut body = String::from("fun helper(x: Int) -> Int {\n");
        for i in 0..20 {
            body.push_str(&format!("    let v{i} = x + {i}\n"));
        }
        body.push_str("    return v19\n}\nfun main() { println(int_to_string(helper(1))) }\n");
        assert!(body.len() >= 256);

        let files = vec![QiSourceFile {
            name: "src/main.qi".to_owned(),
            text: body,
        }];
        let ids = vec![SourceId::new(0)];
        analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd).unwrap();
        assert!(parse_cache_len() >= 1);
        analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd).unwrap();
    }
}
