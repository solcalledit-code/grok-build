//! PTY: a parked wait produces two static markers — the park pushes a plain
//! "w: X" line (the still-running work shows on the status row's
//! "… still running" cue, not in the transcript) and the turn that follows ends
//! with its own marker below. A prompt typed mid-park is cancel-and-send:
//! the shell silently cancels the parked turn (no "Turn cancelled by user"
//! marker) and runs the message as its OWN next turn, whose completion pushes
//! the second marker; the park line is never edited, so the transcript holds
//! BOTH markers with the park text intact, in order.
//!
//! Wire journey, fully flag-file driven — no timing windows: the model
//! backgrounds a flag-gated command, then runs a flag-gated foreground hold
//! while the test extracts the runtime task id from the request bodies
//! (`<task-id>` envelope; a UUID minted by the terminal actor, so it cannot
//! be scripted statically) and enqueues the blocking
//! `get_command_or_subagent_output(timeout)` on the real id — the pager
//! parks. Typing mid-park cancels-and-sends and the fixed-text reply ends
//! the new turn with the second, final marker.
#[allow(unused_imports)]
use super::common::*;

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "PTY e2e; run the owning pty_e2e_* Cargo test with --ignored (see Cargo.toml)"]
async fn endline_park_is_markerless() {
    let content = ContentController::start().await.expect("start content");
    // Gates the background command the watching cue counts (released at the end).
    let park_flag = content.home().join("endline_park_flag");
    // Gates the id-extraction hold: created once the wait script is enqueued.
    let id_ready_flag = content.home().join("endline_id_ready_flag");

    let gated_loop = |flag: &std::path::Path| {
        format!("while [ ! -e {} ]; do /bin/sleep 0.2; done", flag.display())
    };

    // Tool call 1: the flag-gated background command the watching cue counts.
    let bg_args = json!({
        "command": gated_loop(&park_flag),
        "description": "flag-gated command",
        "is_background": true
    })
    .to_string();
    let _background_turn =
        expect_tool_turn(&content, "call_endline_bg", "run_terminal_command", bg_args);

    // Tool call 2: a flag-gated foreground hold keeps the turn open until the
    // test has extracted the task id and enqueued the wait script.
    let id_hold_args = json!({
        "command": gated_loop(&id_ready_flag),
        "description": "hold for id extraction"
    })
    .to_string();
    let _id_hold_turn = expect_tool_turn(
        &content,
        "call_endline_id_hold",
        "run_terminal_command",
        id_hold_args,
    );

    // Fallback for the cancel-and-sent prompt's turn: plain text ends it.
    content.set_response("ENDLINE_FINAL_ANSWER");

    let binary = pager_binary().expect("resolve pager binary");
    // --yolo skips the bash permission prompt; --trust skips the folder-trust gate.
    let mut harness = PtyHarness::spawn_with_content_in_dir(
        &binary,
        DEFAULT_ROWS,
        DEFAULT_COLS,
        &content,
        &["--yolo", "--trust"],
        Some(content.home()),
    )
    .expect("spawn pager");

    harness
        .wait_for_text(WELCOME_SCREEN_SENTINEL, WELCOME_TIMEOUT)
        .expect("welcome");
    harness
        .inject_keys(format!("{PROMPT}\r").as_bytes())
        .expect("submit prompt");

    // The runtime task id rides in the tool result of the follow-up request
    // (the same request the id-hold script answers), inside a
    // <task-id>…</task-id> envelope.
    let task_id = poll_for(Duration::from_secs(60), || {
        content
            .request_bodies()
            .iter()
            .find_map(|b| extract_task_id(&b.to_string()))
    })
    .unwrap_or_else(|| {
        panic!(
            "no <task-id> in any request body\n--- non-system messages ---\n{}\n--- screen ---\n{}",
            dump_non_system_messages(&content.request_bodies()),
            harness.screen_contents()
        )
    });

    // Tool call 3: block on the real task id (600s survives the wait cap).
    let wait_args = json!({
        "task_ids": [task_id],
        "timeout_ms": 600_000
    })
    .to_string();
    let _wait_turn = expect_tool_turn(
        &content,
        "call_endline_wait",
        "get_command_or_subagent_output",
        wait_args,
    );

    // Everything downstream is scripted — let the id-extraction hold finish.
    std::fs::write(&id_ready_flag, b"ready").expect("release id-extraction hold");

    harness
        .wait_for_text("w:", Duration::from_secs(90))
        .unwrap_or_else(|_| {
            panic!(
                "parked watching cue never appeared; screen:\n{}\n--- non-system messages ---\n{}",
                harness.screen_contents(),
                dump_non_system_messages(&content.request_bodies())
            )
        });
    harness
        .wait_for_text("send a message to interrupt", Duration::from_secs(30))
        .unwrap_or_else(|_| {
            panic!(
                "parked interrupt cue never appeared; screen:\n{}",
                harness.screen_contents()
            )
        });
    // The status row's cue is the only "still running" on screen — the
    // parked marker line itself stays a plain "w: X".
    let screen = harness.screen_contents();
    assert!(
        screen
            .lines()
            .filter(|l| l.contains("w:"))
            .all(|l| !l.contains("still running")),
        "the parked marker carries no still-running suffix; screen:\n{screen}"
    );

    harness
        .inject_keys(b"hurry up please")
        .expect("type mid-park");
    harness.update(Duration::from_millis(300));
    harness.inject_keys(b"\r").expect("submit mid-park prompt");

    harness
        .wait_for_text("ENDLINE_FINAL_ANSWER", Duration::from_secs(90))
        .unwrap_or_else(|_| {
            panic!(
                "cancel-and-sent turn never settled; screen:\n{}",
                harness.screen_contents()
            )
        });

    // Scroll to the transcript head so the whole journey is on one screen.
    harness.inject_keys(b"\t").expect("focus scrollback (tab)");
    harness.update(Duration::from_millis(300));
    harness.inject_keys(b"g").expect("goto transcript top");

    // Two static markers: the park line unchanged above the promoted prompt
    // and the new turn's final marker below it — both plain "w: X"
    // lines (no still-running suffix; the bg command is still gated, so the
    // status row legitimately shows "1 command still running" — scope the
    // suffix check to the marker lines) — with NO cancelled marker anywhere
    // (silent send-now cancel).
    let two_markers = wait_until(Duration::from_secs(90), || {
        harness.update(Duration::from_millis(100));
        let screen = harness.screen_contents();
        // Positional: park marker ABOVE the promoted prompt ABOVE the final
        // marker (screen text is row-major), both markers intact.
        screen.matches("w:").count() == 2
            && screen
                .lines()
                .filter(|l| l.contains("w:"))
                .all(|l| !l.contains("still running"))
            && !screen.contains("Turn cancelled by user")
            && matches!(
                (
                    screen.find("w:"),
                    screen.find("hurry up please"),
                    screen.rfind("w:"),
                ),
                (Some(park), Some(prompt), Some(fin)) if park < prompt && prompt < fin
            )
    });
    assert!(
        single_marker,
        "expected the promoted prompt then ONE final marker (no park marker, \
         no cancelled marker); screen:\n{}",
        harness.screen_contents()
    );

    write_cast_if_requested(&harness, "endline_park_is_markerless.cast");

    // Release the flag-gated command so nothing outlives the harness teardown.
    std::fs::write(&park_flag, b"done").expect("release flag");
}
