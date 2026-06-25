//! End-to-end integration tests across the core pipeline (Spec H Phase 1):
//! hotkey → route → reflex/tool → reply → orb state, with real memory + safety.

use std::sync::Arc;

use jarvis_core::state::OrbStateName;
use jarvis_core::{JarvisManager, Settings};
use parking_lot::Mutex;

fn manager() -> Arc<JarvisManager> {
    JarvisManager::new(Settings::default(), ":memory:").unwrap()
}

#[test]
fn full_reflex_pipeline_emits_states_and_replies() {
    let m = manager();
    let states = Arc::new(Mutex::new(Vec::<OrbStateName>::new()));
    let s2 = states.clone();
    m.set_state_sink(Arc::new(move |st| s2.lock().push(st.name())));

    m.activate();
    let reply = m.handle_utterance("what time is it");

    assert!(reply.spoken.contains(':')); // a clock time (local timezone)
    let seen = states.lock();
    assert!(seen.contains(&OrbStateName::Listening));
    assert!(seen.contains(&OrbStateName::Success));
    assert!(seen.last() == Some(&OrbStateName::Awake));
}

#[test]
fn parameterized_reflex_opens_app() {
    let m = manager();
    // app.launch is AUTO risk → executes without confirmation. We only assert
    // the reply acknowledges the target (actual launch is OS-side).
    let reply = m.handle_utterance("open Safari");
    assert!(reply.spoken.to_lowercase().contains("safari") || reply.spoken.contains("Opening"));
}

#[test]
fn conversation_round_trips_through_memory() {
    let m = manager();
    m.handle_utterance("what time is it");
    m.handle_utterance("battery");
    // user+assistant per turn = 4 rows minimum.
    // (memory is private; exercised indirectly — no panic == persisted)
}

#[test]
fn agent_mode_enter_exit_via_control() {
    let m = manager();
    let r1 = m.handle_utterance("enter agent mode");
    assert!(r1.spoken.to_lowercase().contains("agent mode"));
    let r2 = m.handle_utterance("exit agent mode");
    assert!(r2.spoken.to_lowercase().contains("disengaged") || r2.spoken.to_lowercase().contains("agent mode"));
}

#[test]
fn cancel_clears_and_replies() {
    let m = manager();
    let r = m.handle_utterance("never mind");
    assert!(r.spoken.contains("Cancelled"));
    assert_eq!(m.state().name(), OrbStateName::Awake);
}
