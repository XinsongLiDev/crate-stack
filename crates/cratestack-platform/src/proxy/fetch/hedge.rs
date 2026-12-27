//! 小文本与索引回源的并行竞速（hedge）辅助。

use std::future::Future;
use std::time::Duration;

use cratestack_common::AppError;

/// 一次已成功完成的尝试。
pub(super) struct AttemptSuccess<T> {
    pub(super) value: T,
    pub(super) elapsed: Duration,
}

/// 一次失败的尝试，保留耗时用于日志与指标。
pub(super) struct AttemptFailure {
    pub(super) error: AppError,
    pub(super) elapsed: Duration,
}

/// 竞速结果：`winner` 为 `(尝试位置, 成功结果)`，`failures` 只包含已完成的失败尝试。
pub(super) struct HedgeRace<T> {
    pub(super) winner: Option<(usize, AttemptSuccess<T>)>,
    pub(super) failures: Vec<(usize, AttemptFailure)>,
}

/// 单端点尝试，不做竞速。
pub(super) async fn race_single<F, T>(primary: F) -> HedgeRace<T>
where
    F: Future<Output = Result<AttemptSuccess<T>, AttemptFailure>>,
{
    match primary.await {
        Ok(success) => HedgeRace {
            winner: Some((0, success)),
            failures: Vec::new(),
        },
        Err(failure) => HedgeRace {
            winner: None,
            failures: vec![(0, failure)],
        },
    }
}

/// 双端点竞速：首选端点先启动；超过 `delay` 仍未完成（或快速失败）时启动备用端点。
pub(super) async fn race_pair<F0, F1, T>(
    primary: F0,
    secondary: F1,
    delay: Duration,
) -> HedgeRace<T>
where
    F0: Future<Output = Result<AttemptSuccess<T>, AttemptFailure>>,
    F1: Future<Output = Result<AttemptSuccess<T>, AttemptFailure>>,
{
    let mut primary = std::pin::pin!(primary);
    let mut secondary = std::pin::pin!(secondary);
    let mut failures = Vec::new();
    if !delay.is_zero() {
        let timer = tokio::time::sleep(delay);
        tokio::pin!(timer);
        tokio::select! {
            result = primary.as_mut() => match result {
                Ok(success) => {
                    return HedgeRace {
                        winner: Some((0, success)),
                        failures,
                    };
                }
                Err(failure) => {
                    failures.push((0, failure));
                    return match secondary.as_mut().await {
                        Ok(success) => HedgeRace {
                            winner: Some((1, success)),
                            failures,
                        },
                        Err(failure) => {
                            failures.push((1, failure));
                            HedgeRace {
                                winner: None,
                                failures,
                            }
                        }
                    };
                }
            },
            _ = &mut timer => {}
        }
    }
    let mut primary_done = false;
    let mut secondary_done = false;
    loop {
        if primary_done && secondary_done {
            break;
        }
        tokio::select! {
            result = primary.as_mut(), if !primary_done => {
                primary_done = true;
                match result {
                    Ok(success) => {
                        return HedgeRace {
                            winner: Some((0, success)),
                            failures,
                        };
                    }
                    Err(failure) => failures.push((0, failure)),
                }
            }
            result = secondary.as_mut(), if !secondary_done => {
                secondary_done = true;
                match result {
                    Ok(success) => {
                        return HedgeRace {
                            winner: Some((1, success)),
                            failures,
                        };
                    }
                    Err(failure) => failures.push((1, failure)),
                }
            }
        }
    }
    HedgeRace {
        winner: None,
        failures,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use cratestack_common::ErrorCode;

    use super::*;

    fn failure() -> AttemptFailure {
        AttemptFailure {
            error: AppError::with_message(ErrorCode::ProxyUpstreamError, "boom"),
            elapsed: Duration::from_millis(1),
        }
    }

    #[tokio::test]
    async fn slow_primary_triggers_backup_and_backup_wins() {
        let primary = async {
            tokio::time::sleep(Duration::from_millis(120)).await;
            Ok(AttemptSuccess {
                value: "primary",
                elapsed: Duration::from_millis(120),
            })
        };
        let secondary = async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            Ok(AttemptSuccess {
                value: "secondary",
                elapsed: Duration::from_millis(5),
            })
        };
        let race = race_pair(primary, secondary, Duration::from_millis(15)).await;
        let (winner, success) = match race.winner {
            Some((position, success)) => (position, success),
            None => panic!("必须产生胜者"),
        };
        assert_eq!(winner, 1);
        assert_eq!(success.value, "secondary");
        assert!(race.failures.is_empty());
    }

    #[tokio::test]
    async fn fast_primary_never_starts_backup() {
        let started = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&started);
        let primary = async {
            Ok(AttemptSuccess {
                value: "primary",
                elapsed: Duration::from_millis(1),
            })
        };
        let secondary = async move {
            flag.store(true, Ordering::SeqCst);
            Ok(AttemptSuccess {
                value: "secondary",
                elapsed: Duration::from_millis(1),
            })
        };
        let race = race_pair(primary, secondary, Duration::from_millis(30)).await;
        let (winner, success) = match race.winner {
            Some((position, success)) => (position, success),
            None => panic!("必须产生胜者"),
        };
        assert_eq!(winner, 0);
        assert_eq!(success.value, "primary");
        assert!(!started.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn immediate_primary_failure_starts_backup() {
        let primary = async { Err(failure()) };
        let secondary = async {
            Ok(AttemptSuccess {
                value: "secondary",
                elapsed: Duration::from_millis(2),
            })
        };
        let race = race_pair(primary, secondary, Duration::from_millis(30)).await;
        let (winner, success) = match race.winner {
            Some((position, success)) => (position, success),
            None => panic!("必须产生胜者"),
        };
        assert_eq!(winner, 1);
        assert_eq!(success.value, "secondary");
        assert_eq!(race.failures.len(), 1);
        assert_eq!(race.failures[0].0, 0);
    }

    #[tokio::test]
    async fn both_fail_collects_every_failure() {
        let primary = async { Err(failure()) };
        let secondary = async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            Err(failure())
        };
        let race: HedgeRace<()> = race_pair(primary, secondary, Duration::from_millis(30)).await;
        assert!(race.winner.is_none());
        assert_eq!(race.failures.len(), 2);
    }
}
