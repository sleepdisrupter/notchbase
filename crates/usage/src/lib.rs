//! Plan usage for the agents notchbase watches: how much of each limit is used and when it resets. Claude and
//! ChatGPT (Codex) have their own readers; Gemini and Copilot read their account services through `Remote`. All of
//! them are event-driven: a reader sleeps until the Stats page opens, an agent's turn ends or the user asks, and
//! calls `Wake` when something new is in. `UsageSource` is the one shape the Stats page lists. Shared with the dock.

pub mod claude;
pub mod codex;
mod copilot;
mod gemini;
mod http;
mod remote;
mod schedule;
mod source;
mod watch;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub use claude::{Claude, PlanUsage, USAGE_STALE_AFTER, UsageWindow};
pub use codex::Codex;
pub use remote::Remote;
pub use source::{Amount, FIVE_HOURS, KNOWN, Known, State, Support, UsageSource, WEEK, Window, known};

/// Called from a reader's thread when it has something new.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The readers for the agents whose usage comes from an account service. Each stays asleep until it's switched on.
pub fn remotes(wake: &Wake) -> Vec<Remote> {
    vec![
        Remote::new(gemini::source(), gemini::Gemini::system(), Arc::clone(wake)),
        Remote::new(copilot::source(), copilot::Copilot::system(), Arc::clone(wake)),
    ]
}

/// Locks a mutex, and still hands it over if a thread panicked holding it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Days from 1970-01-01, after Howard Hinnant's days_from_civil.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
