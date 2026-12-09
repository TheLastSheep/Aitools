use super::test_support::{answer, begin_run, card_of, Card, TEST_OWNER};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Condvar;
use std::task::Poll;
use tokio::sync::oneshot;
use tokio::time::{timeout, Instant};

const TEST_LIMIT: Duration = Duration::from_secs(1);

fn node(id: &str, deps: &[&str]) -> DagNode {
    DagNode {
        id: id.into(),
        tool_name: id.into(),
        risk_tier: RiskTier::Tier0ReadOnly,
        arguments: json!({}),
        depends_on: deps.iter().map(|dep| (*dep).into()).collect(),
    }
}

fn gate(id: &str) -> DagNode {
    DagNode {
        risk_tier: RiskTier::Tier1StateMutating,
        ..node(id, &[])
    }
}

fn plan(nodes: Vec<DagNode>) -> DagPlan {
    DagPlan {
        trace_id: "controlled-terminal-regression".into(),
        nodes,
    }
}

fn scripted_executor(
    scripts: Vec<(&str, ToolExecFuture)>,
) -> Arc<impl Fn(String, Value) -> ToolExecFuture + Send + Sync> {
    let scripts = Mutex::new(
        scripts
            .into_iter()
            .map(|(id, future)| (id.to_string(), future))
            .collect::<HashMap<_, _>>(),
    );
    Arc::new(move |tool, _| {
        scripts
            .lock()
            .expect("scripts lock")
            .remove(&tool)
            .unwrap_or_else(|| panic!("unexpected execution: {tool}"))
    })
}

fn assert_unique_terminals(events: &[DagEvent]) {
    let mut started = HashSet::new();
    for event in events {
        if let DagEvent::NodeStarted { node_id, .. } = event {
            assert!(started.insert(node_id), "duplicate start: {node_id}");
            let terminals = events.iter().filter(|event| match event {
                DagEvent::NodeCompleted { node_id: id, .. }
                | DagEvent::NodeFailed { node_id: id, .. }
                | DagEvent::DependencyFailed { node_id: id, .. } => id == node_id,
                _ => false,
            });
            assert_eq!(
                terminals.count(),
                1,
                "terminal count for {node_id}: {events:?}"
            );
        }
    }
    for event in events {
        match event {
            DagEvent::NodeCompleted { node_id, .. } | DagEvent::NodeFailed { node_id, .. } => {
                assert!(
                    started.contains(node_id),
                    "terminal without start: {node_id}"
                );
            }
            DagEvent::DependencyFailed { node_id, .. } => {
                assert!(
                    !started.contains(node_id),
                    "started descendant skipped: {node_id}"
                );
            }
            _ => {}
        }
    }
}

fn failure_reason<'a>(events: &'a [DagEvent], id: &str) -> &'a str {
    events
        .iter()
        .find_map(|event| match event {
            DagEvent::NodeFailed { node_id, reason } if node_id == id => Some(reason.as_str()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing failure for {id}: {events:?}"))
}

fn assert_unstarted(events: &[DagEvent], id: &str) {
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, DagEvent::NodeStarted { node_id, .. } if node_id == id)),
        "{id} must remain unstarted: {events:?}"
    );
}

struct DropSignal(Option<oneshot::Sender<()>>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

#[tokio::test]
async fn spec_011_r5a_same_batch_success_survives_independent_denial() {
    let plan = plan(vec![node("safe", &[]), gate("gate"), node("later", &[])]);
    let (broker, run) = begin_run();
    let trigger = Arc::clone(&broker);
    let (safe_done, finished) = oneshot::channel();
    let (suspended, suspension) = oneshot::channel::<Card>();
    let mut suspended = Some(suspended);
    let controller = tokio::spawn(async move {
        let card = suspension.await.expect("gate suspended");
        finished.await.expect("safe future returned");
        // Current-thread execution: safe sends immediately before returning Ready,
        // so it really completed before this independent gate is denied.
        assert!(answer(&trigger, &card, HitlResolution::Deny));
    });
    let mut events = Vec::new();
    let result = timeout(
        TEST_LIMIT,
        execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &run,
            |event| {
                if matches!(event, DagEvent::HitlSuspended { .. }) {
                    suspended.take().unwrap().send(card_of(&event)).unwrap();
                }
                events.push(event);
            },
            scripted_executor(vec![(
                "safe",
                Box::pin(async move {
                    safe_done.send(()).unwrap();
                    Ok(json!({ "retained": 42 }))
                }),
            )]),
        ),
    )
    .await
    .expect("denial must settle within 1s");
    controller.await.unwrap();
    assert!(matches!(result, Err(AiError::HitlDenied { .. })));
    assert!(
        events.iter().any(|event| matches!(event,
            DagEvent::NodeCompleted { node_id, output }
            if node_id == "safe" && output == &json!({ "retained": 42 })
        )),
        "same-batch successful payload was lost: {events:?}"
    );
    assert_unstarted(&events, "later");
    assert_unique_terminals(&events);
    assert_eq!(
        broker.live_approvals(),
        0,
        "the denied gate must not keep its registration"
    );
}

#[tokio::test]
async fn spec_011_r5a_first_error_cancels_pending_and_skips_descendants() {
    let plan = plan(vec![
        node("pending", &[]),
        node("bad", &[]),
        node("child", &["bad"]),
        node("grandchild", &["child"]),
        node("pending_child", &["pending"]),
    ]);
    let (polled, pending_polled) = oneshot::channel();
    let (dropped, pending_dropped) = oneshot::channel();
    let (broker, hitl_run) = begin_run();
    let mut events = Vec::new();
    let result = timeout(
        TEST_LIMIT,
        execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &hitl_run,
            |event| events.push(event),
            scripted_executor(vec![
                (
                    "pending",
                    Box::pin(async move {
                        let _drop = DropSignal(Some(dropped));
                        polled.send(()).unwrap();
                        std::future::pending().await
                    }),
                ),
                (
                    "bad",
                    Box::pin(async move {
                        pending_polled.await.unwrap();
                        Err(AiError::Skill("original error".into()))
                    }),
                ),
            ]),
        ),
    )
    .await;
    timeout(TEST_LIMIT, pending_dropped).await.unwrap().unwrap();
    let result = result.expect("first error must not wait for a permanently pending sibling");
    assert!(matches!(result, Err(AiError::Skill(ref reason)) if reason == "original error"));
    assert!(failure_reason(&events, "pending").starts_with("cancelled:"));
    for (id, dep) in [
        ("child", "bad"),
        ("grandchild", "child"),
        ("pending_child", "pending"),
    ] {
        assert_unstarted(&events, id);
        assert!(events.iter().any(|event| matches!(event,
            DagEvent::DependencyFailed { node_id, blocked_by } if node_id == id && blocked_by == dep
        )), "missing blocked descendant {id}: {events:?}");
    }
    assert_unique_terminals(&events);
    assert_eq!(
        broker.live_approvals(),
        0,
        "SPEC-011-R5c: an auto-approved Tier-0 plan registers no approval"
    );
}

#[tokio::test]
async fn spec_011_r5a_sibling_error_interrupts_hitl_wait() {
    let plan = plan(vec![
        node("bad", &[]),
        gate("gate"),
        node("later", &[]),
        node("child", &["gate"]),
    ]);
    let (suspended, suspension) = oneshot::channel::<()>();
    let mut suspended = Some(suspended);
    let (broker, hitl_run) = begin_run();
    let mut events = Vec::new();
    let result = timeout(
        TEST_LIMIT,
        execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &hitl_run,
            |event| {
                if matches!(event, DagEvent::HitlSuspended { .. }) {
                    suspended.take().unwrap().send(()).unwrap();
                }
                events.push(event);
            },
            scripted_executor(vec![(
                "bad",
                Box::pin(async move {
                    suspension.await.unwrap();
                    Err(AiError::Skill("error during approval".into()))
                }),
            )]),
        ),
    )
    .await
    .expect("sibling error must interrupt approval, not wait for its 120s deadline");
    assert!(matches!(result, Err(AiError::Skill(ref reason)) if reason == "error during approval"));
    assert!(failure_reason(&events, "gate").starts_with("cancelled:"));
    assert_unstarted(&events, "later");
    assert_unstarted(&events, "child");
    assert_unique_terminals(&events);
    assert_eq!(
        broker.live_approvals(),
        0,
        "a first-error halt must release the approval it was waiting on"
    );
}

// Poll the scheduler once, then let the controlled tasks finish without polling
// it again. This queues actual task results in a known order, not a sleep race.
async fn start_scheduler(future: &mut Pin<Box<impl Future>>) {
    std::future::poll_fn(|cx| {
        assert!(
            future.as_mut().poll(cx).is_pending(),
            "controlled tasks must still be pending"
        );
        Poll::Ready(())
    })
    .await;
}

#[tokio::test]
async fn spec_011_r5a_second_error_does_not_replace_first() {
    let plan = plan(vec![node("first", &[]), node("second", &[])]);
    let (release_first, first_release) = oneshot::channel();
    let (first_done, first_finished) = oneshot::channel();
    let (release_second, second_release) = oneshot::channel();
    let (second_done, second_finished) = oneshot::channel();
    let (_broker, approval_run) = begin_run();
    let mut events = Vec::new();
    let mut run = Box::pin(execute_dag(
        &plan,
        Arc::new(PolicyGuard::new()),
        &approval_run,
        |event| events.push(event),
        scripted_executor(vec![
            (
                "first",
                Box::pin(async move {
                    first_release.await.unwrap();
                    first_done.send(()).unwrap();
                    Err(AiError::Skill("first controlled error".into()))
                }),
            ),
            (
                "second",
                Box::pin(async move {
                    second_release.await.unwrap();
                    second_done.send(()).unwrap();
                    Err(AiError::Provider("second controlled error".into()))
                }),
            ),
        ]),
    ));
    start_scheduler(&mut run).await;
    release_first.send(()).unwrap();
    timeout(TEST_LIMIT, first_finished).await.unwrap().unwrap();
    release_second.send(()).unwrap();
    timeout(TEST_LIMIT, second_finished).await.unwrap().unwrap();
    let result = timeout(TEST_LIMIT, run).await.unwrap();
    assert!(
        matches!(result, Err(AiError::Skill(ref reason)) if reason == "first controlled error"),
        "later error replaced first: {result:?}"
    );
    assert!(failure_reason(&events, "first").contains("first controlled error"));
    assert!(failure_reason(&events, "second").contains("second controlled error"));
    assert_unique_terminals(&events);
}

#[tokio::test]
async fn spec_011_r5b_panic_has_exact_node_and_unique_terminal() {
    let plan = plan(vec![
        node("crash", &[]),
        node("ordinary", &[]),
        node("child", &["crash"]),
    ]);
    let (release_crash, crash_release) = oneshot::channel();
    let (crash_done, crash_finished) = oneshot::channel();
    let (release_error, error_release) = oneshot::channel();
    let (error_done, error_finished) = oneshot::channel();
    let (_broker, approval_run) = begin_run();
    let mut events = Vec::new();
    let mut run = Box::pin(execute_dag(
        &plan,
        Arc::new(PolicyGuard::new()),
        &approval_run,
        |event| events.push(event),
        scripted_executor(vec![
            (
                "crash",
                Box::pin(async move {
                    crash_release.await.unwrap();
                    let _drop = DropSignal(Some(crash_done));
                    panic!("controlled crash belongs only to crash");
                }),
            ),
            (
                "ordinary",
                Box::pin(async move {
                    error_release.await.unwrap();
                    error_done.send(()).unwrap();
                    Err(AiError::Skill("ordinary failure".into()))
                }),
            ),
        ]),
    ));
    start_scheduler(&mut run).await;
    release_crash.send(()).unwrap();
    timeout(TEST_LIMIT, crash_finished).await.unwrap().unwrap();
    release_error.send(()).unwrap();
    timeout(TEST_LIMIT, error_finished).await.unwrap().unwrap();
    let result = timeout(TEST_LIMIT, run).await.unwrap();
    assert!(
        failure_reason(&events, "crash").contains("controlled crash belongs only to crash"),
        "panic lost its task identity: {events:?}"
    );
    assert!(failure_reason(&events, "ordinary").contains("ordinary failure"));
    assert!(
        matches!(result, Err(AiError::Provider(ref reason)) if reason.contains("controlled crash"))
    );
    assert_unstarted(&events, "child");
    assert_unique_terminals(&events);
}

async fn assert_invalid_ids_rejected(ids: &[&str]) {
    let plan = plan(ids.iter().map(|id| node(id, &[])).collect());
    let calls = Arc::new(AtomicUsize::new(0));
    let called = Arc::clone(&calls);
    let (broker, approval_run) = begin_run();
    let mut events = Vec::new();
    let result = timeout(
        TEST_LIMIT,
        execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &approval_run,
            |event| events.push(event),
            Arc::new(move |_, _| -> ToolExecFuture {
                called.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok(json!({})) })
            }),
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "invalid IDs executed tools: {ids:?}"
    );
    assert!(events.is_empty(), "invalid IDs emitted events: {events:?}");
    assert_eq!(
        broker.live_approvals(),
        0,
        "invalid IDs must be rejected before any approval is registered: {ids:?}"
    );
    assert!(
        matches!(result, Err(AiError::Provider(_))),
        "invalid IDs accepted: {ids:?}"
    );
}

#[tokio::test]
async fn spec_011_r5b_duplicate_ids_rejected_before_execution() {
    assert_invalid_ids_rejected(&["duplicate", "duplicate"]).await;
}

#[tokio::test]
async fn spec_011_r5b_empty_ids_rejected_before_execution() {
    assert_invalid_ids_rejected(&[""]).await;
    assert_invalid_ids_rejected(&["  "]).await;
}

#[derive(Default)]
struct BlockingLatch {
    released: Mutex<bool>,
    changed: Condvar,
}

impl BlockingLatch {
    fn wait(&self) {
        let mut released = self.released.lock().unwrap();
        while !*released {
            released = self.changed.wait(released).unwrap();
        }
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.changed.notify_all();
    }
}

// Release even when an assertion or timeout fails: never hang runtime shutdown.
struct ReleaseOnDrop(Vec<Arc<BlockingLatch>>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        for latch in &self.0 {
            latch.release();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn spec_011_r5b_settlement_uses_one_budget_and_reports_unknown_effects() {
    let plan = plan(vec![
        node("late_success", &[]),
        node("blocked", &[]),
        node("bad", &[]),
    ]);
    let late = Arc::new(BlockingLatch::default());
    let blocked = Arc::new(BlockingLatch::default());
    let release_on_drop = ReleaseOnDrop(vec![Arc::clone(&late), Arc::clone(&blocked)]);
    let (late_entered, late_entry) = oneshot::channel();
    let (blocked_entered, blocked_entry) = oneshot::channel();
    let (late_left, late_exit) = oneshot::channel();
    let (blocked_left, blocked_exit) = oneshot::channel();
    let (failed, failure) = oneshot::channel();
    let (release_error, error_release) = oneshot::channel();
    let late_controller = Arc::clone(&late);
    let controller = tokio::spawn(async move {
        let failure_time = failure.await.unwrap();
        // This timer tests the settlement deadline itself, not task ordering.
        tokio::time::sleep(Duration::from_millis(60)).await;
        late_controller.release();
        failure_time
    });
    let (_broker, approval_run) = begin_run();
    let mut events = Vec::new();
    let mut run = Box::pin(execute_dag(
        &plan,
        Arc::new(PolicyGuard::new()),
        &approval_run,
        |event| events.push(event),
        scripted_executor(vec![
            (
                "late_success",
                Box::pin(async move {
                    let _drop = DropSignal(Some(late_left));
                    late_entered.send(()).unwrap();
                    // Deliberately non-cooperative fake; no real external actions.
                    late.wait();
                    Ok(json!({ "late": "retained" }))
                }),
            ),
            (
                "blocked",
                Box::pin(async move {
                    let _drop = DropSignal(Some(blocked_left));
                    blocked_entered.send(()).unwrap();
                    blocked.wait();
                    Ok(json!({ "must_not_be_reported_as_success": true }))
                }),
            ),
            (
                "bad",
                Box::pin(async move {
                    error_release.await.unwrap();
                    failed.send(Instant::now()).unwrap();
                    Err(AiError::Skill("settlement origin".into()))
                }),
            ),
        ]),
    ));
    start_scheduler(&mut run).await;
    let result = timeout(TEST_LIMIT, async {
        // Receive these on the test driver, not on a worker task that a blocker
        // could wake into its local queue immediately before blocking that worker.
        late_entry.await.unwrap();
        blocked_entry.await.unwrap();
        release_error.send(()).unwrap();
        run.await
    })
    .await;
    let returned_at = Instant::now();
    // Do all cleanup before asserting, including on the old unbounded implementation.
    drop(release_on_drop);
    timeout(TEST_LIMIT, late_exit).await.unwrap().unwrap();
    timeout(TEST_LIMIT, blocked_exit).await.unwrap().unwrap();
    let failed_at = controller.await.unwrap();
    let result = result.expect("non-cooperative sibling must not cause unbounded settlement");
    assert!(matches!(result, Err(AiError::Skill(ref reason)) if reason == "settlement origin"));
    let elapsed = returned_at.duration_since(failed_at);
    assert!(
        elapsed < Duration::from_millis(150),
        "settlement reset its 100ms budget after the 60ms success: {elapsed:?}"
    );
    assert!(
        events.iter().any(|event| matches!(event,
            DagEvent::NodeCompleted { node_id, output }
            if node_id == "late_success" && output == &json!({ "late": "retained" })
        )),
        "success collected during settlement was lost: {events:?}"
    );
    let reason = failure_reason(&events, "blocked");
    assert!(reason.starts_with("cancellation_unconfirmed:"), "{reason}");
    assert!(reason.contains("external effects unknown"), "{reason}");
    assert_unique_terminals(&events);
}

#[tokio::test]
async fn spec_011_r5a_hitl_approvals_remain_serial() {
    let plan = plan(vec![gate("first"), gate("second")]);
    let (broker, run) = begin_run();
    let card_observer = Arc::clone(&broker);
    let serial_observer = Arc::clone(&broker);
    let (first_suspended, first_suspension) = oneshot::channel::<Card>();
    let (second_suspended, second_suspension) = oneshot::channel::<Card>();
    let mut first_suspended = Some(first_suspended);
    let mut second_suspended = Some(second_suspended);
    let controller = tokio::spawn(async move {
        let first = first_suspension.await.unwrap();
        assert_eq!(
            card_observer.live_approvals(),
            1,
            "SPEC-011-R5: the sibling gate must not register while the first card is open"
        );
        assert!(
            !serial_observer.resolve(
                TEST_OWNER,
                &first.run_id,
                "second",
                &first.approval_id,
                HitlResolution::ApproveOnce
            ),
            "a reply addressed to the other node must not settle the open card"
        );
        assert!(answer(
            &serial_observer,
            &first,
            HitlResolution::ApproveOnce
        ));
        let second = second_suspension.await.unwrap();
        assert_eq!(
            card_observer.live_approvals(),
            1,
            "answering the first card must release it before the second opens"
        );
        assert!(
            !answer(&card_observer, &first, HitlResolution::ApproveOnce),
            "a consumed approval id is single-use"
        );
        assert!(answer(&card_observer, &second, HitlResolution::ApproveOnce));
    });
    let mut events = Vec::new();
    let result = timeout(
        TEST_LIMIT,
        execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &run,
            |event| {
                if let DagEvent::HitlSuspended { node_id, .. } = &event {
                    if node_id == "first" {
                        first_suspended
                            .take()
                            .unwrap()
                            .send(card_of(&event))
                            .unwrap();
                    } else {
                        second_suspended
                            .take()
                            .unwrap()
                            .send(card_of(&event))
                            .unwrap();
                    }
                }
                events.push(event);
            },
            Arc::new(|tool, _| -> ToolExecFuture {
                Box::pin(async move { Ok(json!({ "tool": tool })) })
            }),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    controller.await.unwrap();
    assert_eq!(result.len(), 2);
    assert_unique_terminals(&events);
    assert_eq!(
        broker.live_approvals(),
        0,
        "both cards of the serial run must be released"
    );
}
