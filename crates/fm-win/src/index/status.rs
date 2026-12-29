//! 目前狀態與訂閱者。

use std::sync::{Mutex, PoisonError};

use async_channel::{Receiver, Sender};
use fm_core::search::IndexStatus;

pub(super) struct Hub {
    state: Mutex<(IndexStatus, Vec<Sender<IndexStatus>>)>,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            state: Mutex::new((IndexStatus::Off, Vec::new())),
        }
    }
}

impl Hub {
    pub(super) fn subscribe(&self) -> Receiver<IndexStatus> {
        let (sender, receiver) = async_channel::unbounded();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = sender.try_send(state.0.clone());
        state.1.push(sender);
        receiver
    }

    /// 有變才送；節流由呼叫端負責。
    pub(super) fn publish(&self, status: IndexStatus) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.0 != status {
            state.0 = status.clone();
            state.1.retain(|s| s.try_send(status.clone()).is_ok());
        }
    }
}
