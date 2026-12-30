//! What a UCI engine says, read: its options, its `info` lines and its `bestmove`.
//!
//! UCI is lines of words, and engines take liberties with it: fields in any order, words of their
//! own, scores left out. Reading is therefore forgiving. A line that makes no sense is ignored
//! and a missing field is missing, because the one line the translator can't do without is
//! `bestmove`.
//!
//! ## Pitfalls
//!
//! - **An option's name has spaces** (`Skill Level`, `Clear Hash`), so it ends at the word `type`.
//! - **`string` takes the rest of an `info` line**, whatever words are in it.
//! - **Names are matched without regard to case**, as UCI says.

use cnp::engine::{Bound, Score};

/// A setting the engine offers (`option name … type …`).
#[derive(Clone, Debug, PartialEq)]
pub struct EngineOption {
    /// Its name, as the engine writes it.
    pub name: String,
    /// What it takes.
    pub kind: OptionKind,
}

/// What an [`EngineOption`] takes.
#[derive(Clone, Debug, PartialEq)]
pub enum OptionKind {
    /// On or off.
    Check {
        /// What it is unless set.
        default: bool,
    },
    /// A whole number in a range.
    Spin {
        /// What it is unless set.
        default: i64,
        /// The least it may be.
        min: i64,
        /// The most it may be.
        max: i64,
    },
    /// One of some words.
    Combo {
        /// What it is unless set.
        default: String,
        /// The words it may be.
        choices: Vec<String>,
    },
    /// Something to do rather than a value to keep, such as clearing the hash table.
    Button,
    /// Any text, such as a file's path.
    Text {
        /// What it is unless set. Empty for UCI's `<empty>`.
        default: String,
    },
}

impl EngineOption {
    /// Whether `value` is one the option takes.
    pub fn takes(&self, value: &str) -> bool {
        match &self.kind {
            OptionKind::Check { .. } => matches!(value, "true" | "false"),
            OptionKind::Spin { min, max, .. } => value
                .parse::<i64>()
                .is_ok_and(|value| (*min..=*max).contains(&value)),
            OptionKind::Combo { choices, .. } => choices
                .iter()
                .any(|choice| choice.eq_ignore_ascii_case(value)),
            OptionKind::Button => value.is_empty(),
            // A line break would start another command.
            OptionKind::Text { .. } => !value.contains(char::is_control),
        }
    }
}

/// Reads what follows `option` in the engine's list. `None` for one that can't be understood.
pub(crate) fn read_option(words: &[&str]) -> Option<EngineOption> {
    const KEYS: [&str; 6] = ["name", "type", "default", "min", "max", "var"];
    let start = words.iter().position(|word| *word == "name")? + 1;
    let end = start + words[start..].iter().position(|word| *word == "type")?;
    let name = words[start..end].join(" ");
    if name.is_empty() {
        return None;
    }
    let rest = &words[end..];
    // A value runs to the next key.
    let values = |key: &str| -> Vec<String> {
        rest.iter()
            .enumerate()
            .filter(|(_, word)| **word == key)
            .map(|(at, _)| {
                let value: Vec<&str> = rest[at + 1..]
                    .iter()
                    .take_while(|word| !KEYS.contains(word))
                    .copied()
                    .collect();
                value.join(" ")
            })
            .collect()
    };
    let value = |key: &str| values(key).into_iter().next();
    let number = |key: &str| value(key)?.parse::<i64>().ok();
    let kind = match *rest.get(1)? {
        "check" => OptionKind::Check {
            default: value("default").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        },
        "spin" => {
            let (min, max) = (number("min")?, number("max")?);
            OptionKind::Spin {
                default: number("default").unwrap_or(min),
                min,
                max,
            }
        }
        "combo" => OptionKind::Combo {
            default: value("default").unwrap_or_default(),
            choices: values("var"),
        },
        "button" => OptionKind::Button,
        "string" => OptionKind::Text {
            default: value("default")
                .filter(|v| v != "<empty>")
                .unwrap_or_default(),
        },
        _ => return None,
    };
    Some(EngineOption { name, kind })
}

/// An `info` line that scores a line of moves.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Info {
    pub(crate) multipv: u32,
    pub(crate) depth: u32,
    pub(crate) sel_depth: u32,
    pub(crate) score: Score,
    pub(crate) pv: Vec<String>,
    pub(crate) nodes: u64,
    pub(crate) nps: Option<u64>,
    pub(crate) hash_full: Option<u32>,
    pub(crate) tb_hits: Option<u64>,
}

/// Reads what follows `info`. `None` unless it has a score.
pub(crate) fn read_info(words: &[&str]) -> Option<Info> {
    // The moves come last, and `string` takes the rest of the line.
    let end = words
        .iter()
        .position(|word| *word == "string")
        .unwrap_or(words.len());
    let (facts, pv) = match words[..end].iter().position(|word| *word == "pv") {
        Some(at) => (&words[..at], &words[at + 1..end]),
        None => (&words[..end], &[][..]),
    };
    let after = |key: &str| {
        let at = facts.iter().position(|word| *word == key)?;
        facts.get(at + 1).copied()
    };
    let number = |key: &str| after(key)?.parse::<u64>().ok();
    let small = |key: &str| number(key).map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    let at = facts.iter().position(|word| *word == "score")?;
    let value = facts.get(at + 2)?.parse::<i32>().ok()?;
    let mut score = match *facts.get(at + 1)? {
        "cp" => Score::cp(value),
        "mate" => Score::mate(value),
        _ => return None,
    };
    if facts.contains(&"lowerbound") {
        score.bound = Bound::Lower;
    } else if facts.contains(&"upperbound") {
        score.bound = Bound::Upper;
    }
    Some(Info {
        multipv: small("multipv").unwrap_or(1),
        depth: small("depth").unwrap_or(0),
        sel_depth: small("seldepth").unwrap_or(0),
        score,
        pv: pv.iter().map(|word| word.to_string()).collect(),
        nodes: number("nodes").unwrap_or(0),
        nps: number("nps"),
        hash_full: small("hashfull"),
        tb_hits: number("tbhits"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(line: &str) -> Option<EngineOption> {
        read_option(&line.split_whitespace().collect::<Vec<_>>())
    }

    fn info(line: &str) -> Option<Info> {
        read_info(&line.split_whitespace().collect::<Vec<_>>())
    }

    #[test]
    fn options_are_read_as_engines_write_them() {
        let elo = option("name UCI_Elo type spin default 1320 min 1320 max 3190").unwrap();
        assert_eq!(
            elo.kind,
            OptionKind::Spin {
                default: 1320,
                min: 1320,
                max: 3190
            }
        );
        assert!(elo.takes("1320") && elo.takes("3190"));
        assert!(!elo.takes("1319") && !elo.takes("3191") && !elo.takes("strong"));

        let clear = option("name Clear Hash type button").unwrap();
        assert_eq!(
            (clear.name.as_str(), &clear.kind),
            ("Clear Hash", &OptionKind::Button)
        );

        let style =
            option("name Style type combo default Normal var Solid var Very Risky").unwrap();
        assert!(style.takes("very risky") && !style.takes("Wild"));

        let file = option("name SyzygyPath type string default <empty>").unwrap();
        assert_eq!(
            file.kind,
            OptionKind::Text {
                default: String::new()
            }
        );
        assert!(file.takes("/some where/files") && !file.takes("x\nquit"));

        for broken in [
            "",
            "name",
            "name X",
            "name X type",
            "name X type spin",
            "name type spin",
        ] {
            assert_eq!(option(broken), None, "{broken:?}");
        }
    }

    #[test]
    fn an_info_line_gives_its_score_and_line() {
        let read = info(
            "depth 21 seldepth 33 multipv 2 score cp -35 upperbound wdl 1 900 99 nodes 24000312 \
             nps 2000000 hashfull 512 tbhits 3 time 9120 pv e2e4 e7e5",
        )
        .unwrap();
        assert_eq!((read.depth, read.sel_depth, read.multipv), (21, 33, 2));
        assert_eq!(read.score.bound, Bound::Upper);
        assert_eq!(read.nodes, 24_000_312);
        assert_eq!(read.pv, ["e2e4", "e7e5"]);
        assert_eq!(
            info("depth 5 score mate -2 pv e2e4").unwrap().score,
            Score::mate(-2)
        );
    }

    #[test]
    fn an_info_line_without_a_score_is_nothing() {
        for line in [
            "",
            "depth 5 currmove e2e4 currmovenumber 1",
            "string score cp 5",
            "score cp",
            "score cp many",
            "score wdl 5 5 5",
        ] {
            assert_eq!(info(line), None, "{line:?}");
        }
    }
}
