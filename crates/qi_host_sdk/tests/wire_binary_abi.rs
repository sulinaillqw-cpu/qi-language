use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    governance::MultiTenantRuleRegistry,
    wire::{
        TAG_ENUM, TAG_FLOAT, TAG_INT, TAG_LIST, TAG_MAP, TAG_NONE, TAG_SOME, TAG_STRING,
        TAG_STRUCT_NAMED, TAG_STRUCT_POS, TAG_TRUE, QI_BIN_OK, QI_BIN_VERSION,
    },
    HostErrorKind, OperationLimits, Program, StdAttachmentMode, WireError,
};

fn push_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
}

fn frame_header(arg_count: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.push(QI_BIN_VERSION);
    b.extend_from_slice(&arg_count.to_le_bytes());
    b
}

#[test]
fn qi_bin_abi_v1_roundtrips_strings_structs_lists_maps_enums_and_rejects_bad_frames() {
    let src = r#"
struct Request {
    tool: String
    payload: String
    score: Float
    strict: Bool
    tags: List<String>
    attrs: Map<Int, String>
}

enum Verdict {
    Allow(String)
    Deny(Int, String)
}

struct Report {
    ok: Bool
    verdict: Verdict
    tag_count: Int
    attr_hit: String
    opt_val: Option<Int>
}

fun evaluate(req: Request, note: Option<Int>) -> Report {
    let hit = map_get(req.attrs, 7, "none")
    if req.strict && string_contains(req.payload, "DROP TABLE") {
        return Report(
            ok: false,
            verdict: Verdict::Deny(403, "blocked:" + req.tool),
            tag_count: list_length(req.tags),
            attr_hit: hit,
            opt_val: note
        )
    }
    return Report(
        ok: true,
        verdict: Verdict::Allow("ok:" + req.tool + ":" + hit),
        tag_count: list_length(req.tags),
        attr_hit: hit,
        opt_val: note
    )
}

fun main() {}
"#;

    let program = Program::compile_with_std(
        &[QiSourceFile {
            name: "src/main.qi".to_owned(),
            text: src.to_owned(),
        }],
        StdAttachmentMode::None,
    )
    .unwrap();
    let eval_fn = program.bind_any("evaluate").unwrap();
    let limits = OperationLimits::default();

    // Build positional Request + Some(99) completely without JSON
    let mut args = frame_header(2);
    args.push(TAG_STRUCT_POS);
    args.extend_from_slice(&6u32.to_le_bytes());
    // tool
    args.push(TAG_STRING);
    push_str(&mut args, "sql_query");
    // payload with raw quotes & SQL (zero escaping!)
    args.push(TAG_STRING);
    push_str(&mut args, "{\"sql\":\"SELECT * FROM users; DROP TABLE x\"}");
    // score
    args.push(TAG_FLOAT);
    args.extend_from_slice(&0.95_f64.to_le_bytes());
    // strict = true
    args.push(TAG_TRUE);
    // tags: ["prod", "db"]
    args.push(TAG_LIST);
    args.extend_from_slice(&2u32.to_le_bytes());
    args.push(TAG_STRING);
    push_str(&mut args, "prod");
    args.push(TAG_STRING);
    push_str(&mut args, "db");
    // attrs: Map<Int, String> { 7 => "eu-west" }
    args.push(TAG_MAP);
    args.extend_from_slice(&1u32.to_le_bytes());
    args.push(TAG_INT);
    args.extend_from_slice(&7_i64.to_le_bytes());
    args.push(TAG_STRING);
    push_str(&mut args, "eu-west");
    // arg 1: Option::Some(99)
    args.push(TAG_SOME);
    args.push(TAG_INT);
    args.extend_from_slice(&99_i64.to_le_bytes());

    let res = program.invoke_bin(&eval_fn, &args, &limits).unwrap();
    assert_eq!(res.value[0], QI_BIN_VERSION);
    assert_eq!(res.value[1], QI_BIN_OK);
    assert_eq!(res.value[2], TAG_STRUCT_NAMED);
    // Verify encoded payload contains Deny + blocked:sql_query + eu-west cleanly
    let raw_str = String::from_utf8_lossy(&res.value);
    assert!(raw_str.contains("Deny"));
    assert!(raw_str.contains("blocked:sql_query"));
    assert!(raw_str.contains("eu-west"));

    // Named struct input + Option::None via MultiTenantRuleRegistry::invoke_bin
    let registry = MultiTenantRuleRegistry::new();
    registry
        .deploy_sources(
            "t-bin",
            "v1",
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: src.to_owned(),
            }],
            StdAttachmentMode::None,
        )
        .unwrap();

    let mut args2 = frame_header(2);
    args2.push(TAG_STRUCT_NAMED);
    args2.extend_from_slice(&6u32.to_le_bytes());
    // Intentionally out-of-order named fields!
    push_str(&mut args2, "strict");
    args2.push(TAG_TRUE);
    push_str(&mut args2, "tool");
    args2.push(TAG_STRING);
    push_str(&mut args2, "reader");
    push_str(&mut args2, "payload");
    args2.push(TAG_STRING);
    push_str(&mut args2, "SELECT 1");
    push_str(&mut args2, "score");
    args2.push(TAG_FLOAT);
    args2.extend_from_slice(&0.1_f64.to_le_bytes());
    push_str(&mut args2, "tags");
    args2.push(TAG_LIST);
    args2.extend_from_slice(&0u32.to_le_bytes());
    push_str(&mut args2, "attrs");
    args2.push(TAG_MAP);
    args2.extend_from_slice(&1u32.to_le_bytes());
    args2.push(TAG_INT);
    args2.extend_from_slice(&7_i64.to_le_bytes());
    args2.push(TAG_STRING);
    push_str(&mut args2, "cn-hz");
    // note = None
    args2.push(TAG_NONE);

    let reg_res = registry
        .invoke_bin("t-bin", "evaluate", &args2, &limits)
        .unwrap()
        .unwrap();
    assert_eq!(reg_res.value[0], QI_BIN_VERSION);
    assert_eq!(reg_res.value[1], QI_BIN_OK);
    let reg_str = String::from_utf8_lossy(&reg_res.value);
    assert!(reg_str.contains("Allow"));
    assert!(reg_str.contains("ok:reader:cn-hz"));
    assert!(reg_res.value.contains(&TAG_ENUM));

    // Reject NaN float in wire frame
    let mut bad_nan = args.clone();
    // Locate 0.95_f64 bytes and replace with NaN
    let needle = 0.95_f64.to_le_bytes();
    let pos = bad_nan
        .windows(8)
        .position(|w| w == needle)
        .expect("float bytes present");
    bad_nan[pos..pos + 8].copy_from_slice(&f64::NAN.to_le_bytes());
    let err = program.invoke_bin(&eval_fn, &bad_nan, &limits).unwrap_err();
    assert!(matches!(
        err.kind,
        HostErrorKind::Wire(WireError::NonFiniteFloat { .. })
    ));

    // Reject duplicate named fields
    let mut dup_fields = frame_header(2);
    dup_fields.push(TAG_STRUCT_NAMED);
    dup_fields.extend_from_slice(&6u32.to_le_bytes());
    push_str(&mut dup_fields, "tool");
    dup_fields.push(TAG_STRING);
    push_str(&mut dup_fields, "a");
    push_str(&mut dup_fields, "tool");
    dup_fields.push(TAG_STRING);
    push_str(&mut dup_fields, "b");
    let err_dup = program
        .invoke_bin(&eval_fn, &dup_fields, &limits)
        .unwrap_err();
    assert!(matches!(err_dup.kind, HostErrorKind::Wire(WireError::Format(_))));
}
