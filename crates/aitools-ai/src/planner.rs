//! Streaming multi-tool DAG planner & coroutine HITL suspension (`SPEC-011-R2`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::ops::ControlFlow;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

use aitools_core::RiskTier;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::task::{Id, JoinError, JoinSet};
use tracing::{info_span, Instrument};

use crate::approval::HitlRun;
use crate::broker::{ApiKeyProvider, ModelBroker, ModelProfileKind};
use crate::harness::{prune_tool_output, PromptSanitizer};
use crate::hitl::{GateDecision, PolicyGuard};
use crate::registry::{RegisteredTool, ToolRegistry};
use crate::stream::{SseMessage, StreamEvent};
use crate::{AiError, Result};

/// Maximum DAG nodes allowed per turn (`SPEC-011-R3`).
pub const MAX_DAG_NODES: usize = 8;
/// Maximum topological depth allowed per DAG (`SPEC-011-R3`).
pub const MAX_DAG_DEPTH: usize = 4;
/// Maximum wait for user HITL confirmation (`SPEC-011-R5`).
pub const HITL_TIMEOUT: Duration = Duration::from_secs(120);
/// Single cancellation settlement budget for a halted turn (`SPEC-011-R5b`).
const SETTLEMENT_TIMEOUT: Duration = Duration::from_millis(100);

/// Single step in a multi-tool execution DAG (`SPEC-011-R2`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DagNode {
    pub id: String,
    pub tool_name: String,
    pub risk_tier: RiskTier,
    pub arguments: Value,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// Ordered or parallelizable tool execution plan (`SPEC-011-R2`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DagPlan {
    pub trace_id: String,
    pub nodes: Vec<DagNode>,
}

/// Real-time execution event streamed to the frontend/DSH channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DagEvent {
    NodeStarted {
        node_id: String,
        tool_name: String,
    },
    HitlSuspended {
        /// Host-owned run identity this approval belongs to (`SPEC-011-R5c`).
        run_id: String,
        /// Single-use approval identity issued for this suspension only.
        approval_id: String,
        node_id: String,
        tool_name: String,
        risk_tier: RiskTier,
        arguments: Value,
        timeout_ms: u64,
    },
    NodeCompleted {
        node_id: String,
        output: Value,
    },
    /// Terminal failure for a node that halted the turn (`SPEC-011-R5`).
    NodeFailed {
        node_id: String,
        reason: String,
    },
    /// Terminal marker for a node that never ran because an ancestor failed (`SPEC-011-R5`).
    DependencyFailed {
        node_id: String,
        blocked_by: String,
    },
}

/// Decision passed back into a suspended HITL coroutine (`SPEC-011-R2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitlResolution {
    ApproveOnce,
    ApproveSession,
    Deny,
}

/// Boxed future returned by a DAG tool executor for one node invocation.
pub type ToolExecFuture = Pin<Box<dyn Future<Output = Result<Value>> + Send>>;

/// Executes a [`DagPlan`] using `JoinSet` for independent nodes and run-scoped HITL suspension.
///
/// The first observed failure stops dispatch. Successful payloads remain in the event stream
/// even on error; pending tasks get abort requests with a single 100 ms settlement budget.
/// Cancellation does not undo external effects. A responsive runtime and nonblocking event
/// callback are required; dropping this future does not guarantee terminal event delivery.
///
/// `hitl` is the host-owned run required by `SPEC-011-R5c`: every suspension registers a
/// single-use approval under that run and releases it when the wait ends, so a node name never
/// identifies a decision. The planner cannot invent a run identity.
///
/// # Errors
///
/// Returns [`AiError::Provider`] for invalid IDs, cyclic/unresolvable dependencies, exceeded
/// bounds or a task panic, [`AiError::HitlDenied`] for failed HITL confirmation, or the first
/// observed error from `executor`. No partial output map is returned on error.
pub async fn execute_dag<F, E>(
    plan: &DagPlan,
    guard: Arc<PolicyGuard>,
    hitl: &HitlRun,
    mut on_event: E,
    executor: Arc<F>,
) -> Result<HashMap<String, Value>>
where
    F: Fn(String, Value) -> ToolExecFuture + Send + Sync + 'static,
    E: FnMut(DagEvent) + Send,
{
    let span = info_span!("agent_dag", trace_id = %plan.trace_id);
    async move {
        if plan.nodes.len() > MAX_DAG_NODES {
            return Err(AiError::Provider(format!(
                "DAG exceeds max {MAX_DAG_NODES} nodes per turn"
            )));
        }

        let mut ids = HashSet::with_capacity(plan.nodes.len());
        for node in &plan.nodes {
            if node.id.trim().is_empty() || !ids.insert(&node.id) {
                return Err(AiError::Provider(
                    "DAG node IDs must be nonempty and unique".into(),
                ));
            }
        }

        let mut progress = DagProgress::default();
        let mut depth = 0usize;

        while progress.completed.len() < plan.nodes.len() {
            depth += 1;
            if depth > MAX_DAG_DEPTH {
                return Err(AiError::Provider(format!(
                    "DAG exceeds max depth {MAX_DAG_DEPTH}"
                )));
            }

            let ready: Vec<DagNode> = plan.nodes
                .iter()
                .filter(|n| !progress.completed.contains(&n.id))
                .filter(|n| n.depends_on.iter().all(|dep| progress.completed.contains(dep)))
                .cloned()
                .collect();

            if ready.is_empty() {
                return Err(AiError::Provider(
                    "DAG contains cyclic or unresolvable dependencies".into(),
                ));
            }

            let mut join_set = JoinSet::new();
            let mut task_nodes = HashMap::new();
            for mut node in ready {
                progress.consume_ready(&mut join_set, &mut task_nodes, &mut on_event);
                if progress.halt.is_some() {
                    break;
                }
                interpolate_variables(&mut node.arguments, &progress.outputs);
                let upstream = collect_upstream(&node.depends_on, &progress.outputs);
                if !upstream.is_null() {
                    inject_upstream(&mut node.arguments, upstream);
                }

                on_event(DagEvent::NodeStarted {
                    node_id: node.id.clone(),
                    tool_name: node.tool_name.clone(),
                });
                progress.started.insert(node.id.clone());

                if let GateDecision::RequireSessionApproval { .. }
                | GateDecision::RequireExplicitApproval { .. } = guard.evaluate(
                    &node.tool_name,
                    node.risk_tier,
                    &node.id,
                    &node.arguments,
                    false,
                ) {
                    let mut registration = hitl.register(&node.id, node.risk_tier, HITL_TIMEOUT);
                    let resolution = {
                        on_event(DagEvent::HitlSuspended {
                            run_id: hitl.id().to_owned(),
                            approval_id: registration.approval_id().to_owned(),
                            node_id: node.id.clone(),
                            tool_name: node.tool_name.clone(),
                            risk_tier: node.risk_tier,
                            arguments: node.arguments.clone(),
                            timeout_ms: HITL_TIMEOUT.as_millis().try_into().unwrap_or(u64::MAX),
                        });
                        // Only one approval card at a time, but never stop observing siblings.
                        // Pin one timeout so successful siblings cannot extend the approval window.
                        let approval =
                            tokio::time::timeout(HITL_TIMEOUT, registration.receiver_mut());
                        tokio::pin!(approval);
                        loop {
                            // Biased select without Tokio's dev-only `macros` feature.
                            // join_next_with_id is cancel-safe when its pending future is dropped.
                            let response = std::future::poll_fn(|cx| {
                                let mut next = std::pin::pin!(join_set.join_next_with_id());
                                if let Poll::Ready(Some(result)) = next.as_mut().poll(cx) {
                                    return Poll::Ready(ControlFlow::Continue(result));
                                }
                                approval.as_mut().poll(cx).map(ControlFlow::Break)
                            }).await;
                            match response {
                                ControlFlow::Continue(result) => {
                                    progress.record_join(result, &mut task_nodes, &mut on_event);
                                    if progress.halt.is_some() {
                                        break None;
                                    }
                                }
                                ControlFlow::Break(response) => break Some(response),
                            }
                        }
                    };
                    if let Some(resolution) = resolution {
                        let resolution = match resolution {
                            Err(_) => Err(AiError::HitlDenied {
                                tool: node.tool_name.clone(),
                                reason: "HITL confirmation timed out after 120s".into(),
                            }),
                            Ok(Err(_)) => Err(AiError::HitlDenied {
                                tool: node.tool_name.clone(),
                                reason: "HITL channel closed before user decision".into(),
                            }),
                            Ok(Ok(resolution)) => match resolution {
                                HitlResolution::ApproveOnce => Ok(()),
                                // Second gate only: `SPEC-007-R7a` makes the broker refuse a
                                // Tier-2 session grant without consuming the approval, so a
                                // host-reachable flow never delivers this variant. A planner
                                // built on another broker must still not grant it, hence the
                                // check stays and is exercised directly by
                                // `spec_007_r7_three_tier_hitl_policy_guard`-level coverage.
                                HitlResolution::ApproveSession => {
                                    if node.risk_tier == RiskTier::Tier2DestructiveOrExternal {
                                        Err(AiError::HitlDenied {
                                            tool: node.tool_name.clone(),
                                            reason:
                                                "Tier-2 tools strictly require per-call ApproveOnce"
                                                    .into(),
                                        })
                                    } else {
                                        guard.approve_for_session(&node.tool_name);
                                        Ok(())
                                    }
                                }
                                HitlResolution::Deny => Err(AiError::HitlDenied {
                                    tool: node.tool_name.clone(),
                                    reason: "denied by user".into(),
                                }),
                            },
                        };
                        if let Err(err) = resolution {
                            progress.record_error(node.id, err);
                            break;
                        }
                    }
                }

                // Approval/callbacks may have allowed another task to finish. Observe it
                // before dispatch, including an approved node whose executor has not run.
                progress.consume_ready(&mut join_set, &mut task_nodes, &mut on_event);
                if let Some((origin, _)) = &progress.halt {
                    progress.failures.push((node.id, format!(
                        "cancelled: execution not dispatched after step '{origin}' failed"
                    )));
                    break;
                }
                let exec = Arc::clone(&executor);
                let handle = join_set.spawn(async move {
                    exec(node.tool_name, node.arguments).await
                });
                task_nodes.insert(handle.id(), node.id);
            }

            while progress.halt.is_none() {
                let Some(result) = join_set.join_next_with_id().await else {
                    break;
                };
                progress.record_join(result, &mut task_nodes, &mut on_event);
            }

            if progress.halt.is_some() {
                let deadline = tokio::time::Instant::now() + SETTLEMENT_TIMEOUT;
                join_set.abort_all();
                // Abort does not erase completed results. Collect them through the same
                // path, but never reset this deadline or drain indefinitely after it.
                while let Ok(Some(result)) =
                    tokio::time::timeout_at(deadline, join_set.join_next_with_id()).await
                {
                    progress.record_join(result, &mut task_nodes, &mut on_event);
                }
                let (origin, err) = progress.halt.take().expect("halt latched before settlement");
                emit_terminal_failures(
                    plan,
                    &progress.completed,
                    &progress.started,
                    &progress.failures,
                    &format!(
                        "cancellation_unconfirmed: abort requested after step '{origin}' failed; external effects unknown"
                    ),
                    &mut on_event,
                );
                return Err(err);
            }
        }

        Ok(progress.outputs)
    }
    .instrument(span)
    .await
}

/// Shared result accounting for dispatch, approval waits, and bounded settlement.
#[derive(Default)]
struct DagProgress {
    outputs: HashMap<String, Value>,
    completed: HashSet<String>,
    started: HashSet<String>,
    failures: Vec<(String, String)>,
    halt: Option<(String, AiError)>,
}

impl DagProgress {
    fn record_error(&mut self, node_id: String, err: AiError) {
        let reason = match &err {
            AiError::HitlDenied { reason, .. } => reason.clone(),
            other => other.to_string(),
        };
        self.failures.push((node_id.clone(), reason));
        // Later executor errors and settlement panics must not replace the first cause.
        self.halt.get_or_insert((node_id, err));
    }

    fn record_join<E: FnMut(DagEvent)>(
        &mut self,
        result: std::result::Result<(Id, Result<Value>), JoinError>,
        task_nodes: &mut HashMap<Id, String>,
        on_event: &mut E,
    ) {
        let task_id = match &result {
            Ok((id, _)) => *id,
            Err(err) => err.id(),
        };
        let node_id = task_nodes
            .remove(&task_id)
            .expect("every spawned task has a node");
        match result {
            Ok((_, Ok(output))) => {
                on_event(DagEvent::NodeCompleted {
                    node_id: node_id.clone(),
                    output: output.clone(),
                });
                self.completed.insert(node_id.clone());
                self.outputs.insert(node_id, output);
            }
            Ok((_, Err(err))) => self.record_error(node_id, err),
            Err(err) if err.is_cancelled() => {
                // These tasks can only be aborted by settlement, after a halt is latched.
                self.failures.push((node_id, format!(
                    "cancelled: task drop confirmed after abort; external effects are not rolled back ({err})"
                )));
            }
            Err(err) => {
                let error = AiError::Provider(format!("step '{node_id}' task failed: {err}"));
                self.record_error(node_id, error);
            }
        }
    }

    fn consume_ready<E: FnMut(DagEvent)>(
        &mut self,
        tasks: &mut JoinSet<Result<Value>>,
        task_nodes: &mut HashMap<Id, String>,
        on_event: &mut E,
    ) {
        while self.halt.is_none() {
            let Some(result) = tasks.try_join_next_with_id() else {
                break;
            };
            self.record_join(result, task_nodes, on_event);
        }
    }
}

/// Emits the terminal `node_failed` / `dependency_failed` events for a halted turn
/// (`SPEC-011-R5`). Already completed steps keep their `node_completed` events.
fn emit_terminal_failures<E: FnMut(DagEvent) + Send>(
    plan: &DagPlan,
    completed: &HashSet<String>,
    started: &HashSet<String>,
    failures: &[(String, String)],
    aborted_reason: &str,
    on_event: &mut E,
) {
    let mut failed: HashSet<String> = HashSet::with_capacity(failures.len() + 1);
    for (node_id, reason) in failures {
        if failed.insert(node_id.clone()) {
            on_event(DagEvent::NodeFailed {
                node_id: node_id.clone(),
                reason: reason.clone(),
            });
        }
    }
    let aborted: Vec<String> = plan
        .nodes
        .iter()
        .filter(|n| {
            started.contains(&n.id) && !completed.contains(&n.id) && !failed.contains(&n.id)
        })
        .map(|n| n.id.clone())
        .collect();
    for node_id in aborted {
        failed.insert(node_id.clone());
        on_event(DagEvent::NodeFailed {
            node_id,
            reason: aborted_reason.to_string(),
        });
    }

    let mut blocked: Vec<(String, String)> = Vec::new();
    let mut frontier: Vec<String> = failed.iter().cloned().collect();
    loop {
        let mut next: Vec<String> = Vec::new();
        for node in &plan.nodes {
            if completed.contains(&node.id) || failed.contains(&node.id) {
                continue;
            }
            for dep in &node.depends_on {
                if frontier.iter().any(|f| f == dep) {
                    failed.insert(node.id.clone());
                    blocked.push((node.id.clone(), dep.clone()));
                    next.push(node.id.clone());
                    break;
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }

    for (node_id, blocked_by) in blocked {
        on_event(DagEvent::DependencyFailed {
            node_id,
            blocked_by,
        });
    }
}

fn collect_upstream(deps: &[String], outputs: &HashMap<String, Value>) -> Value {
    if deps.is_empty() {
        return Value::Null;
    }
    let mut map = serde_json::Map::new();
    for dep in deps {
        if let Some(val) = outputs.get(dep) {
            map.insert(dep.clone(), val.clone());
        }
    }
    Value::Object(map)
}

fn inject_upstream(args: &mut Value, upstream: Value) {
    if let Value::Object(obj) = args {
        obj.insert("_upstream".to_string(), upstream);
    } else if args.is_null() {
        *args = json!({ "_upstream": upstream });
    }
}

/// Interpolates `$node.<step_id>.output.<field>` expressions from upstream outputs (`SPEC-011-R4`).
fn interpolate_variables(args: &mut Value, outputs: &HashMap<String, Value>) {
    match args {
        Value::String(s) => {
            if let Some(resolved) = resolve_node_var(s, outputs) {
                *args = resolved;
            }
        }
        Value::Array(items) => {
            for item in items {
                interpolate_variables(item, outputs);
            }
        }
        Value::Object(map) => {
            for val in map.values_mut() {
                interpolate_variables(val, outputs);
            }
        }
        _ => {}
    }
}

fn resolve_node_var(expr: &str, outputs: &HashMap<String, Value>) -> Option<Value> {
    let rest = expr.strip_prefix("$node.")?;
    let (step_id, after_step) = rest.split_once(".output")?;
    let mut current = outputs.get(step_id)?;
    let trimmed = after_step.strip_prefix('.').unwrap_or(after_step);
    if trimmed.is_empty() {
        return Some(current.clone());
    }
    for segment in trimmed.split('.') {
        current = current.get(segment)?;
    }
    Some(current.clone())
}

/// Context chip passed from the launcher frontend into `submit_agent_prompt` (`SPEC-016-R6`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPromptChip {
    /// Chip category (`"selection"`, `"clipboard"`, `"active_app"`, `"active_path"`).
    pub kind: String,
    /// Human-readable label.
    pub label: String,
    /// Raw captured payload text.
    pub value: String,
}

/// Streaming event emitted during `submit_agent_prompt` execution (`SPEC-016-R6`, `SPEC-017-R3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStreamEvent {
    /// Incremental assistant response token.
    Token {
        /// Text delta chunk.
        text: String,
    },
    /// Optional planner/thinking status message.
    Thinking {
        /// Status summary.
        text: String,
    },
    /// A DAG tool node began execution.
    NodeStarted {
        /// Unique node identifier within the DAG.
        node_id: String,
        /// Registered tool name.
        tool_name: String,
    },
    /// Execution suspended awaiting user HITL confirmation.
    HitlSuspended {
        /// Host-owned run identity guarding this approval (`SPEC-016-R6b`).
        run_id: String,
        /// Single-use approval identity; a reply must carry it back unchanged.
        approval_id: String,
        /// Unique node identifier awaiting decision.
        node_id: String,
        /// Registered tool name.
        tool_name: String,
        /// Policy risk tier (`Tier1StateMutating` or `Tier2DestructiveOrExternal`).
        risk_tier: RiskTier,
        /// Tool call arguments shown in the HITL prompt.
        arguments: Value,
        /// Confirmation window advertised to the renderer in milliseconds.
        timeout_ms: u64,
    },
    /// A DAG tool node finished successfully.
    NodeCompleted {
        /// Completed node identifier.
        node_id: String,
        /// Structured tool output.
        output: Value,
    },
    /// A DAG tool node failed or was denied.
    NodeFailed {
        /// Failed node identifier.
        node_id: String,
        /// Error explanation.
        error: String,
    },
    /// A DAG tool node never ran because an ancestor failed.
    DependencyFailed {
        /// Skipped node identifier.
        node_id: String,
        /// Failed ancestor that blocked this node.
        blocked_by: String,
    },
    /// Final stream completion marker.
    Completed {
        /// Complete assistant text for the turn.
        final_text: String,
        /// Correlation trace ID for telemetry lookup.
        trace_id: String,
    },
    /// Fatal error emitted before stream termination.
    Error {
        /// Error description.
        message: String,
    },
}

/// Final return payload of `submit_agent_prompt` (`SPEC-016-R6`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentTurnResult {
    /// Host-owned run identity that served this turn (`SPEC-016-R6b`).
    pub run_id: String,
    /// Correlation trace identifier.
    pub trace_id: String,
    /// Complete response text produced for the prompt.
    pub final_text: String,
    /// Outputs produced by executed DAG tool nodes keyed by `node_id`.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub completed_nodes: HashMap<String, Value>,
}

/// Parameters controlling [`execute_agent_prompt`].
pub struct AgentPromptRequest<'a> {
    /// User prompt entered in the launcher.
    pub prompt: &'a str,
    /// Correlation trace identifier.
    pub trace_id: &'a str,
    /// Active context chips attached from pre-focus capture.
    pub chips: &'a [AgentPromptChip],
    /// Requested model routing tier.
    pub profile: ModelProfileKind,
}

/// Plans and executes an agent prompt turn with streaming tokens, DAG tool execution, and
/// strict `PolicyGuard` HITL enforcement (`SPEC-016-R6`).
///
/// The caller supplies the host-owned `hitl` run and a `guard` created for that run, so a Tier-1
/// session grant and every approval identity stay inside one execution (`SPEC-011-R5c`). The
/// returned [`AgentTurnResult::run_id`] is the same run identity the stream events carry.
///
/// # Errors
///
/// Returns [`AiError`] if quota checks fail, a live provider fails, or a HITL-gated tool is denied.
#[expect(
    clippy::too_many_arguments,
    reason = "Coordinates broker, keychain lookup, tool registry, HITL guards, and async executor"
)]
pub async fn execute_agent_prompt<F, E>(
    req: AgentPromptRequest<'_>,
    client: &reqwest::Client,
    broker: &ModelBroker,
    keys: &dyn ApiKeyProvider,
    registry: &ToolRegistry,
    guard: Arc<PolicyGuard>,
    hitl: &HitlRun,
    on_event: E,
    executor: Arc<F>,
) -> Result<AgentTurnResult>
where
    F: Fn(String, Value) -> ToolExecFuture + Send + Sync + 'static,
    E: FnMut(AgentStreamEvent) + Send,
{
    let span = info_span!("agent_prompt", trace_id = %req.trace_id);
    async move {
        let on_event = Arc::new(Mutex::new(on_event));
        let emit = |ev: AgentStreamEvent| {
            if let Ok(mut cb) = on_event.lock() {
                cb(ev);
            }
        };

        let (sanitized_prompt, prompt_injected) = PromptSanitizer::sanitize_observation(req.prompt);
        let mut ctx_parts = Vec::with_capacity(req.chips.len());
        let mut any_injection = prompt_injected;
        for chip in req.chips {
            let (clean_val, flagged) = PromptSanitizer::sanitize_observation(&chip.value);
            any_injection |= flagged;
            ctx_parts.push(format!("[{}: {}] {}", chip.kind, chip.label, clean_val));
        }
        let ctx_summary = ctx_parts.join("\n");
        if any_injection {
            emit(AgentStreamEvent::Thinking {
                text: "Untrusted prompt-injection markers neutralized before planning.".into(),
            });
        }

        let selected = registry.select_for_prompt(req.prompt, &ctx_summary);
        let tool_schemas: Vec<Value> = selected
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.input_schema,
                    }
                })
            })
            .collect();

        let mut skill_sections = Vec::new();
        for t in &selected {
            if let Some(ref skill) = t.skill_markdown {
                if !skill_sections.contains(skill) {
                    skill_sections.push(skill.clone());
                }
            }
        }
        let system_prompt = build_agent_system_prompt(&ctx_summary, &skill_sections);

        let user_msg = if ctx_summary.is_empty() {
            sanitized_prompt.clone()
        } else {
            format!("Context:\n{ctx_summary}\n\nRequest:\n{sanitized_prompt}")
        };

        // Probe whether live provider credentials exist; if not, run deterministic local DAG + response.
        let messages = [SseMessage {
            role: "user".to_string(),
            content: user_msg,
        }];

        let mut tool_accum: BTreeMap<usize, (Option<String>, String, String)> = BTreeMap::new();
        let mut live_tokens = String::new();

        // Only stream tokens directly during pass 1 if live provider runs; offline path runs DAG first.
        let has_live = broker
            .resolve_profile_with_fallback(req.profile)
            .is_some_and(|p| match p.provider {
                crate::broker::ProviderKind::OfflineMock => false,
                crate::broker::ProviderKind::Ollama => true,
                _ => keys
                    .get_api_key(&p.keychain_account)
                    .ok()
                    .flatten()
                    .is_some_and(|k| !k.trim().is_empty()),
            });

        if has_live {
            emit(AgentStreamEvent::Thinking {
                text: format!("Planning with {} profile...", req.profile.as_str()),
            });
            let outcome = broker
                .stream_chat(
                    client,
                    keys,
                    "host-agent",
                    req.profile,
                    Some(&system_prompt),
                    &messages,
                    &tool_schemas,
                    |ev| match ev {
                        StreamEvent::Token(delta) => {
                            live_tokens.push_str(&delta);
                            emit(AgentStreamEvent::Token { text: delta });
                        }
                        StreamEvent::ToolCallDelta {
                            index,
                            id,
                            name,
                            arguments_delta,
                        } => {
                            let entry = tool_accum
                                .entry(index)
                                .or_insert_with(|| (None, String::new(), String::new()));
                            if id.is_some() {
                                entry.0 = id;
                            }
                            if let Some(n) = name {
                                entry.1.push_str(&n);
                            }
                            entry.2.push_str(&arguments_delta);
                        }
                        StreamEvent::Done { .. } => {}
                    },
                )
                .await?;

            if tool_accum.is_empty() {
                let final_text = if live_tokens.is_empty() {
                    outcome.content
                } else {
                    live_tokens
                };
                emit(AgentStreamEvent::Completed {
                    final_text: final_text.clone(),
                    trace_id: req.trace_id.to_string(),
                });
                return Ok(AgentTurnResult {
                    run_id: hitl.id().to_owned(),
                    trace_id: req.trace_id.to_string(),
                    final_text,
                    completed_nodes: HashMap::new(),
                });
            }

            let mut nodes = Vec::new();
            for (idx, (_, tool_name, raw_args)) in tool_accum {
                let parsed_args: Value =
                    serde_json::from_str(&raw_args).unwrap_or_else(|_| json!({}));
                let risk_tier = registry
                    .get(&tool_name)
                    .map_or(RiskTier::Tier2DestructiveOrExternal, |t| t.risk_tier);
                nodes.push(DagNode {
                    id: format!("step_{}", idx + 1),
                    tool_name,
                    risk_tier,
                    arguments: parsed_args,
                    depends_on: Vec::new(),
                });
                if nodes.len() >= MAX_DAG_NODES {
                    break;
                }
            }
            let plan = DagPlan {
                trace_id: req.trace_id.to_string(),
                nodes,
            };
            let dag_cb = Arc::clone(&on_event);
            let completed_nodes = match execute_dag(
                &plan,
                guard,
                hitl,
                move |dag_ev| {
                    if let Ok(mut cb) = dag_cb.lock() {
                        cb(map_dag_event(dag_ev));
                    }
                },
                executor,
            )
            .await
            {
                Ok(out) => out,
                Err(err) => {
                    emit(AgentStreamEvent::Error {
                        message: err.to_string(),
                    });
                    return Err(err);
                }
            };

            let summary_prompt = format!(
                "User request: {sanitized_prompt}\nTool outputs JSON: {}",
                prune_tool_output(&json!(completed_nodes).to_string(), 6000)
            );
            let mut synthesis = String::new();
            let _ = broker
                .stream_chat(
                    client,
                    keys,
                    "host-agent",
                    req.profile,
                    Some("Summarize the completed tool results clearly and concisely."),
                    &[SseMessage {
                        role: "user".to_string(),
                        content: summary_prompt,
                    }],
                    &[],
                    |ev| {
                        if let StreamEvent::Token(delta) = ev {
                            synthesis.push_str(&delta);
                            emit(AgentStreamEvent::Token { text: delta });
                        }
                    },
                )
                .await?;

            emit(AgentStreamEvent::Completed {
                final_text: synthesis.clone(),
                trace_id: req.trace_id.to_string(),
            });
            return Ok(AgentTurnResult {
                run_id: hitl.id().to_owned(),
                trace_id: req.trace_id.to_string(),
                final_text: synthesis,
                completed_nodes,
            });
        }

        // OfflineMock fallback: execute deterministic context-aware DAG + stream clear synthesis.
        emit(AgentStreamEvent::Thinking {
            text:
                "No live API key configured in OS Keychain; running deterministic offline planner."
                    .into(),
        });
        let plan = plan_deterministic_offline_dag(req.trace_id, req.prompt, req.chips, &selected);
        let completed_nodes = if plan.nodes.is_empty() {
            HashMap::new()
        } else {
            let dag_cb = Arc::clone(&on_event);
            match execute_dag(
                &plan,
                guard,
                hitl,
                move |dag_ev| {
                    if let Ok(mut cb) = dag_cb.lock() {
                        cb(map_dag_event(dag_ev));
                    }
                },
                executor,
            )
            .await
            {
                Ok(out) => out,
                Err(err) => {
                    emit(AgentStreamEvent::Error {
                        message: err.to_string(),
                    });
                    return Err(err);
                }
            }
        };

        // Consume quota cleanly even on offline mode via broker check.
        broker.check_and_consume_quota("host-agent", 16, std::time::Instant::now())?;

        let final_text = format_offline_summary(req.prompt, req.chips, &completed_nodes);
        for chunk in split_stream_chunks(&final_text) {
            emit(AgentStreamEvent::Token { text: chunk });
        }
        emit(AgentStreamEvent::Completed {
            final_text: final_text.clone(),
            trace_id: req.trace_id.to_string(),
        });

        Ok(AgentTurnResult {
            run_id: hitl.id().to_owned(),
            trace_id: req.trace_id.to_string(),
            final_text,
            completed_nodes,
        })
    }
    .instrument(span)
    .await
}

fn map_dag_event(ev: DagEvent) -> AgentStreamEvent {
    match ev {
        DagEvent::NodeStarted { node_id, tool_name } => {
            AgentStreamEvent::NodeStarted { node_id, tool_name }
        }
        DagEvent::HitlSuspended {
            run_id,
            approval_id,
            node_id,
            tool_name,
            risk_tier,
            arguments,
            timeout_ms,
        } => AgentStreamEvent::HitlSuspended {
            run_id,
            approval_id,
            node_id,
            tool_name,
            risk_tier,
            arguments,
            timeout_ms,
        },
        DagEvent::NodeCompleted { node_id, output } => {
            AgentStreamEvent::NodeCompleted { node_id, output }
        }
        DagEvent::NodeFailed { node_id, reason } => AgentStreamEvent::NodeFailed {
            node_id,
            error: reason,
        },
        DagEvent::DependencyFailed {
            node_id,
            blocked_by,
        } => AgentStreamEvent::DependencyFailed {
            node_id,
            blocked_by,
        },
    }
}

fn build_agent_system_prompt(ctx_summary: &str, skills: &[String]) -> String {
    let mut out = String::from(
        "You are aitools, a desktop assistant. Use registered tools safely and keep answers concise.",
    );
    if !ctx_summary.is_empty() {
        out.push_str("\n\nActive desktop context:\n");
        out.push_str(ctx_summary);
    }
    for skill in skills {
        out.push_str("\n\n");
        out.push_str(skill);
    }
    out
}

fn plan_deterministic_offline_dag(
    trace_id: &str,
    prompt: &str,
    chips: &[AgentPromptChip],
    selected_tools: &[&RegisteredTool],
) -> DagPlan {
    let lower = prompt.to_ascii_lowercase();
    let mut nodes: Vec<DagNode> = Vec::new();
    let mut seen_tools = HashSet::new();

    let mut push_node = |tool: &RegisteredTool, arguments: Value| {
        if nodes.len() < MAX_DAG_NODES && seen_tools.insert(tool.name.clone()) {
            let idx = nodes.len() + 1;
            nodes.push(DagNode {
                id: format!("step_{idx}"),
                tool_name: tool.name.clone(),
                risk_tier: tool.risk_tier,
                arguments,
                depends_on: Vec::new(),
            });
        }
    };

    // 1. Explicit @plugin or @tool mentions select matching tools directly.
    for word in prompt.split_whitespace() {
        if let Some(mention) = word.strip_prefix('@') {
            let needle = mention
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != '.')
                .to_ascii_lowercase();
            if needle.is_empty() {
                continue;
            }
            for tool in selected_tools {
                let matches_plugin = tool
                    .plugin_id
                    .as_deref()
                    .is_some_and(|pid| pid.to_ascii_lowercase() == needle);
                let matches_name = tool.name.to_ascii_lowercase().contains(&needle);
                if matches_plugin || matches_name {
                    push_node(tool, json!({ "query": prompt }));
                }
            }
        }
    }

    // 2. Semantic intent matching over built-in OS tools when no explicit mention matched.
    if (lower.contains("clipboard") || lower.contains("剪贴板"))
        && (lower.contains("copy") || lower.contains("write") || lower.contains("写入"))
    {
        if let Some(t) = selected_tools
            .iter()
            .find(|t| t.name == "os.clipboard.write")
        {
            let text_val = chips
                .iter()
                .find(|c| c.kind == "selection" || c.kind == "clipboard")
                .map_or_else(|| prompt.to_string(), |c| c.value.clone());
            push_node(t, json!({ "text": text_val }));
        }
    } else if lower.contains("clipboard") || lower.contains("剪贴板") || lower.contains("paste")
    {
        if let Some(t) = selected_tools
            .iter()
            .find(|t| t.name == "os.clipboard.read")
        {
            push_node(t, json!({}));
        }
    }

    if lower.contains("file") || lower.contains("find") || lower.contains("文件") {
        if let Some(t) = selected_tools.iter().find(|t| t.name == "os.files.find") {
            push_node(t, json!({ "query": prompt }));
        }
    }

    if lower.contains("launch ") || lower.contains("open app") || lower.contains("打开应用") {
        if let Some(t) = selected_tools.iter().find(|t| t.name == "os.apps.launch") {
            let target = prompt
                .split_whitespace()
                .last()
                .unwrap_or("Finder")
                .to_string();
            push_node(t, json!({ "app": target }));
        }
    }

    DagPlan {
        trace_id: trace_id.to_string(),
        nodes,
    }
}

fn format_offline_summary(
    prompt: &str,
    chips: &[AgentPromptChip],
    completed: &HashMap<String, Value>,
) -> String {
    if completed.is_empty() {
        return format!(
            "[offline-mock] No live LLM API key is stored in OS Keychain. Received \"{}\" with {} context chip(s). Add a provider key in Keychain to enable live model streaming.",
            prompt.trim(),
            chips.len()
        );
    }
    let mut keys: Vec<&String> = completed.keys().collect();
    keys.sort();
    let mut lines = vec![format!(
        "[offline-mock] Executed {} tool step(s) for \"{}\":",
        completed.len(),
        prompt.trim()
    )];
    for k in keys {
        if let Some(val) = completed.get(k) {
            lines.push(format!(
                "- {k}: {}",
                prune_tool_output(&val.to_string(), 400)
            ));
        }
    }
    lines.join("\n")
}

fn split_stream_chunks(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() && idx > start {
            chunks.push(text[start..=idx].to_string());
            start = idx + ch.len_utf8();
        }
    }
    if start < text.len() {
        chunks.push(text[start..].to_string());
    }
    if chunks.is_empty() && !text.is_empty() {
        chunks.push(text.to_string());
    }
    chunks
}

#[cfg(test)]
#[path = "planner_terminal_tests.rs"]
mod terminal_tests;

#[cfg(test)]
#[path = "planner_identity_tests.rs"]
mod identity_tests;

/// Shared helpers for the executor test modules; compiled only for `cargo test`.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::approval::{HitlBroker, HitlRun};

    /// Caller identity the host would read from `webview.label()` (`SPEC-016-R6b`).
    pub const TEST_OWNER: &str = "main";

    /// The four identities a suspension event hands the host, kept so a driver can answer
    /// the exact card it saw (`SPEC-011-R5c`).
    #[derive(Clone, Debug)]
    pub struct Card {
        pub run_id: String,
        pub node_id: String,
        pub approval_id: String,
    }

    /// Starts one run on a fresh broker, modelling a single accepted host request.
    pub fn begin_run() -> (Arc<HitlBroker>, HitlRun) {
        let broker = Arc::new(HitlBroker::new());
        let run = broker.begin_run(TEST_OWNER);
        (broker, run)
    }

    pub fn card_of(event: &DagEvent) -> Card {
        match event {
            DagEvent::HitlSuspended {
                run_id,
                node_id,
                approval_id,
                ..
            } => Card {
                run_id: run_id.clone(),
                node_id: node_id.clone(),
                approval_id: approval_id.clone(),
            },
            other => panic!("expected a HITL suspension event, got {other:?}"),
        }
    }

    pub fn card_of_agent(event: &AgentStreamEvent) -> Card {
        match event {
            AgentStreamEvent::HitlSuspended {
                run_id,
                node_id,
                approval_id,
                ..
            } => Card {
                run_id: run_id.clone(),
                node_id: node_id.clone(),
                approval_id: approval_id.clone(),
            },
            other => panic!("expected a HITL suspension event, got {other:?}"),
        }
    }

    /// Delivers one decision for a captured card through the broker's identity check.
    pub fn answer(broker: &HitlBroker, card: &Card, resolution: HitlResolution) -> bool {
        broker.resolve(
            TEST_OWNER,
            &card.run_id,
            &card.node_id,
            &card.approval_id,
            resolution,
        )
    }

    /// Answers the approval carried by a DAG suspension event with all four identities.
    pub fn decide(broker: &HitlBroker, ev: &DagEvent, resolution: HitlResolution) -> bool {
        answer(broker, &card_of(ev), resolution)
    }

    /// Same decision path for the agent stream projection of a suspension.
    pub fn decide_agent(
        broker: &HitlBroker,
        ev: &AgentStreamEvent,
        resolution: HitlResolution,
    ) -> bool {
        answer(broker, &card_of_agent(ev), resolution)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{decide, decide_agent, TEST_OWNER};
    use super::*;
    use crate::approval::HitlBroker;

    #[tokio::test]
    async fn spec_011_r2_executes_parallel_dag_and_suspends_on_hitl() {
        let plan = DagPlan {
            trace_id: "agent-dag-1".into(),
            nodes: vec![
                DagNode {
                    id: "read_a".into(),
                    tool_name: "os.clipboard.read".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({}),
                    depends_on: vec![],
                },
                DagNode {
                    id: "read_b".into(),
                    tool_name: "os.files.find".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({ "query": "spec" }),
                    depends_on: vec![],
                },
                DagNode {
                    id: "write_out".into(),
                    tool_name: "os.clipboard.write".into(),
                    risk_tier: RiskTier::Tier1StateMutating,
                    arguments: json!({ "text": "done" }),
                    depends_on: vec!["read_a".into(), "read_b".into()],
                },
            ],
        };

        let guard = Arc::new(PolicyGuard::new());
        let broker = Arc::new(HitlBroker::new());
        let broker_trigger = Arc::clone(&broker);
        let run = broker.begin_run(TEST_OWNER);
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);

        let exec = Arc::new(|tool: String, args: Value| -> ToolExecFuture {
            Box::pin(async move { Ok(json!({ "tool": tool, "args": args })) })
        });

        let results = execute_dag(
            &plan,
            guard,
            &run,
            move |ev| {
                if matches!(ev, DagEvent::HitlSuspended { .. }) {
                    assert!(decide(&broker_trigger, &ev, HitlResolution::ApproveOnce));
                }
                events_cb.lock().expect("events").push(ev);
            },
            exec,
        )
        .await
        .unwrap();

        assert_eq!(results.len(), 3);
        let write_args = &results["write_out"]["args"];
        assert!(write_args["_upstream"]["read_a"].is_object());
        assert!(write_args["_upstream"]["read_b"].is_object());
        assert!(events.lock().expect("events").iter().any(
            |e| matches!(e, DagEvent::HitlSuspended { node_id, .. } if node_id == "write_out")
        ));
        assert!(
            !broker.has_pending(),
            "a settled approval must not stay registered"
        );
    }

    #[tokio::test]
    async fn spec_011_r5_hitl_event_carries_confirmation_timeout() {
        let plan = DagPlan {
            trace_id: "agent-timeout".into(),
            nodes: vec![DagNode {
                id: "write_out".into(),
                tool_name: "os.clipboard.write".into(),
                risk_tier: RiskTier::Tier1StateMutating,
                arguments: json!({ "text": "done" }),
                depends_on: vec![],
            }],
        };
        let broker = Arc::new(HitlBroker::new());
        let broker_trigger = Arc::clone(&broker);
        let run = broker.begin_run(TEST_OWNER);
        let run_id = run.id().to_owned();
        let event = Arc::new(Mutex::new(None));
        let event_cb = Arc::clone(&event);

        let result = execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &run,
            move |ev| {
                if let DagEvent::HitlSuspended { timeout_ms, .. } = ev {
                    event_cb.lock().expect("event").replace(ev.clone());
                    assert!(decide(&broker_trigger, &ev, HitlResolution::ApproveOnce));
                    assert_eq!(timeout_ms, 120_000);
                }
            },
            Arc::new(|tool, args| -> ToolExecFuture {
                Box::pin(async move { Ok(json!({ "tool": tool, "args": args })) })
            }),
        )
        .await
        .expect("approved HITL node should complete");

        assert!(result.contains_key("write_out"));
        let suspended = event.lock().expect("event").take().expect("HITL event");
        let approval_id = match &suspended {
            DagEvent::HitlSuspended {
                run_id: ev_run,
                approval_id,
                ..
            } => {
                assert_eq!(*ev_run, run_id, "the card names the run that raised it");
                approval_id.clone()
            }
            other => panic!("expected a HITL suspension event, got {other:?}"),
        };
        let mapped = map_dag_event(suspended);
        assert!(matches!(
            &mapped,
            AgentStreamEvent::HitlSuspended {
                timeout_ms: 120_000,
                run_id: mapped_run,
                approval_id: mapped_approval,
                ..
            } if mapped_run == &run_id && mapped_approval == &approval_id
        ));
        assert!(
            !broker.has_pending(),
            "the decision must release the registration"
        );
    }

    #[tokio::test]
    async fn spec_011_r5_deny_marks_step_failed_and_skips_dependents() {
        let plan = DagPlan {
            trace_id: "agent-hitl-deny".into(),
            nodes: vec![
                DagNode {
                    id: "safe".into(),
                    tool_name: "os.clipboard.read".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({}),
                    depends_on: vec![],
                },
                DagNode {
                    id: "gated".into(),
                    tool_name: "os.clipboard.write".into(),
                    risk_tier: RiskTier::Tier1StateMutating,
                    arguments: json!({ "text": "done" }),
                    depends_on: vec!["safe".into()],
                },
                DagNode {
                    id: "after".into(),
                    tool_name: "os.files.find".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({}),
                    depends_on: vec!["gated".into()],
                },
            ],
        };
        let broker = Arc::new(HitlBroker::new());
        let broker_trigger = Arc::clone(&broker);
        let run = broker.begin_run(TEST_OWNER);
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);

        let err = execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &run,
            move |ev| {
                if matches!(ev, DagEvent::HitlSuspended { .. }) {
                    assert!(decide(&broker_trigger, &ev, HitlResolution::Deny));
                }
                events_cb.lock().expect("events").push(ev);
            },
            Arc::new(|tool, args| -> ToolExecFuture {
                Box::pin(async move { Ok(json!({ "tool": tool, "args": args })) })
            }),
        )
        .await
        .expect_err("a denied HITL node must end the turn");

        assert!(matches!(
            err,
            AiError::HitlDenied { ref reason, .. } if reason == "denied by user"
        ));
        assert!(
            !broker.has_pending(),
            "the decision must release the registration"
        );
        let recorded = events.lock().expect("events");
        let kinds: Vec<String> = recorded
            .iter()
            .map(|e| match e {
                DagEvent::NodeStarted { .. } => "node_started".into(),
                DagEvent::HitlSuspended { .. } => "hitl_suspended".into(),
                DagEvent::NodeCompleted { .. } => "node_completed".into(),
                DagEvent::NodeFailed { .. } => "node_failed".into(),
                DagEvent::DependencyFailed { .. } => "dependency_failed".into(),
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                "node_started",
                "node_completed",
                "node_started",
                "hitl_suspended",
                "node_failed",
                "dependency_failed"
            ]
        );
        assert!(recorded
            .iter()
            .any(|e| matches!(e, DagEvent::NodeFailed { node_id, reason }
                if node_id == "gated" && reason == "denied by user")));
        assert!(recorded.iter().any(
            |e| matches!(e, DagEvent::DependencyFailed { node_id, blocked_by }
                if node_id == "after" && blocked_by == "gated")
        ));
        assert!(!recorded
            .iter()
            .any(|e| matches!(e, DagEvent::NodeStarted { node_id, .. } if node_id == "after")));
    }

    #[tokio::test(start_paused = true)]
    async fn spec_011_r5_timeout_marks_step_failed() {
        let plan = DagPlan {
            trace_id: "agent-hitl-timeout".into(),
            nodes: vec![
                DagNode {
                    id: "gated".into(),
                    tool_name: "os.clipboard.write".into(),
                    risk_tier: RiskTier::Tier1StateMutating,
                    arguments: json!({ "text": "done" }),
                    depends_on: vec![],
                },
                DagNode {
                    id: "after".into(),
                    tool_name: "os.files.find".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({}),
                    depends_on: vec!["gated".into()],
                },
            ],
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);
        let hitl = Arc::new(HitlBroker::new());
        let run = hitl.begin_run(TEST_OWNER);

        let err = execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &run,
            move |ev| {
                events_cb.lock().expect("events").push(ev);
            },
            Arc::new(|tool, args| -> ToolExecFuture {
                Box::pin(async move { Ok(json!({ "tool": tool, "args": args })) })
            }),
        )
        .await
        .expect_err("an unanswered HITL confirmation must time out");

        assert!(
            matches!(err, AiError::HitlDenied { ref reason, .. } if reason.contains("timed out")),
            "unexpected error: {err:?}"
        );
        assert!(
            !hitl.has_pending(),
            "an expired confirmation must release its registration without a host-side reset"
        );
        let recorded = events.lock().expect("events");
        assert!(recorded
            .iter()
            .any(|e| matches!(e, DagEvent::NodeFailed { node_id, reason }
                if node_id == "gated" && reason.contains("timed out"))));
        assert!(recorded.iter().any(
            |e| matches!(e, DagEvent::DependencyFailed { node_id, blocked_by }
                if node_id == "after" && blocked_by == "gated")
        ));
        assert!(!recorded
            .iter()
            .any(|e| matches!(e, DagEvent::NodeStarted { node_id, .. } if node_id == "after")));
    }

    #[tokio::test]
    async fn spec_011_r5_completed_safe_result_survives_later_denial() {
        let plan = DagPlan {
            trace_id: "agent-hitl-surviving-completions".into(),
            nodes: vec![
                DagNode {
                    id: "safe_1".into(),
                    tool_name: "os.clipboard.read".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({}),
                    depends_on: vec![],
                },
                DagNode {
                    id: "safe_2".into(),
                    tool_name: "os.files.find".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({ "query": "spec" }),
                    depends_on: vec![],
                },
                DagNode {
                    id: "gated".into(),
                    tool_name: "os.clipboard.write".into(),
                    risk_tier: RiskTier::Tier1StateMutating,
                    arguments: json!({ "text": "done" }),
                    depends_on: vec!["safe_1".into(), "safe_2".into()],
                },
            ],
        };
        let broker = Arc::new(HitlBroker::new());
        let broker_trigger = Arc::clone(&broker);
        let run = broker.begin_run(TEST_OWNER);
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);

        let err = execute_dag(
            &plan,
            Arc::new(PolicyGuard::new()),
            &run,
            move |ev| {
                if matches!(ev, DagEvent::HitlSuspended { .. }) {
                    assert!(decide(&broker_trigger, &ev, HitlResolution::Deny));
                }
                events_cb.lock().expect("events").push(ev);
            },
            Arc::new(|tool, args| -> ToolExecFuture {
                Box::pin(async move { Ok(json!({ "tool": tool, "args": args })) })
            }),
        )
        .await
        .expect_err("a denied HITL node must end the turn");

        assert!(matches!(err, AiError::HitlDenied { .. }));
        let recorded = events.lock().expect("events");
        for completed_id in ["safe_1", "safe_2"] {
            assert!(
                recorded.iter().any(|e| matches!(
                    e,
                    DagEvent::NodeCompleted { node_id, .. } if node_id == completed_id
                )),
                "{completed_id} must keep its completed event"
            );
            assert!(
                !recorded.iter().any(|e| matches!(
                    e,
                    DagEvent::NodeFailed { node_id, .. } if node_id == completed_id
                )),
                "{completed_id} must not be rewritten as failed"
            );
        }
        assert!(recorded
            .iter()
            .any(|e| matches!(e, DagEvent::NodeFailed { node_id, .. } if node_id == "gated")));
    }

    #[tokio::test]
    async fn spec_011_r3_and_r4_enforces_bounds_and_interpolates_jsonpath() {
        let too_many = DagPlan {
            trace_id: "too-many".into(),
            nodes: (0..=MAX_DAG_NODES)
                .map(|i| DagNode {
                    id: format!("n{i}"),
                    tool_name: "os.clipboard.read".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({}),
                    depends_on: vec![],
                })
                .collect(),
        };
        let hitl = Arc::new(HitlBroker::new());
        let bounds_run = hitl.begin_run(TEST_OWNER);
        let err = execute_dag(
            &too_many,
            Arc::new(PolicyGuard::new()),
            &bounds_run,
            |_| {},
            Arc::new(|_, _| Box::pin(async { Ok(json!({})) }) as ToolExecFuture),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("nodes"));

        let pipe_plan = DagPlan {
            trace_id: "pipe".into(),
            nodes: vec![
                DagNode {
                    id: "step1".into(),
                    tool_name: "os.clipboard.read".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({}),
                    depends_on: vec![],
                },
                DagNode {
                    id: "step2".into(),
                    tool_name: "os.files.find".into(),
                    risk_tier: RiskTier::Tier0ReadOnly,
                    arguments: json!({ "query": "$node.step1.output.payload.keyword" }),
                    depends_on: vec!["step1".into()],
                },
            ],
        };
        let pipe_run = hitl.begin_run(TEST_OWNER);
        let out = execute_dag(
            &pipe_plan,
            Arc::new(PolicyGuard::new()),
            &pipe_run,
            |_| {},
            Arc::new(|tool, args| {
                Box::pin(async move {
                    if tool == "os.clipboard.read" {
                        Ok(json!({ "payload": { "keyword": "readme.md" } }))
                    } else {
                        Ok(args)
                    }
                }) as ToolExecFuture
            }),
        )
        .await
        .unwrap();
        assert_eq!(out["step2"]["query"], "readme.md");
    }

    #[tokio::test]
    async fn spec_016_r6_agent_prompt_enforces_tier2_per_call_and_streams_events() {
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

        let guard = Arc::new(PolicyGuard::new());
        let hitl = Arc::new(HitlBroker::new());
        let broker = ModelBroker::new();
        let client = reqwest::Client::new();
        let keys = NoopApiKeyProvider;

        // Tier-2 ApproveSession must be rejected; ApproveOnce must NOT grant future calls.
        let plan_tier2 = DagPlan {
            trace_id: "t2-check".into(),
            nodes: vec![DagNode {
                id: "danger_1".into(),
                tool_name: "mcp.shell.exec".into(),
                risk_tier: RiskTier::Tier2DestructiveOrExternal,
                arguments: json!({ "cmd": "rm -rf /tmp/x" }),
                depends_on: vec![],
            }],
        };

        // SPEC-007-R7a: the broker refuses a Tier-2 session grant without consuming the
        // approval, so the card stays live and the host can still settle it. The planner's
        // own Tier-2 check is the second gate behind that refusal.
        let t2_run = hitl.begin_run(TEST_OWNER);
        let hitl_session_try = Arc::clone(&hitl);
        let session_answer = Arc::new(Mutex::new(None));
        let session_answer_cb = Arc::clone(&session_answer);
        let denied = execute_dag(
            &plan_tier2,
            Arc::clone(&guard),
            &t2_run,
            move |ev| {
                if matches!(ev, DagEvent::HitlSuspended { .. }) {
                    let refused = decide(&hitl_session_try, &ev, HitlResolution::ApproveSession);
                    session_answer_cb.lock().expect("answer").replace(refused);
                    assert!(decide(&hitl_session_try, &ev, HitlResolution::Deny));
                }
            },
            Arc::new(|_, _| Box::pin(async { Ok(json!({ "ok": true })) }) as ToolExecFuture),
        )
        .await
        .unwrap_err();
        assert_eq!(
            session_answer.lock().expect("answer").take(),
            Some(false),
            "a Tier-2 approval must not accept a session grant"
        );
        assert!(
            matches!(denied, AiError::HitlDenied { ref reason, .. } if reason == "denied by user"),
            "the refusal must leave the card answerable: {denied:?}"
        );
        assert!(
            !hitl.has_pending(),
            "the deny must release the Tier-2 registration"
        );

        // Now execute submit_agent_prompt offline against @shell tool with per-call ApproveOnce.
        // SPEC-016-R6b: the prompt turn is its own run with its own policy guard.
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);
        let hitl_once = Arc::clone(&hitl);
        let prompt_run = hitl.begin_run(TEST_OWNER);
        let res = execute_agent_prompt(
            AgentPromptRequest {
                prompt: "Run @shell command",
                trace_id: "agent-trace-1",
                chips: &[AgentPromptChip {
                    kind: "clipboard".into(),
                    label: "Clipboard".into(),
                    value: "echo hi".into(),
                }],
                profile: ModelProfileKind::Balanced,
            },
            &client,
            &broker,
            &keys,
            &registry,
            Arc::new(PolicyGuard::new()),
            &prompt_run,
            move |ev| {
                if matches!(ev, AgentStreamEvent::HitlSuspended { .. }) {
                    assert!(decide_agent(&hitl_once, &ev, HitlResolution::ApproveOnce));
                }
                events_cb.lock().expect("events").push(ev);
            },
            Arc::new(|tool, args| {
                Box::pin(async move { Ok(json!({ "tool": tool, "args": args })) }) as ToolExecFuture
            }),
        )
        .await
        .unwrap();

        assert_eq!(res.trace_id, "agent-trace-1");
        assert_eq!(res.run_id, prompt_run.id());
        assert!(!res.completed_nodes.is_empty());
        let recorded = events.lock().expect("events");
        assert!(recorded
            .iter()
            .any(|e| matches!(e, AgentStreamEvent::HitlSuspended { .. })));
        assert!(recorded
            .iter()
            .any(|e| matches!(e, AgentStreamEvent::Token { .. })));
        assert!(recorded
            .iter()
            .any(|e| matches!(e, AgentStreamEvent::Completed { .. })));
        assert!(
            !hitl.has_pending(),
            "every settled card of the prompt run must be released"
        );
    }
}
