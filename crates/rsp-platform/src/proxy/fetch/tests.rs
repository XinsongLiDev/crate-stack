//! 单飞表与响应判定函数的单元测试。

use std::sync::Arc;
use std::time::Duration;

use rsp_common::{AppError, ErrorCode};
use rsp_infra::storage::StoredObject;

use super::ProxyFetchResult;
use super::flight::{FlightJoin, FlightOutcome, FlightRegistry};
use super::response::{is_retryable, merge_expected_size, status_error};

#[test]
fn expected_size_mismatch_is_rejected() {
    let error = merge_expected_size(Some(10), Some(20)).expect_err("must reject");
    assert_eq!(error.code(), ErrorCode::ProxyUpstreamInvalid);
    assert_eq!(merge_expected_size(Some(10), None).unwrap(), Some(10));
    assert_eq!(merge_expected_size(None, Some(20)).unwrap(), Some(20));
}

#[test]
fn status_mapping_distinguishes_not_found() {
    assert_eq!(status_error(404).code(), ErrorCode::ArtifactFileNotFound);
    assert_eq!(status_error(500).code(), ErrorCode::ProxyUpstreamError);
}

#[test]
fn retryable_statuses_are_detected() {
    assert!(is_retryable(&status_error(503)));
    assert!(is_retryable(&status_error(429)));
    assert!(!is_retryable(&status_error(400)));
    assert!(!is_retryable(&status_error(404)));
}

fn sample_result(from_upstream: bool) -> ProxyFetchResult {
    ProxyFetchResult {
        stored: StoredObject::new("cargo/proxy-cache/demo.crate", 4, "abcd")
            .expect("stored object"),
        fetched_from_upstream: from_upstream,
        domain_registration_required: from_upstream,
    }
}

#[tokio::test]
async fn waiter_receives_leader_result_without_holding_lock() {
    let registry = Arc::new(FlightRegistry::default());
    let leader = match registry.join("key-a") {
        FlightJoin::Leader(leader) => leader,
        FlightJoin::Waiter(_) => panic!("首次加入必须成为领头者"),
    };
    let waiter = match registry.join("key-a") {
        FlightJoin::Waiter(waiter) => waiter,
        FlightJoin::Leader(_) => panic!("进行中的键必须交给等待者"),
    };
    // 等待者只等待结果：领头者发布前它仍在等待，不影响其他键。
    let waiting = tokio::time::timeout(Duration::from_millis(50), waiter.wait()).await;
    assert!(waiting.is_err(), "未发布结果时等待者应继续等待");

    let waiter = match registry.join("key-a") {
        FlightJoin::Waiter(waiter) => waiter,
        FlightJoin::Leader(_) => panic!("进行中的键必须交给等待者"),
    };
    let published = Ok(sample_result(true));
    leader.finish(&published);
    let outcome = tokio::time::timeout(Duration::from_millis(500), waiter.wait())
        .await
        .expect("领头者完成后等待者必须被唤醒");
    match outcome {
        FlightOutcome::Done(Ok(result)) => assert_eq!(result, sample_result(true)),
        _ => panic!("等待者必须拿到领头者的成功结果"),
    }
    assert!(
        !registry
            .entries
            .lock()
            .expect("flights lock poisoned")
            .contains_key("key-a"),
        "完成登记必须注销，避免无界累积"
    );
}

#[tokio::test]
async fn failed_flight_is_cleaned_and_waiters_unblocked() {
    let registry = Arc::new(FlightRegistry::default());
    let leader = match registry.join("key-b") {
        FlightJoin::Leader(leader) => leader,
        FlightJoin::Waiter(_) => panic!("首次加入必须成为领头者"),
    };
    let waiter = match registry.join("key-b") {
        FlightJoin::Waiter(waiter) => waiter,
        FlightJoin::Leader(_) => panic!("进行中的键必须交给等待者"),
    };
    let failed = Err(AppError::with_message(
        ErrorCode::ProxyUpstreamError,
        "上游失败",
    ));
    leader.finish(&failed);
    match waiter.wait().await {
        FlightOutcome::Done(Err(error)) => {
            let error = error.into_error();
            assert_eq!(error.code(), ErrorCode::ProxyUpstreamError);
            assert_eq!(error.message(), "上游失败");
        }
        _ => panic!("等待者必须拿到领头者的失败结果"),
    }
    assert!(
        !registry
            .entries
            .lock()
            .expect("flights lock poisoned")
            .contains_key("key-b"),
        "失败后登记必须清理"
    );
    // 清理后下一次加入者成为新的领头者，不会被旧登记永久卡住。
    assert!(matches!(registry.join("key-b"), FlightJoin::Leader(_)));
}

#[tokio::test]
async fn dropped_leader_releases_waiters() {
    let registry = Arc::new(FlightRegistry::default());
    let leader = match registry.join("key-c") {
        FlightJoin::Leader(leader) => leader,
        FlightJoin::Waiter(_) => panic!("首次加入必须成为领头者"),
    };
    let waiter = match registry.join("key-c") {
        FlightJoin::Waiter(waiter) => waiter,
        FlightJoin::Leader(_) => panic!("进行中的键必须交给等待者"),
    };
    drop(leader);
    let outcome = tokio::time::timeout(Duration::from_millis(500), waiter.wait())
        .await
        .expect("领头者被丢弃后等待者必须被唤醒");
    assert!(matches!(outcome, FlightOutcome::Abandoned));
    assert!(
        !registry
            .entries
            .lock()
            .expect("flights lock poisoned")
            .contains_key("key-c"),
        "取消后登记必须清理"
    );
    assert!(matches!(registry.join("key-c"), FlightJoin::Leader(_)));
}
