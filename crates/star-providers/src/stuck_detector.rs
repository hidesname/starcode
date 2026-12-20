//! O(20) sliding-window stuck-loop & stagnation detector (OpenHands MIT pattern).
//!
//! Catches repeating identical tool calls, repeating tool errors, alternating 2-step cycles,
//! and repeated empty/identical assistant outputs so autonomous loops never burn tokens forever.

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

const WINDOW: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
struct StepSig {
    action_hash: u64,
    outcome_hash: u64,
    is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StuckVerdict {
    Ok,
    /// First time a loop pattern is caught: inject a steering hint so the agent can pivot.
    Warn(String),
    /// Agent kept looping after warning (or exceeded hard limits): abort gracefully.
    Abort(String),
}

#[derive(Debug, Clone)]
pub struct StuckDetector {
    history: VecDeque<StepSig>,
    monologue_hashes: VecDeque<u64>,
    context_errors: usize,
    warned_once: bool,
    step_count: usize,
    max_steps: usize,
}

impl Default for StuckDetector {
    fn default() -> Self {
        Self::new(40)
    }
}

impl StuckDetector {
    pub fn new(max_steps: usize) -> Self {
        Self {
            history: VecDeque::with_capacity(WINDOW),
            monologue_hashes: VecDeque::with_capacity(8),
            context_errors: 0,
            warned_once: false,
            step_count: 0,
            max_steps: max_steps.max(4),
        }
    }

    pub fn record_step_boundary(&mut self) -> StuckVerdict {
        self.step_count += 1;
        if self.step_count > self.max_steps {
            return StuckVerdict::Abort(format!(
                "Stopped after reaching the {} step safety limit.",
                self.max_steps
            ));
        }
        StuckVerdict::Ok
    }

    pub fn record_tool_outcome(
        &mut self,
        tool_name: &str,
        args_json: &str,
        output: &str,
        is_error: bool,
    ) -> StuckVerdict {
        let lower = output.to_ascii_lowercase();
        if is_error
            && (lower.contains("context length")
                || lower.contains("maximum context")
                || lower.contains("too many tokens"))
        {
            self.context_errors += 1;
            if self.context_errors >= 2 {
                return StuckVerdict::Abort(
                    "Repeated context-length errors detected; run compaction or /handoff.".into(),
                );
            }
        }

        let sig = StepSig {
            action_hash: hash_pair(tool_name, args_json),
            outcome_hash: hash_str(&output[..output.len().min(512)]),
            is_error,
        };
        if self.history.len() == WINDOW {
            self.history.pop_front();
        }
        self.history.push_back(sig);

        if let Some(reason) = self.detect_pattern() {
            if !self.warned_once {
                self.warned_once = true;
                return StuckVerdict::Warn(format!(
                    "Loop guard notice: {reason} Stop repeating the same call; change your strategy, inspect a different file, or ask the user for clarification."
                ));
            }
            return StuckVerdict::Abort(format!("Stopped stuck loop: {reason}"));
        }
        StuckVerdict::Ok
    }

    pub fn record_assistant_text(&mut self, text: &str) -> StuckVerdict {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return StuckVerdict::Ok;
        }
        let h = hash_str(trimmed);
        if self.monologue_hashes.len() == 6 {
            self.monologue_hashes.pop_front();
        }
        self.monologue_hashes.push_back(h);
        if self.monologue_hashes.len() >= 3 {
            let n = self.monologue_hashes.len();
            if self.monologue_hashes[n - 1] == self.monologue_hashes[n - 2]
                && self.monologue_hashes[n - 2] == self.monologue_hashes[n - 3]
            {
                return StuckVerdict::Abort(
                    "Stopped repeated identical assistant responses with no progress.".into(),
                );
            }
        }
        StuckVerdict::Ok
    }

    fn detect_pattern(&self) -> Option<&'static str> {
        let len = self.history.len();

        // Pattern 1: 4 identical consecutive action + observation pairs
        if len >= 4 {
            let last = &self.history[len - 1];
            if (1..4).all(|k| &self.history[len - 1 - k] == last) {
                return Some("4 identical consecutive tool calls with the same result.");
            }
        }

        // Pattern 2: 3 identical consecutive failing tool calls
        if len >= 3 {
            let last = &self.history[len - 1];
            if last.is_error
                && (1..3).all(|k| {
                    let prev = &self.history[len - 1 - k];
                    prev.is_error && prev.action_hash == last.action_hash
                })
            {
                return Some("3 consecutive failing calls to the same tool with identical arguments.");
            }
        }

        // Pattern 3: Alternating 2-step cycle A, B, A, B, A, B
        if len >= 6 {
            let a = &self.history[len - 2];
            let b = &self.history[len - 1];
            if a.action_hash != b.action_hash
                && self.history[len - 4] == *a
                && self.history[len - 3] == *b
                && self.history[len - 6] == *a
                && self.history[len - 5] == *b
            {
                return Some("alternating 2-step tool loop detected.");
            }
        }

        None
    }
}

fn hash_str(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn hash_pair(a: &str, b: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    a.hash(&mut h);
    0xffu8.hash(&mut h);
    b.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_repeating_errors_and_alternating_loops() {
        let mut d = StuckDetector::new(20);
        assert_eq!(d.record_tool_outcome("edit_file", "{}", "not found", true), StuckVerdict::Ok);
        assert_eq!(d.record_tool_outcome("edit_file", "{}", "not found", true), StuckVerdict::Ok);
        assert!(matches!(
            d.record_tool_outcome("edit_file", "{}", "not found", true),
            StuckVerdict::Warn(_)
        ));
        assert!(matches!(
            d.record_tool_outcome("edit_file", "{}", "not found", true),
            StuckVerdict::Abort(_)
        ));

        let mut alt = StuckDetector::new(20);
        for _ in 0..2 {
            assert_eq!(alt.record_tool_outcome("read_file", "a", "1", false), StuckVerdict::Ok);
            assert_eq!(alt.record_tool_outcome("read_file", "b", "2", false), StuckVerdict::Ok);
        }
        assert_eq!(alt.record_tool_outcome("read_file", "a", "1", false), StuckVerdict::Ok);
        assert!(matches!(
            alt.record_tool_outcome("read_file", "b", "2", false),
            StuckVerdict::Warn(_)
        ));
    }
}
