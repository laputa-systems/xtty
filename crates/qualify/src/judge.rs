//! Compares the reports of terminals with the specifications and with
//! each other.

use std::collections::BTreeMap;

use crate::cases::{Size, cases};

pub struct Report {
    size: Size,
    replies: BTreeMap<String, String>,
}

impl Report {
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let (rows, columns) = lines.next()?.split_once(' ')?;
        let size = Size { rows: rows.parse().ok()?, columns: columns.parse().ok()? };
        let replies = lines
            .map(|line| line.split_once('\t').map(|(name, reply)| (name.to_owned(), reply.to_owned())))
            .collect::<Option<_>>()?;
        Some(Self { size, replies })
    }

    /// The expected and received reply to every case.
    fn answers(&self) -> Vec<(&'static str, String, Option<&str>)> {
        let answer = |case: crate::cases::Case| {
            (case.name, case.expect.escape_ascii().to_string(), self.replies.get(case.name).map(String::as_str))
        };
        cases(&self.size).into_iter().map(answer).collect()
    }
}

/// Where a terminal is known to leave the specification, and why.
type Known = &'static [(&'static str, &'static str)];

const LNM: (&str, &str) = ("LF with LNM returns", "the engine applies LNM to the Return key only");
const CANDIDATE: Known = &[LNM];
const CONTROL: &str = "its Wayland frontend sends the control character as text";
const KEYSYM: &str = "its Wayland frontend gives the encoder the keysym as a character";
const NUMBER: &str = "its Wayland frontend knows keys by their number only";
const SHIFT: &str = "its Wayland frontend does not say that Shift chose the character";
const ORACLE: Known = &[
    LNM,
    ("Alt+Delete", KEYSYM),
    ("Alt+F5", KEYSYM),
    ("Ctrl+a", CONTROL),
    ("Ctrl+c", CONTROL),
    ("Ctrl+space", CONTROL),
    ("Alt+a", KEYSYM),
    ("Ctrl+Alt+a", CONTROL),
    ("flags 5 Ctrl+Shift+y", CONTROL),
    ("German Ctrl+z", CONTROL),
    ("German Alt+\u{f6}", KEYSYM),
    ("French Ctrl+a", CONTROL),
    ("loose Ctrl+a", NUMBER),
    ("loose Up", NUMBER),
    ("loose F1", NUMBER),
    ("loose Delete", NUMBER),
    ("flag 1 Shift+a", SHIFT),
    ("flag 1 Shift+1", SHIFT),
    ("flag 1 loose Ctrl+a", NUMBER),
    ("flags 9 loose text", NUMBER),
];
/// These say nothing about the engine, only that the case is not universal.
const REFERENCE: Known = &[
    ("LF with LNM returns", "foot has no LNM"),
    ("CUD stops at the bottom margin", "foot ignores margins here"),
    ("CUU stops at the top margin", "foot ignores margins here"),
    ("a stray byte is one replacement", "foot drops bad bytes"),
    ("an overlong form is one for each byte", "foot drops bad bytes"),
    ("flags 9 Shift+a", "foot leaves the modifier's own bit out of its press"),
    ("flags 5 German Ctrl+z", "foot leaves out the base layout key"),
    ("flags 5 German Ctrl+\u{f6}", "foot leaves out the base layout key"),
    ("flags 5 French Ctrl+a", "foot leaves out the base layout key"),
];

/// One line for each problem. Every terminal must follow the specification
/// except where a reason is given, and there a candidate must match the oracle.
pub fn judge(oracle: &Report, reference: &Report, candidates: &[(&str, Report)]) -> Vec<String> {
    let mut terminals = vec![("oracle", oracle, ORACLE), ("reference", reference, REFERENCE)];
    terminals.extend(candidates.iter().map(|(name, report)| (*name, report, CANDIDATE)));
    let mut problems = Vec::new();
    for (terminal, report, known) in terminals {
        for (name, expect, reply) in report.answers() {
            let is_known = known.iter().any(|(known, _)| *known == name);
            let sent = reply.unwrap_or("nothing");
            if (sent == expect) == is_known {
                let note = if is_known { ", listed as a known difference," } else { "" };
                problems.push(format!("{name}{note}: {terminal} sent {sent}, the specification says {expect}"));
            }
        }
    }
    for (terminal, candidate) in candidates {
        for (name, _) in CANDIDATE {
            let [ours, theirs] = [candidate, oracle].map(|report| report.replies.get(*name));
            if ours != theirs {
                problems.push(format!("{name}: {terminal} sent {ours:?}, oracle sent {theirs:?}"));
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A terminal that follows the specification except where it is known not to.
    fn report(known: Known) -> Report {
        let size = Size { rows: 30, columns: 100 };
        let mut text = "30 100\n".to_owned();
        for case in cases(&size) {
            let different = known.iter().any(|(name, _)| *name == case.name);
            let reply = if different { "wrong".to_owned() } else { case.expect.escape_ascii().to_string() };
            text += &format!("{}\t{reply}\n", case.name);
        }
        Report::parse(&text).unwrap()
    }

    #[test]
    fn every_wrong_or_missing_reply_is_a_problem() {
        let (oracle, reference) = (report(ORACLE), report(REFERENCE));
        let judged = |candidate| judge(&oracle, &reference, &[("good", report(CANDIDATE)), ("tested", candidate)]);
        assert_eq!(judged(report(CANDIDATE)), [""; 0]);
        for case in cases(&oracle.size) {
            let mut wrong = report(CANDIDATE);
            wrong.replies.insert(case.name.to_owned(), "another".to_owned());
            assert_eq!(judged(wrong).len(), 1, "{}", case.name);
            let mut missing = report(CANDIDATE);
            missing.replies.remove(case.name);
            assert_eq!(judged(missing).len(), 1, "{}", case.name);
        }
    }

    #[test]
    fn a_known_difference_names_a_case() {
        let cases = cases(&Size { rows: 30, columns: 100 });
        for (name, _) in ORACLE.iter().chain(CANDIDATE).chain(REFERENCE) {
            assert!(cases.iter().any(|case| case.name == *name), "{name}");
        }
    }
}
