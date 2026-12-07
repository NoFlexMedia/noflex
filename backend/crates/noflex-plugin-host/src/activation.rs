// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Shared authorization lifetime of one load, not of one Wasm store.
#[derive(Clone)]
pub(crate) struct Activation(Arc<AtomicBool>);

impl Default for Activation {
    fn default() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }
}

impl Activation {
    /// Whether this generation can start new privileged work.
    pub(crate) fn is_live(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    /// Close admission without waiting for already admitted work to drain.
    pub(crate) fn retire(&self) {
        self.0.store(false, Ordering::Release);
    }
}
