// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use tokio::sync::watch;

/// The authorization lifetime of one load, not of one Wasm store: every
/// capability the generation holds (media, providers, routes, imports)
/// checks this one flag, so retiring it revokes them all at once.
#[derive(Clone)]
pub(crate) struct Activation(Arc<watch::Sender<bool>>);

impl Default for Activation {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new(true)))
    }
}

impl Activation {
    /// Whether this generation can start new privileged work.
    pub(crate) fn is_live(&self) -> bool {
        *self.0.borrow()
    }

    /// Close admission without waiting for already admitted work to drain.
    pub(crate) fn retire(&self) {
        self.0.send_replace(false);
    }

    /// Watch for retirement: `wait_for(|live| !*live)` resolves once retired.
    pub(crate) fn subscribe(&self) -> watch::Receiver<bool> {
        self.0.subscribe()
    }

    /// Whether both handles name the same load.
    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
