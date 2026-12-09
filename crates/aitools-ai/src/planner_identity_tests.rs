//! Executor-seam regressions for run-scoped approval identity (`SPEC-011-R5c`).
//!
//! `approval.rs` proves the broker itself refuses mixed identities. These tests prove the
//! scheduler *uses* that broker per run: the suspension event and the turn result name the
//! run that raised them, a decision reaches only its own card, and cancelling one run's
//! future releases exactly that run's registration.

use super::test_support::{answer, begin_run, card_of, card_of_agent, Card, TEST_OWNER};
use super::*;
use std::collections::HashMap;
use std::task::Poll;
use tokio::time::{timeout, Duration};

const TEST_LIMIT: Duration = Duration::from_secs(1);

type DagOutcome = Result<HashMap<String, Value>>;
type Sinks = Arc<Mutex<Vec<DagEvent>>>;

/// One Tier-1 node, so the scheduler must open exactly one approval card for it.
fn gate_plan(id: &str) -> DagPlan {
    DagPlan {
        trace_id: "run-identity-regression".into(),
        nodes: vec![DagNode {
            id: id.to_string(),
            tool_name: "os.clipboard.write".into(),
            risk_tier: RiskTier::Tier1StateMutating,
            arguments: json!({ "text": id }),
            depends_on: vec![],
        }],
    }
}

fn echo_executor() -> Arc<impl Fn(String, Value) -> ToolExecFuture + Send + Sync> {
    Arc::new(|tool: String, args: Value| -> ToolExecFuture {
        Box::pin(async move { Ok(json!({ "tool": tool, "args": args })) })
    })
}

fn sink() -> (Sinks, impl FnMut(DagEvent) + Send) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let collector = Arc::clone(&events);
    (events, move |event| {
        collector.lock().expect("events").push(event);
    })
}

// Validation, spawning, NodeStarted and the approval registration all happen in the first
// poll, so one poll is enough to observe a card without ever running the tool.
async fn await_card(fut: &mut Pin<Box<impl Future<Output = DagOutcome>>>) {
    std::future::poll_fn(|cx| {
        assert!(
            fut.as_mut().poll(cx).is_pending(),
            "the gated node must still be waiting for its own approval"
        );
        Poll::Ready(())
    })
    .await;
}

async fn drive(fut: &mut Pin<Box<impl Future<Output = DagOutcome>>>) -> DagOutcome {
    std::future::poll_fn(|cx| fut.as_mut().poll(cx)).await
}

fn last_card(events: &Sinks, what: &str) -> Card {
    let recorded = events.lock().expect("events");
    recorded
        .iter()
        .rev()
        .find(|event| matches!(event, DagEvent::HitlSuspended { .. }))
        .map(card_of)
        .unwrap_or_else(|| panic!("missing suspension event for {what}: {recorded:?}"))
}

fn suspensions(events: &Sinks) -> usize {
    events
        .lock()
        .expect("events")
        .iter()
        .filter(|event| matches!(event, DagEvent::HitlSuspended { .. }))
        .count()
}

fn completed(events: &Sinks) -> bool {
    events
        .lock()
        .expect("events")
        .iter()
        .any(|event| matches!(event, DagEvent::NodeCompleted { .. }))
}

#[tokio::test]
async fn spec_011_r5c_two_runs_same_node_are_isolated() {
    let (broker, run_a) = begin_run();
    let run_b = broker.begin_run(TEST_OWNER);
    let plan = gate_plan("gate");
    let exec = echo_executor();

    let (events_a, collect_a) = sink();
    let (events_b, collect_b) = sink();
    let mut fut_a = Box::pin(execute_dag(
        &plan,
        Arc::new(PolicyGuard::new()),
        &run_a,
        collect_a,
        Arc::clone(&exec),
    ));
    let mut fut_b = Box::pin(execute_dag(
        &plan,
        Arc::new(PolicyGuard::new()),
        &run_b,
        collect_b,
        Arc::clone(&exec),
    ));
    await_card(&mut fut_a).await;
    await_card(&mut fut_b).await;

    let card_a = last_card(&events_a, "run A");
    let card_b = last_card(&events_b, "run B");
    assert_eq!(
        card_a.node_id, card_b.node_id,
        "both runs gate the same node name"
    );
    assert_eq!(card_a.run_id, run_a.id());
    assert_eq!(card_b.run_id, run_b.id());
    assert_ne!(card_a.run_id, card_b.run_id, "runs must not share an ID");
    assert_ne!(
        card_a.approval_id, card_b.approval_id,
        "SPEC-011-R5c: the same node ID in two runs must not reuse an approval"
    );
    assert_eq!(
        broker.live_approvals(),
        2,
        "two runs hold two independent cards"
    );

    // Answer run B only. Run A must keep waiting and must not execute its tool.
    assert!(answer(&broker, &card_b, HitlResolution::ApproveOnce));
    let out_b = timeout(TEST_LIMIT, drive(&mut fut_b))
        .await
        .expect("run B must settle once its own card is answered")
        .expect("run B approved node must complete");
    assert!(out_b.contains_key("gate"));
    assert_eq!(
        broker.live_approvals(),
        1,
        "settling run B must not release run A's registration"
    );

    await_card(&mut fut_a).await;
    assert!(
        !completed(&events_a),
        "run A observed run B's decision: {:?}",
        events_a.lock().expect("events")
    );

    // Run A stays answerable after its sibling finished.
    assert!(answer(&broker, &card_a, HitlResolution::ApproveOnce));
    let out_a = timeout(TEST_LIMIT, drive(&mut fut_a))
        .await
        .expect("run A must settle once its own card is answered")
        .expect("run A approved node must complete");
    assert!(out_a.contains_key("gate"));
    assert_eq!(
        broker.live_approvals(),
        0,
        "both cards must be released when both runs end"
    );
}

#[tokio::test]
async fn spec_011_r5c_suspension_needs_all_four_identities() {
    let (broker, run) = begin_run();
    let plan = gate_plan("gate");
    let (events, collect) = sink();
    let mut fut = Box::pin(execute_dag(
        &plan,
        Arc::new(PolicyGuard::new()),
        &run,
        collect,
        echo_executor(),
    ));
    await_card(&mut fut).await;
    let card = last_card(&events, "single run");

    let cases = [
        (
            "a different owner",
            broker.resolve(
                "other-webview",
                &card.run_id,
                &card.node_id,
                &card.approval_id,
                HitlResolution::ApproveOnce,
            ),
        ),
        (
            "a different run",
            broker.resolve(
                TEST_OWNER,
                "another-run",
                &card.node_id,
                &card.approval_id,
                HitlResolution::ApproveOnce,
            ),
        ),
        (
            "a different node",
            broker.resolve(
                TEST_OWNER,
                &card.run_id,
                "another-node",
                &card.approval_id,
                HitlResolution::ApproveOnce,
            ),
        ),
        (
            "an unknown approval",
            broker.resolve(
                TEST_OWNER,
                &card.run_id,
                &card.node_id,
                "00000000-0000-4000-8000-000000000000",
                HitlResolution::ApproveOnce,
            ),
        ),
    ];
    for (label, accepted) in cases {
        assert!(
            !accepted,
            "SPEC-011-R5c: a reply with {label} must not settle the card"
        );
    }
    assert_eq!(
        broker.live_approvals(),
        1,
        "a refused reply must not consume the registration"
    );
    await_card(&mut fut).await;

    assert!(answer(&broker, &card, HitlResolution::ApproveOnce));
    assert!(
        !answer(&broker, &card, HitlResolution::ApproveOnce),
        "a consumed approval ID is single-use"
    );
    let out = timeout(TEST_LIMIT, drive(&mut fut))
        .await
        .expect("the accepted decision must end the wait")
        .expect("approved node must complete");
    assert!(out.contains_key("gate"));
    assert_eq!(broker.live_approvals(), 0);
}

#[tokio::test]
async fn spec_011_r5c_cancelling_a_run_future_releases_only_its_card() {
    let (broker, run_a) = begin_run();
    let run_b = broker.begin_run(TEST_OWNER);
    let plan = gate_plan("gate");
    let exec = echo_executor();

    let (events_a, collect_a) = sink();
    let (events_b, collect_b) = sink();
    let mut fut_a = Box::pin(execute_dag(
        &plan,
        Arc::new(PolicyGuard::new()),
        &run_a,
        collect_a,
        Arc::clone(&exec),
    ));
    let mut fut_b = Box::pin(execute_dag(
        &plan,
        Arc::new(PolicyGuard::new()),
        &run_b,
        collect_b,
        Arc::clone(&exec),
    ));
    await_card(&mut fut_a).await;
    await_card(&mut fut_b).await;
    let card_b = last_card(&events_b, "run B");
    assert_eq!(broker.live_approvals(), 2);

    // The host cancels run A: dropping its future must release A's card and nothing else.
    drop(fut_a);
    assert_eq!(
        broker.live_approvals(),
        1,
        "cancelling one run must release exactly its own registration"
    );
    assert_eq!(
        suspensions(&events_a),
        1,
        "run A opened one card and never a second"
    );

    // Run A's handle going away must not disturb run B either.
    drop(run_a);
    assert_eq!(broker.live_approvals(), 1, "run B's card must stay open");
    assert!(answer(&broker, &card_b, HitlResolution::ApproveOnce));
    let out_b = timeout(TEST_LIMIT, drive(&mut fut_b))
        .await
        .expect("run B must settle after its own approval")
        .expect("run B approved node must complete");
    assert!(out_b.contains_key("gate"));
    assert_eq!(broker.live_approvals(), 0);
}

#[tokio::test]
async fn spec_011_r5c_agent_events_and_result_share_one_run_identity() {
    use crate::approval::HitlBroker;
    use crate::broker::NoopApiKeyProvider;

    let mut registry = ToolRegistry::new();
    registry.register_builtin_os_defaults();
    registry.register_mcp_tool(
        "shell",
        "exec",
        "Execute destructive shell script",
        json!({ "type": "object", "properties": { "cmd": { "type": "string" } } }),
        Some(RiskTier::Tier2DestructiveOrExternal),
    );
    let models = ModelBroker::new();
    let client = reqwest::Client::new();
    let keys = NoopApiKeyProvider;

    let broker = Arc::new(HitlBroker::new());
    let run = broker.begin_run(TEST_OWNER);
    let run_id = run.id().to_owned();
    let observer = Arc::clone(&broker);
    let expected = run_id.clone();
    let cards = Arc::new(Mutex::new(Vec::<Card>::new()));
    let cards_cb = Arc::clone(&cards);
    let events = Arc::new(Mutex::new(Vec::<AgentStreamEvent>::new()));
    let events_cb = Arc::clone(&events);

    let res = execute_agent_prompt(
        AgentPromptRequest {
            prompt: "Run @shell command",
            trace_id: "identity-trace",
            chips: &[AgentPromptChip {
                kind: "clipboard".into(),
                label: "Clipboard".into(),
                value: "echo hi".into(),
            }],
            profile: ModelProfileKind::Balanced,
        },
        &client,
        &models,
        &keys,
        &registry,
        Arc::new(PolicyGuard::new()),
        &run,
        move |event| {
            if matches!(event, AgentStreamEvent::HitlSuspended { .. }) {
                let card = card_of_agent(&event);
                assert_eq!(
                    card.run_id, expected,
                    "SPEC-011-R5c: the card must name the run that raised it"
                );
                cards_cb.lock().expect("cards").push(card.clone());
                assert!(
                    answer(&observer, &card, HitlResolution::ApproveOnce),
                    "the run's own card must accept its own decision"
                );
            }
            events_cb.lock().expect("events").push(event);
        },
        Arc::new(|tool, args| {
            Box::pin(async move { Ok(json!({ "tool": tool, "args": args })) }) as ToolExecFuture
        }),
    )
    .await
    .expect("an approved prompt turn must complete");

    let opened = cards.lock().expect("cards");
    assert!(!opened.is_empty(), "the prompt turn must open a card");
    assert!(
        opened
            .iter()
            .all(|card| card.run_id == res.run_id && !card.approval_id.is_empty()),
        "every card and the result must agree on the run: {opened:?} vs {:?}",
        res.run_id
    );
    assert!(events
        .lock()
        .expect("events")
        .iter()
        .any(|event| matches!(event, AgentStreamEvent::Completed { .. })));
    assert_eq!(res.run_id, run_id);
    drop(run);

    assert_eq!(
        broker.live_approvals(),
        0,
        "a finished turn must leave no registration behind"
    );
    let next_run = broker.begin_run(TEST_OWNER);
    assert_ne!(
        next_run.id(),
        res.run_id,
        "a later run cannot reuse the served run's identity"
    );
}
