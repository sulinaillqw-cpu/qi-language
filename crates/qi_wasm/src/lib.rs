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
use qi_frontend::{analyze_with_source_function_count, lexer, parser, QiSourceFile};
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

static LAST_LEN: AtomicUsize = AtomicUsize::new(0);

#[no_mangle]
pub extern "C" fn qi_wasm_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len.max(1));
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[no_mangle]
pub unsafe extern "C" fn qi_wasm_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        let cap = len.max(1);
        let _ = Vec::from_raw_parts(ptr, 0, cap);
    }
}

#[no_mangle]
pub extern "C" fn qi_wasm_last_len() -> usize {
    LAST_LEN.load(Ordering::SeqCst)
}

fn return_string(text: String) -> *mut u8 {
    let mut bytes = text.into_bytes();
    let len = bytes.len();
    bytes.shrink_to_fit();
    let ptr = bytes.as_mut_ptr();
    LAST_LEN.store(len, Ordering::SeqCst);
    std::mem::forget(bytes);
    ptr
}

unsafe fn read_utf8<'a>(ptr: *const u8, len: usize) -> &'a str {
    if ptr.is_null() || len == 0 {
        return "";
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    std::str::from_utf8(slice).unwrap_or("")
}

#[no_mangle]
pub extern "C" fn qi_wasm_spec() -> *mut u8 {
    return_string(api_spec())
}

#[no_mangle]
pub unsafe extern "C" fn qi_wasm_check(ptr: *const u8, len: usize) -> *mut u8 {
    let input = read_utf8(ptr, len);
    return_string(api_check(input))
}

#[no_mangle]
pub unsafe extern "C" fn qi_wasm_run(ptr: *const u8, len: usize) -> *mut u8 {
    let input = read_utf8(ptr, len);
    return_string(api_run(input))
}

#[no_mangle]
pub unsafe extern "C" fn qi_wasm_shadow_diff(ptr: *const u8, len: usize) -> *mut u8 {
    let input = read_utf8(ptr, len);
    return_string(api_shadow_diff(input))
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
                    if sub == "hash" {
                        needed.insert("codec");
                    }
                    if sub == "jwt" {
                        needed.insert("codec");
                        needed.insert("hash");
                        needed.insert("json");
                        needed.insert("text");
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
    if !source.contains("fun main(") && !source.contains("fun main (") {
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
    match analyze_with_source_function_count(&files, &ids) {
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
                            let (k, v) = obj.iter().next().unwrap();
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
        Type::Function(_) => Ok(Value::String("<function>".into())),
    }
}

fn compile_and_invoke(
    source: &str,
    function_name: &str,
    args: &[Value],
    max_instructions: u64,
    with_profile: bool,
) -> Value {
    let (files, ids, map) = attach_std_sources(source);
    let typed = match analyze_with_source_function_count(&files, &ids) {
        Ok((program, _)) => program,
        Err(diags) => {
            return json!({
                "ok": false,
                "stage": "compile",
                "diagnostics": format_diagnostics(&map, &diags),
            });
        }
    };
    let lowering_opts = TypedLoweringOptions {
        max_functions: 4096,
        max_instructions: 100_000,
        max_type_slots: 100_000,
        max_text_bytes: 1_048_576,
        max_pending_nodes: 100_000,
        max_workspace_bytes: 64 * 1024 * 1024,
        max_work: 50_000_000,
    };
    let lowered = match lower_typed_program_for_preparation(&typed, &lowering_opts) {
        Ok(p) => p,
        Err(e) => return json!({"ok": false, "stage": "lower", "error": format!("{e:?}")}),
    };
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
    let verified = match prepare_program(lowered, &prep_limits) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "stage": "verify", "error": format!("{e:?}")}),
    };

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
        &verified,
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

    let mut matched = 0usize;
    let mut diverged = 0usize;
    let mut cases = Vec::with_capacity(inputs.len());
    for (idx, row) in inputs.iter().enumerate() {
        let row_args = row.as_array().cloned().unwrap_or_default();
        let b = compile_and_invoke(base_src, func, &row_args, max_ins, false);
        let c = compile_and_invoke(cand_src, func, &row_args, max_ins, false);
        let same = b.get("ok") == c.get("ok") && b.get("value") == c.get("value");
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
            "baseline_ok": b.get("ok"),
            "candidate_ok": c.get("ok"),
            "baseline_value": b.get("value"),
            "candidate_value": c.get("value"),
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
}
