//! 单飞表：相同回源键的并发请求只让领头者回源，其余等待结果。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cratestack_common::{AppError, ErrorCode};
use tokio::sync::watch;

use super::ProxyFetchResult;

/// 单飞表：键为回源键（命名空间、仓库与缓存键），值是该键正在进行的回源。
#[derive(Default)]
pub(super) struct FlightRegistry {
    pub(super) entries: Arc<Mutex<HashMap<String, Arc<Flight>>>>,
}

impl FlightRegistry {
    /// 加入一次回源：无人进行时成为领头者，否则成为等待者。
    pub(super) fn join(&self, key: &str) -> FlightJoin {
        let mut entries = lock_flights(&self.entries);
        if let Some(flight) = entries.get(key) {
            return FlightJoin::Waiter(flight.subscribe());
        }
        let flight = Arc::new(Flight::new());
        entries.insert(key.to_owned(), Arc::clone(&flight));
        FlightJoin::Leader(FlightLeader {
            entries: Arc::clone(&self.entries),
            key: key.to_owned(),
            flight,
            finished: false,
        })
    }
}

/// 加入单飞的结果：领头者负责回源并在完成后发布结果，等待者只等待结果可用。
pub(super) enum FlightJoin {
    Leader(FlightLeader),
    Waiter(FlightWaiter),
}

/// 一次在飞回源：通过 watch 通道向所有等待者广播最终结果。
pub(super) struct Flight {
    sender: watch::Sender<Option<FlightOutcome>>,
}

impl Flight {
    fn new() -> Self {
        Self {
            sender: watch::channel(None).0,
        }
    }

    fn subscribe(&self) -> FlightWaiter {
        FlightWaiter {
            receiver: self.sender.subscribe(),
        }
    }

    fn publish(&self, outcome: FlightOutcome) {
        self.sender.send_replace(Some(outcome));
    }
}

/// 等待同 key 领头者结果的句柄；不持有任何锁，可随时取消。
pub(super) struct FlightWaiter {
    receiver: watch::Receiver<Option<FlightOutcome>>,
}

impl FlightWaiter {
    /// 等待领头者发布结果；领头者在发布前被丢弃时返回 Abandoned。
    pub(super) async fn wait(mut self) -> FlightOutcome {
        loop {
            let current = self.receiver.borrow_and_update().clone();
            if let Some(outcome) = current {
                return outcome;
            }
            if self.receiver.changed().await.is_err() {
                return FlightOutcome::Abandoned;
            }
        }
    }
}

/// 领头者的守卫：完成时发布结果并注销登记；被丢弃（取消、panic）时也要注销
/// 登记并唤醒等待者，避免其他调用永久悬挂。
pub(super) struct FlightLeader {
    entries: Arc<Mutex<HashMap<String, Arc<Flight>>>>,
    key: String,
    flight: Arc<Flight>,
    finished: bool,
}

impl FlightLeader {
    pub(super) fn finish(mut self, result: &Result<ProxyFetchResult, AppError>) {
        let outcome = match result {
            Ok(value) => FlightOutcome::Done(Ok(value.clone())),
            Err(error) => FlightOutcome::Done(Err(FlightError::from_error(error))),
        };
        self.flight.publish(outcome);
        self.remove_entry();
        self.finished = true;
    }

    /// 仅当登记仍指向本次回源时删除，避免误删后来者。
    fn remove_entry(&mut self) {
        let mut entries = lock_flights(&self.entries);
        if entries
            .get(&self.key)
            .is_some_and(|current| Arc::ptr_eq(current, &self.flight))
        {
            entries.remove(&self.key);
        }
    }
}

impl Drop for FlightLeader {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.remove_entry();
        self.flight.publish(FlightOutcome::Abandoned);
    }
}

/// 单飞结果：成功结果可直接克隆；失败结果只保留对外可见的错误码与提示语。
#[derive(Clone)]
pub(super) enum FlightOutcome {
    Done(Result<ProxyFetchResult, FlightError>),
    Abandoned,
}

/// 可克隆的错误快照。
#[derive(Clone)]
pub(super) struct FlightError {
    code: ErrorCode,
    message: String,
}

impl FlightError {
    fn from_error(error: &AppError) -> Self {
        Self {
            code: error.code(),
            message: error.message().to_owned(),
        }
    }

    pub(super) fn into_error(self) -> AppError {
        AppError::with_message(self.code, self.message)
    }
}

fn lock_flights(
    entries: &Mutex<HashMap<String, Arc<Flight>>>,
) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Flight>>> {
    match entries.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// 单飞键：命名空间码、仓库编码与缓存键。
pub(super) fn flight_key(request: &super::ProxyCacheRequest) -> String {
    format!(
        "{}|{}|{}",
        request.namespace.code(),
        request.repository_code,
        request.cache_key()
    )
}
