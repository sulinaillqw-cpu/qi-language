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
use lyi_hir::Type;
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
    All,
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
    let mut json_mode = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--lang" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(CliError::Usage("`--lang` requires c, rust, jin, or all".into()));
                };
                lang = match val.as_str() {
                    "c" | "c99" | "h" => TargetLang::C,
                    "rust" | "rs" => TargetLang::Rust,
                    "jin" | "lyi" => TargetLang::Jin,
                    "all" => TargetLang::All,
                    other => {
                        return Err(CliError::Usage(format!(
                            "unknown `--lang` value `{other}`; expected c, rust, jin, or all"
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
        match program.function_pod_layout(&bound) {
            Ok(fn_layout) => {
                for (_, param_layout) in &fn_layout.params {
                    collect_structs_topo(param_layout, &mut emitted_structs, &mut structs);
                }
                collect_structs_topo(&fn_layout.ret, &mut emitted_structs, &mut structs);
                let param_names = fn_decl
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
                functions.push(BindgenFunction {
                    qi_name: qualified,
                    ident: sanitize_ident(&fn_decl.name),
                    param_names,
                    layout: fn_layout,
                });
            }
            Err(err) => {
                skipped_functions.push(json!({
                    "name": qualified,
                    "reason": err.describe(None),
                }));
            }
        }
    }

    if structs.is_empty() && functions.is_empty() {
        return Err(CliError::InvalidProject(format!(
            "no `@layout(c)` / `@repr(c)` structs or Frame/POD-compatible functions found in `{}`",
            file_path.display()
        )));
    }

    let c_code = matches!(lang, TargetLang::C | TargetLang::All)
        .then(|| generate_c99_header(&source_name, &safe_prefix, &structs, &functions));
    let rust_code = matches!(lang, TargetLang::Rust | TargetLang::All)
        .then(|| generate_rust_module(&source_name, &safe_prefix, &structs, &functions));
    let jin_code = matches!(lang, TargetLang::Jin | TargetLang::All)
        .then(|| generate_jin_bridge(&source_name, &safe_prefix, &structs, &functions));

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
        let mut payload = json!({
            "ok": true,
            "abi": "QI_JIN_POD_ABI_V1",
            "source": source_name,
            "prefix": safe_prefix,
            "structs": structs_json,
            "functions": funcs_json,
            "skipped_functions": skipped_functions,
            "files": written_files,
        });
        if out_dir.is_none() {
            payload["generated"] = json!({
                "c": c_code,
                "rust": rust_code,
                "jin": jin_code,
            });
        }
        return Ok(serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into()));
    }

    if out_dir.is_some() {
        let mut summary = format!(
            "qi bindgen ok ({} struct(s), {} POD function(s), ABI QI_JIN_POD_ABI_V1):",
            structs.len(),
            functions.len()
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
