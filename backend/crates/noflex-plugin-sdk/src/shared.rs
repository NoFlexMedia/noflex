// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::{Mutex, OnceLock, PoisonError};

/// State one plugin instance keeps across its calls, held in a `static`.
///
/// On `wasm32-wasip3` each export call runs on a component-model thread of
/// its own, and so gets its own `thread_local!`s: one holds state for a
/// single call, and a pacer or cache kept in one silently does nothing.
/// Keep whatever calls share in a `static Shared` instead.
///
/// The value is built by `init` on first use. The instance is
/// single-threaded and `f` can't `.await`, so no other call runs inside
/// [`Shared::with`] and it never waits.
///
/// ```
/// # use noflex_plugin_sdk::Shared;
/// static TOKEN: Shared<Option<String>> = Shared::new(|| None);
///
/// TOKEN.with(|token| *token = Some("secret".into()));
/// assert_eq!(TOKEN.with(|token| token.clone()).as_deref(), Some("secret"));
/// ```
pub struct Shared<T> {
    cell: OnceLock<Mutex<T>>,
    init: fn() -> T,
}

impl<T> Shared<T> {
    pub const fn new(init: fn() -> T) -> Self {
        Self {
            cell: OnceLock::new(),
            init,
        }
    }

    /// Run `f` with the value, building it first if this is its first use.
    ///
    /// # Panics
    ///
    /// If `f` calls `with` on the same `Shared`, as a nested `RefCell`
    /// borrow would (off the guest, it deadlocks instead).
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mutex = self.cell.get_or_init(|| Mutex::new((self.init)()));
        // A panic traps the whole instance, so a poisoned value is never
        // seen by a later call.
        let mut value = mutex.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut value)
    }
}
