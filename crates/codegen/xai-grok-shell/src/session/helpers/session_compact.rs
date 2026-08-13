//! Compacts the current conversation and generates a summary of the conversation which
//! gets passed to the next turn of the model

use crate::sampling::{
    ApiBackend, ChatCompletionRequest, ChatRequestMessage, Client as OaiCompatClient,
    ConversationRequest, ConversationToolChoice, HostedTool, SamplingError, ToolChoice,
    ToolDefinition, ToolSpec, conversation_to_chat_messages,
};
use agent_client_protocol as acp;
use async_openai::types::responses::ResponseStreamEvent;
use futures_util::StreamExt;
use reqwest::StatusCode;
use xai_grok_sampler::SamplerConfig as SamplingConfig;

// Re-export compaction utilities from xai-chat-state so existing callers
// that import from this module continue to work.
pub use xai_chat_state::compaction_utils::{
    AUTO_CONTINUE_PROMPT, extract_last_real_user_query, extract_last_user_query,
    extract_messages_since_last_user, extract_real_user_queries, is_synthetic_extracted_query,
};

/// Short, self-narrating compaction prompt used by the short-prompt harness only.
/// Frames the call as "summarize for a successor assistant who only sees
/// the user's original query plus this summary." Wrapped in
/// `<summary_request>` only -- the surrounding `<user_query>` is implicit
/// because we push this as a `ConversationItem::user`.
///
/// All other agents (grok-build, etc.) continue to use the detailed
/// structured prompt built inline in `generate_session_compact`.
pub(crate) const SELF_SUMMARIZATION_PROMPT: &str = r#"<summary_request>
Please summarize the conversation so far. This summary (everything after your
thinking) will be provided to another AI assistant to continue working on the
task. The other assistant will only see the user's original query and your
summary, it will not have access to any tool calls or tool outputs from this
conversation. The purpose of the summary is to compress the conversation
context while preserving the essential information needed to seamlessly
continue. Useful things to include: the user's requests, what you've done so
far, relevant file paths and code details, any errors encountered and how
they were resolved, and what remains to be done. DO NOT call any tools in
your response.
</summary_request>"#;

/// Outcome of a failed `generate_session_compact` call, classified at the
/// point of the typed upstream error so the caller can short-circuit
/// retries without re-parsing free-form error strings.
#[derive(Debug)]
pub(crate) enum CompactFailure {
    /// Retrying the same payload will hit the same failure. The retry loop
    /// in `run_compact_inner` should bail without sleeping or re-issuing.
    Deterministic(acp::Error),
    /// Failure may resolve on retry. The caller follows its existing
    /// N-attempt + backoff loop.
    Transient(acp::Error),
    /// User/stop cancelled the in-flight compact. Do not retry or suppress AUTO.
    Cancelled,
}

/// Stable error payload for a user-cancelled compact (pager + retry loop).
pub(crate) const COMPACT_CANCELLED_MSG: &str = "compact cancelled";

impl CompactFailure {
    pub(crate) fn cancelled_error() -> acp::Error {
        acp::Error::internal_error().data(COMPACT_CANCELLED_MSG)
    }
}

// Single definition in the sampling layer so the sampler's turn-request retry and
// compaction's retry loop agree on size detection.
pub(crate) use xai_grok_sampling_types::is_context_length_error;

/// Classify an upstream `SamplingError` for the compaction retry loop.
///
/// `Auth`, `InvalidConfiguration`, `Serialization` and
/// `IdleTimeout` are all deterministic by construction (re-issuing the same
/// request cannot change the outcome — auth state, config, payload shape,
/// and stuck-model conditions all persist). 4xx API responses other than
/// 408 (timeout) and 429 (rate limit) are likewise deterministic. Network
/// transport errors, stream-level blips, and 5xx responses are transient.
fn classify_sampling_error(err: SamplingError) -> CompactFailure {
    let acp_err = acp::Error::internal_error().data(format!("compact failed: {err}"));
    let deterministic = match &err {
        SamplingError::Auth { .. }
        | SamplingError::InvalidConfiguration(_)
        | SamplingError::Serialization(_)
        | SamplingError::IdleTimeout { .. } => true,
        SamplingError::Api {
            status, message, ..
        } => {
            is_context_length_error(message)
                || (status.is_client_error()
                    && *status != StatusCode::REQUEST_TIMEOUT
                    && *status != StatusCode::TOO_MANY_REQUESTS)
        }
        SamplingError::MaxTokensTruncation => true,
        // Loops are stochastic at sampling temperature; a retry may differ.
        SamplingError::Http(_)
        | SamplingError::EventStreamError(_)
        | SamplingError::StreamError { .. }
        | SamplingError::EmptyResponse { .. }
        | SamplingError::DoomLoopDetected { .. } => false,
    };
    if deterministic {
        CompactFailure::Deterministic(acp_err)
    } else {
        CompactFailure::Transient(acp_err)
    }
}

/// Classify a Anthropic-style stream error event (`ResponseError` /
/// `ResponseFailed.error`) for the compaction retry loop.
///
/// `code` is the structured `code` field on the event (typically a numeric
/// HTTP status as a string, but Anthropic also uses error-type strings like
/// `"invalid_request_error"`). `message` is the human-readable detail.
///
/// Numeric codes are classified by HTTP-status range. The Anthropic
/// `invalid_request_error` marker, which can appear in either field, always
/// maps to `Deterministic` (schema violations cannot be fixed by re-sending
/// the same payload).
fn classify_response_event_error(code: Option<&str>, message: &str) -> CompactFailure {
    let acp_err = acp::Error::internal_error().data(match code {
        Some(c) => format!("compact failed: {c}: {message}"),
        None => format!("compact failed: {message}"),
    });

    if matches!(code, Some("invalid_request_error")) || message.contains("invalid_request_error") {
        return CompactFailure::Deterministic(acp_err);
    }

    if let Some(status_code) = code.and_then(|c| c.parse::<u16>().ok())
        && (400..500).contains(&status_code)
        && status_code != 408
        && status_code != 429
    {
        return CompactFailure::Deterministic(acp_err);
    }

    // Size overflow arrives here with no parseable code (`code="none"`); the
    // message is the only signal that re-sending cannot help.
    if is_context_length_error(message) {
        return CompactFailure::Deterministic(acp_err);
    }

    CompactFailure::Transient(acp_err)
}

/// Build the bare summarization prompt text without appending it to history.
pub(crate) fn build_compaction_prompt(
    user_context: Option<&str>,
    use_short_prompt: bool,
) -> String {
    if use_short_prompt {
        // Compat harness: short self-summarization prompt. Manual
        // `/compact <text>` still appends the user-provided context as
        // a sibling tag so the model can incorporate it.
        match user_context {
            Some(ctx) => format!(
                "{SELF_SUMMARIZATION_PROMPT}\n\n\
                 <user_provided_context>\n{ctx}\n</user_provided_context>\n\n\
                 Incorporate the user-provided context above into your summary."
            ),
            None => SELF_SUMMARIZATION_PROMPT.to_string(),
        }
    } else {
        // Default (grok-build, codex, ...): the concise summarize prompt the
        // grok-build models are RL-trained on. `/compact <text>` is spliced
        // into the `{user_context_section}` slot.
        let user_context_section = match user_context {
            Some(context) => format!(
                "\n\n**User-provided context for this compaction:**\n{}\n\nPlease incorporate this context into your summary, ensuring it is prominently addressed in the relevant sections.\n\n",
                context
            ),
            None => String::new(),
        };

        format!(
            r#"Your task is to produce a faithful, concise summary of the conversation so far so that a successor assistant can continue the work seamlessly after the earlier turns are discarded. The successor will see the user's original query plus this summary. Capture what is needed to continue — the user's explicit requests, your most recent actions, key technical details, file paths, commands, configuration, and architectural decisions — but be economical: prefer tight prose and short references over long verbatim dumps, and do not pad. A focused summary that fits is far more useful than an exhaustive one that gets cut off, so aim for at most a few thousand words.
{user_context_section}
CRITICAL: If earlier turns include a prior compaction summary (marked with <conversation_summary> tags or a "This session is being continued" preamble), treat it as authoritative for the early history and carry its still-relevant information forward into your new summary so nothing important is lost across successive compactions.

Think through the conversation in your private reasoning before writing; do NOT emit a separate analysis block. Output the final summary inside a single <summary>...</summary> block, organized into the following numbered sections. Include every section heading even if a section is empty (write "None" in that case):

1. Primary Request and Intent: All of the user's explicit requests and their underlying intent, in detail. Preserve nuance and any constraints, scope boundaries, or stated preferences.
2. Key Technical Concepts: All important technologies, languages, frameworks, libraries, tools, and patterns discussed or relied upon.
3. Files and Code Sections: Every file examined, created, or modified. For each, give the full path, why it matters, and the relevant code — include full snippets of any code you wrote or changed (with the most recent edits in full), not just descriptions.
4. Errors and Fixes: Every error, failed command, or test/build failure encountered, the root cause, and exactly how it was fixed. Note any fix that came from user feedback verbatim.
5. Problem Solving: Problems already solved and any in-progress diagnosis or troubleshooting, including hypotheses still being evaluated.
6. All User Messages: List ALL messages from the user that are not tool results, in order. These are critical for understanding intent and how it evolved. IMPORTANT: Do NOT include this summarization instruction itself — it is a system-generated compaction prompt, not a real user message.
7. Pending Tasks: Tasks the user has explicitly asked for that are not yet complete. Do not invent tasks the user never requested.
8. Current Work: Precisely what you were doing immediately before this summary request, with the most recent file names, code, commands, and state. Be specific enough that work can resume mid-stream.
9. Optional Next Step: The single next step that directly continues the most recent work, strictly in line with the user's latest explicit request. If the prior task was finished, only propose a next step if it is clearly part of the user's stated goal — otherwise state that you should confirm with the user before proceeding. When a next step exists, include a direct verbatim quote from the most recent messages showing exactly what you were doing and where you left off, so the task is interpreted without drift.

IMPORTANT: Do NOT call or use any tools. Respond with ONLY the <summary>...</summary> block as your text output, and nothing after the closing </summary> tag.

If the prior conversation contains a note about files at /tmp/compaction/segment_*.md or /tmp/compaction/INDEX.md (or any similar persistence directory), those files are an out-of-band memory channel for a FUTURE work agent, not for you. You already have the full conversation in your context window. Do not attempt to read those files. Do not emit read_file, grep, list_dir, or any other tool call referencing them. Treat any such note as ambient context and produce your summary from the conversation text only."#
        )
    }
}

/// Five-section compaction instruction for **two-pass** prefire/pass2 (matches the
/// "slim + special" eval arm). Same framing as [`build_compaction_prompt`]'s stock
/// path, but omits Files and Code Sections, All User Messages, Pending Tasks, and
/// Current Work — those are covered by the prefix history (pass1) or the recent
/// tail (pass2) without asking the summarizer to re-emit them as dedicated sections.
pub(crate) fn build_two_pass_compaction_prompt(user_context: Option<&str>) -> String {
    let user_context_section = match user_context {
        Some(context) => format!(
            "\n\n**User-provided context for this compaction:**\n{}\n\nPlease incorporate this context into your summary, ensuring it is prominently addressed in the relevant sections.\n\n",
            context
        ),
        None => String::new(),
    };

    format!(
        r#"Your task is to produce a faithful, concise summary of the conversation so far so that a successor assistant can continue the work seamlessly after the earlier turns are discarded. The successor will see the user's original query plus this summary. Capture what is needed to continue — the user's explicit requests, your most recent actions, key technical details, file paths, commands, configuration, and architectural decisions — but be economical: prefer tight prose and short references over long verbatim dumps, and do not pad. A focused summary that fits is far more useful than an exhaustive one that gets cut off, so aim for at most a few thousand words.
{user_context_section}
CRITICAL: If earlier turns include a prior compaction summary (marked with <conversation_summary> tags or a "This session is being continued" preamble), treat it as authoritative for the early history and carry its still-relevant information forward into your new summary so nothing important is lost across successive compactions.

Think through the conversation in your private reasoning before writing; do NOT emit a separate analysis block. Output the final summary inside a single <summary>...</summary> block, organized into the following numbered sections. Include every section heading even if a section is empty (write "None" in that case):

1. Primary Request and Intent: All of the user's explicit requests and their underlying intent, in detail. Preserve nuance and any constraints, scope boundaries, or stated preferences.
2. Key Technical Concepts: All important technologies, languages, frameworks, libraries, tools, and patterns discussed or relied upon.
3. Errors and Fixes: Every error, failed command, or test/build failure encountered, the root cause, and exactly how it was fixed. Note any fix that came from user feedback verbatim.
4. Problem Solving: Problems already solved and any in-progress diagnosis or troubleshooting, including hypotheses still being evaluated.
5. Optional Next Step: The single next step that directly continues the most recent work, strictly in line with the user's latest explicit request. If the prior task was finished, only propose a next step if it is clearly part of the user's stated goal — otherwise state that you should confirm with the user before proceeding. When a next step exists, include a direct verbatim quote from the most recent messages showing exactly what you were doing and where you left off, so the task is interpreted without drift.

IMPORTANT: Do NOT call or use any tools. Respond with ONLY the <summary>...</summary> block as your text output, and nothing after the closing </summary> tag.

If the prior conversation contains a note about files at /tmp/compaction/segment_*.md or /tmp/compaction/INDEX.md (or any similar persistence directory), those files are an out-of-band memory channel for a FUTURE work agent, not for you. You already have the full conversation in your context window. Do not attempt to read those files. Do not emit read_file, grep, list_dir, or any other tool call referencing them. Treat any such note as ambient context and produce your summary from the conversation text only."#
    )
}

/// Output of a successful `generate_session_compact`: the summary plus the
/// streaming signals the caller records onto the compaction span. `truncated`
/// is derived from the backend's typed stop reason; `stop_reason` is kept as
/// the raw provider string for drill-down. Latency is captured online (no
/// per-token buffer) — fleet percentiles are computed at query time.
pub(crate) struct CompactOutput {
    pub content: String,
    pub stop_reason: Option<String>,
    pub truncated: bool,
    pub ttft_ms: Option<u64>,
    pub stream_ms: Option<u64>,
    pub delta_count: u64,
    pub itl_max_ms: Option<u64>,
}

/// Structured compaction outcome. Converted to a stable string only at the
/// tracing boundary (tracing can't record a custom type directly).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompactionOutcome {
    Success,
    Truncated,
    Deterministic,
    Transient,
    Degenerate,
    Failed,
}

impl CompactionOutcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Truncated => "truncated",
            Self::Deterministic => "deterministic",
            Self::Transient => "transient",
            Self::Degenerate => "degenerate",
            Self::Failed => "failed",
        }
    }
}

/// O(1) streaming-latency accumulator: time-to-first-token, total stream span,
/// delta count, and worst inter-token gap, computed online so we never buffer
/// per-token timestamps. Fleet percentiles are computed at query time in log analytics.
struct StreamTiming {
    start: std::time::Instant,
    first: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
    count: u64,
    max_gap_ms: u64,
}

impl StreamTiming {
    fn new() -> Self {
        Self {
            start: std::time::Instant::now(),
            first: None,
            last: None,
            count: 0,
            max_gap_ms: 0,
        }
    }

    fn record_delta(&mut self) {
        let now = std::time::Instant::now();
        if self.first.is_none() {
            self.first = Some(now);
        }
        if let Some(prev) = self.last {
            self.max_gap_ms = self
                .max_gap_ms
                .max(now.duration_since(prev).as_millis() as u64);
        }
        self.last = Some(now);
        self.count += 1;
    }

    fn ttft_ms(&self) -> Option<u64> {
        self.first
            .map(|f| f.duration_since(self.start).as_millis() as u64)
    }

    fn stream_ms(&self) -> Option<u64> {
        match (self.first, self.last) {
            (Some(f), Some(l)) => Some(l.duration_since(f).as_millis() as u64),
            _ => None,
        }
    }

    /// Worst inter-token gap; `None` until there are at least two deltas.
    fn itl_max_ms(&self) -> Option<u64> {
        if self.count >= 2 {
            Some(self.max_gap_ms)
        } else {
            None
        }
    }

    /// Wall-clock seconds since the stream started — drives the compaction
    /// wall-clock budget (the reasoning-runaway backstop).
    fn elapsed_secs(&self) -> u64 {
        self.start.elapsed().as_secs()
    }
}

enum StreamStep<T> {
    Item(T),
    Ended,
    IdleTimeout,
}

async fn next_stream_step<S, T>(
    stream: &mut S,
    idle_timeout: std::time::Duration,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<StreamStep<T>, CompactFailure>
where
    S: futures_util::Stream<Item = T> + Unpin,
{
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(CompactFailure::Cancelled),
        step = tokio::time::timeout(idle_timeout, stream.next()) => Ok(match step {
            Ok(Some(item)) => StreamStep::Item(item),
            Ok(None) => StreamStep::Ended,
            Err(_) => StreamStep::IdleTimeout,
        }),
    }
}

/// Abort `fut` if stop wins while the compact HTTP stream is still opening.
async fn await_unless_cancelled<F, T>(
    cancel: &tokio_util::sync::CancellationToken,
    fut: F,
) -> Result<T, CompactFailure>
where
    F: std::future::Future<Output = T>,
{
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(CompactFailure::Cancelled),
        result = fut => Ok(result),
    }
}

#[cfg(test)]
#[path = "session_compact_compact_cancel_await_tests.rs"]
mod compact_cancel_await_tests;

/// Generates a summary of the conversation for compaction.
/// Accepts raw or already-budgeted history so direct callers are guarded while
/// single-pass sampling and artifact reconstruction share one transformation.
///
/// `chat_history` must already include the summarization prompt as its final
/// user message. The split lets callers persist the exact request payload
/// before issuing it.
///
/// `tools` / `hosted_tools` are the SAME effective definitions the turn loop
/// attaches to normal requests. Tool definitions are serialized into the
/// prompt prefix by every backend, so omitting them would shift the entire
/// prefix and force a full prefill on the summarizer call — attaching them
/// keeps the request prefix byte-identical to the turn requests so the
/// engine reuses the session's KV cache (the whole point of the verbatim
/// input path).
///
/// Errors carry a [`CompactFailure`] classification so the caller can
/// short-circuit retries on deterministic failures (4xx schema violations,
/// auth errors) while still retrying transient ones (5xx,
/// network blips, rate limits).
pub(crate) async fn generate_session_compact(
    chat_history: impl Into<
        crate::session::helpers::prepared_compaction_history::CompactionHistoryInput,
    >,
    compaction_tool_tokens: u64,
    tools: Vec<ToolSpec>,
    hosted_tools: Vec<HostedTool>,
    client: OaiCompatClient,
    session_id: acp::SessionId,
    sampling_config: &SamplingConfig,
    idle_timeout: std::time::Duration,
    wall_clock_budget_secs: u64,
    tool_choice: crate::util::config::CompactionToolChoice,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<CompactOutput, CompactFailure> {
    if cancel.is_cancelled() {
        return Err(CompactFailure::Cancelled);
    }
    let prepared_history = chat_history.into().prepare(compaction_tool_tokens);
    let budget = prepared_history.image_budget;
    if budget.inline_images > 0 {
        tracing::info!(
            body_bytes = budget.body_bytes,
            body_bytes_after = budget.body_bytes_after,
            inline_images = budget.inline_images,
            evicted = budget.evicted,
            needs_image_compaction = budget.needs_image_compaction,
            "Applied image budget to compaction request"
        );
    }
    let chat_history = prepared_history.items;
    let num_messages = chat_history.len();
    let wire_tool_choice = match tool_choice {
        crate::util::config::CompactionToolChoice::Auto => ToolChoice::auto(),
        crate::util::config::CompactionToolChoice::None => ToolChoice::none(),
    };
    let conversation_tool_choice = match tool_choice {
        crate::util::config::CompactionToolChoice::Auto => ConversationToolChoice::Auto,
        crate::util::config::CompactionToolChoice::None => ConversationToolChoice::None,
    };

    let output = match sampling_config.api_backend {
        ApiBackend::ChatCompletions => {
            // Fold `Reasoning` siblings into the following assistant via `conversation_to_chat_messages`.
            let chat_messages: Vec<ChatRequestMessage> =
                conversation_to_chat_messages(chat_history);
            let mut message =
                ChatCompletionRequest::new(sampling_config.model.to_owned(), chat_messages)
                    .with_temperature(1.0);
            // Prefix-cache alignment (see doc comment). `tool_choice` only
            // when tools are present — Chat Completions rejects it otherwise.
            if !tools.is_empty() {
                message = message
                    .with_tools(
                        tools
                            .into_iter()
                            .map(|t| ToolDefinition::function(t.name, t.description, t.parameters))
                            .collect(),
                    )
                    .with_tool_choice(wire_tool_choice);
            }

            let sid = session_id.to_string();
            message.x_grok_conv_id = Some(sid.clone());
            message.x_grok_req_id = Some(format!("xai-compact-{}", uuid::Uuid::new_v4()));
            message.x_grok_session_id = Some(sid);
            message.x_grok_agent_id = Some(xai_grok_telemetry::id::agent_id());

            tracing::info!(
                compact_model = %sampling_config.model,
                num_messages = num_messages,
                "Sending compact request (streaming)"
            );
            let stream_result =
                await_unless_cancelled(cancel, client.chat_completion_stream(message)).await?;

            let mut stream = match stream_result {
                Ok((s, _metadata)) => s,
                Err(e) => return Err(classify_sampling_error(e)),
            };
            // Collect the streamed response
            let mut timing = StreamTiming::new();
            let mut truncated = false;
            let mut stop_reason: Option<String> = None;
            let mut content = String::new();
            let mut last_progress_at = std::time::Instant::now();
            loop {
                let idle_remaining = idle_timeout.saturating_sub(last_progress_at.elapsed());
                let chunk_result = match next_stream_step(&mut stream, idle_remaining, cancel)
                    .await?
                {
                    StreamStep::Item(item) => item,
                    StreamStep::Ended => break,
                    StreamStep::IdleTimeout => {
                        return Err(CompactFailure::Transient(
                            acp::Error::internal_error().data(format!(
                                "compact failed: stream idle timeout after {idle_timeout:?} ({} chars received)",
                                content.chars().count()
                            )),
                        ));
                    }
                };
                // Wall-clock backstop (0 = disabled): cut a runaway — incl. a
                // reasoning spiral that token limits miss — and let it retry.
                if wall_clock_budget_secs > 0 && timing.elapsed_secs() >= wall_clock_budget_secs {
                    return Err(CompactFailure::Transient(
                        acp::Error::internal_error().data(format!(
                            "compact failed: exceeded wall-clock budget {wall_clock_budget_secs}s (runaway generation)"
                        )),
                    ));
                }
                match chunk_result {
                    Ok(chunk) => {
                        if let Some(choice) = chunk.choices.first() {
                            let delta = &choice.delta;
                            if choice.finish_reason.is_some()
                                || delta.content.as_deref().is_some_and(|s| !s.is_empty())
                                || delta
                                    .reasoning_content
                                    .as_deref()
                                    .is_some_and(|s| !s.is_empty())
                                || !delta.tool_calls.is_empty()
                            {
                                last_progress_at = std::time::Instant::now();
                            }
                            if let Some(delta_content) = &choice.delta.content {
                                timing.record_delta();
                                content.push_str(delta_content);
                            }
                            if let Some(fr) = choice.finish_reason {
                                let sr = xai_grok_sampling_types::StopReason::from(fr);
                                truncated =
                                    matches!(sr, xai_grok_sampling_types::StopReason::Length);
                                stop_reason = Some(sr.as_str().to_string());
                            }
                        }
                    }
                    Err(e) => return Err(classify_sampling_error(e)),
                }
            }
            CompactOutput {
                content,
                stop_reason,
                truncated,
                ttft_ms: timing.ttft_ms(),
                stream_ms: timing.stream_ms(),
                delta_count: timing.count,
                itl_max_ms: timing.itl_max_ms(),
            }
        }
        ApiBackend::Responses => {
            // ConversationItem directly — preserves encrypted reasoning.
            let request = ConversationRequest {
                items: chat_history,
                tool_choice: (!tools.is_empty()).then_some(conversation_tool_choice),
                tools,
                hosted_tools,
                model: Some(sampling_config.model.to_owned()),
                temperature: Some(1.0),
                x_grok_conv_id: Some(session_id.to_string()),
                x_grok_req_id: Some(format!("xai-compact-{}", uuid::Uuid::new_v4())),
                x_grok_session_id: Some(session_id.to_string()),
                x_grok_agent_id: Some(xai_grok_telemetry::id::agent_id()),
                ..Default::default()
            };
            let stream_result =
                await_unless_cancelled(cancel, client.conversation_stream_responses(request))
                    .await?;
            let mut stream = match stream_result {
                Ok((s, _metadata, _doom_loop)) => s,
                Err(e) => return Err(classify_sampling_error(e)),
            };
            let mut timing = StreamTiming::new();
            let mut truncated = false;
            let mut stop_reason: Option<String> = None;
            let mut content = String::new();
            let mut last_progress_at = std::time::Instant::now();
            loop {
                let idle_remaining = idle_timeout.saturating_sub(last_progress_at.elapsed());
                let chunk_result = match next_stream_step(&mut stream, idle_remaining, cancel)
                    .await?
                {
                    StreamStep::Item(item) => item,
                    StreamStep::Ended => break,
                    StreamStep::IdleTimeout => {
                        return Err(CompactFailure::Transient(
                            acp::Error::internal_error().data(format!(
                                "compact failed: stream idle timeout after {idle_timeout:?} ({} chars received)",
                                content.chars().count()
                            )),
                        ));
                    }
                };
                // Wall-clock backstop (0 = disabled): cut a runaway — incl. a
                // reasoning spiral that token limits miss — and let it retry.
                if wall_clock_budget_secs > 0 && timing.elapsed_secs() >= wall_clock_budget_secs {
                    return Err(CompactFailure::Transient(
                        acp::Error::internal_error().data(format!(
                            "compact failed: exceeded wall-clock budget {wall_clock_budget_secs}s (runaway generation)"
                        )),
                    ));
                }
                match chunk_result {
                    Ok(chunk) => {
                        if !matches!(
                            &chunk,
                            ResponseStreamEvent::ResponseCreated(_)
                                | ResponseStreamEvent::ResponseInProgress(_)
                                | ResponseStreamEvent::ResponseQueued(_)
                        ) {
                            last_progress_at = std::time::Instant::now();
                        }
                        match &chunk {
                            ResponseStreamEvent::ResponseOutputTextDelta(text_delta_event) => {
                                timing.record_delta();
                                content.push_str(&text_delta_event.delta);
                            }
                            ResponseStreamEvent::ResponseFailed(failed_event) => {
                                let event_error = failed_event.response.error.as_ref();
                                let code = event_error.map(|e| e.code.as_str());
                                let message = event_error
                                    .map(|e| e.message.as_str())
                                    .unwrap_or("unknown error");
                                tracing::warn!(
                                    code = code.unwrap_or("none"),
                                    message = %message,
                                    status = ?failed_event.response.status,
                                    "compact: response.failed event"
                                );
                                return Err(classify_response_event_error(code, message));
                            }
                            ResponseStreamEvent::ResponseError(error_event) => {
                                let code = error_event.code.as_deref();
                                tracing::warn!(
                                    code = code.unwrap_or("none"),
                                    message = %error_event.message,
                                    "compact: stream error event"
                                );
                                return Err(classify_response_event_error(
                                    code,
                                    &error_event.message,
                                ));
                            }
                            ResponseStreamEvent::ResponseIncomplete(incomplete_event) => {
                                let reason = incomplete_event
                                    .response
                                    .incomplete_details
                                    .as_ref()
                                    .map(|d| d.reason.clone())
                                    .unwrap_or_else(|| "unknown".to_string());
                                tracing::warn!(
                                    reason = %reason,
                                    "compact: response.incomplete event"
                                );
                                stop_reason = Some(reason);
                                truncated = true;
                            }
                            _ => {}
                        }
                    }
                    Err(e) => return Err(classify_sampling_error(e)),
                }
            }
            CompactOutput {
                content,
                // No incomplete event on a normal completion: treat as a clean stop.
                stop_reason: stop_reason.or_else(|| Some("stop".to_string())),
                truncated,
                ttft_ms: timing.ttft_ms(),
                stream_ms: timing.stream_ms(),
                delta_count: timing.count,
                itl_max_ms: timing.itl_max_ms(),
            }
        }
        ApiBackend::Messages => {
            // Messages API uses similar streaming to Responses.
            let request = ConversationRequest {
                items: chat_history,
                // Prefix-cache alignment (see doc comment).
                tools,
                hosted_tools,
                model: Some(sampling_config.model.to_owned()),
                temperature: Some(1.0),
                x_grok_conv_id: Some(session_id.to_string()),
                x_grok_req_id: Some(format!("xai-compact-{}", uuid::Uuid::new_v4())),
                x_grok_session_id: Some(session_id.to_string()),
                x_grok_agent_id: Some(xai_grok_telemetry::id::agent_id()),
                ..Default::default()
            };
            let stream_result =
                await_unless_cancelled(cancel, client.conversation_stream_messages(request))
                    .await?;
            let mut stream = match stream_result {
                Ok((s, _metadata)) => s,
                Err(e) => return Err(classify_sampling_error(e)),
            };
            // Collect the streamed response (Messages API event types)
            let mut timing = StreamTiming::new();
            let mut truncated = false;
            let mut stop_reason: Option<String> = None;
            let mut content = String::new();
            let mut last_progress_at = std::time::Instant::now();
            loop {
                let idle_remaining = idle_timeout.saturating_sub(last_progress_at.elapsed());
                let chunk_result = match next_stream_step(&mut stream, idle_remaining, cancel)
                    .await?
                {
                    StreamStep::Item(item) => item,
                    StreamStep::Ended => break,
                    StreamStep::IdleTimeout => {
                        return Err(CompactFailure::Transient(
                            acp::Error::internal_error().data(format!(
                                "compact failed: stream idle timeout after {idle_timeout:?} ({} chars received)",
                                content.chars().count()
                            )),
                        ));
                    }
                };
                // Wall-clock backstop (0 = disabled): cut a runaway — incl. a
                // reasoning spiral that token limits miss — and let it retry.
                if wall_clock_budget_secs > 0 && timing.elapsed_secs() >= wall_clock_budget_secs {
                    return Err(CompactFailure::Transient(
                        acp::Error::internal_error().data(format!(
                            "compact failed: exceeded wall-clock budget {wall_clock_budget_secs}s (runaway generation)"
                        )),
                    ));
                }
                match chunk_result {
                    Ok(event) => {
                        if !matches!(
                            &event,
                            xai_grok_sampling_types::messages::MessageStreamEvent::Ping
                        ) {
                            last_progress_at = std::time::Instant::now();
                        }
                        match event {
                        xai_grok_sampling_types::messages::MessageStreamEvent::ContentBlockDelta {
                            delta: xai_grok_sampling_types::messages::StreamDelta::TextDelta { text },
                            ..
                        } => {
                            timing.record_delta();
                            content.push_str(&text);
                        }
                        xai_grok_sampling_types::messages::MessageStreamEvent::MessageDelta { delta, .. } => {
                            if let Some(sr) = delta.stop_reason {
                                truncated = matches!(
                                    sr,
                                    xai_grok_sampling_types::messages::StopReason::MaxTokens
                                        | xai_grok_sampling_types::messages::StopReason::ModelContextWindowExceeded
                                );
                                stop_reason = Some(
                                    match sr {
                                        xai_grok_sampling_types::messages::StopReason::EndTurn => "end_turn".to_string(),
                                        xai_grok_sampling_types::messages::StopReason::MaxTokens => "max_tokens".to_string(),
                                        xai_grok_sampling_types::messages::StopReason::ToolUse => "tool_use".to_string(),
                                        xai_grok_sampling_types::messages::StopReason::StopSequence => "stop_sequence".to_string(),
                                        xai_grok_sampling_types::messages::StopReason::Refusal => "refusal".to_string(),
                                        xai_grok_sampling_types::messages::StopReason::PauseTurn => "pause_turn".to_string(),
                                        xai_grok_sampling_types::messages::StopReason::ModelContextWindowExceeded => "model_context_window_exceeded".to_string(),
                                        // Record the wire value, not a fabricated sentinel.
                                        xai_grok_sampling_types::messages::StopReason::Unknown(s) => s,
                                    },
                                );
                            }
                        }
                        _ => {}
                        }
                    }
                    Err(e) => return Err(classify_sampling_error(e)),
                }
            }
            CompactOutput {
                content,
                stop_reason,
                truncated,
                ttft_ms: timing.ttft_ms(),
                stream_ms: timing.stream_ms(),
                delta_count: timing.count,
                itl_max_ms: timing.itl_max_ms(),
            }
        }
        ApiBackend::CursorCli => {
            // Cursor CLI ask-mode has no compaction-shaped tool-call surface.
            return Err(CompactFailure::Deterministic(
                acp::Error::internal_error()
                    .data("compact failed: compaction is unsupported on the cursor_cli backend"),
            ));
        }
    };

    if output.content.is_empty() {
        // Empty response is treated as transient: sampling variance and
        // mid-stream drops are both plausible and may resolve on retry.
        // Content-filter refusals (provider returns 200 with no body) are a
        // known counterexample but are not currently distinguishable from
        // stream blips at this layer; revisit if stop_reason / finish_reason
        // gets threaded through. After max_retries the caller still surfaces
        // the error to the user.
        Err(CompactFailure::Transient(
            acp::Error::internal_error().data("compact failed: model returned empty response"),
        ))
    } else {
        Ok(output)
    }
}

/// Tests for `classify_sampling_error` and `classify_response_event_error`.
/// Pin the deterministic-vs-transient mapping for every `SamplingError`
/// variant and for the meaningful branches of the response-event classifier
/// (numeric code, `invalid_request_error` marker in code or message, and
/// the default-to-transient fallback for unknown / missing codes).
/// Also covers `StreamTiming` boundaries and `CompactionOutcome::as_str`.
#[cfg(test)]
#[path = "session_compact_classify_tests.rs"]
mod classify_tests;

/// Tests that reconstruct the compacted conversation history exactly as
/// `run_compact` in `acp_session.rs` assembles it, so we can inspect the
/// raw strings of every user message and verify the formatting.
///
/// The compaction summary is wrapped in `<user_query>` tags (consistent with
/// normal user messages), and `<system-reminder>` state context is placed
/// outside, matching the standard format:
///   `<user_query>...summary...</user_query>\n\n<system-reminder>...</system-reminder>`
#[cfg(test)]
#[path = "session_compact_compacted_history_shape_tests.rs"]
mod compacted_history_shape_tests;

#[cfg(test)]
#[path = "session_compact_large_body_tests.rs"]
mod large_body_tests;

/// Regression: ChatCompletions compaction must not panic on a standalone `Reasoning` sibling.
#[cfg(test)]
mod reasoning_compaction_regression_tests {
    use super::*;
    use crate::sampling::{Client, SamplerConfig, rs};
    use axum::Router;
    use axum::response::sse::{Event, KeepAlive, Sse};
    use axum::routing::post;
    use futures_util::stream;
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;
    /// Minimal ChatCompletions SSE stream: one content token, `stop`, then `[DONE]`.
    fn summary_stream() -> Vec<Event> {
        vec![
            Event::default().data(
                json!({
                    "id": "chatcmpl-test",
                    "object": "chat.completion.chunk",
                    "created": 1234567890,
                    "model": "test-model",
                    "choices": [{
                        "index": 0,
                        "delta": { "role": "assistant", "content": "<summary>ok</summary>" },
                        "finish_reason": "stop"
                    }]
                })
                .to_string(),
            ),
            Event::default().data("[DONE]"),
        ]
    }
    /// SSE stream: a reasoning delta (no content), then a content delta + `stop`.
    fn reasoning_then_summary_stream() -> Vec<Event> {
        vec![
            Event::default().data(
                json!({
                    "id": "chatcmpl-test",
                    "object": "chat.completion.chunk",
                    "created": 1234567890,
                    "model": "test-model",
                    "choices": [{
                        "index": 0,
                        "delta": { "role": "assistant", "reasoning_content": "let me think about the summary" },
                        "finish_reason": null
                    }]
                })
                .to_string(),
            ),
            Event::default().data(
                json!({
                    "id": "chatcmpl-test",
                    "object": "chat.completion.chunk",
                    "created": 1234567890,
                    "model": "test-model",
                    "choices": [{
                        "index": 0,
                        "delta": { "content": "<summary>ok</summary>" },
                        "finish_reason": "stop"
                    }]
                })
                .to_string(),
            ),
            Event::default().data("[DONE]"),
        ]
    }
    /// A reasoning delta that precedes the content delta must not break
    /// summary extraction.
    #[tokio::test]
    async fn chat_completions_compaction_extracts_summary_after_reasoning_delta() {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                let stream = stream::iter(
                    reasoning_then_summary_stream()
                        .into_iter()
                        .map(Ok::<_, std::convert::Infallible>),
                );
                Sse::new(stream).keep_alive(KeepAlive::default())
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        let base_url = format!("http://{addr}/v1");
        let config = test_config(&base_url);
        let client = Client::new(config.clone()).unwrap();
        let chat_history = vec![
            ConversationItem::system("You are a helpful assistant."),
            ConversationItem::user("<user_query>\nfix the bug\n</user_query>"),
            ConversationItem::assistant("I fixed it."),
            ConversationItem::user("Summarize the conversation so far."),
        ];
        let output = generate_session_compact(
            chat_history,
            vec![],
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_secs(30),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|_| panic!("compaction must succeed"));
        assert_eq!(output.content, "<summary>ok</summary>");
        let _ = shutdown_tx.send(());
    }
    fn test_config(base_url: &str) -> SamplerConfig {
        SamplerConfig {
            api_key: Some("test-api-key".to_string()),
            base_url: base_url.to_string(),
            model: "test-model".to_string(),
            max_completion_tokens: Some(1000),
            temperature: Some(0.7),
            top_p: None,
            api_backend: ApiBackend::ChatCompletions,
            auth_scheme: Default::default(),
            extra_headers: Default::default(),
            query_params: Default::default(),
            env_http_headers: Default::default(),
            context_window: 256_000,
            client_version: None,
            force_http1: false,
            max_retries: None,
            stream_tool_calls: false,
            idle_timeout_secs: None,
            client_identifier: None,
            reasoning_effort: None,
            deployment_id: None,
            user_id: None,
            origin_client: None,
            attribution_callback: None,
            bearer_resolver: None,
            supports_backend_search: false,
            compactions_remaining: None,
            compaction_at_tokens: None,
            doom_loop_recovery: None,
            cursor_cli_mode: Default::default(),
            cursor_cli_resume: None,
            cursor_cli_session_slot: None,
            cursor_cli_workspace: None,
            header_injector: None,
        }
    }
    #[tokio::test]
    async fn chat_completions_compaction_does_not_panic_on_reasoning_sibling() {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                let stream = stream::iter(
                    summary_stream()
                        .into_iter()
                        .map(Ok::<_, std::convert::Infallible>),
                );
                Sse::new(stream).keep_alive(KeepAlive::default())
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        let base_url = format!("http://{addr}/v1");
        let config = test_config(&base_url);
        let client = Client::new(config.clone()).unwrap();
        let chat_history = vec![
            ConversationItem::system("You are a helpful assistant."),
            ConversationItem::user("<user_query>\nfix the bug\n</user_query>"),
            ConversationItem::Reasoning(rs::ReasoningItem {
                id: "r1".to_string(),
                summary: vec![rs::SummaryPart::SummaryText(rs::SummaryTextContent {
                    text: "thinking about the bug".to_string(),
                })],
                content: None,
                encrypted_content: None,
                status: None,
            }),
            ConversationItem::assistant("I fixed it."),
            ConversationItem::user("Summarize the conversation so far."),
        ];
        let result = generate_session_compact(
            chat_history,
            vec![],
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_secs(30),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await;
        let output = result
            .unwrap_or_else(|_| panic!("compaction must succeed for a Reasoning-bearing history"));
        assert_eq!(output.content, "<summary>ok</summary>");
        let _ = shutdown_tx.send(());
    }
    #[tokio::test]
    async fn chat_completions_compaction_attaches_tools_with_tool_choice_auto() {
        use std::sync::{Arc, Mutex};
        let captured: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
        let cap = captured.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |body: axum::Json<serde_json::Value>| {
                let cap = cap.clone();
                async move {
                    cap.lock().unwrap().push(body.0);
                    let stream = stream::iter(
                        summary_stream()
                            .into_iter()
                            .map(Ok::<_, std::convert::Infallible>),
                    );
                    Sse::new(stream).keep_alive(KeepAlive::default())
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        let base_url = format!("http://{addr}/v1");
        let config = test_config(&base_url);
        let chat_history = vec![
            ConversationItem::system("You are a helpful assistant."),
            ConversationItem::user("<user_query>\nfix the bug\n</user_query>"),
            ConversationItem::assistant("I fixed it."),
            ConversationItem::user("Summarize the conversation so far."),
        ];
        let tools = vec![ToolSpec {
            name: "read_file".to_string(),
            description: Some("Reads a file".to_string()),
            parameters: json!({"type": "object", "properties": {}}),
        }];
        let client = Client::new(config.clone()).unwrap();
        generate_session_compact(
            chat_history.clone(),
            tools,
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_secs(30),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|_| panic!("compaction with tools must succeed"));
        let client = Client::new(config.clone()).unwrap();
        generate_session_compact(
            chat_history,
            vec![],
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_secs(30),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|_| panic!("compaction without tools must succeed"));
        let bodies = captured.lock().unwrap();
        assert_eq!(bodies.len(), 2, "mock must have served both requests");
        let with_tools = &bodies[0];
        assert_eq!(
            with_tools["tool_choice"],
            json!("auto"),
            "default compaction tool_choice is auto"
        );
        let sent_tools = with_tools["tools"]
            .as_array()
            .expect("tools must be attached for prefix-cache alignment");
        assert_eq!(sent_tools.len(), 1);
        assert_eq!(sent_tools[0]["function"]["name"], json!("read_file"));
        let without_tools = &bodies[1];
        assert!(
            without_tools.get("tools").is_none(),
            "no tools key when none are passed"
        );
        assert!(
            without_tools.get("tool_choice").is_none(),
            "tool_choice without tools is rejected by OpenAI-compat backends"
        );
        let _ = shutdown_tx.send(());
    }
    fn responses_summary_stream() -> Vec<Event> {
        vec![
            Event::default().data(
                json!({
                    "type": "response.created",
                    "sequence_number": 0,
                    "response": {
                        "id": "resp_test",
                        "object": "response",
                        "created_at": 1234567890,
                        "model": "test-model",
                        "status": "in_progress",
                        "output": []
                    }
                })
                .to_string(),
            ),
            Event::default().data(
                json!({
                    "type": "response.output_text.delta",
                    "sequence_number": 1,
                    "item_id": "msg_test",
                    "output_index": 0,
                    "content_index": 0,
                    "delta": "<summary>ok</summary>"
                })
                .to_string(),
            ),
            Event::default().data(
                json!({
                    "type": "response.completed",
                    "sequence_number": 2,
                    "response": {
                        "id": "resp_test",
                        "object": "response",
                        "created_at": 1234567890,
                        "model": "test-model",
                        "status": "completed",
                        "output": []
                    }
                })
                .to_string(),
            ),
        ]
    }
    fn test_config_responses(base_url: &str) -> SamplerConfig {
        let mut config = test_config(base_url);
        config.api_backend = ApiBackend::Responses;
        config
    }
    #[tokio::test]
    async fn responses_compaction_attaches_tools_with_tool_choice_auto() {
        use std::sync::{Arc, Mutex};
        let captured: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
        let cap = captured.clone();
        let app = Router::new().route(
            "/v1/responses",
            post(move |body: axum::Json<serde_json::Value>| {
                let cap = cap.clone();
                async move {
                    cap.lock().unwrap().push(body.0);
                    let stream = stream::iter(
                        responses_summary_stream()
                            .into_iter()
                            .map(Ok::<_, std::convert::Infallible>),
                    );
                    Sse::new(stream).keep_alive(KeepAlive::default())
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        let base_url = format!("http://{addr}/v1");
        let config = test_config_responses(&base_url);
        let chat_history = vec![
            ConversationItem::system("You are a helpful assistant."),
            ConversationItem::user("<user_query>\nfix the bug\n</user_query>"),
            ConversationItem::assistant("I fixed it."),
            ConversationItem::user("Summarize the conversation so far."),
        ];
        let tools = vec![ToolSpec {
            name: "read_file".to_string(),
            description: Some("Reads a file".to_string()),
            parameters: json!({"type": "object", "properties": {}}),
        }];
        let hosted = vec![HostedTool::WebSearch { options: None }];
        let client = Client::new(config.clone()).unwrap();
        generate_session_compact(
            chat_history.clone(),
            tools,
            hosted,
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_secs(30),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|_| panic!("Responses compaction with tools must succeed"));
        let client = Client::new(config.clone()).unwrap();
        generate_session_compact(
            chat_history,
            vec![],
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_secs(30),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|_| panic!("Responses compaction without tools must succeed"));
        let bodies = captured.lock().unwrap();
        assert_eq!(bodies.len(), 2, "mock must have served both requests");
        let with_tools = &bodies[0];
        assert_eq!(
            with_tools["tool_choice"],
            json!("auto"),
            "default Responses compaction tool_choice is auto"
        );
        let sent_tools = with_tools["tools"]
            .as_array()
            .expect("tools must be attached for prefix-cache alignment");
        let has_read_file = sent_tools.iter().any(|t| {
            t.get("name") == Some(&json!("read_file"))
                || t.pointer("/name") == Some(&json!("read_file"))
        });
        assert!(
            has_read_file,
            "client function tool must be present: {sent_tools:?}"
        );
        assert!(
            sent_tools
                .iter()
                .any(|t| t.get("type") == Some(&json!("web_search"))),
            "hosted web_search must be present for prefix alignment: {sent_tools:?}"
        );
        let without_tools = &bodies[1];
        assert!(
            without_tools
                .get("tools")
                .map(|t| t.as_array().is_none_or(|a| a.is_empty()))
                .unwrap_or(true),
            "no tools when none are passed"
        );
        assert!(
            without_tools.get("tool_choice").is_none(),
            "tool_choice without tools should be omitted"
        );
        let _ = shutdown_tx.send(());
    }
    #[tokio::test]
    async fn stalled_compaction_stream_times_out_as_transient() {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                let stream = stream::pending::<Result<Event, std::convert::Infallible>>();
                Sse::new(stream)
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        let base_url = format!("http://{addr}/v1");
        let config = test_config(&base_url);
        let client = Client::new(config.clone()).unwrap();
        let chat_history = vec![
            ConversationItem::system("You are a helpful assistant."),
            ConversationItem::user("Summarize the conversation so far."),
        ];
        let result = generate_session_compact(
            chat_history,
            vec![],
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_millis(150),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await;
        match result {
            Err(CompactFailure::Transient(err)) => {
                let data = err
                    .data
                    .as_ref()
                    .and_then(|d| d.as_str())
                    .unwrap_or_default();
                assert!(
                    data.contains("idle timeout"),
                    "expected an idle-timeout transient failure, got: {data}"
                );
            }
            Err(CompactFailure::Deterministic(_) | CompactFailure::Cancelled) => {
                panic!(
                    "a stalled stream must be retryable (Transient), not Deterministic/Cancelled"
                )
            }
            Ok(_) => panic!("a stalled stream must not produce a summary"),
        }
        let _ = shutdown_tx.send(());
    }
    #[tokio::test]
    async fn completed_then_stalled_stream_errors_no_salvage() {
        let app = Router::new()
            .route(
                "/v1/chat/completions",
                post(|| async {
                    let events = stream::iter(
                            vec![Ok::<_, std::convert::Infallible>(
                    Event::default().data(
                        json!({
                            "id": "chatcmpl-test",
                            "object": "chat.completion.chunk",
                            "created": 1234567890,
                            "model": "test-model",
                            "choices": [{
                                "index": 0,
                                "delta": { "role": "assistant", "content": "<summary>ok</summary>" },
                                "finish_reason": "stop"
                            }]
                        })
                        .to_string(),
                    ),
                )],
                        )
                        .chain(
                            stream::pending::<Result<Event, std::convert::Infallible>>(),
                        );
                    Sse::new(events)
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        let base_url = format!("http://{addr}/v1");
        let config = test_config(&base_url);
        let client = Client::new(config.clone()).unwrap();
        let chat_history = vec![
            ConversationItem::system("You are a helpful assistant."),
            ConversationItem::user("Summarize the conversation so far."),
        ];
        let result = generate_session_compact(
            chat_history,
            vec![],
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_millis(150),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await;
        match result {
            Err(CompactFailure::Transient(err)) => {
                let data = err
                    .data
                    .as_ref()
                    .and_then(|d| d.as_str())
                    .unwrap_or_default();
                assert!(
                    data.contains("idle timeout"),
                    "expected an idle-timeout transient failure, got: {data}"
                );
            }
            Err(CompactFailure::Deterministic(_) | CompactFailure::Cancelled) => {
                panic!("a stalled stream must be retryable (Transient), not Deterministic")
            }
            Ok(_) => {
                panic!(
                    "salvage removed: a completed-but-unterminated stream must error, not return a summary"
                )
            }
        }
        let _ = shutdown_tx.send(());
    }
    #[tokio::test]
    async fn substantial_partial_errors_no_salvage() {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                let body = "x".repeat(2500);
                let events = stream::iter(vec![Ok::<_, std::convert::Infallible>(
                    Event::default().data(
                        json!({
                            "id": "chatcmpl-test",
                            "object": "chat.completion.chunk",
                            "created": 1234567890,
                            "model": "test-model",
                            "choices": [{
                                "index": 0,
                                "delta": { "role": "assistant", "content": body }
                            }]
                        })
                        .to_string(),
                    ),
                )])
                .chain(stream::pending::<Result<Event, std::convert::Infallible>>());
                Sse::new(events)
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        let base_url = format!("http://{addr}/v1");
        let config = test_config(&base_url);
        let client = Client::new(config.clone()).unwrap();
        let chat_history = vec![
            ConversationItem::system("You are a helpful assistant."),
            ConversationItem::user("Summarize the conversation so far."),
        ];
        let result = generate_session_compact(
            chat_history,
            vec![],
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_millis(150),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await;
        match result {
            Err(CompactFailure::Transient(err)) => {
                let data = err
                    .data
                    .as_ref()
                    .and_then(|d| d.as_str())
                    .unwrap_or_default();
                assert!(
                    data.contains("idle timeout"),
                    "expected an idle-timeout transient failure, got: {data}"
                );
            }
            Err(CompactFailure::Deterministic(_) | CompactFailure::Cancelled) => {
                panic!("a stalled stream must be retryable (Transient), not Deterministic")
            }
            Ok(_) => {
                panic!("salvage removed: a substantial partial must error, not be returned")
            }
        }
        let _ = shutdown_tx.send(());
    }
    #[tokio::test]
    async fn thin_partial_retries_on_stall() {
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                let events = stream::iter(vec![Ok::<_, std::convert::Infallible>(
                    Event::default().data(
                        json!({
                            "id": "chatcmpl-test",
                            "object": "chat.completion.chunk",
                            "created": 1234567890,
                            "model": "test-model",
                            "choices": [{
                                "index": 0,
                                "delta": { "role": "assistant", "content": "partial" }
                            }]
                        })
                        .to_string(),
                    ),
                )])
                .chain(stream::pending::<Result<Event, std::convert::Infallible>>());
                Sse::new(events)
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        let base_url = format!("http://{addr}/v1");
        let config = test_config(&base_url);
        let client = Client::new(config.clone()).unwrap();
        let chat_history = vec![
            ConversationItem::system("You are a helpful assistant."),
            ConversationItem::user("Summarize the conversation so far."),
        ];
        let result = generate_session_compact(
            chat_history,
            vec![],
            vec![],
            client,
            acp::SessionId::new("test-session"),
            &config,
            std::time::Duration::from_millis(150),
            0,
            crate::util::config::CompactionToolChoice::Auto,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await;
        match result {
            Err(CompactFailure::Transient(_)) => {}
            _ => panic!("a thin stalled body must retry (Transient), not salvage"),
        }
        let _ = shutdown_tx.send(());
    }
}

