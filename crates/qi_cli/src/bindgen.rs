#![forbid(unsafe_code)]

//! Single-source-of-truth zero-glue POD binding generator (`qi bindgen`).
//!
//! Compiles a `.qi` source through `qi_host_sdk::Program` (enforcing `@repr(c)`
//! and `@repr(c, size = N)` compile-time verification), queries exact C99 POD
//! layouts via `qi_host_sdk::pod`, and emits matching bindings for:
//! - C99 (`<prefix>_qi_pod.h` with `_Static_assert(sizeof/offsetof)` + typed `qi_runtime_invoke_pod` wrappers)
//! - Rust (`<prefix>_qi_pod.rs`, `#![forbid(unsafe_code)]`-clean `#[repr(C)]` + safe LE codecs)
//! - Jin (`<prefix>_qi_bridge.lyi`, exact byte size/offset constants + `QI_JIN_POD_ABI_V1` contract)

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use lyi_diagnostics::SourceId;
use lyi_hir::{
    schema::{RawDeclKind, RawListElement, RawType, Schema, SchemaTypeId},
    Type,
};
use qi_frontend::{
    ast::TypeDeclKind, decode_schema_type_name, lexer, parser, schema_type_name, QiSourceFile,
};
use qi_host_sdk::{
    pod::{layout_for_type, PodField, PodFunctionLayout, PodLayout},
    Program, StdAttachmentMode,
};
use serde_json::{json, Value};

use crate::CliError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetLang {
    C,
    Rust,
    Jin,
    RustBridge,
    JinBridge,
    All,
}

struct BridgeFunction {
    qi_name: String,
    ident: String,
    param_names: Vec<String>,
    param_types: Vec<Type>,
    return_type: Type,
    pod_layout: Option<PodFunctionLayout>,
}

struct BindgenStruct {
    name: String,
    size: usize,
    align: usize,
    fields: Vec<PodField>,
}

struct BindgenFunction {
    qi_name: String,
    ident: String,
    param_names: Vec<String>,
    layout: PodFunctionLayout,
}

pub(crate) fn dispatch(args: &[String]) -> Result<String, CliError> {
    if args.is_empty() {
        return Err(CliError::Usage(
            "`qi bindgen` requires `<FILE.qi> [--lang c|rust|jin|all] [--out-dir DIR] [--prefix NAME] [--json]`"
                .into(),
        ));
    }

    let mut file_path: Option<PathBuf> = None;
    let mut lang = TargetLang::All;
    let mut out_dir: Option<PathBuf> = None;
    let mut prefix: Option<String> = None;
    let mut stdlib_prefix = "std/".to_owned();
    let mut json_mode = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--lang" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(CliError::Usage(
                        "`--lang` requires c, rust, jin, rust-bridge, jin-bridge, or all".into(),
                    ));
                };
                lang = match val.as_str() {
                    "c" | "c99" | "h" => TargetLang::C,
                    "rust" | "rs" => TargetLang::Rust,
                    "jin" | "lyi" => TargetLang::Jin,
                    "rust-bridge" => TargetLang::RustBridge,
                    "jin-bridge" => TargetLang::JinBridge,
                    "all" => TargetLang::All,
                    other => {
                        return Err(CliError::Usage(format!(
                            "unknown `--lang` value `{other}`; expected c, rust, jin, rust-bridge, jin-bridge, or all"
                        )))
                    }
                };
                i += 2;
            }
            "--out-dir" | "-o" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(CliError::Usage("`--out-dir` requires a directory path".into()));
                };
                out_dir = Some(PathBuf::from(val));
                i += 2;
            }
            "--prefix" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(CliError::Usage("`--prefix` requires an identifier".into()));
                };
                prefix = Some(val.clone());
                i += 2;
            }
            "--stdlib-prefix" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(CliError::Usage(
                        "`--stdlib-prefix` requires a prefix string (e.g. `std/` or `\"\"`)".into(),
                    ));
                };
                stdlib_prefix = val.clone();
                i += 2;
            }
            "--json" => {
                json_mode = true;
                i += 1;
            }
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!(
                    "unknown `qi bindgen` option `{flag}`"
                )));
            }
            pos => {
                if file_path.is_some() {
                    return Err(CliError::Usage(format!(
                        "unexpected extra positional argument `{pos}`"
                    )));
                }
                file_path = Some(PathBuf::from(pos));
                i += 1;
            }
        }
    }

    let Some(file_path) = file_path else {
        return Err(CliError::Usage("`qi bindgen` requires a `.qi` source file".into()));
    };

    let source_text = fs::read_to_string(&file_path).map_err(|err| {
        CliError::InvalidProject(format!(
            "cannot read `{}`: {err}",
            file_path.display()
        ))
    })?;
    let source_name = file_path.to_string_lossy().into_owned();

    let raw_prefix = prefix.unwrap_or_else(|| {
        file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("qi_pod")
            .to_owned()
    });
    let safe_prefix = sanitize_ident(&raw_prefix);
    if safe_prefix.is_empty() {
        return Err(CliError::Usage(
            "`--prefix` must contain at least one ASCII letter or digit".into(),
        ));
    }

    // 1. Compile through qi_host_sdk so @repr(c, size = N), POD validation, and
    //    type checking are 100% compiler-verified before emitting any bindings.
    let program = Program::compile_with_std(
        &[QiSourceFile {
            name: source_name.clone(),
            text: source_text.clone(),
        }],
        StdAttachmentMode::Auto,
    )
    .map_err(|err| CliError::Diagnostics {
        rendered: err.describe(None),
    })?;

    // 2. Parse AST to preserve source order, @repr(c) annotations, and parameter names.
    let tokens = lexer::lex(SourceId::new(0), &source_text).map_err(|err| {
        CliError::Diagnostics {
            rendered: format!("lex error: {err:?}"),
        }
    })?;
    let unit = parser::parse(SourceId::new(0), &source_name, &tokens).map_err(|err| {
        CliError::Diagnostics {
            rendered: format!("parse error: {err:?}"),
        }
    })?;

    let module_name = unit.module.as_ref().map(|m| m.name.as_str());
    let schema = program.schema();

    // 3. Collect all @repr(c) structs and any POD structs referenced by POD functions,
    //    ordered topologically (dependencies before dependents).
    let mut structs: Vec<BindgenStruct> = Vec::new();
    let mut emitted_structs: BTreeSet<String> = BTreeSet::new();

    for ty_decl in &unit.types {
        if ty_decl.repr.is_none() {
            continue;
        }
        if !matches!(ty_decl.kind, TypeDeclKind::Struct(_)) {
            continue;
        }
        let canonical = schema_type_name(module_name, &ty_decl.name);
        if let Some(schema) = schema {
            if let Some(type_id) = find_schema_type_id(schema, &canonical, &ty_decl.name) {
                if let Ok(layout) = layout_for_type(Some(schema), &Type::Named(type_id), 0) {
                    collect_structs_topo(&layout, &mut emitted_structs, &mut structs);
                }
            }
        }
    }

    let mut functions: Vec<BindgenFunction> = Vec::new();
    let mut bridge_functions: Vec<BridgeFunction> = Vec::new();
    let mut skipped_functions: Vec<Value> = Vec::new();

    for fn_decl in &unit.functions {
        if fn_decl.is_private || fn_decl.name == "main" || !fn_decl.type_params.is_empty() {
            continue;
        }
        let qualified = match module_name {
            Some(m) => format!("{m}.{}", fn_decl.name),
            None => fn_decl.name.clone(),
        };
        let bound = match program.bind_any(&qualified).or_else(|_| program.bind_any(&fn_decl.name)) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let param_names: Vec<String> = fn_decl
            .params
            .iter()
            .enumerate()
            .map(|(idx, p)| {
                let s = sanitize_ident(&p.name);
                if s.is_empty() {
                    format!("arg{idx}")
                } else {
                    s
                }
            })
            .collect();
        let pod_opt = match program.function_pod_layout(&bound) {
            Ok(fn_layout) => {
                for (_, param_layout) in &fn_layout.params {
                    collect_structs_topo(param_layout, &mut emitted_structs, &mut structs);
                }
                collect_structs_topo(&fn_layout.ret, &mut emitted_structs, &mut structs);
                functions.push(BindgenFunction {
                    qi_name: qualified.clone(),
                    ident: sanitize_ident(&fn_decl.name),
                    param_names: param_names.clone(),
                    layout: fn_layout.clone(),
                });
                Some(fn_layout)
            }
            Err(err) => {
                skipped_functions.push(json!({
                    "name": qualified,
                    "reason": err.describe(None),
                }));
                None
            }
        };
        if let Ok((param_types, return_type)) = program.function_signature(&bound) {
            bridge_functions.push(BridgeFunction {
                qi_name: qualified,
                ident: sanitize_ident(&fn_decl.name),
                param_names,
                param_types,
                return_type,
                pod_layout: pod_opt,
            });
        }
    }

    let is_bridge_mode = matches!(lang, TargetLang::RustBridge | TargetLang::JinBridge);
    if !is_bridge_mode && structs.is_empty() && functions.is_empty() {
        return Err(CliError::InvalidProject(format!(
            "no `@layout(c)` / `@repr(c)` structs or Frame/POD-compatible functions found in `{}` (hint: pass `--lang rust-bridge` for full QI_BIN_ABI_V1 String/List/Struct/Enum bridges)",
            file_path.display()
        )));
    }
    if is_bridge_mode && structs.is_empty() && bridge_functions.is_empty() {
        return Err(CliError::InvalidProject(format!(
            "no exported structs or functions found in `{}`",
            file_path.display()
        )));
    }

    let c_code = matches!(lang, TargetLang::C | TargetLang::All)
        .then(|| generate_c99_header(&source_name, &safe_prefix, &structs, &functions));
    let rust_code = matches!(lang, TargetLang::Rust | TargetLang::All)
        .then(|| generate_rust_module(&source_name, &safe_prefix, &structs, &functions));
    let jin_code = matches!(lang, TargetLang::Jin | TargetLang::All)
        .then(|| generate_jin_bridge(&source_name, &safe_prefix, &structs, &functions));
    let rust_bridge_code = matches!(lang, TargetLang::RustBridge).then(|| {
        generate_rust_host_bridge(
            &source_name,
            &safe_prefix,
            schema,
            &structs,
            &bridge_functions,
        )
    });
    let jin_bridge_code = matches!(lang, TargetLang::JinBridge).then(|| {
        generate_jin_inproc_bridge(
            &source_name,
            &safe_prefix,
            &stdlib_prefix,
            &structs,
            &functions,
            &bridge_functions,
        )
    });

    let mut written_files: Vec<Value> = Vec::new();
    if let Some(dir) = &out_dir {
        fs::create_dir_all(dir).map_err(|err| {
            CliError::InvalidProject(format!("cannot create `{}`: {err}", dir.display()))
        })?;
        if let Some(code) = &c_code {
            let p = dir.join(format!("{safe_prefix}_qi_pod.h"));
            write_output_file(&p, code)?;
            written_files.push(json!({"lang": "c", "path": p.to_string_lossy()}));
        }
        if let Some(code) = &rust_code {
            let p = dir.join(format!("{safe_prefix}_qi_pod.rs"));
            write_output_file(&p, code)?;
            written_files.push(json!({"lang": "rust", "path": p.to_string_lossy()}));
        }
        if let Some(code) = &jin_code {
            let p = dir.join(format!("{safe_prefix}_qi_bridge.lyi"));
            write_output_file(&p, code)?;
            written_files.push(json!({"lang": "jin", "path": p.to_string_lossy()}));
        }
        if let Some(code) = &rust_bridge_code {
            let p = dir.join(format!("{safe_prefix}_qi_host_bridge.rs"));
            write_output_file(&p, code)?;
            written_files.push(json!({"lang": "rust-bridge", "path": p.to_string_lossy()}));
        }
        if let Some(code) = &jin_bridge_code {
            let p = dir.join(format!("{safe_prefix}_jin_inproc_bridge.lyi"));
            write_output_file(&p, code)?;
            written_files.push(json!({"lang": "jin-bridge", "path": p.to_string_lossy()}));
        }
    }

    if json_mode {
        let structs_json: Vec<Value> = structs
            .iter()
            .map(|s| {
                let fields: Vec<Value> = s
                    .fields
                    .iter()
                    .map(|f| {
                        json!({
                            "name": f.name,
                            "offset": f.offset,
                            "size": f.layout.size(),
                            "align": f.layout.align(),
                            "type": layout_qi_name(&f.layout),
                        })
                    })
                    .collect();
                json!({
                    "name": s.name,
                    "size": s.size,
                    "align": s.align,
                    "fields": fields,
                })
            })
            .collect();
        let funcs_json: Vec<Value> = functions
            .iter()
            .map(|f| {
                json!({
                    "name": f.qi_name,
                    "in_bytes": f.layout.in_bytes,
                    "out_bytes": f.layout.out_bytes,
                })
            })
            .collect();
        let bridge_funcs_json: Vec<Value> = bridge_functions
            .iter()
            .map(|f| {
                json!({
                    "name": f.qi_name,
                    "abi": if f.pod_layout.is_some() { "QI_JIN_POD_ABI_V1" } else { "QI_BIN_ABI_V1" },
                    "arity": f.param_names.len(),
                })
            })
            .collect();
        let mut payload = json!({
            "ok": true,
            "abi": if is_bridge_mode { "dual(QI_JIN_POD_ABI_V1+QI_BIN_ABI_V1)" } else { "QI_JIN_POD_ABI_V1" },
            "source": source_name,
            "prefix": safe_prefix,
            "structs": structs_json,
            "functions": funcs_json,
            "bridge_functions": bridge_funcs_json,
            "skipped_functions": skipped_functions,
            "files": written_files,
        });
        if out_dir.is_none() {
            payload["generated"] = json!({
                "c": c_code,
                "rust": rust_code,
                "jin": jin_code,
                "rust_bridge": rust_bridge_code,
                "jin_bridge": jin_bridge_code,
            });
        }
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into()));
    }

    if out_dir.is_some() {
        let mut summary = format!(
            "qi bindgen ok ({} POD struct(s), {} POD function(s), {} bridge function(s)):",
            structs.len(),
            functions.len(),
            bridge_functions.len()
        );
        for item in &written_files {
            if let Some(p) = item["path"].as_str() {
                let _ = write!(summary, "\n  wrote {p}");
            }
        }
        return Ok(summary);
    }

    // Stdout mode (no --out-dir): single target prints clean code directly; `all` prints delimited sections.
    match lang {
        TargetLang::C => Ok(c_code.unwrap_or_default()),
        TargetLang::Rust => Ok(rust_code.unwrap_or_default()),
        TargetLang::Jin => Ok(jin_code.unwrap_or_default()),
        TargetLang::RustBridge => Ok(rust_bridge_code.unwrap_or_default()),
        TargetLang::JinBridge => Ok(jin_bridge_code.unwrap_or_default()),
        TargetLang::All => {
            let mut out = String::new();
            if let Some(code) = c_code {
                let _ = writeln!(out, "// === {safe_prefix}_qi_pod.h ===");
                out.push_str(&code);
            }
            if let Some(code) = rust_code {
                let _ = writeln!(out, "\n// === {safe_prefix}_qi_pod.rs ===");
                out.push_str(&code);
            }
            if let Some(code) = jin_code {
                let _ = writeln!(out, "\n// === {safe_prefix}_qi_bridge.lyi ===");
                out.push_str(&code);
            }
            Ok(out)
        }
    }
}

fn write_output_file(path: &Path, content: &str) -> Result<(), CliError> {
    fs::write(path, content).map_err(|err| {
        CliError::InvalidProject(format!("cannot write `{}`: {err}", path.display()))
    })
}

fn find_schema_type_id(
    schema: &lyi_hir::schema::Schema,
    canonical: &str,
    short_name: &str,
) -> Option<lyi_hir::schema::SchemaTypeId> {
    for idx in 0..schema.declaration_count() {
        if let Some((id, decl)) = schema.declaration_at(idx) {
            if decl.name == canonical || decl.name == short_name {
                return Some(id);
            }
        }
    }
    None
}

fn clean_struct_name(raw: &str) -> String {
    let (_, short) = decode_schema_type_name(raw);
    sanitize_ident(&short)
}

fn fixed_array_info(layout: &PodLayout) -> Option<(&'static str, usize)> {
    match layout {
        PodLayout::Struct { name, .. } => qi_frontend::decode_fixed_array_struct_name(name),
        _ => None,
    }
}

fn collect_structs_topo(
    layout: &PodLayout,
    emitted: &mut BTreeSet<String>,
    out: &mut Vec<BindgenStruct>,
) {
    if fixed_array_info(layout).is_some() {
        return;
    }
    if let PodLayout::Struct {
        name,
        size,
        align,
        fields,
        ..
    } = layout
    {
        let clean = clean_struct_name(name);
        if emitted.contains(&clean) {
            return;
        }
        for field in fields {
            collect_structs_topo(&field.layout, emitted, out);
        }
        if emitted.insert(clean.clone()) {
            out.push(BindgenStruct {
                name: clean,
                size: *size,
                align: *align,
                fields: fields.clone(),
            });
        }
    }
}

fn sanitize_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for (idx, ch) in raw.chars().enumerate() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if idx == 0 && ch.is_ascii_digit() {
                out.push('_');
            }
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

fn layout_qi_name(layout: &PodLayout) -> String {
    if let Some((elem_name, len)) = fixed_array_info(layout) {
        return format!("[{elem_name}; {len}]");
    }
    match layout {
        PodLayout::Unit => "Unit".to_owned(),
        PodLayout::Int => "Int".to_owned(),
        PodLayout::Float => "Float".to_owned(),
        PodLayout::Bool => "Bool".to_owned(),
        PodLayout::Struct { name, .. } => clean_struct_name(name),
    }
}

fn c_scalar_name(elem_name: &str) -> &'static str {
    match elem_name {
        "Int" => "int64_t",
        "Float" => "double",
        "Bool" => "uint8_t",
        _ => "uint8_t",
    }
}

fn c_field_decl(layout: &PodLayout, ident: &str) -> String {
    if let Some((elem_name, len)) = fixed_array_info(layout) {
        return format!("{} {ident}[{len}]", c_scalar_name(elem_name));
    }
    format!("{} {ident}", c_type_name(layout))
}

fn c_type_name(layout: &PodLayout) -> String {
    if let Some((elem_name, _)) = fixed_array_info(layout) {
        return c_scalar_name(elem_name).to_owned();
    }
    match layout {
        PodLayout::Unit => "void".to_owned(),
        PodLayout::Int => "int64_t".to_owned(),
        PodLayout::Float => "double".to_owned(),
        PodLayout::Bool => "uint8_t".to_owned(),
        PodLayout::Struct { name, .. } => clean_struct_name(name),
    }
}

fn rust_type_name(layout: &PodLayout) -> String {
    if let Some((elem_name, len)) = fixed_array_info(layout) {
        let rt = match elem_name {
            "Int" => "i64",
            "Float" => "f64",
            "Bool" => "bool",
            _ => "u8",
        };
        return format!("[{rt}; {len}]");
    }
    match layout {
        PodLayout::Unit => "()".to_owned(),
        PodLayout::Int => "i64".to_owned(),
        PodLayout::Float => "f64".to_owned(),
        PodLayout::Bool => "bool".to_owned(),
        PodLayout::Struct { name, .. } => clean_struct_name(name),
    }
}

fn generate_c99_header(
    source_name: &str,
    prefix: &str,
    structs: &[BindgenStruct],
    functions: &[BindgenFunction],
) -> String {
    let guard = format!("{}_QI_POD_H", prefix.to_ascii_uppercase());
    let mut out = String::new();
    let _ = writeln!(out, "/* Auto-generated by `qi bindgen` (v{}) — DO NOT EDIT.", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, " * Source: {source_name}");
    let _ = writeln!(out, " * ABI: QI_JIN_POD_ABI_V1 (little-endian C99 #[repr(C)], zero-JSON)");
    let _ = writeln!(out, " */");
    let _ = writeln!(out, "#ifndef {guard}");
    let _ = writeln!(out, "#define {guard}\n");
    let _ = writeln!(out, "#include <stddef.h>");
    let _ = writeln!(out, "#include <stdint.h>");
    let _ = writeln!(out, "#include <string.h>");
    let _ = writeln!(out, "#include \"qi_runtime_capi.h\"\n");
    let _ = writeln!(out, "#ifdef __cplusplus");
    let _ = writeln!(out, "extern \"C\" {{");
    let _ = writeln!(out, "#endif\n");
    let _ = writeln!(out, "#if defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L");
    let _ = writeln!(out, "#define QI_POD_STATIC_ASSERT(cond, msg) _Static_assert((cond), msg)");
    let _ = writeln!(out, "#elif defined(__cplusplus) && __cplusplus >= 201103L");
    let _ = writeln!(out, "#define QI_POD_STATIC_ASSERT(cond, msg) static_assert((cond), msg)");
    let _ = writeln!(out, "#else");
    let _ = writeln!(out, "#define QI_POD_STATIC_ASSERT(cond, msg)");
    let _ = writeln!(out, "#endif\n");

    for st in structs {
        let _ = writeln!(
            out,
            "/* @repr(c, size = {}), align = {} */",
            st.size, st.align
        );
        let _ = writeln!(out, "typedef struct {} {{", st.name);
        if st.fields.is_empty() {
            let _ = writeln!(out, "    uint8_t _empty;");
        } else {
            for f in &st.fields {
                let _ = writeln!(
                    out,
                    "    {}; /* offset {} ({}B) */",
                    c_field_decl(&f.layout, &sanitize_ident(&f.name)),
                    f.offset,
                    f.layout.size()
                );
            }
        }
        let _ = writeln!(out, "}} {};", st.name);
        if !st.fields.is_empty() {
            let _ = writeln!(
                out,
                "QI_POD_STATIC_ASSERT(sizeof({}) == {}, \"Qi POD size mismatch for {}\");",
                st.name, st.size, st.name
            );
            for f in &st.fields {
                let fname = sanitize_ident(&f.name);
                let _ = writeln!(
                    out,
                    "QI_POD_STATIC_ASSERT(offsetof({}, {}) == {}, \"Qi POD offset mismatch for {}.{}\");",
                    st.name, fname, f.offset, st.name, fname
                );
            }
        }
        out.push('\n');
    }

    for func in functions {
        let upper = format!(
            "{}_{}",
            prefix.to_ascii_uppercase(),
            func.ident.to_ascii_uppercase()
        );
        let _ = writeln!(
            out,
            "enum {{ {upper}_IN_BYTES = {}, {upper}_OUT_BYTES = {} }};",
            func.layout.in_bytes, func.layout.out_bytes
        );

        let args_struct = format!("{}_{}_Args", prefix, func.ident);
        let non_unit_params: Vec<(usize, &str, &PodLayout)> = func
            .layout
            .params
            .iter()
            .enumerate()
            .filter(|(_, (_, l))| !matches!(l, PodLayout::Unit))
            .map(|(idx, (_, l))| (idx, func.param_names[idx].as_str(), l))
            .collect();

        if !non_unit_params.is_empty() {
            let _ = writeln!(out, "typedef struct {args_struct} {{");
            for (idx, pname, playout) in &non_unit_params {
                let off = func.layout.params[*idx].0;
                let _ = writeln!(
                    out,
                    "    {}; /* offset {} */",
                    c_field_decl(playout, pname),
                    off
                );
            }
            let _ = writeln!(out, "}} {args_struct};");
            let _ = writeln!(
                out,
                "QI_POD_STATIC_ASSERT(sizeof({args_struct}) == {}, \"Qi POD args size mismatch for {}\");\n",
                func.layout.in_bytes, func.qi_name
            );
        }

        // Typed direct function wrapper
        let _ = write!(out, "static inline int32_t {}_{}(int64_t fn_handle", prefix, func.ident);
        for (_, pname, playout) in &non_unit_params {
            match playout {
                PodLayout::Struct { .. } => {
                    let _ = write!(out, ", const {}* {}", c_type_name(playout), pname);
                }
                _ => {
                    let _ = write!(out, ", {} {}", c_type_name(playout), pname);
                }
            }
        }
        if !matches!(func.layout.ret, PodLayout::Unit) {
            let _ = write!(out, ", {}* out_result", c_type_name(&func.layout.ret));
        }
        let _ = writeln!(
            out,
            ", uint64_t max_instructions, uint64_t timeout_ms, int64_t cancel_handle) {{"
        );
        let _ = writeln!(out, "    size_t written = 0;");
        if !non_unit_params.is_empty() {
            let _ = writeln!(out, "    {args_struct} args;");
            let _ = writeln!(out, "    memset(&args, 0, sizeof(args));");
            for (_, pname, playout) in &non_unit_params {
                if fixed_array_info(playout).is_some() {
                    let _ = writeln!(out, "    if ({pname} == NULL) return QI_POD_ERR_LAYOUT_MISMATCH;");
                    let _ = writeln!(out, "    memcpy(args.{pname}, {pname}, sizeof(args.{pname}));");
                } else {
                    match playout {
                        PodLayout::Struct { .. } => {
                            let _ = writeln!(out, "    if ({pname} == NULL) return QI_POD_ERR_LAYOUT_MISMATCH;");
                            let _ = writeln!(out, "    args.{pname} = *{pname};");
                        }
                        _ => {
                            let _ = writeln!(out, "    args.{pname} = {pname};");
                        }
                    }
                }
            }
        }
        let in_expr = if non_unit_params.is_empty() {
            "NULL, 0"
        } else {
            "(const uint8_t*)&args, sizeof(args)"
        };
        let out_expr = if matches!(func.layout.ret, PodLayout::Unit) {
            "NULL, 0".to_owned()
        } else if fixed_array_info(&func.layout.ret).is_some() {
            format!("(uint8_t*)out_result, {}", func.layout.out_bytes)
        } else {
            "(uint8_t*)out_result, sizeof(*out_result)".to_owned()
        };
        if !matches!(func.layout.ret, PodLayout::Unit) {
            let _ = writeln!(out, "    if (out_result == NULL) return QI_POD_ERR_LAYOUT_MISMATCH;");
        }
        let _ = writeln!(
            out,
            "    return qi_runtime_invoke_pod(fn_handle, {in_expr}, {out_expr}, &written, max_instructions, timeout_ms, cancel_handle);"
        );
        let _ = writeln!(out, "}}\n");

        // Typed multi-tenant registry wrapper
        let _ = write!(
            out,
            "static inline int32_t {}_registry_{}(int64_t registry_handle, const char* tenant_id, size_t tenant_len",
            prefix, func.ident
        );
        for (_, pname, playout) in &non_unit_params {
            match playout {
                PodLayout::Struct { .. } => {
                    let _ = write!(out, ", const {}* {}", c_type_name(playout), pname);
                }
                _ => {
                    let _ = write!(out, ", {} {}", c_type_name(playout), pname);
                }
            }
        }
        if !matches!(func.layout.ret, PodLayout::Unit) {
            let _ = write!(out, ", {}* out_result", c_type_name(&func.layout.ret));
        }
        let _ = writeln!(
            out,
            ", uint64_t max_instructions, uint64_t timeout_ms, int64_t cancel_handle) {{"
        );
        let _ = writeln!(out, "    size_t written = 0;");
        let _ = writeln!(
            out,
            "    static const char kFnName[] = \"{}\";",
            func.qi_name
        );
        if !non_unit_params.is_empty() {
            let _ = writeln!(out, "    {args_struct} args;");
            let _ = writeln!(out, "    memset(&args, 0, sizeof(args));");
            for (_, pname, playout) in &non_unit_params {
                if fixed_array_info(playout).is_some() {
                    let _ = writeln!(out, "    if ({pname} == NULL) return QI_POD_ERR_LAYOUT_MISMATCH;");
                    let _ = writeln!(out, "    memcpy(args.{pname}, {pname}, sizeof(args.{pname}));");
                } else {
                    match playout {
                        PodLayout::Struct { .. } => {
                            let _ = writeln!(out, "    if ({pname} == NULL) return QI_POD_ERR_LAYOUT_MISMATCH;");
                            let _ = writeln!(out, "    args.{pname} = *{pname};");
                        }
                        _ => {
                            let _ = writeln!(out, "    args.{pname} = {pname};");
                        }
                    }
                }
            }
        }
        if !matches!(func.layout.ret, PodLayout::Unit) {
            let _ = writeln!(out, "    if (out_result == NULL) return QI_POD_ERR_LAYOUT_MISMATCH;");
        }
        let _ = writeln!(
            out,
            "    return qi_runtime_registry_invoke_pod(registry_handle, (const uint8_t*)tenant_id, tenant_len, (const uint8_t*)kFnName, sizeof(kFnName) - 1, {in_expr}, {out_expr}, &written, max_instructions, timeout_ms, cancel_handle);"
        );
        let _ = writeln!(out, "}}\n");
    }

    let _ = writeln!(out, "#ifdef __cplusplus");
    let _ = writeln!(out, "}}");
    let _ = writeln!(out, "#endif");
    let _ = writeln!(out, "#endif /* {guard} */");
    out
}

fn generate_rust_module(
    source_name: &str,
    prefix: &str,
    structs: &[BindgenStruct],
    functions: &[BindgenFunction],
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "//! Auto-generated by `qi bindgen` (v{}) — DO NOT EDIT.",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "//! Source: {source_name}");
    let _ = writeln!(out, "//! ABI: QI_JIN_POD_ABI_V1 (little-endian #[repr(C)], #![forbid(unsafe_code)] safe)\n");
    let _ = writeln!(out, "#![forbid(unsafe_code)]");
    let _ = writeln!(out, "#![allow(dead_code, non_camel_case_types, non_snake_case, unused_variables)]\n");
    let _ = writeln!(out, "pub const QI_POD_PREFIX: &str = \"{prefix}\";\n");

    for st in structs {
        let _ = writeln!(out, "#[repr(C)]");
        let _ = writeln!(out, "#[derive(Debug, Clone, Copy, PartialEq)]");
        let _ = writeln!(out, "pub struct {} {{", st.name);
        for f in &st.fields {
            let _ = writeln!(
                out,
                "    pub {}: {}, // offset {} ({}B)",
                sanitize_ident(&f.name),
                rust_type_name(&f.layout),
                f.offset,
                f.layout.size()
            );
        }
        let _ = writeln!(out, "}}");
        let _ = writeln!(
            out,
            "const _: () = assert!(core::mem::size_of::<{}>() == {});",
            st.name, st.size
        );
        let _ = writeln!(
            out,
            "const _: () = assert!(core::mem::align_of::<{}>() == {});",
            st.name, st.align
        );
        for f in &st.fields {
            let fname = sanitize_ident(&f.name);
            let _ = writeln!(
                out,
                "const _: () = assert!(core::mem::offset_of!({}, {}) == {});",
                st.name, fname, f.offset
            );
        }
        let _ = writeln!(out, "\nimpl {} {{", st.name);
        let _ = writeln!(out, "    pub const BYTE_SIZE: usize = {};", st.size);
        let _ = writeln!(out, "    pub const BYTE_ALIGN: usize = {};", st.align);
        let _ = writeln!(out, "    pub fn to_le_bytes(&self) -> [u8; {}] {{", st.size);
        let _ = writeln!(out, "        let mut buf = [0u8; {}];", st.size);
        for f in &st.fields {
            let fname = sanitize_ident(&f.name);
            emit_rust_encode_into(&mut out, &format!("self.{fname}"), &f.layout, f.offset, "        ");
        }
        let _ = writeln!(out, "        buf");
        let _ = writeln!(out, "    }}");
        let _ = writeln!(
            out,
            "    pub fn from_le_bytes(bytes: &[u8]) -> Result<Self, &'static str> {{"
        );
        let _ = writeln!(out, "        if bytes.len() != {} {{", st.size);
        let _ = writeln!(out, "            return Err(\"POD byte length mismatch\");");
        let _ = writeln!(out, "        }}");
        let _ = writeln!(out, "        Ok(Self {{");
        for f in &st.fields {
            let fname = sanitize_ident(&f.name);
            let expr = rust_decode_expr(&f.layout, "bytes", f.offset);
            let _ = writeln!(out, "            {fname}: {expr},");
        }
        let _ = writeln!(out, "        }})");
        let _ = writeln!(out, "    }}");
        let _ = writeln!(out, "}}\n");
    }

    for func in functions {
        let upper = func.ident.to_ascii_uppercase();
        let _ = writeln!(out, "pub const {upper}_FN_NAME: &str = \"{}\";", func.qi_name);
        let _ = writeln!(out, "pub const {upper}_IN_BYTES: usize = {};", func.layout.in_bytes);
        let _ = writeln!(out, "pub const {upper}_OUT_BYTES: usize = {};", func.layout.out_bytes);

        let _ = write!(out, "pub fn encode_{}_args(", func.ident);
        for (idx, (_, playout)) in func.layout.params.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            let pname = &func.param_names[idx];
            match playout {
                PodLayout::Struct { .. } => {
                    let _ = write!(out, "{pname}: &{}", rust_type_name(playout));
                }
                _ => {
                    let _ = write!(out, "{pname}: {}", rust_type_name(playout));
                }
            }
        }
        let _ = writeln!(out, ") -> [u8; {}] {{", func.layout.in_bytes);
        let _ = writeln!(out, "    let mut buf = [0u8; {}];", func.layout.in_bytes);
        for (idx, (off, playout)) in func.layout.params.iter().enumerate() {
            let pname = &func.param_names[idx];
            emit_rust_encode_into(&mut out, pname, playout, *off, "    ");
        }
        let _ = writeln!(out, "    buf");
        let _ = writeln!(out, "}}");

        let ret_ty = rust_type_name(&func.layout.ret);
        let _ = writeln!(
            out,
            "pub fn decode_{}_return(bytes: &[u8]) -> Result<{ret_ty}, &'static str> {{",
            func.ident
        );
        let _ = writeln!(out, "    if bytes.len() != {} {{", func.layout.out_bytes);
        let _ = writeln!(out, "        return Err(\"POD output byte length mismatch\");");
        let _ = writeln!(out, "    }}");
        let ret_expr = rust_decode_expr(&func.layout.ret, "bytes", 0);
        let _ = writeln!(out, "    Ok({ret_expr})");
        let _ = writeln!(out, "}}\n");
    }

    out
}

fn emit_rust_encode_into(
    out: &mut String,
    expr: &str,
    layout: &PodLayout,
    offset: usize,
    indent: &str,
) {
    if let Some((elem_name, len)) = fixed_array_info(layout) {
        let _ = writeln!(out, "{indent}for _i in 0..{len} {{");
        match elem_name {
            "Int" | "Float" => {
                let _ = writeln!(
                    out,
                    "{indent}    let _off = {offset} + _i * 8;\n{indent}    buf[_off.._off + 8].copy_from_slice(&({expr})[_i].to_le_bytes());"
                );
            }
            "Bool" => {
                let _ = writeln!(
                    out,
                    "{indent}    buf[{offset} + _i] = if ({expr})[_i] {{ 1 }} else {{ 0 }};"
                );
            }
            _ => {}
        }
        let _ = writeln!(out, "{indent}}}");
        return;
    }
    match layout {
        PodLayout::Unit => {}
        PodLayout::Int => {
            let _ = writeln!(
                out,
                "{indent}buf[{offset}..{}].copy_from_slice(&({expr}).to_le_bytes());",
                offset + 8
            );
        }
        PodLayout::Float => {
            let _ = writeln!(
                out,
                "{indent}buf[{offset}..{}].copy_from_slice(&({expr}).to_le_bytes());",
                offset + 8
            );
        }
        PodLayout::Bool => {
            let _ = writeln!(out, "{indent}buf[{offset}] = if {expr} {{ 1 }} else {{ 0 }};");
        }
        PodLayout::Struct { size, .. } => {
            let _ = writeln!(
                out,
                "{indent}buf[{offset}..{}].copy_from_slice(&({expr}).to_le_bytes());",
                offset + size
            );
        }
    }
}

fn rust_decode_expr(layout: &PodLayout, slice: &str, offset: usize) -> String {
    if let Some((elem_name, len)) = fixed_array_info(layout) {
        return match elem_name {
            "Int" => format!(
                "{{ let mut _a = [0i64; {len}]; for _i in 0..{len} {{ let _o = {offset} + _i * 8; _a[_i] = i64::from_le_bytes({slice}[_o.._o + 8].try_into().map_err(|_| \"short Int array\")?); }} _a }}"
            ),
            "Float" => format!(
                "{{ let mut _a = [0.0f64; {len}]; for _i in 0..{len} {{ let _o = {offset} + _i * 8; let _v = f64::from_le_bytes({slice}[_o.._o + 8].try_into().map_err(|_| \"short Float array\")?); if !_v.is_finite() {{ return Err(\"non-finite Float in array\"); }} _a[_i] = _v; }} _a }}"
            ),
            "Bool" => format!(
                "{{ let mut _a = [false; {len}]; for _i in 0..{len} {{ _a[_i] = match {slice}[{offset} + _i] {{ 0 => false, 1 => true, _ => return Err(\"invalid Bool byte in array\") }}; }} _a }}"
            ),
            _ => unreachable!(),
        };
    }
    match layout {
        PodLayout::Unit => "()".to_owned(),
        PodLayout::Int => format!(
            "i64::from_le_bytes({slice}[{offset}..{}].try_into().map_err(|_| \"short Int\")?)",
            offset + 8
        ),
        PodLayout::Float => format!(
            "{{ let v = f64::from_le_bytes({slice}[{offset}..{}].try_into().map_err(|_| \"short Float\")?); if !v.is_finite() {{ return Err(\"non-finite Float\"); }} v }}",
            offset + 8
        ),
        PodLayout::Bool => format!(
            "match {slice}[{offset}] {{ 0 => false, 1 => true, _ => return Err(\"invalid Bool byte\") }}"
        ),
        PodLayout::Struct { name, size, .. } => format!(
            "{}::from_le_bytes(&{slice}[{offset}..{}])?",
            clean_struct_name(name),
            offset + size
        ),
    }
}

fn generate_jin_bridge(
    source_name: &str,
    prefix: &str,
    structs: &[BindgenStruct],
    functions: &[BindgenFunction],
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Auto-generated by `qi bindgen` (v{}) — DO NOT EDIT.",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "// Source: {source_name}");
    let _ = writeln!(out, "// ABI: QI_JIN_POD_ABI_V1 (little-endian C99 #[repr(C)], zero-JSON)");
    let _ = writeln!(out, "// Prefix: {prefix}\n");
    let _ = writeln!(out, "// Shared QI_JIN_POD_ABI_V1 return status codes:");
    let _ = writeln!(out, "//   QI_POD_OK                  = 0");
    let _ = writeln!(out, "//   QI_POD_ERR_INVALID_HANDLE  = 1");
    let _ = writeln!(out, "//   QI_POD_ERR_LAYOUT_MISMATCH = 2");
    let _ = writeln!(out, "//   QI_POD_ERR_INVALID_VALUE   = 3");
    let _ = writeln!(out, "//   QI_POD_ERR_LIMIT_EXCEEDED  = 4");
    let _ = writeln!(out, "//   QI_POD_ERR_CANCELLED       = 5");
    let _ = writeln!(out, "//   QI_POD_ERR_RUNTIME         = 6\n");

    for st in structs {
        let upper = st.name.to_ascii_uppercase();
        let _ = writeln!(
            out,
            "// POD layout `{}`: size = {} bytes, align = {} bytes",
            st.name, st.size, st.align
        );
        let _ = writeln!(out, "pub const {upper}_BYTES: Int = {}", st.size);
        let _ = writeln!(out, "pub const {upper}_ALIGN: Int = {}", st.align);
        for f in &st.fields {
            let fupper = sanitize_ident(&f.name).to_ascii_uppercase();
            let _ = writeln!(
                out,
                "pub const {upper}_{fupper}_OFFSET: Int = {}",
                f.offset
            );
            if let Some((elem_name, len)) = fixed_array_info(&f.layout) {
                let stride = if elem_name == "Bool" { 1 } else { 8 };
                let _ = writeln!(out, "pub const {upper}_{fupper}_LEN: Int = {len}");
                let _ = writeln!(out, "pub const {upper}_{fupper}_STRIDE: Int = {stride}");
            }
        }
        let _ = writeln!(out, "struct {} {{", st.name);
        for f in &st.fields {
            let _ = writeln!(
                out,
                "    {}: {} // offset {} ({}B)",
                sanitize_ident(&f.name),
                layout_qi_name(&f.layout),
                f.offset,
                f.layout.size()
            );
        }
        let _ = writeln!(out, "}}\n");
    }

    for func in functions {
        let upper = func.ident.to_ascii_uppercase();
        let _ = writeln!(
            out,
            "// Qi POD entry `{}` -> C ABI qi_runtime_invoke_pod / qi_runtime_registry_invoke_pod",
            func.qi_name
        );
        let _ = writeln!(
            out,
            "pub const {upper}_IN_BYTES: Int = {}",
            func.layout.in_bytes
        );
        let _ = writeln!(
            out,
            "pub const {upper}_OUT_BYTES: Int = {}",
            func.layout.out_bytes
        );
        let params_sig: Vec<String> = func
            .layout
            .params
            .iter()
            .enumerate()
            .map(|(idx, (off, l))| {
                format!("{}: {} /* @{}B */", func.param_names[idx], layout_qi_name(l), off)
            })
            .collect();
        let _ = writeln!(
            out,
            "// Signature: {}({}) -> {} ({}B in -> {}B out)\n",
            func.qi_name,
            params_sig.join(", "),
            layout_qi_name(&func.layout.ret),
            func.layout.in_bytes,
            func.layout.out_bytes
        );
    }

    let _ = writeln!(out, "// C ABI symbols exported by `qi_runtime_capi` (libqi_runtime_capi / qi_runtime_capi.dll):");
    let _ = writeln!(out, "//   int32_t qi_runtime_function_pod_layout(int64_t fn_handle, size_t* out_in_bytes, size_t* out_out_bytes);");
    let _ = writeln!(out, "//   int32_t qi_runtime_invoke_pod(int64_t fn_handle, const uint8_t* in_ptr, size_t in_len, uint8_t* out_ptr, size_t out_cap, size_t* out_len_written, uint64_t max_instructions, uint64_t timeout_ms, int64_t cancel_handle);");
    let _ = writeln!(out, "//   int32_t qi_runtime_registry_invoke_pod(int64_t registry_handle, const uint8_t* tenant_ptr, size_t tenant_len, const uint8_t* fn_name_ptr, size_t fn_name_len, const uint8_t* in_ptr, size_t in_len, uint8_t* out_ptr, size_t out_cap, size_t* out_len_written, uint64_t max_instructions, uint64_t timeout_ms, int64_t cancel_handle);");
    let _ = writeln!(out, "// Reverse Jin Kernel C ABI callback (JinKernelExecV1):");
    let _ = writeln!(out, "//   typedef int32_t (*JinKernelExecV1)(const uint8_t* in_ptr, size_t in_len, uint8_t* out_ptr, size_t out_cap, size_t* out_len_written, const volatile uint8_t* cancel_flag, uint64_t deadline_unix_ms);");
    out
}

// ============================================================================
// v2.0-M1: Zero-Glue Strongly-Typed Rust Host Bridge (`--lang rust-bridge`)
// Covers BOTH QI_BIN_ABI_V1 (String/List/Struct/Enum/Result) AND QI_JIN_POD_ABI_V1,
// plus `.qicart` v2 Ed25519 verified loading with zero `unsafe` and zero manual JSON!
// ============================================================================

fn pascal_case(raw: &str) -> String {
    let mut out = String::new();
    let mut cap_next = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if cap_next {
                out.push(ch.to_ascii_uppercase());
                cap_next = false;
            } else {
                out.push(ch);
            }
        } else {
            cap_next = true;
        }
    }
    if out.is_empty() {
        "QiHost".to_owned()
    } else {
        out
    }
}

enum GenericNamed {
    None,
    Map(RawType, RawType),
    Option(RawType),
    Result(RawType, RawType),
}

fn classify_generic_named(schema: &Schema, decl: &lyi_hir::schema::RawDecl) -> GenericNamed {
    if decl.name.starts_with("_qi_generic_type_map_") {
        if let RawDeclKind::Struct(fields) = &decl.kind {
            if fields.len() == 1 && fields[0].name == "entries" {
                if let RawType::List(RawListElement::Named(entry_raw_id)) = fields[0].ty {
                    if let Some(entry_tid) = schema.type_id(entry_raw_id) {
                        if let Ok(entry_decl) = schema.declaration(&entry_tid) {
                            if let RawDeclKind::Struct(ef) = &entry_decl.kind {
                                if ef.len() == 2 && ef[0].name == "key" && ef[1].name == "value" {
                                    return GenericNamed::Map(ef[0].ty, ef[1].ty);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if decl.name.starts_with("_qi_generic_type_") {
        if let RawDeclKind::Enum(variants) = &decl.kind {
            if variants.len() == 2 {
                let none_v = variants.iter().find(|v| v.name == "None" && v.payloads.is_empty());
                let some_v = variants.iter().find(|v| v.name == "Some" && v.payloads.len() == 1);
                if let (Some(_), Some(sv)) = (none_v, some_v) {
                    return GenericNamed::Option(sv.payloads[0]);
                }
                let ok_v = variants.iter().find(|v| v.name == "Ok" && v.payloads.len() == 1);
                let err_v = variants.iter().find(|v| v.name == "Err" && v.payloads.len() == 1);
                if let (Some(ov), Some(ev)) = (ok_v, err_v) {
                    return GenericNamed::Result(ov.payloads[0], ev.payloads[0]);
                }
            }
        }
    }
    GenericNamed::None
}

fn collect_bridge_named_types(
    schema: &Schema,
    ty: &Type,
    visited: &mut BTreeSet<String>,
    order: &mut Vec<SchemaTypeId>,
) {
    match ty {
        Type::List(list_id) => {
            if let Ok(RawListElement::Named(raw_id)) = schema.list_element(list_id) {
                if let Some(tid) = schema.type_id(raw_id) {
                    collect_bridge_named_types(schema, &Type::Named(tid), visited, order);
                }
            }
        }
        Type::Named(tid) => {
            let Ok(decl) = schema.declaration(tid) else {
                return;
            };
            if qi_frontend::decode_fixed_array_struct_name(&decl.name).is_some() {
                return;
            }
            match classify_generic_named(schema, decl) {
                GenericNamed::Map(k, v) => {
                    if let Some(kt) = bridge_raw_to_type(schema, k) {
                        collect_bridge_named_types(schema, &kt, visited, order);
                    }
                    if let Some(vt) = bridge_raw_to_type(schema, v) {
                        collect_bridge_named_types(schema, &vt, visited, order);
                    }
                    return;
                }
                GenericNamed::Option(inner) => {
                    if let Some(it) = bridge_raw_to_type(schema, inner) {
                        collect_bridge_named_types(schema, &it, visited, order);
                    }
                    return;
                }
                GenericNamed::Result(ok, err) => {
                    if let Some(ot) = bridge_raw_to_type(schema, ok) {
                        collect_bridge_named_types(schema, &ot, visited, order);
                    }
                    if let Some(et) = bridge_raw_to_type(schema, err) {
                        collect_bridge_named_types(schema, &et, visited, order);
                    }
                    return;
                }
                GenericNamed::None => {}
            }
            if !visited.insert(decl.name.clone()) {
                return;
            }
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    for f in fields {
                        if let Some(ft) = bridge_raw_to_type(schema, f.ty) {
                            collect_bridge_named_types(schema, &ft, visited, order);
                        }
                    }
                    order.push(tid.clone());
                }
                RawDeclKind::Enum(variants) => {
                    for v in variants {
                        for &pt in &v.payloads {
                            if let Some(ft) = bridge_raw_to_type(schema, pt) {
                                collect_bridge_named_types(schema, &ft, visited, order);
                            }
                        }
                    }
                    order.push(tid.clone());
                }
                RawDeclKind::Function { .. } => {}
            }
        }
        _ => {}
    }
}

fn bridge_raw_to_type(schema: &Schema, raw: RawType) -> Option<Type> {
    Some(match raw {
        RawType::Bool => Type::Bool,
        RawType::Int => Type::Int,
        RawType::Float => Type::Float,
        RawType::String => Type::String,
        RawType::OptionInt => Type::OptionInt,
        RawType::ResultInt => Type::ResultInt,
        RawType::Named(id) => Type::Named(schema.type_id(id)?),
        RawType::Function(id) => Type::Function(schema.type_id(id)?),
        RawType::List(elem) => Type::List(schema.list_type(elem)?),
    })
}

fn bridge_rust_type(schema: Option<&Schema>, ty: &Type) -> Option<String> {
    Some(match ty {
        Type::Unit => "()".to_owned(),
        Type::Bool => "bool".to_owned(),
        Type::Int => "i64".to_owned(),
        Type::Float => "f64".to_owned(),
        Type::String => "String".to_owned(),
        Type::BytesView => "Vec<u8>".to_owned(),
        Type::OptionInt => "Option<i64>".to_owned(),
        Type::ResultInt => "Result<i64, String>".to_owned(),
        Type::List(list_id) => {
            let s = schema?;
            let elem = s.list_element(list_id).ok()?;
            let elem_ty = match elem {
                RawListElement::Bool => Type::Bool,
                RawListElement::Int => Type::Int,
                RawListElement::Float => Type::Float,
                RawListElement::String => Type::String,
                RawListElement::OptionInt => Type::OptionInt,
                RawListElement::ResultInt => Type::ResultInt,
                RawListElement::Named(id) => Type::Named(s.type_id(id)?),
                RawListElement::Function(_) => return None,
            };
            format!("Vec<{}>", bridge_rust_type(schema, &elem_ty)?)
        }
        Type::Named(tid) => {
            let s = schema?;
            let decl = s.declaration(tid).ok()?;
            if let Some((elem_name, len)) = qi_frontend::decode_fixed_array_struct_name(&decl.name) {
                let rs_elem = match elem_name {
                    "Int" => "i64",
                    "Float" => "f64",
                    "Bool" => "bool",
                    _ => return None,
                };
                return Some(format!("[{rs_elem}; {len}]"));
            }
            match classify_generic_named(s, decl) {
                GenericNamed::Map(k, v) => {
                    let kt = bridge_raw_to_type(s, k)?;
                    let vt = bridge_raw_to_type(s, v)?;
                    return Some(format!(
                        "Vec<({}, {})>",
                        bridge_rust_type(schema, &kt)?,
                        bridge_rust_type(schema, &vt)?
                    ));
                }
                GenericNamed::Option(inner) => {
                    let it = bridge_raw_to_type(s, inner)?;
                    return Some(format!("Option<{}>", bridge_rust_type(schema, &it)?));
                }
                GenericNamed::Result(ok, err) => {
                    let ot = bridge_raw_to_type(s, ok)?;
                    let et = bridge_raw_to_type(s, err)?;
                    return Some(format!(
                        "Result<{}, {}>",
                        bridge_rust_type(schema, &ot)?,
                        bridge_rust_type(schema, &et)?
                    ));
                }
                GenericNamed::None => {}
            }
            clean_struct_name(&decl.name)
        }
        Type::Function(_) => return None,
    })
}

fn emit_bin_encode(out: &mut String, indent: &str, schema: Option<&Schema>, ty: &Type, expr: &str) {
    match ty {
        Type::Unit => {
            let _ = writeln!(out, "{indent}wire_out.push(0x00);");
        }
        Type::Bool => {
            let _ = writeln!(out, "{indent}wire_out.push(if {expr} {{ 0x02 }} else {{ 0x01 }});");
        }
        Type::Int => {
            let _ = writeln!(out, "{indent}wire_out.push(0x03);");
            let _ = writeln!(out, "{indent}wire_out.extend_from_slice(&({expr}).to_le_bytes());");
        }
        Type::Float => {
            let _ = writeln!(out, "{indent}if !({expr}).is_finite() {{ return Err(\"non-finite Float\".into()); }}");
            let _ = writeln!(out, "{indent}wire_out.push(0x04);");
            let _ = writeln!(out, "{indent}wire_out.extend_from_slice(&({expr}).to_le_bytes());");
        }
        Type::String => {
            let _ = writeln!(out, "{indent}wire_write_str(wire_out, &({expr}));");
        }
        Type::BytesView => {
            let _ = writeln!(out, "{indent}wire_write_bytes(wire_out, &({expr}));");
        }
        Type::OptionInt => {
            let _ = writeln!(out, "{indent}match {expr} {{");
            let _ = writeln!(out, "{indent}    None => wire_out.push(0x0B),");
            let _ = writeln!(out, "{indent}    Some(v) => {{ wire_out.push(0x0C); wire_out.push(0x03); wire_out.extend_from_slice(&v.to_le_bytes()); }}");
            let _ = writeln!(out, "{indent}}}");
        }
        Type::ResultInt => {
            let _ = writeln!(out, "{indent}match ({expr}).as_ref() {{");
            let _ = writeln!(out, "{indent}    Ok(v) => {{ wire_out.push(0x09); wire_write_raw_str(wire_out, \"Ok\"); wire_out.extend_from_slice(&1u32.to_le_bytes()); wire_out.push(0x03); wire_out.extend_from_slice(&v.to_le_bytes()); }}");
            let _ = writeln!(out, "{indent}    Err(e) => {{ wire_out.push(0x09); wire_write_raw_str(wire_out, \"Err\"); wire_out.extend_from_slice(&1u32.to_le_bytes()); wire_write_str(wire_out, e); }}");
            let _ = writeln!(out, "{indent}}}");
        }
        Type::List(list_id) => {
            if let Some(s) = schema {
                if let Ok(elem) = s.list_element(list_id) {
                    let elem_ty = match elem {
                        RawListElement::Bool => Some(Type::Bool),
                        RawListElement::Int => Some(Type::Int),
                        RawListElement::Float => Some(Type::Float),
                        RawListElement::String => Some(Type::String),
                        RawListElement::OptionInt => Some(Type::OptionInt),
                        RawListElement::ResultInt => Some(Type::ResultInt),
                        RawListElement::Named(id) => s.type_id(id).map(Type::Named),
                        RawListElement::Function(_) => None,
                    };
                    if let Some(et) = elem_ty {
                        let _ = writeln!(out, "{indent}wire_out.push(0x06);");
                        let _ = writeln!(out, "{indent}wire_out.extend_from_slice(&( ({expr}).len() as u32 ).to_le_bytes());");
                        let _ = writeln!(out, "{indent}for _item in ({expr}).iter() {{");
                        let item_expr = match et {
                            Type::Int | Type::Float | Type::Bool | Type::OptionInt => "*_item",
                            _ => "_item",
                        };
                        emit_bin_encode(out, &format!("{indent}    "), schema, &et, item_expr);
                        let _ = writeln!(out, "{indent}}}");
                    }
                }
            }
        }
        Type::Named(tid) => {
            if let Some(s) = schema {
                if let Ok(decl) = s.declaration(tid) {
                    if let Some((elem_name, len)) = qi_frontend::decode_fixed_array_struct_name(&decl.name) {
                        let elem_ty = match elem_name {
                            "Int" => Type::Int,
                            "Float" => Type::Float,
                            _ => Type::Bool,
                        };
                        let _ = writeln!(out, "{indent}wire_out.push(0x07);");
                        let _ = writeln!(out, "{indent}wire_out.extend_from_slice(&({len}u32).to_le_bytes());");
                        let _ = writeln!(out, "{indent}for _idx in 0..{len} {{");
                        emit_bin_encode(out, &format!("{indent}    "), schema, &elem_ty, &format!("({expr})[_idx]"));
                        let _ = writeln!(out, "{indent}}}");
                        return;
                    }
                    match classify_generic_named(s, decl) {
                        GenericNamed::Map(k, v) => {
                            if let (Some(kt), Some(vt)) =
                                (bridge_raw_to_type(s, k), bridge_raw_to_type(s, v))
                            {
                                let _ = writeln!(out, "{indent}wire_out.push(0x0A);");
                                let _ = writeln!(
                                    out,
                                    "{indent}wire_out.extend_from_slice(&( ({expr}).len() as u32 ).to_le_bytes());"
                                );
                                let _ = writeln!(out, "{indent}for (_mk, _mv) in ({expr}).iter() {{");
                                let k_expr = match kt {
                                    Type::Int | Type::Float | Type::Bool | Type::OptionInt => "*_mk",
                                    _ => "_mk",
                                };
                                let v_expr = match vt {
                                    Type::Int | Type::Float | Type::Bool | Type::OptionInt => "*_mv",
                                    _ => "_mv",
                                };
                                emit_bin_encode(out, &format!("{indent}    "), schema, &kt, k_expr);
                                emit_bin_encode(out, &format!("{indent}    "), schema, &vt, v_expr);
                                let _ = writeln!(out, "{indent}}}");
                                return;
                            }
                        }
                        GenericNamed::Option(inner) => {
                            if let Some(it) = bridge_raw_to_type(s, inner) {
                                let i_expr = match it {
                                    Type::Int | Type::Float | Type::Bool | Type::OptionInt => "*_ov",
                                    _ => "_ov",
                                };
                                let _ = writeln!(out, "{indent}match ({expr}).as_ref() {{");
                                let _ = writeln!(out, "{indent}    None => wire_out.push(0x0B),");
                                let _ = writeln!(out, "{indent}    Some(_ov) => {{");
                                let _ = writeln!(out, "{indent}        wire_out.push(0x0C);");
                                emit_bin_encode(out, &format!("{indent}        "), schema, &it, i_expr);
                                let _ = writeln!(out, "{indent}    }}");
                                let _ = writeln!(out, "{indent}}}");
                                return;
                            }
                        }
                        GenericNamed::Result(ok, err) => {
                            if let (Some(ot), Some(et)) =
                                (bridge_raw_to_type(s, ok), bridge_raw_to_type(s, err))
                            {
                                let o_expr = match ot {
                                    Type::Int | Type::Float | Type::Bool | Type::OptionInt => "*_rv",
                                    _ => "_rv",
                                };
                                let e_expr = match et {
                                    Type::Int | Type::Float | Type::Bool | Type::OptionInt => "*_re",
                                    _ => "_re",
                                };
                                let _ = writeln!(out, "{indent}match ({expr}).as_ref() {{");
                                let _ = writeln!(out, "{indent}    Ok(_rv) => {{");
                                let _ = writeln!(out, "{indent}        wire_out.push(0x09);");
                                let _ = writeln!(out, "{indent}        wire_write_raw_str(wire_out, \"Ok\");");
                                let _ = writeln!(out, "{indent}        wire_out.extend_from_slice(&1u32.to_le_bytes());");
                                emit_bin_encode(out, &format!("{indent}        "), schema, &ot, o_expr);
                                let _ = writeln!(out, "{indent}    }}");
                                let _ = writeln!(out, "{indent}    Err(_re) => {{");
                                let _ = writeln!(out, "{indent}        wire_out.push(0x09);");
                                let _ = writeln!(out, "{indent}        wire_write_raw_str(wire_out, \"Err\");");
                                let _ = writeln!(out, "{indent}        wire_out.extend_from_slice(&1u32.to_le_bytes());");
                                emit_bin_encode(out, &format!("{indent}        "), schema, &et, e_expr);
                                let _ = writeln!(out, "{indent}    }}");
                                let _ = writeln!(out, "{indent}}}");
                                return;
                            }
                        }
                        GenericNamed::None => {}
                    }
                }
            }
            let _ = writeln!(out, "{indent}({expr}).encode_bin(wire_out)?;");
        }
        Type::Function(_) => {}
    }
}

fn bin_decode_expr(schema: Option<&Schema>, ty: &Type) -> String {
    match ty {
        Type::Unit => "wire_read_unit(buf, pos)?".to_owned(),
        Type::Bool => "wire_read_bool(buf, pos)?".to_owned(),
        Type::Int => "wire_read_int(buf, pos)?".to_owned(),
        Type::Float => "wire_read_float(buf, pos)?".to_owned(),
        Type::String => "wire_read_string(buf, pos)?".to_owned(),
        Type::BytesView => "return Err(\"BytesView cannot escape as output\".into())".to_owned(),
        Type::OptionInt => "wire_read_option_int(buf, pos)?".to_owned(),
        Type::ResultInt => "wire_read_result_int(buf, pos)?".to_owned(),
        Type::List(list_id) => {
            if let Some(s) = schema {
                if let Ok(elem) = s.list_element(list_id) {
                    let elem_ty = match elem {
                        RawListElement::Bool => Some(Type::Bool),
                        RawListElement::Int => Some(Type::Int),
                        RawListElement::Float => Some(Type::Float),
                        RawListElement::String => Some(Type::String),
                        RawListElement::OptionInt => Some(Type::OptionInt),
                        RawListElement::ResultInt => Some(Type::ResultInt),
                        RawListElement::Named(id) => s.type_id(id).map(Type::Named),
                        RawListElement::Function(_) => None,
                    };
                    if let Some(et) = elem_ty {
                        let inner = bin_decode_expr(schema, &et);
                        return format!(
                            "{{ let _n = wire_read_list_len(buf, pos)?; let mut _v = Vec::with_capacity(_n); for _ in 0.._n {{ _v.push({inner}); }} _v }}"
                        );
                    }
                }
            }
            "return Err(\"unsupported list element\".into())".to_owned()
        }
        Type::Named(tid) => {
            if let Some(s) = schema {
                if let Ok(decl) = s.declaration(tid) {
                    if let Some((elem_name, len)) = qi_frontend::decode_fixed_array_struct_name(&decl.name) {
                        let (def, reader) = match elem_name {
                            "Int" => ("0i64", "wire_read_int(buf, pos)?"),
                            "Float" => ("0.0f64", "wire_read_float(buf, pos)?"),
                            _ => ("false", "wire_read_bool(buf, pos)?"),
                        };
                        return format!(
                            "{{ let (_named, _cnt) = wire_read_struct_hdr(buf, pos)?; if _cnt != {len} {{ return Err(\"array length mismatch\".into()); }} let mut _a = [{def}; {len}]; for _i in 0..{len} {{ if _named {{ let _ = wire_read_raw_str(buf, pos)?; }} _a[_i] = {reader}; }} _a }}"
                        );
                    }
                    match classify_generic_named(s, decl) {
                        GenericNamed::Map(k, v) => {
                            if let (Some(kt), Some(vt)) =
                                (bridge_raw_to_type(s, k), bridge_raw_to_type(s, v))
                            {
                                let dk = bin_decode_expr(schema, &kt);
                                let dv = bin_decode_expr(schema, &vt);
                                return format!(
                                    "{{ let _n = wire_read_map_len(buf, pos)?; let mut _m = Vec::with_capacity(_n); for _ in 0.._n {{ let _k = {dk}; let _v = {dv}; _m.push((_k, _v)); }} _m }}"
                                );
                            }
                        }
                        GenericNamed::Option(inner) => {
                            if let Some(it) = bridge_raw_to_type(s, inner) {
                                let di = bin_decode_expr(schema, &it);
                                return format!(
                                    "match wire_read_option_hdr(buf, pos)? {{ false => None, true => Some({di}) }}"
                                );
                            }
                        }
                        GenericNamed::Result(ok, err) => {
                            if let (Some(ot), Some(et)) =
                                (bridge_raw_to_type(s, ok), bridge_raw_to_type(s, err))
                            {
                                let dok = bin_decode_expr(schema, &ot);
                                let derr = bin_decode_expr(schema, &et);
                                return format!(
                                    "{{ let (_rv, _rc) = wire_read_enum_hdr(buf, pos)?; if _rc != 1 {{ return Err(\"expected 1 payload for Result\".into()); }} match _rv.as_str() {{ \"Ok\" => Ok({dok}), \"Err\" => Err({derr}), _ => return Err(format!(\"unknown Result variant `{{_rv}}`\")) }} }}"
                                );
                            }
                        }
                        GenericNamed::None => {}
                    }
                    let name = clean_struct_name(&decl.name);
                    return format!("{name}::decode_bin(buf, pos)?");
                }
            }
            "return Err(\"unknown named type\".into())".to_owned()
        }
        Type::Function(_) => "return Err(\"function value unsupported\".into())".to_owned(),
    }
}

fn generate_rust_host_bridge(
    source_name: &str,
    prefix: &str,
    schema: Option<&Schema>,
    pod_structs: &[BindgenStruct],
    bridge_functions: &[BridgeFunction],
) -> String {
    let mut out = String::new();
    let bridge_name = format!("{}Bridge", pascal_case(prefix));
    let _ = writeln!(out, "#![forbid(unsafe_code)]");
    let _ = writeln!(out, "#![allow(dead_code, clippy::all)]");
    let _ = writeln!(
        out,
        "// Auto-generated by `qi bindgen --lang rust-bridge` (v{}) — DO NOT EDIT.",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "// Source: {source_name}");
    let _ = writeln!(out, "// Zero-glue typed host bridge over `qi_host_sdk` (QI_JIN_POD_ABI_V1 + QI_BIN_ABI_V1 + .qicart v2).");
    let _ = writeln!(out, "use std::sync::Arc;");
    let _ = writeln!(out, "use qi_host_sdk::{{");
    let _ = writeln!(out, "    cartridge_v2::{{verify_qicart_v2, QicartManifest, QicartV2, QicartVerifyPolicy, VerifiedQicartV2}},");
    let _ = writeln!(out, "    BoundFunction, OperationLimits, Program, QiSourceFile, StdAttachmentMode,");
    let _ = writeln!(out, "}};\n");

    // 1. Collect all referenced named structs & enums in topological order.
    let mut visited = BTreeSet::new();
    let mut type_order = Vec::new();
    if let Some(s) = schema {
        for f in bridge_functions {
            for pt in &f.param_types {
                collect_bridge_named_types(s, pt, &mut visited, &mut type_order);
            }
            collect_bridge_named_types(s, &f.return_type, &mut visited, &mut type_order);
        }
    }

    let pod_by_name: std::collections::BTreeMap<&str, &BindgenStruct> =
        pod_structs.iter().map(|s| (s.name.as_str(), s)).collect();

    // 2. Emit typed Rust structs and enums with QI_BIN_ABI_V1 codecs (+ POD codecs if @layout(c)).
    if let Some(s) = schema {
        for tid in &type_order {
            let Ok(decl) = s.declaration(tid) else {
                continue;
            };
            let clean = clean_struct_name(&decl.name);
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    let is_pod = pod_by_name.get(clean.as_str()).copied();
                    if is_pod.is_some() {
                        let _ = writeln!(out, "#[repr(C)]");
                        let _ = writeln!(out, "#[derive(Debug, Clone, Copy, PartialEq)]");
                    } else {
                        let _ = writeln!(out, "#[derive(Debug, Clone, PartialEq)]");
                    }
                    let _ = writeln!(out, "pub struct {clean} {{");
                    let mut field_tys = Vec::new();
                    for f in fields {
                        let Some(ft) = bridge_raw_to_type(s, f.ty) else {
                            continue;
                        };
                        let Some(rs_ty) = bridge_rust_type(Some(s), &ft) else {
                            continue;
                        };
                        let fname = sanitize_ident(&f.name);
                        let _ = writeln!(out, "    pub {fname}: {rs_ty},");
                        field_tys.push((fname, f.name.clone(), ft));
                    }
                    let _ = writeln!(out, "}}\n");
                    let _ = writeln!(out, "impl {clean} {{");
                    let _ = writeln!(out, "    pub fn encode_bin(&self, wire_out: &mut Vec<u8>) -> Result<(), String> {{");
                    let _ = writeln!(out, "        wire_out.push(0x07);");
                    let _ = writeln!(out, "        wire_out.extend_from_slice(&({}u32).to_le_bytes());", field_tys.len());
                    for (fname, _, ft) in &field_tys {
                        let expr = match ft {
                            Type::Int | Type::Float | Type::Bool | Type::OptionInt => format!("self.{fname}"),
                            _ => format!("self.{fname}"),
                        };
                        emit_bin_encode(&mut out, "        ", Some(s), ft, &expr);
                    }
                    let _ = writeln!(out, "        Ok(())");
                    let _ = writeln!(out, "    }}\n");
                    let _ = writeln!(out, "    pub fn decode_bin(buf: &[u8], pos: &mut usize) -> Result<Self, String> {{");
                    let _ = writeln!(out, "        let (named, cnt) = wire_read_struct_hdr(buf, pos)?;");
                    let _ = writeln!(out, "        if cnt != {} {{ return Err(format!(\"{clean} expected {} fields, got {{cnt}}\")); }}", field_tys.len(), field_tys.len());
                    for (fname, orig, ft) in &field_tys {
                        let dec = bin_decode_expr(Some(s), ft);
                        let _ = writeln!(out, "        if named {{ let _n = wire_read_raw_str(buf, pos)?; if _n != \"{orig}\" {{ return Err(format!(\"unexpected field {{_n}}\")); }} }}");
                        let _ = writeln!(out, "        let {fname} = {dec};");
                    }
                    let _ = writeln!(out, "        Ok(Self {{");
                    for (fname, _, _) in &field_tys {
                        let _ = writeln!(out, "            {fname},");
                    }
                    let _ = writeln!(out, "        }})");
                    let _ = writeln!(out, "    }}");
                    if let Some(ps) = is_pod {
                        let _ = writeln!(out, "\n    pub const POD_BYTES: usize = {};", ps.size);
                        let _ = writeln!(out, "    pub fn to_le_bytes(&self) -> [u8; {}] {{", ps.size);
                        let _ = writeln!(out, "        let mut buf = [0u8; {}];", ps.size);
                        for f in &ps.fields {
                            emit_rust_encode_into(&mut out, &format!("self.{}", sanitize_ident(&f.name)), &f.layout, f.offset, "        ");
                        }
                        let _ = writeln!(out, "        buf");
                        let _ = writeln!(out, "    }}");
                        let _ = writeln!(out, "    pub fn from_le_bytes(buf: &[u8]) -> Result<Self, &'static str> {{");
                        let _ = writeln!(out, "        if buf.len() != {} {{ return Err(\"POD size mismatch\"); }}", ps.size);
                        let _ = writeln!(out, "        Ok(Self {{");
                        for f in &ps.fields {
                            let fname = sanitize_ident(&f.name);
                            let dec = rust_decode_expr(&f.layout, "buf", f.offset);
                            let _ = writeln!(out, "            {fname}: {dec},");
                        }
                        let _ = writeln!(out, "        }})");
                        let _ = writeln!(out, "    }}");
                    }
                    let _ = writeln!(out, "}}\n");
                }
                RawDeclKind::Enum(variants) => {
                    let _ = writeln!(out, "#[derive(Debug, Clone, PartialEq)]");
                    let _ = writeln!(out, "pub enum {clean} {{");
                    let mut var_specs = Vec::new();
                    for v in variants {
                        let vname = sanitize_ident(&v.name);
                        let mut ptys = Vec::new();
                        for &p in &v.payloads {
                            if let Some(ft) = bridge_raw_to_type(s, p) {
                                if let Some(rt) = bridge_rust_type(Some(s), &ft) {
                                    ptys.push((ft, rt));
                                }
                            }
                        }
                        if ptys.is_empty() {
                            let _ = writeln!(out, "    {vname},");
                        } else {
                            let joined: Vec<&str> = ptys.iter().map(|(_, r)| r.as_str()).collect();
                            let _ = writeln!(out, "    {vname}({}),", joined.join(", "));
                        }
                        var_specs.push((vname, v.name.clone(), ptys));
                    }
                    let _ = writeln!(out, "}}\n");
                    let _ = writeln!(out, "impl {clean} {{");
                    let _ = writeln!(out, "    pub fn encode_bin(&self, wire_out: &mut Vec<u8>) -> Result<(), String> {{");
                    let _ = writeln!(out, "        wire_out.push(0x09);");
                    let _ = writeln!(out, "        match self {{");
                    for (vname, orig, ptys) in &var_specs {
                        if ptys.is_empty() {
                            let _ = writeln!(out, "            Self::{vname} => {{ wire_write_raw_str(wire_out, \"{orig}\"); wire_out.extend_from_slice(&0u32.to_le_bytes()); }}");
                        } else {
                            let binds: Vec<String> = (0..ptys.len()).map(|i| format!("v{i}")).collect();
                            let _ = writeln!(out, "            Self::{vname}({}) => {{", binds.join(", "));
                            let _ = writeln!(out, "                wire_write_raw_str(wire_out, \"{orig}\");");
                            let _ = writeln!(out, "                wire_out.extend_from_slice(&({}u32).to_le_bytes());", ptys.len());
                            for (i, (ft, _)) in ptys.iter().enumerate() {
                                let expr = match ft {
                                    Type::Int | Type::Float | Type::Bool | Type::OptionInt => format!("*v{i}"),
                                    _ => format!("v{i}"),
                                };
                                emit_bin_encode(&mut out, "                ", Some(s), ft, &expr);
                            }
                            let _ = writeln!(out, "            }}");
                        }
                    }
                    let _ = writeln!(out, "        }}");
                    let _ = writeln!(out, "        Ok(())");
                    let _ = writeln!(out, "    }}\n");
                    let _ = writeln!(out, "    pub fn decode_bin(buf: &[u8], pos: &mut usize) -> Result<Self, String> {{");
                    let _ = writeln!(out, "        let (vname, pcnt) = wire_read_enum_hdr(buf, pos)?;");
                    let _ = writeln!(out, "        match vname.as_str() {{");
                    for (vname, orig, ptys) in &var_specs {
                        let _ = writeln!(out, "            \"{orig}\" => {{");
                        let _ = writeln!(out, "                if pcnt != {} {{ return Err(\"enum payload arity mismatch\".into()); }}", ptys.len());
                        if ptys.is_empty() {
                            let _ = writeln!(out, "                Ok(Self::{vname})");
                        } else {
                            for (i, (ft, _)) in ptys.iter().enumerate() {
                                let dec = bin_decode_expr(Some(s), ft);
                                let _ = writeln!(out, "                let v{i} = {dec};");
                            }
                            let binds: Vec<String> = (0..ptys.len()).map(|i| format!("v{i}")).collect();
                            let _ = writeln!(out, "                Ok(Self::{vname}({}))", binds.join(", "));
                        }
                        let _ = writeln!(out, "            }}");
                    }
                    let _ = writeln!(out, "            other => Err(format!(\"unknown {clean} variant `{{other}}`\")),");
                    let _ = writeln!(out, "        }}");
                    let _ = writeln!(out, "    }}");
                    let _ = writeln!(out, "}}\n");
                }
                RawDeclKind::Function { .. } => {}
            }
        }
    }

    // 3. Emit the zero-glue host bridge struct + constructors (source / .lybc / .qicart v2) + typed methods.
    let usable_funcs: Vec<&BridgeFunction> = bridge_functions
        .iter()
        .filter(|f| {
            f.param_types.iter().all(|t| bridge_rust_type(schema, t).is_some())
                && bridge_rust_type(schema, &f.return_type).is_some()
        })
        .collect();

    let _ = writeln!(out, "pub struct {bridge_name} {{");
    let _ = writeln!(out, "    program: Arc<Program>,");
    let _ = writeln!(out, "    cartridge: Option<VerifiedQicartV2>,");
    for f in &usable_funcs {
        let _ = writeln!(out, "    fn_{}: BoundFunction,", f.ident);
    }
    let _ = writeln!(out, "}}\n");

    let _ = writeln!(out, "impl {bridge_name} {{");
    let _ = writeln!(out, "    fn from_program(program: Arc<Program>, cartridge: Option<VerifiedQicartV2>) -> Result<Self, String> {{");
    for f in &usable_funcs {
        let _ = writeln!(
            out,
            "        let fn_{} = program.bind_any(\"{}\").map_err(|e| e.describe(None))?;",
            f.ident, f.qi_name
        );
    }
    let _ = writeln!(out, "        Ok(Self {{ program, cartridge, {} }})",
        usable_funcs.iter().map(|f| format!("fn_{}", f.ident)).collect::<Vec<_>>().join(", ")
    );
    let _ = writeln!(out, "    }}\n");
    let _ = writeln!(out, "    pub fn from_source(source: &str) -> Result<Self, String> {{");
    let _ = writeln!(out, "        let prog = Program::compile_with_std(&[QiSourceFile {{ name: \"src/main.qi\".into(), text: source.to_owned() }}], StdAttachmentMode::Auto).map_err(|e| e.describe(None))?;");
    let _ = writeln!(out, "        Self::from_program(Arc::new(prog), None)");
    let _ = writeln!(out, "    }}\n");
    let _ = writeln!(out, "    pub fn from_artifact_bytes(bytes: &[u8]) -> Result<Self, String> {{");
    let _ = writeln!(out, "        let prog = Program::from_artifact_bytes(bytes).map_err(|e| e.describe(None))?;");
    let _ = writeln!(out, "        Self::from_program(Arc::new(prog), None)");
    let _ = writeln!(out, "    }}\n");
    let _ = writeln!(out, "    /// Verifies an Ed25519-signed `.qicart` v2 cartridge (signature, key trust/revocation,");
    let _ = writeln!(out, "    /// anti-rollback `version_seq`, and least-privilege `permissions`) and clamps all calls");
    let _ = writeln!(out, "    /// to the stricter of host vs. cartridge instruction/timeout budgets.");
    let _ = writeln!(out, "    pub fn from_qicart_v2(cart: &QicartV2, policy: &QicartVerifyPolicy) -> Result<Self, String> {{");
    let _ = writeln!(out, "        let verified = verify_qicart_v2(cart, policy)?;");
    let _ = writeln!(out, "        let prog = verified.load_program().map_err(|e| e.describe(None))?;");
    let _ = writeln!(out, "        Self::from_program(Arc::new(prog), Some(verified))");
    let _ = writeln!(out, "    }}\n");
    let _ = writeln!(out, "    pub fn from_qicart_v2_file(path: &std::path::Path, policy: &QicartVerifyPolicy) -> Result<Self, String> {{");
    let _ = writeln!(out, "        let raw = std::fs::read_to_string(path).map_err(|e| format!(\"failed to read `{{}}`: {{e}}\", path.display()))?;");
    let _ = writeln!(out, "        let cart: QicartV2 = serde_json::from_str(&raw).map_err(|e| format!(\"invalid .qicart v2 JSON: {{e}}\"))?;");
    let _ = writeln!(out, "        Self::from_qicart_v2(&cart, policy)");
    let _ = writeln!(out, "    }}\n");
    let _ = writeln!(out, "    pub fn cartridge_manifest(&self) -> Option<&QicartManifest> {{");
    let _ = writeln!(out, "        self.cartridge.as_ref().map(|v| &v.manifest)");
    let _ = writeln!(out, "    }}\n");
    let _ = writeln!(out, "    fn effective_limits(&self, host: &OperationLimits) -> OperationLimits {{");
    let _ = writeln!(out, "        match &self.cartridge {{");
    let _ = writeln!(out, "            Some(v) => v.clamp_limits(host.clone()),");
    let _ = writeln!(out, "            None => host.clone(),");
    let _ = writeln!(out, "        }}");
    let _ = writeln!(out, "    }}\n");

    for f in &usable_funcs {
        let ret_rs = bridge_rust_type(schema, &f.return_type).unwrap();
        let params_sig: Vec<String> = f
            .param_types
            .iter()
            .enumerate()
            .map(|(idx, pt)| {
                let rs = bridge_rust_type(schema, pt).unwrap();
                let arg_ty = match pt {
                    Type::Int | Type::Float | Type::Bool | Type::Unit | Type::OptionInt => rs,
                    Type::String => "&str".to_owned(),
                    Type::BytesView => "&[u8]".to_owned(),
                    _ => format!("&{rs}"),
                };
                format!("{}: {arg_ty}", f.param_names[idx])
            })
            .collect();
        let param_list = if params_sig.is_empty() {
            "&self, limits: &OperationLimits".to_owned()
        } else {
            format!("&self, {}, limits: &OperationLimits", params_sig.join(", "))
        };

        if let Some(ref pl) = f.pod_layout {
            let _ = writeln!(
                out,
                "    /// Zero-copy `QI_JIN_POD_ABI_V1` call ({}B in -> {}B out).",
                pl.in_bytes, pl.out_bytes
            );
            let _ = writeln!(out, "    pub fn {}({param_list}) -> Result<{ret_rs}, String> {{", f.ident);
            let _ = writeln!(out, "        let lim = self.effective_limits(limits);");
            let _ = writeln!(out, "        let mut buf = [0u8; {}];", pl.in_bytes);
            for (idx, (off, layout)) in pl.params.iter().enumerate() {
                emit_rust_encode_into(&mut out, &f.param_names[idx], layout, *off, "        ");
            }
            let _ = writeln!(out, "        let mut out_buf = [0u8; {}];", pl.out_bytes);
            let _ = writeln!(out, "        let _m = self.program.invoke_pod(&self.fn_{}, &buf, &mut out_buf, &lim).map_err(|e| e.describe(None))?;", f.ident);
            let dec = rust_decode_expr(&pl.ret, "out_buf", 0);
            let _ = writeln!(out, "        (|| -> Result<{ret_rs}, &'static str> {{ Ok({dec}) }})().map_err(str::to_owned)");
            let _ = writeln!(out, "    }}\n");
        } else if f.param_types.iter().any(|t| matches!(t, Type::BytesView))
            && qi_host_sdk::pod::function_view_pod_layout(schema, &f.param_types, &f.return_type)
                .is_ok()
        {
            let vl = qi_host_sdk::pod::function_view_pod_layout(
                schema,
                &f.param_types,
                &f.return_type,
            )
            .unwrap();
            let _ = writeln!(
                out,
                "    /// Zero-allocation W^X JIT `BytesView` + POD call ({}B POD + {} view(s) -> {}B out).",
                vl.pod_in_bytes, vl.view_count, vl.out_bytes
            );
            let _ = writeln!(out, "    pub fn {}({param_list}) -> Result<{ret_rs}, String> {{", f.ident);
            let _ = writeln!(out, "        let lim = self.effective_limits(limits);");
            let _ = writeln!(out, "        let mut buf = [0u8; {}];", vl.pod_in_bytes);
            let mut view_exprs = Vec::new();
            for (idx, vp) in vl.params.iter().enumerate() {
                match vp {
                    qi_host_sdk::pod::ViewPodParam::Pod { offset, layout } => {
                        emit_rust_encode_into(&mut out, &f.param_names[idx], layout, *offset, "        ");
                    }
                    qi_host_sdk::pod::ViewPodParam::View { is_raw_bytes, .. } => {
                        if *is_raw_bytes {
                            view_exprs.push(f.param_names[idx].clone());
                        } else {
                            view_exprs.push(format!("{}.as_bytes()", f.param_names[idx]));
                        }
                    }
                }
            }
            let _ = writeln!(out, "        let views: &[&[u8]] = &[{}];", view_exprs.join(", "));
            let _ = writeln!(out, "        let mut out_buf = [0u8; {}];", vl.out_bytes);
            let _ = writeln!(out, "        let _m = self.program.invoke_view_pod(&self.fn_{}, &buf, views, &mut out_buf, &lim, 0).map_err(|e| e.describe(None))?;", f.ident);
            let dec = rust_decode_expr(&vl.ret, "out_buf", 0);
            let _ = writeln!(out, "        (|| -> Result<{ret_rs}, &'static str> {{ Ok({dec}) }})().map_err(str::to_owned)");
            let _ = writeln!(out, "    }}\n");
        } else {
            let _ = writeln!(out, "    /// Zero-JSON `QI_BIN_ABI_V1` typed call.");
            let _ = writeln!(out, "    pub fn {}({param_list}) -> Result<{ret_rs}, String> {{", f.ident);
            let _ = writeln!(out, "        let lim = self.effective_limits(limits);");
            let _ = writeln!(out, "        let mut wire_buf = Vec::with_capacity(64);");
            let _ = writeln!(out, "        wire_buf.push(1u8); // QI_BIN_VERSION");
            let _ = writeln!(out, "        wire_buf.extend_from_slice(&({}u32).to_le_bytes());", f.param_types.len());
            let _ = writeln!(out, "        let wire_out = &mut wire_buf;");
            for (idx, pt) in f.param_types.iter().enumerate() {
                emit_bin_encode(&mut out, "        ", schema, pt, &f.param_names[idx]);
            }
            let _ = writeln!(out, "        let resp = self.program.invoke_bin(&self.fn_{}, &wire_buf, &lim).map_err(|e| e.describe(None))?;", f.ident);
            let _ = writeln!(out, "        let buf = resp.value.as_slice();");
            let _ = writeln!(out, "        if buf.len() < 2 || buf[0] != 1 {{ return Err(\"invalid QI_BIN_ABI_V1 response\".into()); }}");
            let _ = writeln!(out, "        if buf[1] != 0 {{ return Err(format!(\"Qi call failed with wire status {{}}\", buf[1])); }}");
            let _ = writeln!(out, "        let mut pos_val = 2usize;");
            let _ = writeln!(out, "        let pos = &mut pos_val;");
            let dec = bin_decode_expr(schema, &f.return_type);
            let _ = writeln!(out, "        Ok({dec})");
            let _ = writeln!(out, "    }}\n");
        }
    }
    let _ = writeln!(out, "}}\n");

    // 4. Emit compact zero-unsafe QI_BIN_ABI_V1 primitive reader/writer helpers.
    let needs_wire_bytes = usable_funcs.iter().any(|f| {
        f.pod_layout.is_none()
            && f.param_types.iter().any(|t| matches!(t, Type::BytesView))
            && qi_host_sdk::pod::function_view_pod_layout(schema, &f.param_types, &f.return_type)
                .is_err()
    });
    out.push_str(
r#"fn wire_write_raw_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}
fn wire_write_str(out: &mut Vec<u8>, s: &str) {
    out.push(0x05);
    wire_write_raw_str(out, s);
}
"#);
    if needs_wire_bytes {
        out.push_str(
r#"fn wire_write_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.push(0x0D);
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
}
"#);
    }
    out.push_str(
r#"fn wire_read_u8(buf: &[u8], pos: &mut usize) -> Result<u8, String> {
    let b = *buf.get(*pos).ok_or_else(|| "unexpected EOF".to_owned())?;
    *pos += 1;
    Ok(b)
}
fn wire_read_u32(buf: &[u8], pos: &mut usize) -> Result<u32, String> {
    let s = buf.get(*pos..*pos + 4).ok_or_else(|| "unexpected EOF u32".to_owned())?;
    *pos += 4;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn wire_read_raw_str(buf: &[u8], pos: &mut usize) -> Result<String, String> {
    let n = wire_read_u32(buf, pos)? as usize;
    let s = buf.get(*pos..*pos + n).ok_or_else(|| "unexpected EOF str".to_owned())?;
    *pos += n;
    std::str::from_utf8(s).map(ToOwned::to_owned).map_err(|_| "invalid utf-8".to_owned())
}
fn wire_read_unit(buf: &[u8], pos: &mut usize) -> Result<(), String> {
    if wire_read_u8(buf, pos)? != 0x00 { return Err("expected Unit tag".into()); }
    Ok(())
}
fn wire_read_bool(buf: &[u8], pos: &mut usize) -> Result<bool, String> {
    match wire_read_u8(buf, pos)? {
        0x01 => Ok(false),
        0x02 => Ok(true),
        _ => Err("expected Bool tag".into()),
    }
}
fn wire_read_int(buf: &[u8], pos: &mut usize) -> Result<i64, String> {
    if wire_read_u8(buf, pos)? != 0x03 { return Err("expected Int tag".into()); }
    let s = buf.get(*pos..*pos + 8).ok_or_else(|| "unexpected EOF i64".to_owned())?;
    *pos += 8;
    Ok(i64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}
fn wire_read_float(buf: &[u8], pos: &mut usize) -> Result<f64, String> {
    if wire_read_u8(buf, pos)? != 0x04 { return Err("expected Float tag".into()); }
    let s = buf.get(*pos..*pos + 8).ok_or_else(|| "unexpected EOF f64".to_owned())?;
    *pos += 8;
    let v = f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
    if !v.is_finite() { return Err("non-finite Float".into()); }
    Ok(v)
}
fn wire_read_string(buf: &[u8], pos: &mut usize) -> Result<String, String> {
    if wire_read_u8(buf, pos)? != 0x05 { return Err("expected String tag".into()); }
    wire_read_raw_str(buf, pos)
}
fn wire_read_list_len(buf: &[u8], pos: &mut usize) -> Result<usize, String> {
    if wire_read_u8(buf, pos)? != 0x06 { return Err("expected List tag".into()); }
    Ok(wire_read_u32(buf, pos)? as usize)
}
fn wire_read_map_len(buf: &[u8], pos: &mut usize) -> Result<usize, String> {
    if wire_read_u8(buf, pos)? != 0x0A { return Err("expected Map tag".into()); }
    Ok(wire_read_u32(buf, pos)? as usize)
}
fn wire_read_option_hdr(buf: &[u8], pos: &mut usize) -> Result<bool, String> {
    match wire_read_u8(buf, pos)? {
        0x0B | 0x00 => Ok(false),
        0x0C => Ok(true),
        0x09 => {
            let name = wire_read_raw_str(buf, pos)?;
            let cnt = wire_read_u32(buf, pos)? as usize;
            match (name.as_str(), cnt) {
                ("None", 0) => Ok(false),
                ("Some", 1) => Ok(true),
                _ => Err(format!("invalid Option variant `{name}` (arity {cnt})")),
            }
        }
        other => Err(format!("expected Option tag, got 0x{other:02x}")),
    }
}
fn wire_read_struct_hdr(buf: &[u8], pos: &mut usize) -> Result<(bool, usize), String> {
    let tag = wire_read_u8(buf, pos)?;
    let named = match tag {
        0x07 => false,
        0x08 => true,
        _ => return Err(format!("expected Struct tag 0x07/0x08, got 0x{tag:02x}")),
    };
    Ok((named, wire_read_u32(buf, pos)? as usize))
}
fn wire_read_enum_hdr(buf: &[u8], pos: &mut usize) -> Result<(String, usize), String> {
    if wire_read_u8(buf, pos)? != 0x09 { return Err("expected Enum tag".into()); }
    let name = wire_read_raw_str(buf, pos)?;
    let cnt = wire_read_u32(buf, pos)? as usize;
    Ok((name, cnt))
}
fn wire_read_option_int(buf: &[u8], pos: &mut usize) -> Result<Option<i64>, String> {
    match wire_read_u8(buf, pos)? {
        0x0B => Ok(None),
        0x0C => Ok(Some(wire_read_int(buf, pos)?)),
        _ => Err("expected OptionInt tag".into()),
    }
}
fn wire_read_result_int(buf: &[u8], pos: &mut usize) -> Result<Result<i64, String>, String> {
    let (v, c) = wire_read_enum_hdr(buf, pos)?;
    if c != 1 { return Err("expected 1 payload for ResultInt".into()); }
    match v.as_str() {
        "Ok" => Ok(Ok(wire_read_int(buf, pos)?)),
        "Err" => Ok(Err(wire_read_string(buf, pos)?)),
        _ => Err(format!("unknown ResultInt variant `{v}`")),
    }
}
"#,
    );
    out
}

// ============================================================================
// v2.0-M1: Pure-Jin In-Process W^X JIT / VM Bridge (`--lang jin-bridge`)
// Directly replaces hand-written `call_i64_2/3/4` boilerplate in Jin hosts!
// ============================================================================

fn generate_jin_inproc_bridge(
    source_name: &str,
    prefix: &str,
    stdlib_prefix: &str,
    structs: &[BindgenStruct],
    functions: &[BindgenFunction],
    bridge_functions: &[BridgeFunction],
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "module qi_bridge.{prefix} version 1\n");
    let _ = writeln!(
        out,
        "# Auto-generated by `qi bindgen --lang jin-bridge` (v{}) — DO NOT EDIT.",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "# Source: {source_name}");
    let _ = writeln!(out, "# Dual-track pure-Jin zero-drift bridge: W^X x86-64 JIT + ARM64 VM fallback (POD)");
    let _ = writeln!(out, "# + full QI_BIN_ABI_V1 / zero-copy BytesView execution (`std/jin_qi_vm_kernel.lyi`).\n");
    let _ = writeln!(out, "import vm from \"{stdlib_prefix}jin_qi_vm_kernel.lyi\"");
    let _ = writeln!(out, "import jit from \"{stdlib_prefix}jin_qi_jit_x64.lyi\"");
    let _ = writeln!(out, "import hp from \"{stdlib_prefix}jin_qi_vm_heap.lyi\"");
    let _ = writeln!(out, "import bw from \"{stdlib_prefix}jin_qi_bin_wire.lyi\"");
    let _ = writeln!(out, "import fm from \"{stdlib_prefix}file_mmap.lyi\"\n");

    let _ = writeln!(out, "# ---- One-time reusable workspace & scratch allocators (0 B steady-state Arena drift!) ----");
    let _ = writeln!(out, "export func bridge_ws_new() -> Buffer");
    let _ = writeln!(out, "    return vm.vm_ws_new()");
    let _ = writeln!(out, "end");
    let _ = writeln!(out, "export func bridge_vm_full_new(dyn_cap: Int) -> Buffer");
    let _ = writeln!(out, "    return hp.vm_full_new(dyn_cap)");
    let _ = writeln!(out, "end");
    let _ = writeln!(out, "export func bridge_wb_new() -> Buffer");
    let _ = writeln!(out, "    return buffer_new(8)");
    let _ = writeln!(out, "end");
    let _ = writeln!(out, "export func bridge_cb_new() -> Buffer");
    let _ = writeln!(out, "    return buffer_new(8)");
    let _ = writeln!(out, "end");
    let _ = writeln!(out, "export func bridge_cancel_set(cb: Buffer, cancelled: Int) -> Unit");
    let _ = writeln!(out, "    store_int(cb, 0, cancelled)");
    let _ = writeln!(out, "end");
    let _ = writeln!(out, "export func bridge_jit_free(jh: Buffer) -> Unit");
    let _ = writeln!(out, "    if jit.jit_ok(jh) then");
    let _ = writeln!(out, "        jit.jit_free(jh)");
    let _ = writeln!(out, "    end");
    let _ = writeln!(out, "end\n");

    let _ = writeln!(out, "export func load_lybc_file(path: Bytes) -> Buffer");
    let _ = writeln!(out, "    var mm: Buffer = fm.mmap_open_ro(path)");
    let _ = writeln!(out, "    if not fm.mmap_ok(mm) then");
    let _ = writeln!(out, "        return buffer_new(16)");
    let _ = writeln!(out, "    end");
    let _ = writeln!(out, "    var sz: Int = fm.mmap_size(mm)");
    let _ = writeln!(out, "    if sz <= 0 or sz > 16777216 then");
    let _ = writeln!(out, "        var _c0: Int = fm.mmap_close(mm)");
    let _ = writeln!(out, "        return buffer_new(16)");
    let _ = writeln!(out, "    end");
    let _ = writeln!(out, "    var raw: Buffer = buffer_new(sz)");
    let _ = writeln!(out, "    var _rd: Int = fm.mmap_read_into(mm, 0, raw, 0, sz)");
    let _ = writeln!(out, "    var _c1: Int = fm.mmap_close(mm)");
    let _ = writeln!(out, "    return vm.lybc_load_bytes(raw, sz)");
    let _ = writeln!(out, "end\n");

    for st in structs {
        let low = st.name.to_ascii_lowercase();
        let _ = writeln!(out, "# @layout(c) struct `{}` ({} bytes, align {})", st.name, st.size, st.align);
        let _ = writeln!(out, "export func {low}_bytes() -> Int");
        let _ = writeln!(out, "    return {}", st.size);
        let _ = writeln!(out, "end");
        for f in &st.fields {
            let fn_f = sanitize_ident(&f.name);
            let _ = writeln!(out, "export func {low}_off_{fn_f}() -> Int");
            let _ = writeln!(out, "    return {}", f.offset);
            let _ = writeln!(out, "end");
            match &f.layout {
                PodLayout::Int => {
                    let _ = writeln!(out, "export func {low}_get_{fn_f}(buf: Buffer, base: Int) -> Int");
                    let _ = writeln!(out, "    return load_int(buf, base + {})", f.offset);
                    let _ = writeln!(out, "end");
                    let _ = writeln!(out, "export func {low}_set_{fn_f}(buf: Buffer, base: Int, v: Int) -> Unit");
                    let _ = writeln!(out, "    store_int(buf, base + {}, v)", f.offset);
                    let _ = writeln!(out, "end");
                }
                PodLayout::Bool => {
                    let _ = writeln!(out, "export func {low}_get_{fn_f}(buf: Buffer, base: Int) -> Int");
                    let _ = writeln!(out, "    return to_int(buffer_get(buf, base + {}))", f.offset);
                    let _ = writeln!(out, "end");
                    let _ = writeln!(out, "export func {low}_set_{fn_f}(buf: Buffer, base: Int, v: Int) -> Unit");
                    let _ = writeln!(out, "    buffer_set(buf, base + {}, to_byte(bit_and(v, 1)))", f.offset);
                    let _ = writeln!(out, "end");
                }
                _ => {}
            }
        }
        let _ = writeln!(out);
    }

    for func in functions {
        let name = &func.ident;
        let _ = writeln!(
            out,
            "# Track A (POD / W^X JIT + 0B-drift VM fallback): Qi `{}` ({}B in -> {}B out)",
            func.qi_name, func.layout.in_bytes, func.layout.out_bytes
        );
        let _ = writeln!(out, "export func find_{name}(prog: Buffer) -> Int");
        let _ = writeln!(out, "    return vm.lybc_find_function(prog, \"{}\")", func.qi_name);
        let _ = writeln!(out, "end");
        let _ = writeln!(out, "export func jit_{name}(prog: Buffer) -> Buffer");
        let _ = writeln!(out, "    var fid: Int = find_{name}(prog)");
        let _ = writeln!(out, "    if fid < 0 then");
        let _ = writeln!(out, "        return buffer_new(16)");
        let _ = writeln!(out, "    end");
        let _ = writeln!(out, "    return jit.jit_compile_lybc_fn(prog, fid)");
        let _ = writeln!(out, "end");
        let _ = writeln!(
            out,
            "export func call_{name}_pod(prog: Buffer, jh: Buffer, ws: Buffer, wb: Buffer, cb: Buffer, fid: Int, in_buf: Buffer, out_buf: Buffer, max_inst: Int) -> Int"
        );
        let _ = writeln!(out, "    if jit.jit_ok(jh) then");
        let _ = writeln!(
            out,
            "        return jit.jit_exec_pod_batch(jh, 1, in_buf, {}, out_buf, {}, max_inst, load_int(cb, 0))",
            func.layout.in_bytes, func.layout.out_bytes
        );
        let _ = writeln!(out, "    end");
        let _ = writeln!(
            out,
            "    return vm.lybc_exec_pod(prog, ws, fid, in_buf, 0, {}, out_buf, 0, {}, wb, max_inst, 0, cb)",
            func.layout.in_bytes, func.layout.out_bytes
        );
        let _ = writeln!(out, "end");
        let _ = writeln!(
            out,
            "export func call_{name}_pod_batch(prog: Buffer, jh: Buffer, ws: Buffer, wb: Buffer, cb: Buffer, fid: Int, count: Int, in_buf: Buffer, out_buf: Buffer, max_inst: Int) -> Int"
        );
        let _ = writeln!(out, "    if jit.jit_ok(jh) then");
        let _ = writeln!(
            out,
            "        return jit.jit_exec_pod_batch(jh, count, in_buf, count * {}, out_buf, count * {}, max_inst, load_int(cb, 0))",
            func.layout.in_bytes, func.layout.out_bytes
        );
        let _ = writeln!(out, "    end");
        let _ = writeln!(out, "    var bi: Int = 0");
        let _ = writeln!(out, "    while bi < count do");
        let _ = writeln!(
            out,
            "        var rc: Int = vm.lybc_exec_pod(prog, ws, fid, in_buf, bi * {}, {}, out_buf, bi * {}, {}, wb, max_inst, 0, cb)",
            func.layout.in_bytes, func.layout.in_bytes, func.layout.out_bytes, func.layout.out_bytes
        );
        let _ = writeln!(out, "        if rc != 0 then");
        let _ = writeln!(out, "            return rc");
        let _ = writeln!(out, "        end");
        let _ = writeln!(out, "        bi = bi + 1");
        let _ = writeln!(out, "    end");
        let _ = writeln!(out, "    return 0");
        let _ = writeln!(out, "end");

        // If all parameters and return value are scalar `Int`, also emit a zero-drift scalar helper taking pre-allocated `wb`/`cb`/`inb`/`outb`.
        let all_int = func.layout.params.iter().all(|(_, l)| matches!(l, PodLayout::Int))
            && matches!(func.layout.ret, PodLayout::Int);
        if all_int {
            let p_args: Vec<String> = func
                .param_names
                .iter()
                .map(|p| format!("{p}: Int"))
                .collect();
            let extra = if p_args.is_empty() {
                String::new()
            } else {
                format!(", {}", p_args.join(", "))
            };
            let _ = writeln!(
                out,
                "export func call_{name}_i64(prog: Buffer, jh: Buffer, ws: Buffer, wb: Buffer, cb: Buffer, inb: Buffer, outb: Buffer, fid: Int{extra}, max_inst: Int) -> Int"
            );
            for (idx, (off, _)) in func.layout.params.iter().enumerate() {
                let _ = writeln!(out, "    store_int(inb, {off}, {})", func.param_names[idx]);
            }
            let _ = writeln!(
                out,
                "    var rc: Int = call_{name}_pod(prog, jh, ws, wb, cb, fid, inb, outb, max_inst)"
            );
            let _ = writeln!(out, "    if rc != 0 then");
            let _ = writeln!(out, "        return -900000 - rc");
            let _ = writeln!(out, "    end");
            let _ = writeln!(out, "    return load_int(outb, 0)");
            let _ = writeln!(out, "end");
        }
        let _ = writeln!(out);
    }

    // Track B: Non-POD functions (String / List / Struct / Enum / Map / Option / Result)
    // Exported in the SAME bridge file over pure-Jin `QI_BIN_ABI_V1` (`vm.lybc_exec_bin`)
    // and zero-copy `BytesView` (`vm.lybc_exec_str_view`) with 0 B Arena drift!
    let pod_names: BTreeSet<&str> = functions.iter().map(|f| f.qi_name.as_str()).collect();
    for bf in bridge_functions {
        if pod_names.contains(bf.qi_name.as_str()) {
            continue;
        }
        let name = &bf.ident;
        let _ = writeln!(
            out,
            "# Track B (Pure-Jin QI_BIN_ABI_V1 / zero-copy BytesView, 0 B Arena drift): Qi `{}` (arity {})",
            bf.qi_name,
            bf.param_types.len()
        );
        let _ = writeln!(out, "export func find_{name}(prog: Buffer) -> Int");
        let _ = writeln!(out, "    return vm.lybc_find_function(prog, \"{}\")", bf.qi_name);
        let _ = writeln!(out, "end");
        let _ = writeln!(
            out,
            "export func call_{name}_bin(prog: Buffer, vm_full: Buffer, wb: Buffer, cb: Buffer, fid: Int, req_buf: Buffer, req_len: Int, resp_buf: Buffer, resp_cap: Int, max_inst: Int) -> Int"
        );
        let _ = writeln!(
            out,
            "    return vm.lybc_exec_bin(prog, vm_full, fid, req_buf, 0, req_len, resp_buf, 0, resp_cap, wb, max_inst, 0, cb)"
        );
        let _ = writeln!(out, "end");
        if bf.param_types.len() == 1 && matches!(bf.param_types[0], Type::String | Type::BytesView) {
            let _ = writeln!(
                out,
                "# Zero-copy single-String BytesView fast entrypoint (0 bytes copied from host buffer!)"
            );
            let _ = writeln!(
                out,
                "export func call_{name}_str_view(prog: Buffer, vm_full: Buffer, cb: Buffer, fid: Int, view_buf: Buffer, voff: Int, vlen: Int, max_inst: Int) -> Int"
            );
            let _ = writeln!(
                out,
                "    return vm.lybc_exec_str_view(prog, vm_full, fid, view_buf, voff, vlen, max_inst, 0, cb)"
            );
            let _ = writeln!(out, "end");
            let _ = writeln!(
                out,
                "export func call_{name}_str(prog: Buffer, vm_full: Buffer, wb: Buffer, cb: Buffer, req_buf: Buffer, resp_buf: Buffer, resp_cap: Int, fid: Int, text: Bytes, max_inst: Int) -> Int"
            );
            let _ = writeln!(out, "    var p0: Int = bw.wire_begin_req(req_buf, 1)");
            let _ = writeln!(out, "    var p1: Int = bw.wire_put_str(req_buf, p0, text)");
            let _ = writeln!(
                out,
                "    return vm.lybc_exec_bin(prog, vm_full, fid, req_buf, 0, p1, resp_buf, 0, resp_cap, wb, max_inst, 0, cb)"
            );
            let _ = writeln!(out, "end");
        }
        let _ = writeln!(out);
    }

    out
}
