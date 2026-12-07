use lyi_vm::application::{AppCapabilities, AppControl, AppFailure, PublicationState};
use std::time::{Duration, Instant};

#[test]
fn cancellation_before_gate_prevents_publication() {
    let control = AppControl::new(None);
    assert!(control.cancel());
    assert_eq!(control.checkpoint(), Err(AppFailure::Cancelled));
    assert_eq!(control.authorize_publication(), Err(AppFailure::Cancelled));
    assert_eq!(control.state(), PublicationState::Pending);
}

#[test]
fn absolute_deadline_is_not_refreshed_at_gate() {
    let control = AppControl::new(Some(Instant::now() - Duration::from_millis(1)));
    assert_eq!(
        control.authorize_publication(),
        Err(AppFailure::DeadlineExceeded)
    );
    assert_eq!(control.state(), PublicationState::Pending);
}

#[test]
fn authorized_publication_keeps_late_cancellation_fact() {
    let control = AppControl::new(None);
    control.authorize_publication().unwrap();
    assert!(!control.cancel());
    assert!(control.late_cancel());
    control.mark_published().unwrap();
    assert_eq!(control.state(), PublicationState::Published);
    assert_eq!(control.mark_failed(), Err(AppFailure::Lifecycle));
    assert_eq!(control.state(), PublicationState::Published);
}

#[test]
fn gate_can_only_be_authorized_once_and_failure_is_explicit() {
    let control = AppControl::new(None);
    assert_eq!(control.mark_published(), Err(AppFailure::Lifecycle));
    control.authorize_publication().unwrap();
    assert_eq!(control.authorize_publication(), Err(AppFailure::Lifecycle));
    control.mark_failed().unwrap();
    assert_eq!(control.state(), PublicationState::Failed);
}

#[test]
fn unknown_publication_is_distinct_from_not_published() {
    let control = AppControl::new(None);
    control.authorize_publication().unwrap();
    control.mark_unknown().unwrap();
    assert_eq!(control.state(), PublicationState::PublicationUnknown);
}

#[test]
fn immutable_capability_identity_does_not_follow_structural_equality() {
    let first = AppCapabilities::new(
        "F:\\checks".into(),
        vec!["missing.qcfg".into()],
        Some("new.jsonl".into()),
    );
    let alias = first.clone();
    let other = AppCapabilities::new(
        first.base().into(),
        first.read_files().to_vec(),
        first.new_utf8().map(str::to_owned),
    );
    assert!(first.same_instance(&alias));
    assert!(!first.same_instance(&other));
    assert_eq!(first.read_files(), &["missing.qcfg"]);
    let a = AppControl::new(None);
    let b = AppControl::new(None);
    assert_ne!(a.identity(), b.identity());
    a.cancel();
    b.checkpoint().unwrap();
}
