//! Regular expressions of `pattern` validations (E04-012).
//!
//! Patterns are compiled with the [`regex`] crate, whose matching time is linear in the size
//! of the input: there is no backtracking, so "catastrophic" patterns such as `(a+)+$` cannot
//! hang the server. On top of that, the pattern text, the compiled program and the lazy DFA
//! are bounded, so a hostile pattern cannot exhaust memory either. Look-around and
//! back-references are not supported (publish rejects them).
//!
//! A pattern must match the **whole** value (it is anchored as `^(?:pattern)$`), like the
//! HTML `pattern` attribute the runtime UI uses for instant feedback.

use regex::{Regex, RegexBuilder};

/// Longest pattern text accepted, in bytes.
pub const MAX_PATTERN_LEN: usize = 500;
/// Upper bound for the compiled program, in bytes.
const SIZE_LIMIT: usize = 256 * 1024;
/// Upper bound for the lazy DFA cache, in bytes.
const DFA_SIZE_LIMIT: usize = 1024 * 1024;
/// Maximum nesting depth of groups and repetitions.
const NEST_LIMIT: u32 = 32;

/// Compiles a validation pattern anchored to the whole value.
///
/// # Errors
/// A human-readable reason when the pattern is too long, invalid, or too large.
pub fn compile(pattern: &str) -> Result<Regex, String> {
    if pattern.len() > MAX_PATTERN_LEN {
        return Err(format!(
            "pattern is longer than {MAX_PATTERN_LEN} characters"
        ));
    }
    RegexBuilder::new(&format!("^(?:{pattern})$"))
        .size_limit(SIZE_LIMIT)
        .dfa_size_limit(DFA_SIZE_LIMIT)
        .nest_limit(NEST_LIMIT)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => "pattern is too complex".to_owned(),
            other => {
                // The first line names the problem; the rest repeats the pattern with a caret.
                let text = other.to_string();
                let reason = text
                    .lines()
                    .rev()
                    .find(|l| l.starts_with("error:"))
                    .map_or(text.as_str(), |l| l.trim_start_matches("error:").trim());
                format!("invalid pattern: {reason}")
            }
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn anchors_to_the_whole_value() {
        let re = compile("[A-Z]{2}-[0-9]{3}").unwrap();
        assert!(re.is_match("PR-001"));
        assert!(!re.is_match("xPR-001"));
        assert!(!re.is_match("PR-0012"));
        // Alternation stays inside the anchors.
        let re = compile("a|b").unwrap();
        assert!(re.is_match("a") && re.is_match("b") && !re.is_match("ab"));
    }

    #[test]
    fn rejects_unsupported_too_long_and_too_big_patterns() {
        assert!(compile("(?=a)a").unwrap_err().contains("invalid pattern"));
        assert!(compile(r"(a)\1").unwrap_err().contains("invalid pattern"));
        assert!(compile("[").unwrap_err().contains("invalid pattern"));
        assert!(
            compile(&"a".repeat(MAX_PATTERN_LEN + 1))
                .unwrap_err()
                .contains("longer")
        );
        // Counted repetition explodes the compiled program.
        assert!(
            compile(r"(\w{100}){100}")
                .unwrap_err()
                .contains("too complex")
        );
        assert!(compile(&format!("{}a{}", "(".repeat(40), ")".repeat(40))).is_err());
    }

    #[test]
    fn catastrophic_patterns_run_in_linear_time() {
        // Classic ReDoS shapes that take exponential time in backtracking engines.
        let input = format!("{}!", "a".repeat(100_000));
        for pattern in ["(a+)+", "(a|a)*", "(a|aa)+", "(.*a){12}", "([a-zA-Z]+)*"] {
            let re = compile(pattern).unwrap();
            let start = Instant::now();
            assert!(!re.is_match(&input), "{pattern}");
            // Generous margin for slow CI machines; a backtracking engine would never finish.
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{pattern} took {:?}",
                start.elapsed()
            );
        }
    }
}
