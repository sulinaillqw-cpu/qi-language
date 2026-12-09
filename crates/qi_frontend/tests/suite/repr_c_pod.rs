use lyi_diagnostics::SourceId;
use qi_frontend::{analyze, QiSourceFile};

fn check(src: &str) -> Result<(), Vec<String>> {
    let files = [QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: src.to_owned(),
    }];
    analyze(&files, &[SourceId::new(0)])
        .map(|_| ())
        .map_err(|diags| {
            diags
                .into_iter()
                .map(|d| format!("{}: {}", d.code(), d.message()))
                .collect()
        })
}

#[test]
fn repr_c_80_byte_particle_anchor_and_nested_pod_structs_verify_at_compile_time() {
    let ok_src = r#"
@repr(c, size = 80)
pub struct ParticleAnchor {
    id: Int
    x: Float
    y: Float
    z: Float
    vx: Float
    vy: Float
    vz: Float
    mass: Float
    energy: Float
    flags: Int
}

@repr(c, size = 32)
struct HostTelemetry {
    now_unix_ms: Int
    gpu_temp_mc: Int
    disk_free_mb: Int
    healthy: Bool
}

@repr(c, size = 112)
struct StepInput {
    anchor: ParticleAnchor
    telemetry: HostTelemetry
}

fun step(inp: StepInput) -> ParticleAnchor {
    return inp.anchor
}

fun main() {}
"#;
    assert_eq!(check(ok_src), Ok(()));
}

#[test]
fn repr_c_rejects_wrong_size_non_pod_fields_and_generic_structs() {
    // Wrong size assertion (QI4602)
    let bad_size = r#"
@repr(c, size = 72)
struct Bad80 {
    id: Int
    x: Float
    y: Float
    z: Float
    vx: Float
    vy: Float
    vz: Float
    mass: Float
    energy: Float
    flags: Int
}
fun main() {}
"#;
    let err = check(bad_size).unwrap_err();
    assert!(
        err[0].contains("QI4602") && err[0].contains("80 bytes"),
        "expected QI4602 size mismatch, got {err:?}"
    );

    // Non-POD String field (QI4601)
    let bad_field = r#"
@repr(c)
struct BadString {
    id: Int
    label: String
}
fun main() {}
"#;
    let err = check(bad_field).unwrap_err();
    assert!(
        err[0].contains("QI4601"),
        "expected QI4601 non-POD field error, got {err:?}"
    );

    // Generic @repr(c) struct (QI4601)
    let bad_generic = r#"
@repr(c)
struct Box<T> {
    value: T
}
fun main() {}
"#;
    let err = check(bad_generic).unwrap_err();
    assert!(
        err[0].contains("QI4601"),
        "expected QI4601 generic error, got {err:?}"
    );
}
