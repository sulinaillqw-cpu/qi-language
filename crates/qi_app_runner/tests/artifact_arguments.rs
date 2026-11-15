use qi_app_runner::{parse_command, parse_launch, RunnerError};
use std::ffi::OsString;

fn command(args: &[&str]) -> Result<qi_app_runner::LaunchCommand, RunnerError> {
    parse_command(args.iter().map(OsString::from))
}

#[test]
fn embedded_default_and_legacy_parser_remain_compatible() {
    let args = ["--app-base", r"F:\application", "--", "--help"];
    let actual = command(&args).unwrap();
    assert_eq!(actual.artifact, None);
    assert_eq!(
        actual.config,
        parse_launch(args.iter().map(OsString::from)).unwrap()
    );
    assert!(parse_launch(
        [
            "--app-base",
            r"F:\application",
            "--artifact",
            r"F:\program.lybc",
            "--"
        ]
        .iter()
        .map(OsString::from)
    )
    .is_err());
}

#[test]
fn artifact_selection_does_not_grant_business_file_access() {
    let actual = command(&[
        "--artifact",
        r"F:\program.lybc",
        "--app-base",
        r"F:\application",
        "--allow-read-file",
        "rules.qrules",
        "--",
        "--artifact",
        "business-value",
        "--",
    ])
    .unwrap();
    assert_eq!(actual.artifact.as_deref(), Some(r"F:\program.lybc"));
    assert_eq!(actual.config.read_files, ["rules.qrules"]);
    assert_eq!(actual.config.argv, ["--artifact", "business-value", "--"]);
}

#[test]
fn artifact_selection_rejects_duplicate_missing_and_nonlocal_values() {
    for args in [
        vec!["--app-base", r"F:\application", "--artifact"],
        vec!["--app-base", r"F:\application", "--artifact", "", "--"],
        vec!["--app-base", r"F:\application", "--artifact", "--"],
        vec![
            "--app-base",
            r"F:\application",
            "--artifact",
            "relative.lybc",
            "--",
        ],
        vec![
            "--app-base",
            r"F:\application",
            "--artifact",
            r"F:relative.lybc",
            "--",
        ],
        vec![
            "--app-base",
            r"F:\application",
            "--artifact",
            r"\\server\share\program.lybc",
            "--",
        ],
        vec![
            "--app-base",
            r"F:\application",
            "--artifact",
            r"F:\program.lybc:stream",
            "--",
        ],
        vec![
            "--app-base",
            r"F:\application",
            "--artifact",
            r"F:\one.lybc",
            "--artifact",
            r"F:\two.lybc",
            "--",
        ],
    ] {
        assert!(command(&args).is_err(), "{args:?}");
    }
}

#[test]
fn artifact_arguments_count_toward_raw_limits_before_the_boundary() {
    let mut args = vec![
        OsString::from("--app-base"),
        OsString::from(r"F:\application"),
        OsString::from("--artifact"),
        OsString::from(r"F:\program.lybc"),
        OsString::from("--"),
    ];
    args.extend((0..252).map(|_| OsString::from("x")));
    assert!(parse_command(args).is_err());
    let long_path = format!("F:\\{}", "x".repeat(65_536));
    assert!(command(&[
        "--app-base",
        r"F:\application",
        "--artifact",
        &long_path,
        "--"
    ])
    .is_err());
}
