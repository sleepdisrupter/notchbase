//! How long things wait: how long a held prompt waits for you is each agent's own (see the registry), and the hook's
//! timeout and patience follow from it.

use std::time::Duration;

use super::provider::Provider;

const HOOK_GRACE: Duration = Duration::from_secs(60);

pub(super) const FINISHED_TTL: Duration = Duration::from_secs(10 * 60);
pub(super) const ATTENTION_TTL: Duration = Duration::from_secs(15 * 60);
pub(super) const NOTE_TTL: Duration = Duration::from_secs(30 * 60);

pub(super) fn hold(provider: Provider, in_agent: bool) -> Duration {
    provider.hold(in_agent)
}

/// The hook's timeout in the agent's config: the hold plus a minute, so we always answer first.
pub(super) fn hook_timeout_secs(provider: Provider) -> u64 {
    (hold(provider, false) + HOOK_GRACE).as_secs()
}

/// How long the hook client waits for an answer, a little past the longest hold of any agent.
pub(super) fn patience() -> Duration {
    let longest = Provider::all().map(|provider| hold(provider, false).max(hold(provider, true))).max();
    longest.unwrap_or_default() + HOOK_GRACE * 2
}
