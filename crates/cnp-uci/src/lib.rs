//! Makes a UCI engine a Chess Node Protocol node.
//!
//! Most chess engines speak [UCI](https://www.chessprogramming.org/UCI), a protocol of text lines
//! from 2000. This crate stands between one and a CNP client: it reads the client's requests,
//! says the UCI commands that mean the same, and turns what the engine answers into CNP's
//! results. A client written for CNP can then play against an engine that has never heard
//! of it.
//!
//! ```text
//! client ── CNP ──▶ cnp-uci ── UCI ──▶ engine
//! ```
//!
//! The crate reads and writes streams, and starts nothing. The program that starts the engine
//! gives [`Engine::greet`] its standard input and output, sets what it likes with
//! [`Engine::set`], and hands [`Engine::serve`] the client's end. Ending the process is that
//! program's too (see the pitfalls). The `cnp-uci` binary does all of it for one engine:
//!
//! ```sh
//! cnp-uci --option Threads=4 -- path/to/engine
//! ```
//!
//! # What it offers
//!
//! `clock` and `progress` always; `multipv`, `ponder`, `chess960` and `strength` when the engine
//! lists the options they need. It offers nothing UCI has no words for (`window`, `techniques`,
//! `evaluate`, `tree`, `root`, `deterministic`), nor `mate` and `rootMoves`: UCI has words for
//! those two, but an engine that doesn't know them ignores them and can't be asked whether it does.
//!
//! # What isn't the same, and how it is bridged
//!
//! - **A cancelled search still answers.** CNP drops a search at once. A UCI engine told to `stop`
//!   sends its `bestmove` when it gets round to it, with nothing to say which search it is for. So
//!   the next search waits until the cancelled one has answered, or its move would be played in the
//!   wrong position. What the client says of the waiting search (stop, cancel, the ponder hit) is
//!   kept for it.
//! - **Pondering.** CNP counts a search's time from the ponder hit, and a UCI engine counts
//!   `movetime` from `go ponder`. The translator keeps that time itself and says `stop`. An
//!   engine that answers before the hit is held back until it.
//! - **Strength** is `UCI_LimitStrength` and `UCI_Elo`, so ratings are on the engine's own scale. A
//!   rating outside its range is refused, never changed.
//! - **The rules.** UCI can't refuse a position. The translator checks positions and moves itself,
//!   answers a finished game without the engine, and reports an engine that plays an illegal
//!   move as an error.
//!
//! # Pitfalls
//!
//! - **A weakened engine's score is its best line's**, not that of the move it chose to play. Its
//!   `pv` is then just the move.
//! - **`serve` returning isn't the process ending.** It has said `quit` by then, but an engine
//!   may take its time, or ignore it. Wait a little, then kill it, or it is left running.
//! - **[`Engine::greet`] waits.** A program that isn't an engine usually says nothing at all, which
//!   can only be told from a slow engine by waiting. Don't call it where a wait shows.

mod board;
mod engine;
mod node;
mod uci;

pub use engine::{About, Engine, NotAnEngine, SetError};
pub use node::Ended;
pub use uci::{EngineOption, OptionKind};
