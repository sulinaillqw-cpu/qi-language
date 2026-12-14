//! Zero-install WebAssembly compiler & checked VM for the Qi Browser Playground.
//!
//! Exposes a minimal linear-memory C ABI (`qi_wasm_alloc`, `qi_wasm_free`,
//! `qi_wasm_last_len`, `qi_wasm_spec`, `qi_wasm_check`, `qi_wasm_run`,
//! `qi_wasm_shadow_diff`) requiring zero JS glue generators (`wasm-bindgen` not
//! needed). All compiler/VM internals are 100% safe Rust; `unsafe` is confined
//! strictly to the raw linear-memory pointer boundary.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use lyi_bytecode::{
    lower_typed_program_for_preparation, prepare_program, PreparationLimits, TypedLoweringOptions,
};
use lyi_diagnostics::{LabelStyle, SourceId, SourceMap};
use lyi_hir::{
    schema::{RawDeclKind, RawListElement, RawType, Schema},
    FiniteFloat, Type,
};
use lyi_vm::{
    run_checked_function_with_observer, CancellationToken, CheckedExecutionLimits, CheckedValue,
    DebugAction, DebugState, ExecutionLimits, ExecutionObserver, ListPolicy, ValueContext,
    ValueLimits,
};
use qi_frontend::{analyze_with_dce, lexer, parser, DcePolicy, QiSourceFile};
use serde_json::{json, Map, Number, Value};

const LLMS_TXT: &str = include_str!("../../../llms.txt");
const QI_STD_LIB_QI: &str = include_str!("../../../libraries/qi_std/src/lib.qi");
const QI_STD_LIST_QI: &str = include_str!("../../../libraries/qi_std/src/list.qi");
const QI_STD_TEXT_QI: &str = include_str!("../../../libraries/qi_std/src/text.qi");
const QI_STD_DECIMAL_QI: &str = include_str!("../../../libraries/qi_std/src/decimal.qi");
const QI_STD_PATTERN_QI: &str = include_str!("../../../libraries/qi_std/src/pattern.qi");
const QI_STD_DATETIME_QI: &str = include_str!("../../../libraries/qi_std/src/datetime.qi");
const QI_STD_NET_QI: &str = include_str!("../../../libraries/qi_std/src/net.qi");
const QI_STD_JSON_QI: &str = include_str!("../../../libraries/qi_std/src/json.qi");
const QI_STD_CODEC_QI: &str = include_str!("../../../libraries/qi_std/src/codec.qi");
const QI_STD_HASH_QI: &str = include_str!("../../../libraries/qi_std/src/hash.qi");
const QI_STD_JWT_QI: &str = include_str!("../../../libraries/qi_std/src/jwt.qi");
const QI_STD_SET_QI: &str = include_str!("../../../libraries/qi_std/src/set.qi");
const QI_STD_BYTES_QI: &str = include_str!("../../../libraries/qi_std/src/bytes.qi");
const QI_STD_JIN_ABI_QI: &str = include_str!("../../../libraries/qi_std/src/jin_abi.qi");
const QI_STD_MATH_QI: &str = include_str!("../../../libraries/qi_std/src/math.qi");

static LAST_LEN: AtomicUsize = AtomicUsize::new(0);
const MAX_WASM_ALLOC: usize = 32 * 1024 * 1024;

#[no_mangle]
pub extern "C" fn qi_wasm_alloc(len: usize) -> *mut u8 {
    if len == 0 || len > MAX_WASM_ALLOC {
        return std::ptr::null_mut();
    }
    let Ok(layout) = std::alloc::Layout::from_size_align(len, 1) else {
        return std::ptr::null_mut();
    };
    unsafe { std::alloc::alloc(layout) }
}

#[no_mangle]
pub unsafe extern "C" fn qi_wasm_free(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 || len > MAX_WASM_ALLOC {
        return;
    }
    if let Ok(layout) = std::alloc::Layout::from_size_align(len, 1) {
        std::alloc::dealloc(ptr, layout);
    }
}

#[no_mangle]
pub extern "C" fn qi_wasm_last_len() -> usize {
    LAST_LEN.load(Ordering::SeqCst)
}

fn return_string(text: String) -> *mut u8 {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if len == 0 {
        LAST_LEN.store(0, Ordering::SeqCst);
        return std::ptr::null_mut();
    }
    let ptr = qi_wasm_alloc(len);
    if ptr.is_null() {
        LAST_LEN.store(0, Ordering::SeqCst);
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, len);
    }
    LAST_LEN.store(len, Ordering::SeqCst);
    ptr
}

unsafe fn read_utf8<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> {
    if len == 0 {
        return Ok("");
    }
    if ptr.is_null() || len > MAX_WASM_ALLOC {
        return Err("invalid input buffer pointer or length".to_owned());
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    std::str::from_utf8(slice).map_err(|e| format!("invalid UTF-8 input: {e}"))
}

#[no_mangle]
pub extern "C" fn qi_wasm_spec() -> *mut u8 {
    return_string(api_spec())
}

#[no_mangle]
pub unsafe extern "C" fn qi_wasm_check(ptr: *const u8, len: usize) -> *mut u8 {
    match read_utf8(ptr, len) {
        Ok(input) => return_string(api_check(input)),
        Err(err) => return_string(json!({"ok": false, "stage": "input", "error": err}).to_string()),
    }
}

#[no_mangle]
pub unsafe extern "C" fn qi_wasm_run(ptr: *const u8, len: usize) -> *mut u8 {
    match read_utf8(ptr, len) {
        Ok(input) => return_string(api_run(input)),
        Err(err) => return_string(json!({"ok": false, "stage": "input", "error": err}).to_string()),
    }
}

#[no_mangle]
pub unsafe extern "C" fn qi_wasm_shadow_diff(ptr: *const u8, len: usize) -> *mut u8 {
    match read_utf8(ptr, len) {
        Ok(input) => return_string(api_shadow_diff(input)),
        Err(err) => return_string(json!({"ok": false, "stage": "input", "error": err}).to_string()),
    }
}

fn std_module_source(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "lib" => Some(("deps/qi_std/src/lib.qi", QI_STD_LIB_QI)),
        "list" => Some(("deps/qi_std/src/list.qi", QI_STD_LIST_QI)),
        "text" => Some(("deps/qi_std/src/text.qi", QI_STD_TEXT_QI)),
        "decimal" => Some(("deps/qi_std/src/decimal.qi", QI_STD_DECIMAL_QI)),
        "pattern" => Some(("deps/qi_std/src/pattern.qi", QI_STD_PATTERN_QI)),
        "datetime" => Some(("deps/qi_std/src/datetime.qi", QI_STD_DATETIME_QI)),
        "net" => Some(("deps/qi_std/src/net.qi", QI_STD_NET_QI)),
        "json" => Some(("deps/qi_std/src/json.qi", QI_STD_JSON_QI)),
        "codec" => Some(("deps/qi_std/src/codec.qi", QI_STD_CODEC_QI)),
        "hash" => Some(("deps/qi_std/src/hash.qi", QI_STD_HASH_QI)),
        "jwt" => Some(("deps/qi_std/src/jwt.qi", QI_STD_JWT_QI)),
        "set" => Some(("deps/qi_std/src/set.qi", QI_STD_SET_QI)),
        "bytes" => Some(("deps/qi_std/src/bytes.qi", QI_STD_BYTES_QI)),
        "jin_abi" => Some(("deps/qi_std/src/jin_abi.qi", QI_STD_JIN_ABI_QI)),
        "math" => Some(("deps/qi_std/src/math.qi", QI_STD_MATH_QI)),
        _ => None,
    }
}

fn attach_std_sources(source: &str) -> (Vec<QiSourceFile>, Vec<SourceId>, SourceMap) {
    let mut needed = BTreeSet::new();
    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("import ") {
            let module_path = rest.split_whitespace().next().unwrap_or("");
            if let Some(sub) = module_path.strip_prefix("qi_std.") {
                if std_module_source(sub).is_some() {
                    needed.insert(sub);
                    if sub == "lib" {
                        needed.insert("list");
                        needed.insert("text");
                    }
                    if sub == "net" || sub == "json" {
                        needed.insert("text");
                    }
                    if sub == "hash" || sub == "bytes" {
                        needed.insert("codec");
                    }
                    if sub == "jwt" {
                        needed.insert("codec");
                        needed.insert("hash");
                        needed.insert("json");
                        needed.insert("text");
                    }
                    if sub == "math" {
                        needed.insert("jin_abi");
                    }
                }
            }
        }
    }

    let mut files = Vec::with_capacity(needed.len() + 1);
    for m in needed {
        if let Some((path, text)) = std_module_source(m) {
            files.push(QiSourceFile {
                name: path.to_owned(),
                text: text.to_owned(),
            });
        }
    }
    files.push(QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: source.to_owned(),
    });
    if !has_main_function(source) {
        files.push(QiSourceFile {
            name: "src/__qi_wasm_entry.qi".to_owned(),
            text: "fun main() {}\n".to_owned(),
        });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));

    let mut map = SourceMap::new();
    let mut ids = Vec::with_capacity(files.len());
    for f in &files {
        ids.push(map.add_source(f.name.clone(), f.text.clone()));
    }
    (files, ids, map)
}

fn has_main_function(source: &str) -> bool {
    let Ok(tokens) = lexer::lex(SourceId::new(0), source) else {
        return false;
    };
    let code: Vec<&lexer::TokenKind> = tokens
        .iter()
        .map(|t| &t.kind)
        .filter(|k| !matches!(k, lexer::TokenKind::Newline | lexer::TokenKind::Eof))
        .collect();
    for win in code.windows(3) {
        if matches!(win[0], lexer::TokenKind::KwFun)
            && matches!(win[1], lexer::TokenKind::Ident(name) if name == "main")
            && matches!(win[2], lexer::TokenKind::LParen)
        {
            return true;
        }
    }
    false
}

fn is_map_decl_name(name: &str) -> bool {
    name.starts_with("$qi$map$") || name.starts_with("_qi_generic_type_map_")
}

fn format_diagnostics(map: &SourceMap, diags: &[lyi_diagnostics::Diagnostic]) -> Vec<Value> {
    diags
        .iter()
        .map(|d| {
            let label = d
                .labels()
                .iter()
                .find(|l| l.style() == LabelStyle::Primary)
                .or_else(|| d.labels().first());
            let (path, line, column) = label
                .map(|l| {
                    let span = l.span();
                    let pos = map.span_start(span);
                    (
                        map.source(span.source_id()).map(|s| s.name().to_owned()),
                        pos.map(|p| p.line).unwrap_or(1),
                        pos.map(|p| p.column).unwrap_or(1),
                    )
                })
                .unwrap_or((None, 1, 1));
            json!({
                "severity": d.severity().as_str(),
                "code": d.code(),
                "message": d.message(),
                "path": path,
                "line": line,
                "column": column,
                "notes": d.notes(),
            })
        })
        .collect()
}

fn extract_functions(source: &str) -> Vec<Value> {
    let Ok(tokens) = lexer::lex(SourceId::new(0), source) else {
        return Vec::new();
    };
    let Ok(unit) = parser::parse(SourceId::new(0), "src/main.qi", &tokens) else {
        return Vec::new();
    };
    unit.functions
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "arity": f.params.len(),
                "private": f.is_private,
            })
        })
        .collect()
}

pub fn api_spec() -> String {
    json!({
        "ok": true,
        "language": "Qi",
        "version": env!("CARGO_PKG_VERSION"),
        "llms_txt": LLMS_TXT,
    })
    .to_string()
}

pub fn api_check(source: &str) -> String {
    let (files, ids, map) = attach_std_sources(source);
    let functions = extract_functions(source);
    match analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd) {
        Ok((_, fn_count)) => json!({
            "ok": true,
            "function_count": fn_count,
            "functions": functions,
            "diagnostics": [],
        })
        .to_string(),
        Err(diags) => json!({
            "ok": false,
            "functions": functions,
            "diagnostics": format_diagnostics(&map, &diags),
        })
        .to_string(),
    }
}

struct WasmProfileObserver {
    self_ins: Vec<u64>,
    incl_ins: Vec<u64>,
    calls: Vec<u64>,
    prev_depth: usize,
    total: u64,
}

impl WasmProfileObserver {
    fn new(fn_count: usize) -> Self {
        Self {
            self_ins: vec![0; fn_count],
            incl_ins: vec![0; fn_count],
            calls: vec![0; fn_count],
            prev_depth: 0,
            total: 0,
        }
    }
}

impl ExecutionObserver for WasmProfileObserver {
    fn before_instruction(&mut self, state: &DebugState<'_>) -> DebugAction {
        let depth = state.frames.len();
        if depth == 0 {
            return DebugAction::Continue;
        }
        self.total += 1;
        let top = state.frames[depth - 1].function.index();
        if top < self.self_ins.len() {
            self.self_ins[top] += 1;
            if depth > self.prev_depth {
                self.calls[top] += 1;
            }
        }
        let mut seen = BTreeSet::new();
        for f in state.frames {
            let idx = f.function.index();
            if idx < self.incl_ins.len() && seen.insert(idx) {
                self.incl_ins[idx] += 1;
            }
        }
        self.prev_depth = depth;
        DebugAction::Continue
    }
}

fn wasm_checked_limits(max_instructions: u64) -> CheckedExecutionLimits {
    CheckedExecutionLimits {
        execution: ExecutionLimits {
            max_instructions,
            max_stdout_bytes: 64 * 1024,
            max_string_bytes: 64 * 1024,
            deadline: None, // Never call Instant::now() on wasm32-unknown-unknown
            cancellation: CancellationToken::default(),
        },
        values: ValueLimits {
            max_logical_nodes: 100_000,
            max_logical_slots: 100_000,
            max_logical_string_bytes: 1_048_576,
            max_depth: 64,
            max_stored_nodes: 1_000_000,
            max_stored_slots: 1_000_000,
            max_stored_string_bytes: 16_777_216,
            max_reference_copies: 1_000_000,
            max_work: max_instructions.saturating_mul(64).max(10_000_000),
            max_string_bytes: 65_536,
        },
        max_call_depth: 256,
        max_operand_slots: 4096,
        max_frame_slots: 16_384,
        max_workspace_bytes: 16 * 1024 * 1024,
        max_work: max_instructions.saturating_mul(64).max(10_000_000),
    }
}

fn raw_list_elem_to_type(schema: &Schema, elem: RawListElement) -> Option<Type> {
    Some(match elem {
        RawListElement::String => Type::String,
        RawListElement::Bool => Type::Bool,
        RawListElement::Int => Type::Int,
        RawListElement::Float => Type::Float,
        RawListElement::OptionInt => Type::OptionInt,
        RawListElement::ResultInt => Type::ResultInt,
        RawListElement::Named(id) => Type::Named(schema.type_id(id)?),
        RawListElement::Function(id) => Type::Function(schema.type_id(id)?),
    })
}

fn raw_type_to_type(schema: &Schema, raw: RawType) -> Option<Type> {
    Some(match raw {
        RawType::String => Type::String,
        RawType::Bool => Type::Bool,
        RawType::Int => Type::Int,
        RawType::Float => Type::Float,
        RawType::OptionInt => Type::OptionInt,
        RawType::ResultInt => Type::ResultInt,
        RawType::Named(id) => Type::Named(schema.type_id(id)?),
        RawType::Function(id) => Type::Function(schema.type_id(id)?),
        RawType::List(elem) => Type::List(schema.list_type(elem)?),
    })
}

fn encode_json_arg(
    ctx: &mut ValueContext,
    schema: Option<&Schema>,
    ty: &Type,
    val: &Value,
    path: &str,
) -> Result<CheckedValue, String> {
    match ty {
        Type::Unit => Err(format!("Unit cannot be encoded at {path}")),
        Type::Bool => val
            .as_bool()
            .ok_or_else(|| format!("expected Bool at {path}"))
            .and_then(|v| ctx.boolean(v).map_err(|e| e.to_string())),
        Type::Int => val
            .as_i64()
            .ok_or_else(|| format!("expected Int at {path}"))
            .and_then(|v| ctx.integer(v).map_err(|e| e.to_string())),
        Type::Float => {
            let num = val
                .as_f64()
                .ok_or_else(|| format!("expected Float at {path}"))?;
            let finite = FiniteFloat::new(num).map_err(|_| format!("non-finite Float at {path}"))?;
            ctx.float(finite).map_err(|e| e.to_string())
        }
        Type::String => val
            .as_str()
            .ok_or_else(|| format!("expected String at {path}"))
            .and_then(|s| ctx.string(s).map_err(|e| e.to_string())),
        Type::OptionInt => match val {
            Value::Null => ctx.option_int(None).map_err(|e| e.to_string()),
            _ => {
                let n = val
                    .as_i64()
                    .ok_or_else(|| format!("expected Int or null at {path}"))?;
                ctx.option_int(Some(n)).map_err(|e| e.to_string())
            }
        },
        Type::ResultInt => {
            let obj = val
                .as_object()
                .ok_or_else(|| format!("expected ResultInt object at {path}"))?;
            if obj.len() != 1 {
                return Err(format!(
                    "expected single-key {{\"Ok\": Int}} or {{\"Err\": String}} at {path}"
                ));
            }
            if let Some(ok) = obj.get("Ok").and_then(Value::as_i64) {
                ctx.result_ok_int(ok).map_err(|e| e.to_string())
            } else if let Some(err) = obj.get("Err").and_then(Value::as_str) {
                ctx.result_err_int(err, lyi_diagnostics::Span::empty(SourceId::new(0), 0))
                    .map_err(|e| e.to_string())
            } else {
                Err(format!("expected {{\"Ok\": Int}} or {{\"Err\": String}} at {path}"))
            }
        }
        Type::List(list_id) => {
            let schema = schema.ok_or_else(|| "missing schema".to_owned())?;
            let elem_raw = schema
                .list_element(list_id)
                .map_err(|_| "invalid list type".to_owned())?;
            let elem_ty = raw_list_elem_to_type(schema, elem_raw)
                .ok_or_else(|| "unknown list element type".to_owned())?;
            let arr = val
                .as_array()
                .ok_or_else(|| format!("expected JSON array at {path}"))?;
            let mut items = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                items.push(encode_json_arg(
                    ctx,
                    Some(schema),
                    &elem_ty,
                    item,
                    &format!("{path}[{idx}]"),
                )?);
            }
            ctx.list_from_values(list_id, &items)
                .map_err(|e| e.to_string())
        }
        Type::Named(type_id) => {
            let schema = schema.ok_or_else(|| "missing schema".to_owned())?;
            let decl = schema
                .declaration(type_id)
                .map_err(|_| "unknown named type".to_owned())?;
            if is_map_decl_name(&decl.name) {
                let RawDeclKind::Struct(fields) = &decl.kind else {
                    return Err(format!("invalid map declaration `{}`", decl.name));
                };
                let Some(entries_field) = fields.first() else {
                    return Err("invalid map entries field".to_owned());
                };
                let Some(Type::List(list_id)) = raw_type_to_type(schema, entries_field.ty) else {
                    return Err("invalid map list field".to_owned());
                };
                let elem_raw = schema
                    .list_element(&list_id)
                    .map_err(|_| "invalid map entry list".to_owned())?;
                let Some(Type::Named(entry_type_id)) = raw_list_elem_to_type(schema, elem_raw) else {
                    return Err("invalid map entry struct".to_owned());
                };
                let entry_decl = schema
                    .declaration(&entry_type_id)
                    .map_err(|_| "missing map entry decl".to_owned())?;
                let RawDeclKind::Struct(entry_fields) = &entry_decl.kind else {
                    return Err("invalid map entry struct fields".to_owned());
                };
                if entry_fields.len() != 2 {
                    return Err("invalid map entry field count".to_owned());
                }
                let key_raw = entry_fields[0].ty;
                let key_ty = raw_type_to_type(schema, key_raw)
                    .ok_or_else(|| "unknown map key type".to_owned())?;
                let val_ty = raw_type_to_type(schema, entry_fields[1].ty)
                    .ok_or_else(|| "unknown map value type".to_owned())?;
                let mut entry_vals = Vec::new();
                match val {
                    Value::Object(obj) if key_raw == RawType::String => {
                        for (k_str, v_json) in obj {
                            let k = ctx.string(k_str).map_err(|e| e.to_string())?;
                            let v = encode_json_arg(
                                ctx,
                                Some(schema),
                                &val_ty,
                                v_json,
                                &format!("{path}.{k_str}"),
                            )?;
                            entry_vals.push(
                                ctx.structure(&entry_type_id, &[k, v])
                                    .map_err(|e| e.to_string())?,
                            );
                        }
                    }
                    Value::Array(items) => {
                        for (idx, item) in items.iter().enumerate() {
                            let item_obj = item.as_object().ok_or_else(|| {
                                format!("expected {{key, value}} at {path}[{idx}]")
                            })?;
                            let kv = item_obj
                                .get("key")
                                .ok_or_else(|| format!("missing `key` at {path}[{idx}]"))?;
                            let vv = item_obj
                                .get("value")
                                .ok_or_else(|| format!("missing `value` at {path}[{idx}]"))?;
                            let k = encode_json_arg(
                                ctx,
                                Some(schema),
                                &key_ty,
                                kv,
                                &format!("{path}[{idx}].key"),
                            )?;
                            let v = encode_json_arg(
                                ctx,
                                Some(schema),
                                &val_ty,
                                vv,
                                &format!("{path}[{idx}].value"),
                            )?;
                            entry_vals.push(
                                ctx.structure(&entry_type_id, &[k, v])
                                    .map_err(|e| e.to_string())?,
                            );
                        }
                    }
                    _ => {
                        return Err(format!(
                            "expected JSON object (String keys) or [{{key, value}}] array for Map at {path}"
                        ));
                    }
                }
                let list_val = ctx
                    .list_from_values(&list_id, &entry_vals)
                    .map_err(|e| e.to_string())?;
                return ctx.structure(type_id, &[list_val]).map_err(|e| e.to_string());
            }
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    let obj = val
                        .as_object()
                        .ok_or_else(|| format!("expected object for struct `{}` at {path}", decl.name))?;
                    let mut vals = Vec::with_capacity(fields.len());
                    for field in fields {
                        let fv = obj.get(&field.name).ok_or_else(|| {
                            format!("missing field `{}` for `{}` at {path}", field.name, decl.name)
                        })?;
                        let fty = raw_type_to_type(schema, field.ty)
                            .ok_or_else(|| "unknown field type".to_owned())?;
                        vals.push(encode_json_arg(
                            ctx,
                            Some(schema),
                            &fty,
                            fv,
                            &format!("{path}.{}", field.name),
                        )?);
                    }
                    ctx.structure(type_id, &vals).map_err(|e| e.to_string())
                }
                RawDeclKind::Enum(variants) => {
                    let (vname, payload_json) = if let Some(s) = val.as_str() {
                        (s, None)
                    } else if let Some(obj) = val.as_object() {
                        if let Some(v) = obj.get("variant").and_then(Value::as_str) {
                            (v, obj.get("payload"))
                        } else if obj.len() == 1 {
                            let Some((k, v)) = obj.iter().next() else {
                                return Err(format!("invalid enum representation at {path}"));
                            };
                            (k.as_str(), Some(v))
                        } else {
                            return Err(format!("invalid enum representation at {path}"));
                        }
                    } else {
                        return Err(format!("expected enum string or object at {path}"));
                    };
                    let (vidx, variant) = variants
                        .iter()
                        .enumerate()
                        .find(|(_, v)| v.name == vname)
                        .ok_or_else(|| format!("unknown variant `{vname}` at {path}"))?;
                    let mut payloads = Vec::with_capacity(variant.payloads.len());
                    match (variant.payloads.len(), payload_json) {
                        (0, None) | (0, Some(Value::Null)) => {}
                        (1, Some(single)) => {
                            let pty = raw_type_to_type(schema, variant.payloads[0])
                                .ok_or_else(|| "unknown payload type".to_owned())?;
                            payloads.push(encode_json_arg(
                                ctx,
                                Some(schema),
                                &pty,
                                single,
                                &format!("{path}.{vname}"),
                            )?);
                        }
                        (n, Some(Value::Array(arr))) if arr.len() == n => {
                            for (i, (raw_p, item)) in variant.payloads.iter().zip(arr).enumerate() {
                                let pty = raw_type_to_type(schema, *raw_p)
                                    .ok_or_else(|| "unknown payload type".to_owned())?;
                                payloads.push(encode_json_arg(
                                    ctx,
                                    Some(schema),
                                    &pty,
                                    item,
                                    &format!("{path}.{vname}[{i}]"),
                                )?);
                            }
                        }
                        (n, _) => {
                            return Err(format!(
                                "variant `{vname}` expects {n} payload(s) at {path}"
                            ));
                        }
                    }
                    ctx.enumeration(type_id, vidx, &payloads)
                        .map_err(|e| e.to_string())
                }
                RawDeclKind::Function { .. } => {
                    Err(format!("function values cannot be passed via JSON at {path}"))
                }
            }
        }
        Type::BytesView => match val {
            Value::String(s) => ctx.bytes_view(s.as_bytes()).map_err(|e| e.to_string()),
            Value::Array(arr) => {
                let mut bytes = Vec::with_capacity(arr.len());
                for (i, item) in arr.iter().enumerate() {
                    let b = item
                        .as_u64()
                        .and_then(|v| u8::try_from(v).ok())
                        .ok_or_else(|| format!("expected byte 0..=255 at {path}[{i}]"))?;
                    bytes.push(b);
                }
                ctx.bytes_view(&bytes).map_err(|e| e.to_string())
            }
            _ => Err(format!("expected String or byte array for BytesView at {path}")),
        },
        Type::Function(_) => Err(format!("function values cannot be passed via JSON at {path}")),
    }
}

fn decode_checked_val(
    ctx: &mut ValueContext,
    schema: Option<&Schema>,
    ty: &Type,
    val: &CheckedValue,
) -> Result<Value, String> {
    match ty {
        Type::Unit => Ok(Value::Null),
        Type::Bool => Ok(Value::Bool(ctx.as_bool(val).map_err(|e| e.to_string())?)),
        Type::Int => Ok(Value::Number(Number::from(
            ctx.as_int(val).map_err(|e| e.to_string())?,
        ))),
        Type::Float => {
            let f = ctx.as_float(val).map_err(|e| e.to_string())?.get();
            Number::from_f64(f)
                .map(Value::Number)
                .ok_or_else(|| "non-finite Float".to_owned())
        }
        Type::String => Ok(Value::String(
            ctx.as_string(val).map_err(|e| e.to_string())?.to_owned(),
        )),
        Type::OptionInt => match ctx.as_option_int(val).map_err(|e| e.to_string())? {
            Some(v) => Ok(Value::Number(Number::from(v))),
            None => Ok(Value::Null),
        },
        Type::ResultInt => match ctx.as_result_int(val).map_err(|e| e.to_string())? {
            Ok(v) => Ok(json!({"Ok": v})),
            Err((msg, _)) => Ok(json!({"Err": msg})),
        },
        Type::List(list_id) => {
            let schema = schema.ok_or_else(|| "missing schema".to_owned())?;
            let elem_raw = schema
                .list_element(list_id)
                .map_err(|_| "invalid list type".to_owned())?;
            let elem_ty = raw_list_elem_to_type(schema, elem_raw)
                .ok_or_else(|| "unknown list element".to_owned())?;
            let len = ctx.list_length(val).map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(len.max(0) as usize);
            for i in 0..len {
                let child = ctx.list_get(val, i).map_err(|e| e.to_string())?;
                out.push(decode_checked_val(ctx, Some(schema), &elem_ty, &child)?);
            }
            Ok(Value::Array(out))
        }
        Type::Named(type_id) => {
            let schema = schema.ok_or_else(|| "missing schema".to_owned())?;
            let decl = schema
                .declaration(type_id)
                .map_err(|_| "unknown named type".to_owned())?;
            if is_map_decl_name(&decl.name) {
                if let RawDeclKind::Struct(fields) = &decl.kind {
                    if let Some(entries_field) = fields.first() {
                        if let Some(Type::List(list_id)) = raw_type_to_type(schema, entries_field.ty) {
                            let elem_raw = schema
                                .list_element(&list_id)
                                .map_err(|_| "invalid map list".to_owned())?;
                            if let Some(Type::Named(entry_type_id)) =
                                raw_list_elem_to_type(schema, elem_raw)
                            {
                                let entry_decl = schema
                                    .declaration(&entry_type_id)
                                    .map_err(|_| "missing map entry decl".to_owned())?;
                                if let RawDeclKind::Struct(entry_fields) = &entry_decl.kind {
                                    if entry_fields.len() == 2 {
                                        let key_raw = entry_fields[0].ty;
                                        let key_ty = raw_type_to_type(schema, key_raw)
                                            .ok_or_else(|| "unknown map key type".to_owned())?;
                                        let val_ty = raw_type_to_type(schema, entry_fields[1].ty)
                                            .ok_or_else(|| "unknown map value type".to_owned())?;
                                        let list_val = ctx.field(val, 0).map_err(|e| e.to_string())?;
                                        let len = ctx.list_length(&list_val).map_err(|e| e.to_string())?;
                                        if key_raw == RawType::String {
                                            let mut obj = Map::new();
                                            for i in 0..len {
                                                let entry = ctx.list_get(&list_val, i).map_err(|e| e.to_string())?;
                                                let kv = ctx.field(&entry, 0).map_err(|e| e.to_string())?;
                                                let vv = ctx.field(&entry, 1).map_err(|e| e.to_string())?;
                                                let k_dec = decode_checked_val(ctx, Some(schema), &key_ty, &kv)?;
                                                let v_dec = decode_checked_val(ctx, Some(schema), &val_ty, &vv)?;
                                                if let Some(ks) = k_dec.as_str() {
                                                    obj.insert(ks.to_owned(), v_dec);
                                                }
                                            }
                                            return Ok(Value::Object(obj));
                                        } else {
                                            let mut arr = Vec::with_capacity(len.max(0) as usize);
                                            for i in 0..len {
                                                let entry = ctx.list_get(&list_val, i).map_err(|e| e.to_string())?;
                                                let kv = ctx.field(&entry, 0).map_err(|e| e.to_string())?;
                                                let vv = ctx.field(&entry, 1).map_err(|e| e.to_string())?;
                                                arr.push(json!({
                                                    "key": decode_checked_val(ctx, Some(schema), &key_ty, &kv)?,
                                                    "value": decode_checked_val(ctx, Some(schema), &val_ty, &vv)?,
                                                }));
                                            }
                                            return Ok(Value::Array(arr));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    let mut map = Map::new();
                    for (idx, field) in fields.iter().enumerate() {
                        let fval = ctx.field(val, idx).map_err(|e| e.to_string())?;
                        let fty = raw_type_to_type(schema, field.ty)
                            .ok_or_else(|| "unknown field type".to_owned())?;
                        map.insert(
                            field.name.clone(),
                            decode_checked_val(ctx, Some(schema), &fty, &fval)?,
                        );
                    }
                    Ok(Value::Object(map))
                }
                RawDeclKind::Enum(variants) => {
                    let vidx = ctx.variant(val).map_err(|e| e.to_string())?;
                    let variant = variants
                        .get(vidx)
                        .ok_or_else(|| "invalid variant index".to_owned())?;
                    if variant.payloads.is_empty() {
                        Ok(json!({"variant": variant.name}))
                    } else if variant.payloads.len() == 1 {
                        let pv = ctx.payload(val, 0).map_err(|e| e.to_string())?;
                        let pty = raw_type_to_type(schema, variant.payloads[0])
                            .ok_or_else(|| "unknown payload type".to_owned())?;
                        let dec = decode_checked_val(ctx, Some(schema), &pty, &pv)?;
                        Ok(json!({"variant": variant.name, "payload": dec}))
                    } else {
                        let mut arr = Vec::with_capacity(variant.payloads.len());
                        for (i, raw_p) in variant.payloads.iter().enumerate() {
                            let pv = ctx.payload(val, i).map_err(|e| e.to_string())?;
                            let pty = raw_type_to_type(schema, *raw_p)
                                .ok_or_else(|| "unknown payload type".to_owned())?;
                            arr.push(decode_checked_val(ctx, Some(schema), &pty, &pv)?);
                        }
                        Ok(json!({"variant": variant.name, "payload": arr}))
                    }
                }
                RawDeclKind::Function { .. } => Ok(Value::String("<function>".into())),
            }
        }
        Type::BytesView => Err("BytesView cannot escape as an output".into()),
        Type::Function(_) => Ok(Value::String("<function>".into())),
    }
}

fn compile_prepared_source(source: &str) -> Result<lyi_bytecode::VerifiedProgram, Value> {
    let (files, ids, map) = attach_std_sources(source);
    let typed = analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd).map_err(|diags| {
        json!({
            "ok": false,
            "stage": "compile",
            "diagnostics": format_diagnostics(&map, &diags),
        })
    })?;
    let lowering_opts = TypedLoweringOptions {
        max_functions: 4096,
        max_instructions: 100_000,
        max_type_slots: 100_000,
        max_text_bytes: 1_048_576,
        max_pending_nodes: 100_000,
        max_workspace_bytes: 64 * 1024 * 1024,
        max_work: 50_000_000,
    };
    let lowered = lower_typed_program_for_preparation(&typed.0, &lowering_opts)
        .map_err(|e| json!({"ok": false, "stage": "lower", "error": format!("{e:?}")}))?;
    let prep_limits = PreparationLimits {
        max_functions: 4096,
        max_instructions: 100_000,
        max_type_slots: 100_000,
        max_stack_depth: 4096,
        max_pending_nodes: 100_000,
        max_input_text_bytes: 16 * 1_048_576,
        max_saved_state_slots: 4_000_000,
        max_workspace_bytes: 64 * 1024 * 1024,
        max_work: 50_000_000,
    };
    prepare_program(lowered, &prep_limits)
        .map_err(|e| json!({"ok": false, "stage": "verify", "error": format!("{e:?}")}))
}

fn invoke_prepared(
    verified: &lyi_bytecode::VerifiedProgram,
    function_name: &str,
    args: &[Value],
    max_instructions: u64,
    with_profile: bool,
) -> Value {
    let program = verified.program();
    let Some((fn_idx, _func)) = program
        .functions
        .iter()
        .enumerate()
        .find(|(_, f)| f.name == function_name)
    else {
        return json!({
            "ok": false,
            "stage": "bind",
            "error": format!("function `{function_name}` not found"),
        });
    };

    let Some(sig) = program.signatures().and_then(|s| s.get(fn_idx)) else {
        return json!({
            "ok": false,
            "stage": "bind",
            "error": format!("missing signature for `{function_name}`"),
        });
    };

    if sig.parameter_types.len() != args.len() {
        return json!({
            "ok": false,
            "stage": "args",
            "error": format!(
                "function `{function_name}` expects {} argument(s), got {}",
                sig.parameter_types.len(),
                args.len()
            ),
        });
    }

    let list_policy = ListPolicy {
        max_list_elements: 100_000,
        max_array_request_bytes: 16 * 1024 * 1024,
        checkpoint_batch_elements: 256,
    };
    let limits = wasm_checked_limits(max_instructions);
    let schema_opt = program.schema().cloned();
    let make_ctx = |schema: Option<Schema>| -> Result<ValueContext, String> {
        match schema {
            Some(s) => ValueContext::new_with_lists(
                s,
                limits.values.clone(),
                list_policy.clone(),
                &limits.execution,
            )
            .map_err(|e| e.to_string()),
            None => Ok(ValueContext::scalar_only(limits.values.clone())),
        }
    };
    let mut ctx = match make_ctx(schema_opt.clone()) {
        Ok(c) => c,
        Err(e) => return json!({"ok": false, "stage": "context", "error": e}),
    };
    let mut encoded_args = Vec::with_capacity(args.len());
    for (i, (param_ty, arg_json)) in sig.parameter_types.iter().zip(args).enumerate() {
        match encode_json_arg(
            &mut ctx,
            program.schema(),
            param_ty,
            arg_json,
            &format!("args[{i}]"),
        ) {
            Ok(v) => encoded_args.push(v),
            Err(err) => return json!({"ok": false, "stage": "args", "error": err}),
        }
    }

    let mut observer = WasmProfileObserver::new(program.functions.len());
    let fn_id = lyi_bytecode::FunctionId::new(fn_idx as u32);
    let exec_res = run_checked_function_with_observer(
        verified,
        fn_id,
        &encoded_args,
        &limits,
        if program.schema().is_some_and(|s| s.list_type_count() > 0) {
            Some(&list_policy)
        } else {
            None
        },
        &mut observer,
    );

    match exec_res {
        Ok(exec) => {
            let mut dec_ctx = match make_ctx(schema_opt) {
                Ok(c) => c,
                Err(e) => return json!({"ok": false, "stage": "context", "error": e}),
            };
            let decoded_value = match (&sig.return_type, &exec.return_value) {
                (Type::Unit, _) | (_, None) => Value::Null,
                (ret_ty, Some(v)) => {
                    match decode_checked_val(&mut dec_ctx, program.schema(), ret_ty, v) {
                        Ok(jv) => jv,
                        Err(e) => return json!({"ok": false, "stage": "decode", "error": e}),
                    }
                }
            };
            let mut out = json!({
                "ok": true,
                "stdout": exec.stdout,
                "value": decoded_value,
                "instructions": exec.instructions_executed,
                "work": exec.execution_usage.work,
                "peak_frames": exec.execution_usage.peak_frames,
            });
            if with_profile {
                let total = observer.total.max(exec.instructions_executed).max(1);
                let mut rows: Vec<(u64, Value)> = program
                    .functions
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| observer.self_ins[*i] > 0 || observer.incl_ins[*i] > 0)
                    .map(|(i, f)| {
                        let s = observer.self_ins[i];
                        let incl = observer.incl_ins[i];
                        (
                            s,
                            json!({
                                "name": f.name,
                                "calls": observer.calls[i],
                                "self_instructions": s,
                                "inclusive_instructions": incl,
                                "self_pct": ((s as f64) * 1000.0 / (total as f64)).round() / 10.0,
                            }),
                        )
                    })
                    .collect();
                rows.sort_by(|a, b| b.0.cmp(&a.0));
                out["profile"] = Value::Array(rows.into_iter().take(12).map(|(_, v)| v).collect());
            }
            out
        }
        Err(err) => json!({
            "ok": false,
            "stage": "runtime",
            "error": err.to_string(),
            "instructions": err.execution_usage.instructions,
            "work": err.execution_usage.work,
        }),
    }
}

fn compile_and_invoke(
    source: &str,
    function_name: &str,
    args: &[Value],
    max_instructions: u64,
    with_profile: bool,
) -> Value {
    match compile_prepared_source(source) {
        Ok(verified) => invoke_prepared(&verified, function_name, args, max_instructions, with_profile),
        Err(err_json) => err_json,
    }
}

pub fn api_run(request_json: &str) -> String {
    let req: Value = match serde_json::from_str(request_json) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "error": format!("invalid request JSON: {e}")}).to_string(),
    };
    let Some(source) = req.get("source").and_then(Value::as_str) else {
        return json!({"ok": false, "error": "missing `source`"}).to_string();
    };
    let func = req
        .get("function")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("main");
    let args = req
        .get("args")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let max_ins = req
        .get("max_instructions")
        .and_then(Value::as_u64)
        .unwrap_or(500_000)
        .clamp(1_000, 5_000_000);
    let profile = req.get("profile").and_then(Value::as_bool).unwrap_or(true);
    compile_and_invoke(source, func, &args, max_ins, profile).to_string()
}

pub fn api_shadow_diff(request_json: &str) -> String {
    let req: Value = match serde_json::from_str(request_json) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "error": format!("invalid request JSON: {e}")}).to_string(),
    };
    let Some(base_src) = req.get("baseline_source").and_then(Value::as_str) else {
        return json!({"ok": false, "error": "missing `baseline_source`"}).to_string();
    };
    let Some(cand_src) = req.get("candidate_source").and_then(Value::as_str) else {
        return json!({"ok": false, "error": "missing `candidate_source`"}).to_string();
    };
    let func = req
        .get("function")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("main");
    let inputs = req
        .get("inputs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let max_ins = req
        .get("max_instructions")
        .and_then(Value::as_u64)
        .unwrap_or(500_000)
        .clamp(1_000, 5_000_000);

    let base_verified = match compile_prepared_source(base_src) {
        Ok(v) => v,
        Err(mut err) => {
            err["stage"] = Value::String(format!(
                "baseline_{}",
                err["stage"].as_str().unwrap_or("compile")
            ));
            return err.to_string();
        }
    };
    let cand_verified = match compile_prepared_source(cand_src) {
        Ok(v) => v,
        Err(mut err) => {
            err["stage"] = Value::String(format!(
                "candidate_{}",
                err["stage"].as_str().unwrap_or("compile")
            ));
            return err.to_string();
        }
    };

    let mut matched = 0usize;
    let mut diverged = 0usize;
    let mut cases = Vec::with_capacity(inputs.len());
    for (idx, row) in inputs.iter().enumerate() {
        let Some(row_args) = row.as_array() else {
            return json!({
                "ok": false,
                "stage": "inputs",
                "error": format!("shadow diff input row #{idx} must be a JSON array"),
            })
            .to_string();
        };
        let b = invoke_prepared(&base_verified, func, row_args, max_ins, false);
        let c = invoke_prepared(&cand_verified, func, row_args, max_ins, false);
        let b_ok = b.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let c_ok = c.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let same = if b_ok && c_ok {
            b.get("value") == c.get("value")
        } else if !b_ok && !c_ok {
            b.get("stage") == c.get("stage") && b.get("error") == c.get("error")
        } else {
            false
        };
        if same {
            matched += 1;
        } else {
            diverged += 1;
        }
        let b_ins = b.get("instructions").and_then(Value::as_u64).unwrap_or(0);
        let c_ins = c.get("instructions").and_then(Value::as_u64).unwrap_or(0);
        cases.push(json!({
            "case_index": idx,
            "matched": same,
            "baseline_ok": b_ok,
            "candidate_ok": c_ok,
            "baseline_value": b.get("value"),
            "candidate_value": c.get("value"),
            "baseline_error": b.get("error"),
            "candidate_error": c.get("error"),
            "baseline_instructions": b_ins,
            "candidate_instructions": c_ins,
            "instruction_delta": (c_ins as i64) - (b_ins as i64),
        }));
    }
    json!({
        "ok": true,
        "total": inputs.len(),
        "matched": matched,
        "diverged": diverged,
        "cases": cases,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_api_runs_sha256_and_shadow_diff() {
        let run_out: Value = serde_json::from_str(&api_run(
            &json!({
                "source": "import qi_std.hash as hash\nfun digest(s: String) -> String { return hash.sha256(s) }",
                "function": "digest",
                "args": ["abc"],
                "profile": true
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(run_out["ok"], true, "run_out: {run_out}");
        assert_eq!(
            run_out["value"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(run_out["instructions"].as_u64().unwrap() < 50);

        let diff_out: Value = serde_json::from_str(&api_shadow_diff(
            &json!({
                "baseline_source": "fun allow(x: Int) -> Bool { return x <= 100 }",
                "candidate_source": "fun allow(x: Int) -> Bool { return x <= 50 }",
                "function": "allow",
                "inputs": [[20], [80]]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(diff_out["ok"], true);
        assert_eq!(diff_out["matched"], 1);
        assert_eq!(diff_out["diverged"], 1);
    }

    #[test]
    fn wasm_v101_alloc_utf8_map_and_shadow_diff_hardening() {
        // 1. Safe exact-size alloc/free including zero & null guards.
        assert!(qi_wasm_alloc(0).is_null());
        unsafe { qi_wasm_free(std::ptr::null_mut(), 0) };
        let buf = qi_wasm_alloc(32);
        assert!(!buf.is_null());
        unsafe { qi_wasm_free(buf, 32) };

        // 2. Invalid UTF-8 bytes return a clean JSON error without UB.
        let bad_utf8: [u8; 3] = [0xFF, 0xFE, 0xFD];
        let out_ptr = unsafe { qi_wasm_run(bad_utf8.as_ptr(), bad_utf8.len()) };
        let out_len = qi_wasm_last_len();
        assert!(!out_ptr.is_null() && out_len > 0);
        let err_str = unsafe {
            let slice = std::slice::from_raw_parts(out_ptr, out_len);
            let s = std::str::from_utf8(slice).unwrap().to_owned();
            qi_wasm_free(out_ptr, out_len);
            s
        };
        let err_json: Value = serde_json::from_str(&err_str).unwrap();
        assert_eq!(err_json["ok"], false);
        assert!(err_json["error"].as_str().unwrap().contains("UTF-8"));

        // 3. Map<String, Int> and Map<Int, String> JSON codec round-trip.
        let map_src = r#"
fun bump_str_map(m: Map<String, Int>) -> Map<String, Int> {
    let cur = map_get(m, "a", 0)
    return map_put(m, "a", cur + 10)
}
fun bump_int_map(m: Map<Int, String>) -> Map<Int, String> {
    return map_put(m, 2, "two")
}
"#;
        let str_map_out: Value = serde_json::from_str(&api_run(
            &json!({
                "source": map_src,
                "function": "bump_str_map",
                "args": [{"a": 5, "b": 1}]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(str_map_out["ok"], true, "str_map_out: {str_map_out}");
        assert_eq!(str_map_out["value"]["a"], 15);
        assert_eq!(str_map_out["value"]["b"], 1);

        let int_map_out: Value = serde_json::from_str(&api_run(
            &json!({
                "source": map_src,
                "function": "bump_int_map",
                "args": [[{"key": 1, "value": "one"}]]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(int_map_out["ok"], true, "int_map_out: {int_map_out}");
        assert_eq!(
            int_map_out["value"],
            json!([{"key": 1, "value": "one"}, {"key": 2, "value": "two"}])
        );

        // 4. ResultInt rejects ambiguous objects with extra keys.
        let res_src = "fun id(r: Result<Int, Int>) -> Result<Int, Int> { return r }";
        let bad_res: Value = serde_json::from_str(&api_run(
            &json!({
                "source": res_src,
                "function": "id",
                "args": [{"Ok": 1, "Err": 2}]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(bad_res["ok"], false, "bad_res: {bad_res}");

        // 5. Shadow diff distinguishes distinct runtime errors and validates row arrays.
        let diff_err: Value = serde_json::from_str(&api_shadow_diff(
            &json!({
                "baseline_source": "fun f(x: Int) -> Int { return 10 / x }",
                "candidate_source": "fun f(x: Int) -> Int { assert(x != 0)\n return x }",
                "function": "f",
                "inputs": [[0]]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(diff_err["ok"], true, "diff_err: {diff_err}");
        assert_eq!(diff_err["matched"], 0, "distinct errors must diverge: {diff_err}");
        assert_eq!(diff_err["diverged"], 1, "diff_err: {diff_err}");
        assert_ne!(
            diff_err["cases"][0]["baseline_error"],
            diff_err["cases"][0]["candidate_error"]
        );

        let bad_rows: Value = serde_json::from_str(&api_shadow_diff(
            &json!({
                "baseline_source": "fun f(x: Int) -> Int { return x }",
                "candidate_source": "fun f(x: Int) -> Int { return x }",
                "function": "f",
                "inputs": [42]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(bad_rows["ok"], false);
        assert_eq!(bad_rows["stage"], "inputs");
    }
}
