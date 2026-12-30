//! `uci-example-engine`: a small UCI engine to test the translator with.
//!
//! It counts material a few plies ahead and plays badly, but it speaks all the UCI the translator
//! uses: several lines, pondering, Chess960, a clock, a strength to keep to (which it does by
//! playing its second choice), and `stop` in the middle of a search. A real engine isn't in this
//! repository's tests, since they would then need one installed.

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cozy_chess::{Board, Color, GameStatus, Move, Piece, util};

/// The deepest it searches, which takes it long enough to be stopped.
const MAX_DEPTH: u32 = 6;
/// A checkmate's score, less the plies to it.
const MATE: i32 = 30_000;
/// How much of its clock a move may take.
const CLOCK_SHARE: u64 = 30;
/// How often a search with nothing left to do looks whether it may answer.
const WAIT: Duration = Duration::from_millis(1);

/// What a search is told while it runs.
#[derive(Default)]
struct Signals {
    stop: AtomicBool,
    /// On the opponent's time, or with no limit: no answer until `stop` or `ponderhit`.
    hold: AtomicBool,
    /// When the time is up, once it runs.
    deadline: Mutex<Option<Instant>>,
}

impl Signals {
    fn over(&self) -> bool {
        let deadline = *self.deadline.lock().unwrap_or_else(|e| e.into_inner());
        self.stop.load(Ordering::Relaxed)
            || (!self.hold.load(Ordering::Relaxed)
                && deadline.is_some_and(|at| Instant::now() >= at))
    }
}

/// The engine's settings and position.
struct Engine {
    board: Board,
    chess960: bool,
    multipv: usize,
    weak: bool,
}

fn main() {
    let mut engine = Engine {
        board: Board::default(),
        chess960: false,
        multipv: 1,
        weak: false,
    };
    let mut running: Option<(Arc<Signals>, JoinHandle<()>, Option<Duration>)> = None;
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["uci"] => {
                say("id name Example Engine 0.1");
                say("id author the Chess Node Protocol's authors");
                say("option name Hash type spin default 1 min 1 max 64");
                say("option name MultiPV type spin default 1 min 1 max 8");
                say("option name Ponder type check default false");
                say("option name UCI_Chess960 type check default false");
                say("option name UCI_LimitStrength type check default false");
                say("option name UCI_Elo type spin default 800 min 400 max 1200");
                say("uciok");
            }
            ["isready"] => say("readyok"),
            ["setoption", "name", name, "value", value] => match *name {
                "MultiPV" => engine.multipv = value.parse().unwrap_or(1),
                "UCI_Chess960" => engine.chess960 = *value == "true",
                "UCI_LimitStrength" => engine.weak = *value == "true",
                _ => {}
            },
            ["position", "fen", rest @ ..] => {
                let fen = rest[..rest.len().min(6)].join(" ");
                engine.board = fen.parse().expect("the translator sends legal positions");
                for mv in rest.iter().skip(7) {
                    let mv = util::parse_uci_move(&engine.board, mv).expect("a move");
                    engine.board.play(mv);
                }
            }
            ["go", limits @ ..] => {
                let after = |key: &str| -> Option<u64> {
                    let at = limits.iter().position(|word| *word == key)?;
                    limits.get(at + 1)?.parse().ok()
                };
                let clock = match engine.board.side_to_move() {
                    Color::White => after("wtime"),
                    Color::Black => after("btime"),
                };
                let time = after("movetime").or(clock.map(|ms| ms / CLOCK_SHARE));
                let time = time.map(Duration::from_millis);
                let ponder = limits.contains(&"ponder");
                let signals = Arc::new(Signals {
                    hold: AtomicBool::new(ponder || limits.contains(&"infinite")),
                    deadline: Mutex::new(time.map(|time| Instant::now() + time)),
                    ..Signals::default()
                });
                let depth = after("depth").map_or(MAX_DEPTH, |d| d.min(6) as u32);
                let search = Search {
                    board: engine.board.clone(),
                    chess960: engine.chess960,
                    multipv: engine.multipv,
                    weak: engine.weak,
                    nodes: 0,
                    signals: Arc::clone(&signals),
                };
                let thread = thread::spawn(move || search.run(depth));
                running = Some((signals, thread, time));
            }
            ["stop"] => {
                if let Some((signals, thread, _)) = running.take() {
                    signals.stop.store(true, Ordering::Relaxed);
                    let _ = thread.join();
                }
            }
            ["ponderhit"] => {
                if let Some((signals, _, time)) = &running {
                    *signals.deadline.lock().unwrap_or_else(|e| e.into_inner()) =
                        time.map(|time| Instant::now() + time);
                    signals.hold.store(false, Ordering::Relaxed);
                }
            }
            ["quit"] => break,
            _ => {}
        }
    }
}

struct Search {
    board: Board,
    chess960: bool,
    multipv: usize,
    weak: bool,
    nodes: u64,
    signals: Arc<Signals>,
}

impl Search {
    fn run(mut self, depth: u32) {
        let mut lines: Vec<(i32, Vec<Move>)> = moves(&self.board)
            .into_iter()
            .map(|mv| (0, vec![mv]))
            .collect();
        for depth in 1..=depth {
            let mut searched = Vec::new();
            for (_, line) in &lines {
                let mut board = self.board.clone();
                board.play(line[0]);
                let (score, mut rest) = self.search(&board, depth - 1, 1, -MATE, MATE);
                rest.insert(0, line[0]);
                searched.push((-score, rest));
            }
            // The first depth is always finished, so there is a move to answer with.
            if depth > 1 && self.signals.over() {
                break;
            }
            searched.sort_by_key(|(score, _)| -score);
            lines = searched;
            for (rank, (score, line)) in (1..).zip(lines.iter().take(self.multipv)) {
                let score = match MATE - score.abs() {
                    plies if plies < 100 => format!("mate {}", (plies + 1) / 2 * score.signum()),
                    _ => format!("cp {score}"),
                };
                say(&format!(
                    "info depth {depth} multipv {rank} score {score} nodes {} pv {}",
                    self.nodes,
                    self.written(line).join(" ")
                ));
            }
        }
        while self.signals.hold.load(Ordering::Relaxed) && !self.signals.over() {
            thread::sleep(WAIT);
        }
        let choice = usize::from(self.weak && lines.len() > 1);
        let Some((_, line)) = lines.get(choice) else {
            return say("bestmove (none)");
        };
        match self.written(line).as_slice() {
            [best, reply, ..] => say(&format!("bestmove {best} ponder {reply}")),
            [best] => say(&format!("bestmove {best}")),
            [] => {}
        }
    }

    /// The score for the side to move, and the line that gives it.
    fn search(
        &mut self,
        board: &Board,
        depth: u32,
        ply: i32,
        mut alpha: i32,
        beta: i32,
    ) -> (i32, Vec<Move>) {
        self.nodes += 1;
        match board.status() {
            GameStatus::Won => return (ply - MATE, Vec::new()),
            GameStatus::Drawn => return (0, Vec::new()),
            GameStatus::Ongoing => {}
        }
        if depth == 0 || self.signals.over() {
            return (material(board), Vec::new());
        }
        let mut best = Vec::new();
        for mv in moves(board) {
            let mut next = board.clone();
            next.play(mv);
            let (score, line) = self.search(&next, depth - 1, ply + 1, -beta, -alpha);
            if -score > alpha || best.is_empty() {
                alpha = alpha.max(-score);
                best = line;
                best.insert(0, mv);
            }
            if alpha >= beta {
                break;
            }
        }
        (alpha, best)
    }

    /// A line as UCI writes it.
    fn written(&self, line: &[Move]) -> Vec<String> {
        let mut board = self.board.clone();
        line.iter()
            .map(|mv| {
                let text = if self.chess960 {
                    mv.to_string()
                } else {
                    util::display_uci_move(&board, *mv).to_string()
                };
                board.play(*mv);
                text
            })
            .collect()
    }
}

fn moves(board: &Board) -> Vec<Move> {
    let mut all = Vec::new();
    board.generate_moves(|moves| {
        all.extend(moves);
        false
    });
    all
}

/// The side to move's pieces less the other's, in centipawns.
fn material(board: &Board) -> i32 {
    [
        (Piece::Pawn, 100),
        (Piece::Knight, 300),
        (Piece::Bishop, 310),
        (Piece::Rook, 500),
        (Piece::Queen, 900),
    ]
    .into_iter()
    .map(|(piece, value)| {
        let ours = board.colored_pieces(board.side_to_move(), piece).len() as i32;
        let theirs = board.colored_pieces(!board.side_to_move(), piece).len() as i32;
        (ours - theirs) * value
    })
    .sum()
}

/// Says a line and sends it at once.
fn say(line: &str) {
    let mut output = io::stdout().lock();
    let _ = writeln!(output, "{line}").and_then(|()| output.flush());
}
