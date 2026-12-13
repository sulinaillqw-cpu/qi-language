//! Embedded official `qi_std` modules for single-string / host-embedded rule cartridges.
use qi_frontend::QiSourceFile;
use std::collections::BTreeSet;

pub const QI_STD_LIB_QI: &str = include_str!("../../../libraries/qi_std/src/lib.qi");
pub const QI_STD_LIST_QI: &str = include_str!("../../../libraries/qi_std/src/list.qi");
pub const QI_STD_TEXT_QI: &str = include_str!("../../../libraries/qi_std/src/text.qi");
pub const QI_STD_DECIMAL_QI: &str = include_str!("../../../libraries/qi_std/src/decimal.qi");
pub const QI_STD_PATTERN_QI: &str = include_str!("../../../libraries/qi_std/src/pattern.qi");
pub const QI_STD_DATETIME_QI: &str = include_str!("../../../libraries/qi_std/src/datetime.qi");
pub const QI_STD_NET_QI: &str = include_str!("../../../libraries/qi_std/src/net.qi");
pub const QI_STD_JSON_QI: &str = include_str!("../../../libraries/qi_std/src/json.qi");
pub const QI_STD_CODEC_QI: &str = include_str!("../../../libraries/qi_std/src/codec.qi");
pub const QI_STD_HASH_QI: &str = include_str!("../../../libraries/qi_std/src/hash.qi");
pub const QI_STD_JWT_QI: &str = include_str!("../../../libraries/qi_std/src/jwt.qi");
pub const QI_STD_SET_QI: &str = include_str!("../../../libraries/qi_std/src/set.qi");
pub const QI_STD_BYTES_QI: &str = include_str!("../../../libraries/qi_std/src/bytes.qi");
pub const QI_STD_JIN_ABI_QI: &str = include_str!("../../../libraries/qi_std/src/jin_abi.qi");
pub const QI_STD_MATH_QI: &str = include_str!("../../../libraries/qi_std/src/math.qi");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StdAttachmentMode {
    /// Attach only the `qi_std.*` modules referenced by `import qi_std.*` statements.
    #[default]
    Auto,
    /// Always attach all `qi_std` modules if `deps/qi_std/` is not already supplied.
    All,
    /// Do not attach any embedded `qi_std` files.
    None,
}

fn module_source(module_name: &str) -> Option<(&'static str, &'static str)> {
    match module_name {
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

/// Returns `files` augmented with requested embedded `qi_std` modules, sorted
/// deterministically while preserving user file order if no std modules apply.
pub fn attach_qi_std(files: &[QiSourceFile], mode: StdAttachmentMode) -> Vec<QiSourceFile> {
    if mode == StdAttachmentMode::None
        || files
            .iter()
            .any(|file| file.name.starts_with("deps/qi_std/"))
    {
        return files.to_vec();
    }

    let mut needed = BTreeSet::new();
    match mode {
        StdAttachmentMode::None => {}
        StdAttachmentMode::All => {
            for name in [
                "lib", "list", "text", "decimal", "pattern", "datetime", "net", "json", "codec",
                "hash", "jwt", "set", "bytes", "jin_abi", "math",
            ] {
                needed.insert(name.to_owned());
            }
        }
        StdAttachmentMode::Auto => {
            for file in files {
                for line in file.text.lines() {
                    let trimmed = line.trim_start();
                    if let Some(rest) = trimmed.strip_prefix("import ") {
                        let module_path = rest.split_whitespace().next().unwrap_or("");
                        if let Some(sub) = module_path.strip_prefix("qi_std.") {
                            if module_source(sub).is_some() {
                                needed.insert(sub.to_owned());
                                if sub == "lib" {
                                    needed.insert("list".to_owned());
                                    needed.insert("text".to_owned());
                                }
                                if sub == "net" || sub == "json" {
                                    needed.insert("text".to_owned());
                                }
                                if sub == "hash" || sub == "bytes" {
                                    needed.insert("codec".to_owned());
                                }
                                if sub == "jwt" {
                                    needed.insert("codec".to_owned());
                                    needed.insert("hash".to_owned());
                                    needed.insert("json".to_owned());
                                    needed.insert("text".to_owned());
                                }
                                if sub == "math" {
                                    needed.insert("jin_abi".to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if needed.is_empty() {
        return files.to_vec();
    }

    // Dependency `deps/qi_std` requires `src/lib.qi` for project structure consistency
    // when multiple modules exist, though `qi_frontend::modules` accepts individual
    // `deps/qi_std/src/*.qi` files directly. Attach requested modules cleanly.
    let mut out = files.to_vec();
    for name in needed {
        if let Some((path, text)) = module_source(&name) {
            out.push(QiSourceFile {
                name: path.to_owned(),
                text: text.to_owned(),
            });
        }
    }
    out
}
