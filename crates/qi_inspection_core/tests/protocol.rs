use qi_inspection_core::{
    codec,
    dto::{BusinessError, ErrorTarget, RuleConfig},
    session::{Operation, Outcome, Response},
    OperationLimits,
};

#[test]
fn request_envelopes_are_strict_and_typed() {
    let limits = OperationLimits::default();
    let add=br#"{"protocol_version":1,"request_id":1,"operation":"add","draft":{"title":"title","category":"category","notes":""}}"#;
    assert!(matches!(
        codec::decode_request(add, &[], &limits).unwrap().operation,
        Operation::Add(_)
    ));
    for status in ["open", "resolved"] {
        let edit = format!(
            r#"{{"protocol_version":1,"request_id":2,"operation":"edit","id":1,"draft":{{"title":"t","category":"c","notes":"","status":"{status}"}}}}"#
        );
        assert!(matches!(
            codec::decode_request(edit.as_bytes(), &[], &limits)
                .unwrap()
                .operation,
            Operation::Edit { .. }
        ));
        let query = format!(
            r#"{{"protocol_version":1,"request_id":2,"operation":"query","query":{{"title_contains":"","category":null,"status":"{status}"}}}}"#
        );
        assert!(matches!(
            codec::decode_request(query.as_bytes(), &[], &limits)
                .unwrap()
                .operation,
            Operation::Query(_)
        ));
    }
    assert!(codec::decode_request(br#"{"protocol_version":1,"request_id":2,"operation":"query","query":{"title_contains":"","category":null,"status":null}}"#, &[], &limits).is_ok());
    for invalid in [
        r#"[1,5,"export"]"#,
        r#"[1,5,"export",null,null,null,null,null]"#,
        r#"[1,5,"add",{"title":"t","category":"c","notes":""}]"#,
        r#"[1,5,"edit",{"title":"t","category":"c","notes":"","status":"open"},1]"#,
        r#"[]"#,
        r#"null"#,
        r#"true"#,
        r#"1"#,
        r#""export""#,
        r#"{"protocol_version":1,"request_id":1,"request_id":2,"operation":"export"}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"export","operation":"reload"}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"export","unknown":null}"#,
        r#"{"protocol_version":1,"request_id":true,"operation":"export"}"#,
        r#"{"protocol_version":1,"request_id":1.0,"operation":"export"}"#,
        r#"{"protocol_version":1,"request_id":9223372036854775808,"operation":"export"}"#,
        r#"{"protocol_version":1,"request_id":0,"operation":"export"}"#,
        r#"{"protocol_version":2,"request_id":1,"operation":"export"}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"export","draft":null}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"export","id":1}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"add","draft":{"title":"t","category":"c","notes":"","status":"open"}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"add","draft":{"title":"t","category":"c","notes":"","status":null}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"add","draft":["t","c",""]}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"edit","id":1,"draft":["t","c","","resolved"]}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"add","draft":[]}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"add","draft":{}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"add","draft":{"title":"t","\u0074itle":"x","category":"c","notes":""}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"edit","id":1,"draft":{"title":"t","category":"c","notes":""}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"edit","id":1,"draft":{"title":"t","category":"c","notes":"","status":{"open":null}}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"edit","id":1,"draft":{"title":"t","category":"c","notes":"","status":{"resolved":null}}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"edit","id":1,"draft":{"title":"t","category":"c","notes":"","status":[]}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"query","query":{"title_contains":"","category":null,"status":"OPEN"}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"query","query":{"title_contains":"","category":null,"status":{"open":null}}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"query","query":{"title_contains":"","category":null,"status":{"resolved":null}}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"query","query":["",null,null]}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"query","query":[]}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"query","query":{}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"query","query":{"title_contains":"","\u0074itle_contains":"x","category":null,"status":null}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"unknown"}"#,
    ] {
        assert!(
            codec::decode_request(invalid.as_bytes(), &[], &limits).is_err(),
            "{invalid}"
        );
    }
    assert!(codec::decode_request(add, b"unexpected attachment", &limits).is_err());
    assert!(codec::decode_request(
        br#"{"protocol_version":1,"request_id":2,"operation":"preview_import"}"#,
        b"not parsed until the worker",
        &limits
    )
    .is_ok());
}

#[test]
fn exchange_rejects_duplicate_escaped_keys_trailing_values_and_nested_unknown_fields() {
    let limits = OperationLimits::default();
    for invalid in [
        r#"[1,1,[]]"#,
        r#"[1,2,[[1,"t","c","open",""]]]"#,
        r#"[]"#,
        r#"{}"#,
        r#"{"format_version":1,"next_id":2,"records":[[1,"t","c","open",""]]}"#,
        r#"{"format_version":1,"next_id":2,"records":[[]]}"#,
        r#"{"format_version":1,"next_id":2,"records":[{}]}"#,
        r#"{"format_version":1,"next_id":2,"records":[{"id":1,"title":"t","category":"c","status":{"open":null},"notes":""}]}"#,
        r#"{"format_version":1,"next_id":2,"records":[{"id":1,"title":"t","category":"c","status":{"resolved":null},"notes":""}]}"#,
        r#"{"format_version":1,"next_id":2,"records":[{"id":1,"title":"t","category":"c","status":null,"notes":""}]}"#,
        r#"{"format_version":1,"next_id":2,"records":[{"id":1,"title":"t","category":"c","status":[],"notes":""}]}"#,
        r#"{"format_version":1,"next_id":2,"records":[{"id":1,"title":"t","category":"c","status":"open","notes":"","\u006eotes":"x"}]}"#,
        r#"{"format_version":1,"next_id":1,"\u006eext_id":2,"records":[]}"#,
        r#"{"format_version":1,"next_id":1,"records":[]}{}"#,
        r#"{"format_version":1,"next_id":2,"records":[{"id":1,"title":"t","category":"c","status":"open","notes":"","extra":true}]}"#,
        r#"{"format_version":1,"next_id":2,"records":[{"id":1,"title":"t","title":"x","category":"c","status":"open","notes":""}]}"#,
    ] {
        assert!(
            codec::decode_snapshot(invalid.as_bytes(), &limits).is_err(),
            "{invalid}"
        );
    }
    let huge = vec![b' '; codec::MAX_IMPORT_BYTES + 1];
    assert_eq!(
        codec::decode_snapshot(&huge, &limits).unwrap_err().code,
        "LimitExceeded"
    );
    let cancelled = OperationLimits::default();
    cancelled.execution.execution.cancellation.cancel();
    assert_eq!(
        codec::decode_snapshot(b"{}", &cancelled).unwrap_err().code,
        "Cancelled"
    );
}

#[test]
fn completed_envelopes_include_version_revision_structured_targets_and_export_document() {
    let limits = OperationLimits::default();
    let business = Response {
        request_id: 7,
        revision: 3,
        late_cancelled: false,
        outcome: Outcome::BusinessRejected(BusinessError {
            code: "InvalidTitle".into(),
            target: ErrorTarget::RecordField(2, "title".into()),
            message: "标题无效".into(),
        }),
    };
    let actual: serde_json::Value =
        serde_json::from_slice(&codec::encode_response(&business, &limits).unwrap()).unwrap();
    assert_eq!(actual["protocol_version"], 1);
    assert_eq!(actual["request_id"], 7);
    assert_eq!(actual["revision"], 3);
    assert_eq!(actual["outcome"], "business_rejected");
    assert_eq!(
        actual["error"]["target"],
        serde_json::json!({"kind":"record_field","id":2,"name":"title"})
    );
    let export = Response {
        request_id: 8,
        revision: 3,
        late_cancelled: false,
        outcome: Outcome::Export(br#"{"format_version":1,"next_id":1,"records":[]}"#.to_vec()),
    };
    let actual: serde_json::Value =
        serde_json::from_slice(&codec::encode_response(&export, &limits).unwrap()).unwrap();
    assert_eq!(actual["outcome"], "export");
    assert_eq!(actual["snapshot"]["format_version"], 1);
    assert!(actual["snapshot"]["records"].is_array());
}

#[test]
fn rule_configuration_envelopes_are_strict_and_acknowledged() {
    let limits = OperationLimits::default();
    let valid = br#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":{"require_resolution_notes":true}}"#;
    assert!(
        matches!(codec::decode_request(valid, &[], &limits).unwrap().operation, Operation::ConfigureRules(rules) if rules.require_resolution_notes)
    );
    let disabled = br#"{"protocol_version":1,"request_id":6,"operation":"configure_rules","rules":{"require_resolution_notes":false}}"#;
    assert!(
        matches!(codec::decode_request(disabled, &[], &limits).unwrap().operation, Operation::ConfigureRules(rules) if !rules.require_resolution_notes)
    );
    for invalid in [
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules"}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":null}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":[true]}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":[false]}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":[]}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":true}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":false}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":1}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":1.0}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":"true"}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":{}}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":{"require_resolution_notes":1}}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":{"require_resolution_notes":true,"require_resolution_notes":false}}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":{"require_resolution_notes":true,"\u0072equire_resolution_notes":false}}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":{"require_resolution_notes":true,"extra":true}}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"configure_rules","rules":{"require_resolution_notes":true},"id":1}"#,
        r#"{"protocol_version":1,"request_id":5,"operation":"export","rules":{"require_resolution_notes":true}}"#,
    ] {
        assert!(
            codec::decode_request(invalid.as_bytes(), &[], &limits).is_err(),
            "{invalid}"
        );
    }
    assert!(codec::decode_request(valid, b"unexpected attachment", &limits).is_err());
    let response = Response {
        request_id: 5,
        revision: 2,
        late_cancelled: false,
        outcome: Outcome::RulesConfigured(RuleConfig {
            require_resolution_notes: true,
        }),
    };
    let encoded: serde_json::Value =
        serde_json::from_slice(&codec::encode_response(&response, &limits).unwrap()).unwrap();
    assert_eq!(
        encoded,
        serde_json::json!({"protocol_version":1,"request_id":5,"revision":2,"late_cancelled":false,"outcome":"rules_configured","rules":{"require_resolution_notes":true}})
    );
}
