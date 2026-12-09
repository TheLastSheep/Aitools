//! Run-scoped, single-use approval identities and cancellation-safe leases (`SPEC-007-R7a`).
//!
//! A trusted host binds its verified caller to a [`HitlRun`], then keeps each
//! [`HitlRegistration`] alive while awaiting its decision. IDs are random, in-memory
//! correlation values, not authentication credentials or persistent session grants.
//! [`HitlResolution`] remains the planner's wire type.
//!
//! # Lifecycle
//!
//! Dropping a registration removes only its own approval; dropping a run removes all
//! of that run's approvals, even if registrations outlive it. Neither lease is cloneable.
//! Keep the run inside the outer execution future so cancellation drops it as well.
//! Cleanup does not undo a decision already delivered or any external tool effects.
//!
//! No timer task is spawned: callers must wrap the borrowed receiver in a timeout and
//! drop the registration on timeout/error. Resolution checks the original deadline,
//! and [`HitlBroker::has_pending`] also prunes expired or closed channels. Borrowing
//! a receiver in a timeout does not itself drop the registration.
//!
//! Broker operations panic on a poisoned mutex; destructors perform best-effort
//! cleanup without panicking on poison. Leaking a lease bypasses its RAII cleanup.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aitools_core::RiskTier;
use tokio::sync::oneshot;
use tokio::time::Instant;
use uuid::Uuid;

use crate::planner::HitlResolution;

/// Coordinates approval channels without allowing node names to identify a decision.
#[derive(Debug, Default)]
pub struct HitlBroker {
    pending: Mutex<HashMap<String, PendingApproval>>,
}

#[derive(Debug)]
struct PendingApproval {
    owner: String,
    run_id: String,
    node_id: String,
    risk_tier: RiskTier,
    deadline: Instant,
    sender: oneshot::Sender<HitlResolution>,
}

impl PendingApproval {
    fn is_live(&self, now: Instant) -> bool {
        now < self.deadline && !self.sender.is_closed()
    }
}

impl HitlBroker {
    /// Creates an empty broker; equivalent to [`Self::default`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a uniquely owned run bound to the host-verified caller identity.
    ///
    /// The caller must supply the authenticated owner, not an untrusted payload field.
    /// The returned run owns a broker reference and a fresh random UUID; its ownership
    /// is the only way to register approvals, so arbitrary run IDs cannot register.
    ///
    /// # Panics
    ///
    /// Panics if the UUID generator cannot obtain randomness from the operating system.
    pub fn begin_run(self: &Arc<Self>, owner: &str) -> HitlRun {
        HitlRun {
            broker: Arc::clone(self),
            id: Uuid::new_v4().to_string(),
            owner: owner.to_owned(),
        }
    }

    /// Delivers one decision only when all four identity fields match a live approval.
    ///
    /// Returns `false` for a mismatch or previously consumed ID without consuming any
    /// registration. An exact but expired/closed registration is removed and returns
    /// `false`. A live Tier-2 `ApproveSession` returns `false` without consuming it,
    /// allowing a later `ApproveOnce` or `Deny`. A receiver closing during delivery also
    /// returns `false`; `true` means delivery, not that the tool has executed.
    ///
    /// # Panics
    ///
    /// Panics if the broker mutex is poisoned.
    pub fn resolve(
        &self,
        owner: &str,
        run_id: &str,
        node_id: &str,
        approval_id: &str,
        resolution: HitlResolution,
    ) -> bool {
        let mut pending = self.pending.lock().expect("approval broker mutex poisoned");
        let Some(approval) = pending.get(approval_id) else {
            return false;
        };
        if approval.owner != owner || approval.run_id != run_id || approval.node_id != node_id {
            return false;
        }
        if !approval.is_live(Instant::now()) {
            pending.remove(approval_id);
            return false;
        }
        if approval.risk_tier == RiskTier::Tier2DestructiveOrExternal
            && resolution == HitlResolution::ApproveSession
        {
            return false;
        }
        pending
            .remove(approval_id)
            .is_some_and(|approval| approval.sender.send(resolution).is_ok())
    }

    /// Reports whether any live approval remains, pruning expired and closed channels.
    ///
    /// This is a synchronized snapshot for focus policy, not a reservation: another
    /// thread can register or resolve immediately afterwards. No separate global flag
    /// is required. Pruning closes the corresponding receivers without a decision.
    ///
    /// # Panics
    ///
    /// Panics if the broker mutex is poisoned.
    #[must_use]
    pub fn has_pending(&self) -> bool {
        self.live_approvals_probe() != 0
    }

    /// Counts live approvals after pruning expired and closed channels.
    ///
    /// Test-only observability for the one-card-at-a-time invariant (`SPEC-011-R5`); the
    /// shipped host API needs only [`Self::has_pending`], so no count is exposed there.
    ///
    /// # Panics
    ///
    /// Panics if the broker mutex is poisoned.
    #[cfg(test)]
    pub(crate) fn live_approvals(&self) -> usize {
        self.live_approvals_probe()
    }

    fn live_approvals_probe(&self) -> usize {
        let mut pending = self.pending.lock().expect("approval broker mutex poisoned");
        let now = Instant::now();
        pending.retain(|_, approval| approval.is_live(now));
        pending.len()
    }
}

/// Owns a run's registration authority and removes its pending approvals on drop.
///
/// Not cloneable: borrowing this handle does not create another owner whose drop could
/// prematurely end the run. Registrations may outlive it, but cannot keep a run open.
#[derive(Debug)]
#[must_use = "dropping the run cancels all of its pending approvals"]
pub struct HitlRun {
    broker: Arc<HitlBroker>,
    id: String,
    owner: String,
}

impl HitlRun {
    /// Returns this run's random correlation ID, unrelated to node IDs or trace IDs.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Registers an independent approval, even when this run already has the same node.
    ///
    /// Each call gets a fresh random approval ID and its own receiver. The deadline is
    /// measured from this call using Tokio's clock and is never extended by replies.
    /// A zero timeout or an unrepresentably large timeout expires immediately (fail
    /// closed). No runtime task is started; callers own the timeout and lease lifetime.
    ///
    /// # Panics
    ///
    /// Panics if the broker mutex is poisoned or the UUID generator cannot obtain
    /// randomness from the operating system.
    pub fn register(
        &self,
        node_id: &str,
        risk_tier: RiskTier,
        timeout: Duration,
    ) -> HitlRegistration {
        let now = Instant::now();
        let deadline = now.checked_add(timeout).unwrap_or(now);
        let (sender, receiver) = oneshot::channel();
        let mut pending = self
            .broker
            .pending
            .lock()
            .expect("approval broker mutex poisoned");
        // Even a UUID collision must not replace a live sender.
        let approval_id = loop {
            let id = Uuid::new_v4().to_string();
            if !pending.contains_key(&id) {
                break id;
            }
        };
        pending.insert(
            approval_id.clone(),
            PendingApproval {
                owner: self.owner.clone(),
                run_id: self.id.clone(),
                node_id: node_id.to_owned(),
                risk_tier,
                deadline,
                sender,
            },
        );
        HitlRegistration {
            broker: Arc::clone(&self.broker),
            approval_id,
            receiver,
        }
    }
}

impl Drop for HitlRun {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.broker.pending.lock() {
            pending.retain(|_, approval| approval.run_id != self.id);
        }
    }
}

/// Owns one receiver and removes only its approval ID on drop, never a newer lease.
#[derive(Debug)]
#[must_use = "dropping the registration cancels its pending approval"]
pub struct HitlRegistration {
    broker: Arc<HitlBroker>,
    approval_id: String,
    receiver: oneshot::Receiver<HitlResolution>,
}

impl HitlRegistration {
    /// Returns the single-use approval ID to include in the host's approval event.
    #[must_use]
    pub fn approval_id(&self) -> &str {
        &self.approval_id
    }

    /// Borrows the decision receiver without transferring the cleanup lease.
    ///
    /// Pass this borrow to a timeout/select, then drop the registration on completion,
    /// error or cancellation. A dropped run closes the receiver without a decision.
    pub fn receiver_mut(&mut self) -> &mut oneshot::Receiver<HitlResolution> {
        &mut self.receiver
    }
}

impl Drop for HitlRegistration {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.broker.pending.lock() {
            pending.remove(&self.approval_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{self, Future};
    use std::task::Poll;
    use tokio::sync::oneshot::error::TryRecvError;

    const OWNER: &str = "launcher";
    const NODE: &str = "shared-node";
    const TIMEOUT: Duration = Duration::from_secs(60);
    const TIER: RiskTier = RiskTier::Tier1StateMutating;

    #[test]
    fn spec_007_r7a_same_node_registration_preserves_first_receiver() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut first = run.register(NODE, TIER, TIMEOUT);
        let mut second = run.register(NODE, TIER, TIMEOUT);

        assert_ne!(first.approval_id(), second.approval_id());
        assert_eq!(
            first.receiver_mut().try_recv(),
            Err(TryRecvError::Empty),
            "registering another same-name node must not close the first approval receiver"
        );
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            second.approval_id(),
            HitlResolution::Deny
        ));
        assert_eq!(second.receiver_mut().try_recv(), Ok(HitlResolution::Deny));
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            first.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(
            first.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveOnce)
        );
        assert!(!broker.has_pending());
    }

    #[tokio::test(start_paused = true)]
    async fn spec_007_r7a_stale_resolution_cannot_approve_replacement() {
        let broker = Arc::new(HitlBroker::new());
        let run = broker.begin_run(OWNER);
        let mut old = run.register(NODE, TIER, Duration::from_secs(1));
        let old_id = old.approval_id().to_owned();
        assert!(
            tokio::time::timeout(Duration::from_secs(1), old.receiver_mut())
                .await
                .is_err()
        );
        drop(old);
        let mut replacement = run.register(NODE, TIER, TIMEOUT);

        let accepted = broker.resolve(OWNER, run.id(), NODE, &old_id, HitlResolution::ApproveOnce);
        let replacement_result = replacement.receiver_mut().try_recv();
        assert!(
            !accepted,
            "stale reply was accepted={accepted}; replacement received {replacement_result:?}"
        );
        assert_eq!(replacement_result, Err(TryRecvError::Empty));
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            replacement.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(
            replacement.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveOnce)
        );
    }

    #[test]
    fn spec_007_r7a_two_runs_same_node_are_independent() {
        let broker = Arc::new(HitlBroker::default());
        let first_run = broker.begin_run(OWNER);
        let second_run = broker.begin_run(OWNER);
        let mut first = first_run.register(NODE, TIER, TIMEOUT);
        let mut second = second_run.register(NODE, TIER, TIMEOUT);
        assert_ne!(first_run.id(), second_run.id());
        assert_ne!(first.approval_id(), second.approval_id());

        assert!(broker.resolve(
            OWNER,
            second_run.id(),
            NODE,
            second.approval_id(),
            HitlResolution::Deny
        ));
        assert_eq!(second.receiver_mut().try_recv(), Ok(HitlResolution::Deny));
        assert_eq!(first.receiver_mut().try_recv(), Err(TryRecvError::Empty));
        assert!(broker.has_pending());
        assert!(broker.resolve(
            OWNER,
            first_run.id(),
            NODE,
            first.approval_id(),
            HitlResolution::ApproveSession
        ));
        assert_eq!(
            first.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveSession)
        );
        assert!(!broker.has_pending());
    }

    #[test]
    fn spec_007_r7a_mixed_identity_does_not_consume_either_approval() {
        let broker = Arc::new(HitlBroker::default());
        let first_run = broker.begin_run(OWNER);
        let second_run = broker.begin_run("other-owner");
        let mut first = first_run.register(NODE, TIER, TIMEOUT);
        let mut second = second_run.register("other-node", TIER, TIMEOUT);
        let cases = [
            ("other-owner", first_run.id(), NODE, first.approval_id()),
            (OWNER, second_run.id(), NODE, first.approval_id()),
            (OWNER, first_run.id(), "other-node", first.approval_id()),
            (OWNER, first_run.id(), NODE, second.approval_id()),
            (OWNER, "nonexistent-run", NODE, first.approval_id()),
            (OWNER, first_run.id(), NODE, "nonexistent-approval"),
            ("", first_run.id(), NODE, first.approval_id()),
        ];
        for (owner, run_id, node_id, approval_id) in cases {
            assert!(
                !broker.resolve(owner, run_id, node_id, approval_id, HitlResolution::Deny),
                "mixed identity must be rejected: {owner}/{run_id}/{node_id}/{approval_id}"
            );
        }
        assert_eq!(first.receiver_mut().try_recv(), Err(TryRecvError::Empty));
        assert_eq!(second.receiver_mut().try_recv(), Err(TryRecvError::Empty));
        assert!(broker.resolve(
            OWNER,
            first_run.id(),
            NODE,
            first.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert!(broker.resolve(
            "other-owner",
            second_run.id(),
            "other-node",
            second.approval_id(),
            HitlResolution::Deny
        ));
        assert_eq!(
            first.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveOnce)
        );
        assert_eq!(second.receiver_mut().try_recv(), Ok(HitlResolution::Deny));
    }

    #[test]
    fn spec_007_r7a_duplicate_resolution_is_false() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut registration = run.register(NODE, TIER, TIMEOUT);
        for (resolution, expected) in [
            (HitlResolution::Deny, true),
            (HitlResolution::ApproveOnce, false),
            (HitlResolution::ApproveSession, false),
            (HitlResolution::Deny, false),
        ] {
            assert_eq!(
                broker.resolve(
                    OWNER,
                    run.id(),
                    NODE,
                    registration.approval_id(),
                    resolution
                ),
                expected,
                "decision {resolution:?} must respect single-use identity"
            );
        }
        assert_eq!(
            registration.receiver_mut().try_recv(),
            Ok(HitlResolution::Deny)
        );
        assert!(!broker.has_pending());
    }

    #[tokio::test(start_paused = true)]
    async fn spec_007_r7a_deadline_rejects_at_boundary_without_receiver_drop() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut expired = run.register(NODE, TIER, TIMEOUT);
        tokio::time::advance(TIMEOUT - Duration::from_secs(1)).await;
        assert!(broker.has_pending());
        let mut live = run.register(NODE, TIER, TIMEOUT);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!broker.resolve(
            OWNER,
            run.id(),
            NODE,
            expired.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(expired.receiver_mut().try_recv(), Err(TryRecvError::Closed));
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            live.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(
            live.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveOnce)
        );
        assert!(!broker.has_pending());
    }

    #[tokio::test(start_paused = true)]
    async fn spec_007_r7a_has_pending_prunes_expired_and_closed_channels() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut expired = run.register(NODE, TIER, TIMEOUT);
        let mut closed = run.register("closed", TIER, TIMEOUT * 2);
        closed.receiver_mut().close();
        tokio::time::advance(TIMEOUT).await;
        assert!(!broker.has_pending());
        assert!(broker.pending.lock().unwrap().is_empty());
        assert_eq!(expired.receiver_mut().try_recv(), Err(TryRecvError::Closed));
        assert_eq!(closed.receiver_mut().try_recv(), Err(TryRecvError::Closed));
    }

    #[test]
    fn spec_007_r7a_closed_receiver_is_removed_and_cannot_approve_replacement() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut old = run.register(NODE, TIER, TIMEOUT);
        old.receiver_mut().close();
        let mut replacement = run.register(NODE, TIER, TIMEOUT);
        assert!(!broker.resolve(
            OWNER,
            run.id(),
            NODE,
            old.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(broker.pending.lock().unwrap().len(), 1);
        drop(old);
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            replacement.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(
            replacement.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveOnce)
        );
    }

    #[test]
    fn spec_007_r7a_registration_drop_removes_only_its_approval() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let old = run.register(NODE, TIER, TIMEOUT);
        let old_id = old.approval_id().to_owned();
        let mut live = run.register(NODE, TIER, TIMEOUT);
        drop(old);
        assert_eq!(broker.pending.lock().unwrap().len(), 1);
        assert!(!broker.resolve(OWNER, run.id(), NODE, &old_id, HitlResolution::ApproveOnce));
        assert!(broker.has_pending());
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            live.approval_id(),
            HitlResolution::Deny
        ));
        assert_eq!(live.receiver_mut().try_recv(), Ok(HitlResolution::Deny));
        assert!(!broker.has_pending());
    }

    #[test]
    fn spec_007_r7a_run_drop_closes_all_its_receivers_only() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let other_run = broker.begin_run(OWNER);
        let run_id = run.id().to_owned();
        let mut first = run.register(NODE, TIER, TIMEOUT);
        let mut second = run.register("second-node", TIER, TIMEOUT);
        let mut unrelated = other_run.register(NODE, TIER, TIMEOUT);
        drop(run);
        assert_eq!(broker.pending.lock().unwrap().len(), 1);
        assert_eq!(first.receiver_mut().try_recv(), Err(TryRecvError::Closed));
        assert_eq!(second.receiver_mut().try_recv(), Err(TryRecvError::Closed));
        assert!(!broker.resolve(
            OWNER,
            &run_id,
            NODE,
            first.approval_id(),
            HitlResolution::ApproveOnce
        ));
        drop(first);
        drop(second);
        assert!(broker.resolve(
            OWNER,
            other_run.id(),
            NODE,
            unrelated.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(
            unrelated.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveOnce)
        );
        assert!(!broker.has_pending());
    }

    #[test]
    fn spec_007_r7a_resolved_old_lease_drop_preserves_new_registration() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut old = run.register(NODE, TIER, TIMEOUT);
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            old.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(
            old.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveOnce)
        );
        let mut new = run.register(NODE, TIER, TIMEOUT);
        assert_ne!(old.approval_id(), new.approval_id());
        drop(old);
        assert!(broker.has_pending());
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            new.approval_id(),
            HitlResolution::Deny
        ));
        assert_eq!(new.receiver_mut().try_recv(), Ok(HitlResolution::Deny));
    }

    #[test]
    fn spec_007_r7a_tier2_session_rejection_preserves_once_approval() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut registration = run.register(NODE, RiskTier::Tier2DestructiveOrExternal, TIMEOUT);
        assert!(!broker.resolve(
            OWNER,
            run.id(),
            NODE,
            registration.approval_id(),
            HitlResolution::ApproveSession
        ));
        assert!(broker.has_pending());
        assert_eq!(
            registration.receiver_mut().try_recv(),
            Err(TryRecvError::Empty)
        );
        assert!(broker.resolve(
            OWNER,
            run.id(),
            NODE,
            registration.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(
            registration.receiver_mut().try_recv(),
            Ok(HitlResolution::ApproveOnce)
        );
        assert!(!broker.has_pending());
    }

    #[tokio::test(start_paused = true)]
    async fn spec_007_r7a_rejected_session_does_not_extend_deadline() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut registration = run.register(NODE, RiskTier::Tier2DestructiveOrExternal, TIMEOUT);
        tokio::time::advance(TIMEOUT - Duration::from_secs(1)).await;
        assert!(!broker.resolve(
            OWNER,
            run.id(),
            NODE,
            registration.approval_id(),
            HitlResolution::ApproveSession
        ));
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!broker.resolve(
            OWNER,
            run.id(),
            NODE,
            registration.approval_id(),
            HitlResolution::ApproveOnce
        ));
        assert_eq!(
            registration.receiver_mut().try_recv(),
            Err(TryRecvError::Closed)
        );
        assert!(!broker.has_pending());
    }

    #[tokio::test]
    async fn spec_007_r7a_outer_future_drop_cleans_run_and_registration() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut outer = Box::pin(async move {
            let mut registration = run.register(NODE, TIER, TIMEOUT);
            registration.receiver_mut().await
        });
        future::poll_fn(|cx| {
            assert!(outer.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        assert!(broker.has_pending());
        drop(outer);
        assert!(broker.pending.lock().unwrap().is_empty());
        assert!(!broker.has_pending());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn spec_007_r7a_concurrent_resolvers_deliver_exactly_once() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        let mut registration = run.register(NODE, TIER, TIMEOUT);
        let mut tasks = tokio::task::JoinSet::new();
        for resolution in [HitlResolution::ApproveOnce, HitlResolution::Deny] {
            let broker = Arc::clone(&broker);
            let run_id = run.id().to_owned();
            let approval_id = registration.approval_id().to_owned();
            tasks.spawn(async move {
                (
                    resolution,
                    broker.resolve(OWNER, &run_id, NODE, &approval_id, resolution),
                )
            });
        }
        let mut winners = Vec::new();
        while let Some(result) = tasks.join_next().await {
            let (resolution, delivered) = result.unwrap();
            if delivered {
                winners.push(resolution);
            }
        }
        assert_eq!(winners.len(), 1);
        assert_eq!(registration.receiver_mut().try_recv(), Ok(winners[0]));
        assert!(!broker.has_pending());
    }

    #[test]
    fn spec_007_r7a_zero_and_overflow_timeouts_fail_closed() {
        let broker = Arc::new(HitlBroker::default());
        let run = broker.begin_run(OWNER);
        for timeout in [Duration::ZERO, Duration::MAX] {
            let mut registration = run.register(NODE, TIER, timeout);
            assert!(!broker.resolve(
                OWNER,
                run.id(),
                NODE,
                registration.approval_id(),
                HitlResolution::ApproveOnce
            ));
            assert_eq!(
                registration.receiver_mut().try_recv(),
                Err(TryRecvError::Closed)
            );
        }
        assert!(!broker.has_pending());
    }
}
