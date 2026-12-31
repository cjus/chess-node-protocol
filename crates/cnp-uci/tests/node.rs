//! The translator between a scripted client and a scripted engine: what each is told, and when.
//!
//! The test plays both ends, so it can make an engine be slow, answer early, answer nonsense or
//! die, as real ones have.

use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Write, pipe};
use std::sync::mpsc::{Receiver, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cnp::engine::{
    Bound, Clock, EngineProgress, Levels, PonderHit, PonderHitParams, Position, Score, Search,
    SearchLimits, SearchParams, SearchResult, SideClock, Stop, StopParams, Strength,
};
use cnp::lifecycle::{
    CancelParams, CancelRequest, Exit, Initialize, InitializeParams, InitializeResult,
    PROTOCOL_VERSION, Ping, Shutdown, Software,
};
use cnp::stdio::{read_message, write_message};
use cnp::{Id, Message, NoParams, Notification, Request, Response, code};
use cnp_uci::{Ended, Engine, NotAnEngine, OptionKind, SetError};

/// How long to wait for what should come.
const SOON: Duration = Duration::from_secs(10);
/// How long to wait to see that something doesn't come.
const A_WHILE: Duration = Duration::from_millis(100);

/// An engine with every option the translator uses.
const FULL: &[&str] = &[
    "id name Script 2.0",
    "id author Someone",
    "option name Threads type spin default 1 min 1 max 8",
    "option name Hash type spin default 16 min 1 max 1024",
    "option name MultiPV type spin default 1 min 1 max 3",
    "option name Ponder type check default false",
    "option name UCI_Chess960 type check default false",
    "option name UCI_LimitStrength type check default false",
    "option name UCI_Elo type spin default 1320 min 1320 max 3190",
    "uciok",
];
/// One with none.
const PLAIN: &[&str] = &["id name Plain", "uciok"];

/// The engine's end: what it was told, and how it answers.
struct Script {
    told: Receiver<String>,
    says: PipeWriter,
}

impl Script {
    fn say(&mut self, line: &str) {
        // The line and its end in one write: `writeln!` makes two, and a test's other thread
        // that writes to the same pipe could come between them.
        self.says.write_all(format!("{line}\n").as_bytes()).unwrap();
    }

    /// The next line it is told is this one.
    #[track_caller]
    fn hears(&self, line: &str) {
        assert_eq!(self.told.recv_timeout(SOON).as_deref(), Ok(line));
    }

    /// It is told nothing for a while.
    #[track_caller]
    fn hears_nothing(&self) {
        assert!(self.told.recv_timeout(A_WHILE).is_err());
    }

    /// Skips to the `go` of the next search.
    #[track_caller]
    fn go(&self) -> String {
        loop {
            let line = self.told.recv_timeout(SOON).expect("a go");
            if line.starts_with("go") {
                return line;
            }
        }
    }
}

/// The client's end.
struct Client {
    says: PipeWriter,
    hears: Receiver<Message>,
    node: JoinHandle<Ended>,
}

impl Client {
    fn say(&mut self, message: impl Into<Message>) {
        write_message(&mut self.says, &message.into()).unwrap();
    }

    fn search(&mut self, id: i64, params: &SearchParams) {
        self.say(Request::new::<Search>(id, params));
    }

    fn stop(&mut self, request: i64, id: i64) {
        self.say(Request::new::<Stop>(
            request,
            &StopParams { id: Id::from(id) },
        ));
        assert!(self.response(request).result::<Stop>().is_ok());
    }

    fn hit(&mut self, request: i64, id: i64) -> Response {
        let params = PonderHitParams { id: Id::from(id) };
        self.say(Request::new::<PonderHit>(request, &params));
        self.response(request)
    }

    fn cancel(&mut self, id: i64) {
        let params = CancelParams { id: Id::from(id) };
        self.say(Notification::new::<CancelRequest>(&params));
    }

    #[track_caller]
    fn next(&self) -> Message {
        self.hears.recv_timeout(SOON).expect("a message")
    }

    #[track_caller]
    fn response(&self, id: i64) -> Response {
        match self.next() {
            Message::Response(response) if response.id == Some(Id::from(id)) => response,
            other => panic!("not the response to {id}: {other:?}"),
        }
    }

    #[track_caller]
    fn result(&self, id: i64) -> SearchResult {
        self.response(id).result::<Search>().unwrap()
    }

    #[track_caller]
    fn refused(&self, id: i64) -> i64 {
        self.response(id).result::<Search>().unwrap_err().code
    }

    #[track_caller]
    fn hears_nothing(&self) {
        assert!(self.hears.recv_timeout(A_WHILE).is_err());
    }
}

/// A script, and the streams that go to [`Engine::greet`].
fn script() -> (Script, PipeWriter, PipeReader) {
    let (reads, input) = pipe().unwrap();
    let (output, says) = pipe().unwrap();
    let (tell, told) = channel();
    thread::spawn(move || {
        for line in BufReader::new(reads).lines().map_while(Result::ok) {
            if tell.send(line).is_err() {
                return;
            }
        }
    });
    (Script { told, says }, input, output)
}

/// An engine that has said `lines`.
fn greeted(lines: &[&str]) -> (Script, Engine) {
    let (mut script, input, output) = script();
    for line in lines {
        script.say(line);
    }
    let engine = Engine::greet(input, output, SOON).unwrap();
    script.hears("uci");
    (script, engine)
}

/// A client that has said nothing yet, and the engine it will be served by.
fn connected(engine: Engine) -> Client {
    let (node_reads, says) = pipe().unwrap();
    let (reads, node_writes) = pipe().unwrap();
    let node = thread::spawn(move || engine.serve(BufReader::new(node_reads), node_writes));
    let (tell, hears) = channel();
    thread::spawn(move || {
        let mut reads = BufReader::new(reads);
        while let Ok(Some(message)) = read_message(&mut reads, 1 << 20) {
            if tell.send(message).is_err() {
                return;
            }
        }
    });
    Client { says, hears, node }
}

fn initialize(client: &mut Client) -> InitializeResult {
    let params = InitializeParams {
        protocol: PROTOCOL_VERSION,
        client: Software {
            name: "test".to_string(),
            version: "1".to_string(),
        },
    };
    client.say(Request::new::<Initialize>(1, &params));
    client.response(1).result::<Initialize>().unwrap()
}

/// Both ends, ready for a search.
fn started(lines: &[&str]) -> (Script, Client) {
    let (script, engine) = greeted(lines);
    let mut client = connected(engine);
    initialize(&mut client);
    (script, client)
}

fn start(limits: SearchLimits) -> SearchParams {
    SearchParams::new(Position::start()).limits(limits)
}

fn infinite() -> SearchParams {
    start(SearchLimits::infinite())
}

fn for_ms(ms: u64) -> SearchLimits {
    SearchLimits {
        time_ms: Some(ms),
        ..SearchLimits::default()
    }
}

fn clock(white_ms: u64, black_ms: u64) -> SearchLimits {
    let side = |time_ms| SideClock {
        time_ms,
        increment_ms: 2000,
    };
    SearchLimits {
        clock: Some(Clock {
            white: side(white_ms),
            black: side(black_ms),
            moves_to_go: None,
        }),
        ..SearchLimits::default()
    }
}

/// A search that ponders on the reply to 1.e4 e5.
fn ponder(limits: SearchLimits) -> SearchParams {
    let position = Position::start().with_moves(["e2e4", "e7e5"]);
    let mut params = SearchParams::new(position).limits(limits);
    params.ponder = true;
    params
}

/// The number after `key` in a `go`.
fn number(go: &str, key: &str) -> Option<u64> {
    let mut words = go.split(' ').skip_while(|word| *word != key);
    words.nth(1)?.parse().ok()
}

#[test]
fn an_engine_says_who_it_is_and_what_it_offers() {
    let (_script, mut engine) = greeted(FULL);
    assert_eq!(engine.about().ratings(), Some((1320, 3190)));
    engine.set("threads", "4").unwrap();
    let mut client = connected(engine);
    let said = initialize(&mut client);
    assert_eq!(
        (said.node.name.as_str(), said.node.version.as_str()),
        ("Script", "2.0")
    );
    assert_eq!(said.node.author.as_deref(), Some("Someone"));
    let offers = said.capabilities.engine.unwrap();
    assert!(offers.clock && offers.progress && offers.multipv && offers.ponder);
    assert!(offers.chess960 && offers.strength);
    assert!(!offers.evaluate && !offers.tree && !offers.mate && !offers.root_moves);
    assert_eq!(said.limits.multipv(), 3);
    let resources = said.resources.unwrap();
    assert_eq!((resources.threads, resources.hash_mb), (Some(4), Some(16)));

    client.say(Request::new::<Levels>(2, &NoParams {}));
    let levels = client.response(2).result::<Levels>().unwrap();
    let elo = levels.elo.unwrap();
    assert_eq!((elo.min, elo.max), (1320, 3190));
}

#[test]
fn an_engine_without_options_offers_only_what_every_engine_has() {
    let (_script, engine) = greeted(PLAIN);
    let mut client = connected(engine);
    let said = initialize(&mut client);
    assert_eq!(
        (said.node.name.as_str(), said.node.version.as_str()),
        ("Plain", "")
    );
    let offers = said.capabilities.engine.unwrap();
    assert!(offers.clock && offers.progress);
    assert!(!offers.multipv && !offers.ponder && !offers.chess960 && !offers.strength);

    client.say(Request::new::<Levels>(2, &NoParams {}));
    let refused = client.response(2).result::<Levels>().unwrap_err();
    assert_eq!(refused.code, code::UNSUPPORTED);
    let mut asks = vec![infinite(); 4];
    asks[0].strength = Some(Strength {
        level: None,
        elo: Some(1500),
    });
    asks[1].position.chess960 = true;
    asks[2].multipv = Some(2);
    asks[3].ponder = true;
    for (id, ask) in (10..).zip(&asks) {
        client.search(id, ask);
        assert_eq!(client.refused(id), code::UNSUPPORTED, "{ask:?}");
    }
}

#[test]
fn a_program_that_is_no_engine_is_told_from_one() {
    let (script_, input, output) = script();
    let silent = Engine::greet(input, output, A_WHILE).unwrap_err();
    assert!(matches!(silent, NotAnEngine::Silent), "{silent}");
    drop(script_);

    let (mut chatty, input, output) = script();
    chatty.say("Welcome to Not An Engine");
    drop(chatty);
    let ended = Engine::greet(input, output, SOON).unwrap_err();
    assert!(
        matches!(ended, NotAnEngine::Ended | NotAnEngine::Io(_)),
        "{ended}"
    );
}

#[test]
fn a_program_that_floods_its_output_is_no_engine_either() {
    let (mut script, input, output) = script();
    thread::spawn(move || while script.says.write_all(&[b'y'; 4096]).is_ok() {});
    let silent = Engine::greet(input, output, A_WHILE).unwrap_err();
    assert!(matches!(silent, NotAnEngine::Silent), "{silent}");
}

#[test]
fn only_options_and_values_the_engine_takes_are_set() {
    let (mut script, mut engine) = greeted(FULL);
    engine.set("hash", "64").unwrap();
    script.hears("setoption name Hash value 64");
    assert_eq!(
        engine.set("Contempt", "5"),
        Err(SetError::Unknown("Contempt".to_string()))
    );
    for value in ["9", "0", "many", "2\nquit"] {
        let refused = engine.set("Threads", value).unwrap_err();
        assert!(matches!(refused, SetError::Refused { .. }), "{value:?}");
    }
    let threads = engine.about().option("Threads").unwrap();
    assert!(matches!(threads.kind, OptionKind::Spin { max: 8, .. }));
    script.say("readyok");
    engine.ready(SOON).unwrap();
    script.hears("isready");
}

#[test]
fn a_search_is_said_in_uci_and_answered_in_cnp() {
    let (mut script, mut client) = started(FULL);
    let mut params = SearchParams::new(Position::start().with_moves(["e2e4"]));
    params.limits = for_ms(5000);
    params.limits.depth = Some(12);
    params.game = Some("g1".to_string());
    client.search(2, &params);
    script.hears("ucinewgame");
    script.hears("setoption name MultiPV value 1");
    script.hears("setoption name UCI_LimitStrength value false");
    let start = Position::start().fen;
    script.hears(&format!("position fen {start} moves e2e4"));
    let go = script.go();
    assert!(go.starts_with("go depth 12 movetime "), "{go}");
    assert!(number(&go, "movetime").unwrap() > 4000, "{go}");
    script.say("info depth 12 seldepth 20 score cp -30 nodes 900 hashfull 7 pv e7e5 g1f3 b8c6");
    script.say("info depth 13 score cp -10 lowerbound nodes 950 pv c7c5");
    script.say("bestmove e7e5 ponder g1f3");
    let result = client.result(2);
    assert_eq!(result.best_move.as_deref(), Some("e7e5"));
    assert_eq!(result.ponder.as_deref(), Some("g1f3"));
    assert_eq!(result.score, Some(Score::cp(-30)));
    assert_eq!(result.pv, ["e7e5", "g1f3", "b8c6"]);
    assert_eq!(
        (result.depth, result.sel_depth, result.nodes),
        (12, 20, 950)
    );
    assert_eq!(result.stats.unwrap().hash_full, Some(7));
    assert!(!result.stopped && result.lines.is_empty() && result.ponder_ms.is_none());

    // The next search of the same game sets nothing again.
    client.search(3, &params);
    assert!(
        script
            .told
            .recv_timeout(SOON)
            .unwrap()
            .starts_with("position")
    );
    script.go();
    script.say("bestmove e7e5");
    client.result(3);
    // A new game says so.
    params.game = Some("g2".to_string());
    client.search(4, &params);
    script.hears("ucinewgame");
}

#[test]
fn a_clock_is_passed_on() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &start(clock(60_000, 50_000)));
    let go = script.go();
    let white = number(&go, "wtime").unwrap();
    assert!((59_000..=60_000).contains(&white), "{go}");
    assert_eq!(number(&go, "btime"), Some(50_000));
    assert_eq!(number(&go, "winc"), Some(2000));
    assert_eq!(number(&go, "movetime"), None);
    script.say("bestmove e2e4");
    client.result(2);
}

#[test]
fn strength_is_the_engines_own_and_never_changed() {
    let (mut script, mut client) = started(FULL);
    let mut params = start(SearchLimits::depth(5));
    params.strength = Some(Strength {
        level: None,
        elo: Some(1500),
    });
    client.search(2, &params);
    script.hears("ucinewgame");
    script.hears("setoption name MultiPV value 1");
    script.hears("setoption name UCI_LimitStrength value true");
    script.hears("setoption name UCI_Elo value 1500");
    script.go();
    // Weakened, it plays a move that isn't its best line's.
    script.say("info depth 5 score cp 40 pv e2e4 e7e5");
    script.say("bestmove a2a3 ponder e7e5");
    let result = client.result(2);
    assert_eq!(result.best_move.as_deref(), Some("a2a3"));
    assert_eq!(result.pv, ["a2a3"]);
    assert_eq!(result.ponder.as_deref(), Some("e7e5"));
    assert_eq!(result.score, Some(Score::cp(40)));

    for elo in [1319, 3191] {
        params.strength = Some(Strength {
            level: None,
            elo: Some(elo),
        });
        client.search(3, &params);
        assert_eq!(client.refused(3), code::INVALID_PARAMS);
    }
    // Back to full strength.
    params.strength = None;
    client.search(4, &params);
    script.hears("setoption name UCI_LimitStrength value false");
}

#[test]
fn several_lines_come_together_and_in_order() {
    let (mut script, mut client) = started(FULL);
    let mut params = start(SearchLimits::depth(5));
    params.multipv = Some(2);
    params.progress_ms = Some(0);
    client.search(2, &params);
    script.go();
    script.say("info depth 5 multipv 1 score cp 40 nodes 10 pv e2e4 e7e5");
    script.say("info depth 5 multipv 2 score cp 30 nodes 20 pv d2d4 d7d5");
    for rank in [1, 2] {
        let Message::Notification(told) = client.next() else {
            panic!("progress first");
        };
        let progress = told.params::<EngineProgress>().unwrap();
        assert_eq!((progress.multipv, progress.id), (Some(rank), Id::from(2)));
    }
    script.say("bestmove e2e4");
    let result = client.result(2);
    let firsts: Vec<_> = result
        .lines
        .iter()
        .map(|line| line.pv[0].as_str())
        .collect();
    assert_eq!(firsts, ["e2e4", "d2d4"]);
    assert_eq!(result.lines[1].multipv, 2);

    params.multipv = Some(4);
    client.search(3, &params);
    assert_eq!(client.refused(3), code::LIMIT_EXCEEDED);
}

#[test]
fn progress_comes_before_the_result_however_quick_the_search() {
    let (mut script, mut client) = started(FULL);
    let mut params = start(SearchLimits::depth(1));
    params.progress_ms = Some(60_000);
    client.search(2, &params);
    script.go();
    script.say("info depth 1 score cp 1 pv e2e4");
    script.say("info depth 2 score cp 2 pv e2e4 e7e5");
    script.say("bestmove e2e4");
    let Message::Notification(told) = client.next() else {
        panic!("progress first");
    };
    assert_eq!(told.params::<EngineProgress>().unwrap().depth, 1);
    assert_eq!(client.result(2).depth, 2);
}

#[test]
fn a_bound_is_given_only_when_nothing_better_is_known() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &start(SearchLimits::depth(1)));
    script.go();
    script.say("info depth 1 score cp 50 lowerbound pv e2e4");
    script.say("bestmove e2e4");
    assert_eq!(client.result(2).score.unwrap().bound, Bound::Lower);
}

#[test]
fn a_cancelled_search_is_answered_at_once_and_its_move_is_never_played() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &infinite());
    assert_eq!(script.go(), "go infinite");
    client.cancel(2);
    assert_eq!(client.refused(2), code::CANCELLED);
    script.hears("stop");
    // The next search waits for the engine to be done with the last.
    let after = SearchParams::new(Position::start().with_moves(["d2d4"]));
    client.search(3, &after);
    script.hears_nothing();
    client.search(4, &after);
    assert_eq!(client.refused(4), code::BUSY);
    script.say("info depth 9 score cp 900 pv e2e4");
    script.say("bestmove e2e4");
    let told = script.told.recv_timeout(SOON).unwrap();
    assert!(told.ends_with("moves d2d4"), "{told}");
    script.go();
    script.say("bestmove d7d5");
    let result = client.result(3);
    assert_eq!(result.best_move.as_deref(), Some("d7d5"));
    assert_eq!(result.score, None);
}

#[test]
fn a_waiting_search_can_be_cancelled_too() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &infinite());
    script.go();
    client.cancel(2);
    client.refused(2);
    script.hears("stop");
    client.search(3, &infinite());
    client.cancel(3);
    assert_eq!(client.refused(3), code::CANCELLED);
    script.say("bestmove e2e4");
    script.hears_nothing();
    client.search(4, &infinite());
    script.go();
}

#[test]
fn move_now_reaches_a_search_that_is_still_waiting() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &infinite());
    script.go();
    client.cancel(2);
    client.refused(2);
    client.search(3, &infinite());
    client.stop(4, 3);
    script.say("bestmove e2e4");
    assert_eq!(script.go(), "go depth 1");
    script.say("bestmove d2d4");
    let result = client.result(3);
    assert_eq!(result.best_move.as_deref(), Some("d2d4"));
    assert!(result.stopped);
}

#[test]
fn time_spent_waiting_comes_off_the_clock() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &infinite());
    script.go();
    client.cancel(2);
    client.refused(2);
    client.search(3, &start(clock(60_000, 60_000)));
    // Once this is answered, the node has the search.
    client.say(Request::new::<Ping>(4, &NoParams {}));
    client.response(4);
    thread::sleep(Duration::from_millis(300));
    script.say("bestmove e2e4");
    let go = script.go();
    assert!(number(&go, "wtime").unwrap() <= 59_700, "{go}");
    assert_eq!(number(&go, "btime"), Some(60_000));
}

#[test]
fn stop_keeps_the_result() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &infinite());
    script.go();
    client.stop(3, 2);
    script.hears("stop");
    // Twice is no more than once, and neither is one for a search that never was.
    client.stop(4, 2);
    client.stop(5, 77);
    script.hears_nothing();
    script.say("bestmove e2e4");
    assert!(client.result(2).stopped);
    client.stop(6, 2);
}

#[test]
fn an_engine_that_ignores_its_time_is_told_to_stop() {
    let (mut script, mut client) = started(FULL);
    let asked = Instant::now();
    client.search(2, &start(for_ms(50)));
    assert!(script.go().contains("movetime"));
    script.hears("stop");
    assert!(asked.elapsed() >= Duration::from_millis(50));
    script.say("bestmove e2e4");
    // It reached its limit: nobody stopped it.
    assert!(!client.result(2).stopped);
}

#[test]
fn an_engine_that_never_stops_talking_is_still_told_to_stop() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &start(for_ms(50)));
    script.go();
    let mut says = script.says.try_clone().unwrap();
    thread::spawn(move || while says.write_all(b"info depth 1 currmove e2e4\n").is_ok() {});
    script.hears("stop");
    script.say("bestmove e2e4");
    client.result(2);
}

#[test]
fn a_ponder_searchs_time_counts_from_the_hit() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &ponder(for_ms(300)));
    // Told the time, the engine would count it from here.
    assert_eq!(script.go(), "go ponder");
    thread::sleep(Duration::from_millis(400));
    let hit = Instant::now();
    assert!(client.hit(3, 2).result::<PonderHit>().is_ok());
    script.hears("ponderhit");
    script.hears("stop");
    assert!(hit.elapsed() >= Duration::from_millis(300));
    script.say("bestmove g1f3");
    let result = client.result(2);
    assert!(result.ponder_ms.unwrap() >= 400);
    assert!(result.time_ms >= result.ponder_ms.unwrap() + 300);
    assert!(!result.stopped);
}

#[test]
fn an_answer_before_the_ponder_hit_is_held_until_it() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &ponder(clock(60_000, 60_000)));
    let go = script.go();
    assert!(go.starts_with("go ponder wtime 60000 btime 60000"), "{go}");
    script.say("bestmove g1f3");
    client.hears_nothing();
    assert!(client.hit(3, 2).result::<PonderHit>().is_ok());
    assert_eq!(client.result(2).best_move.as_deref(), Some("g1f3"));
    // The engine was done, so it hears nothing of it.
    script.hears_nothing();
    // And a second hit is nothing.
    assert!(client.hit(4, 2).result::<PonderHit>().is_ok());
}

#[test]
fn a_ponder_miss_makes_way_for_the_real_position() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &ponder(clock(60_000, 60_000)));
    script.go();
    // Both at once, as a client that was wrong about the move sends them.
    client.cancel(2);
    client.search(3, &start(clock(60_000, 60_000)));
    assert_eq!(client.refused(2), code::CANCELLED);
    script.hears("stop");
    script.say("bestmove g1f3");
    assert!(script.go().starts_with("go wtime"));
    script.say("bestmove e2e4");
    assert_eq!(client.result(3).best_move.as_deref(), Some("e2e4"));
}

#[test]
fn a_hit_for_a_waiting_ponder_search_is_kept_for_it() {
    let (mut script, mut client) = started(FULL);
    client.search(2, &infinite());
    script.go();
    client.cancel(2);
    client.refused(2);
    client.search(3, &ponder(for_ms(5000)));
    assert!(client.hit(4, 3).result::<PonderHit>().is_ok());
    script.say("bestmove e2e4");
    // No longer pondering by the time it starts, so the engine can be told its time.
    assert!(script.go().starts_with("go movetime"));
}

#[test]
fn a_hit_for_a_search_that_does_not_ponder_is_wrong() {
    let (script, mut client) = started(FULL);
    client.search(2, &infinite());
    script.go();
    let refused = client.hit(3, 2).result::<PonderHit>().unwrap_err();
    assert_eq!(refused.code, code::INVALID_PARAMS);
}

#[test]
fn chess960_is_switched_on_only_for_it() {
    let (mut script, mut client) = started(FULL);
    let mut params = SearchParams::new(Position::fen("4k3/8/8/8/8/8/8/R5KR w HA - 0 1"));
    params.position.chess960 = true;
    params.limits = SearchLimits::depth(1);
    client.search(2, &params);
    script.hears("ucinewgame");
    script.hears("setoption name UCI_Chess960 value true");
    script.go();
    script.say("bestmove g1h1");
    assert_eq!(client.result(2).best_move.as_deref(), Some("g1h1"));
    client.search(3, &start(SearchLimits::depth(1)));
    script.hears("setoption name UCI_Chess960 value false");
}

#[test]
fn an_illegal_move_is_an_error_not_a_move() {
    let (mut script, mut client) = started(FULL);
    for (id, said) in [(2, "e2e5"), (3, "(none)"), (4, "0000"), (5, "")] {
        client.search(id, &start(SearchLimits::depth(1)));
        script.go();
        script.say(&format!("bestmove {said}"));
        assert_eq!(client.refused(id), code::INTERNAL_ERROR, "{said:?}");
    }
}

#[test]
fn a_finished_game_never_reaches_the_engine() {
    let (script, mut client) = started(FULL);
    let mated = "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3";
    client.search(2, &SearchParams::new(Position::fen(mated)));
    let result = client.result(2);
    assert_eq!(
        (result.best_move, result.score, result.depth),
        (None, None, 0)
    );
    client.search(3, &SearchParams::new(Position::fen("not a position")));
    assert_eq!(client.refused(3), code::INVALID_POSITION);
    script.hears_nothing();
}

#[test]
fn an_engine_that_dies_ends_the_node() {
    let (script, mut client) = started(FULL);
    client.search(2, &infinite());
    script.go();
    drop(script);
    assert_eq!(client.node.join().unwrap(), Ended::EngineGone);
    // Which the client sees as the end of its input.
    let deadline = Instant::now() + SOON;
    while client.hears.recv_timeout(A_WHILE).is_ok() {
        assert!(Instant::now() < deadline);
    }
    assert!(client.hears.recv().is_err());
}

#[test]
fn leaving_ends_the_search_and_quits_the_engine() {
    let (script, mut client) = started(FULL);
    client.search(2, &infinite());
    script.go();
    client.say(Request::new::<Shutdown>(3, &NoParams {}));
    assert_eq!(client.refused(2), code::CANCELLED);
    assert!(client.response(3).result::<Shutdown>().is_ok());
    client.say(Request::new::<Ping>(4, &NoParams {}));
    let refused = client.response(4).result::<Ping>().unwrap_err();
    assert_eq!(refused.code, code::SHUTTING_DOWN);
    client.say(Notification::new::<Exit>(&NoParams {}));
    script.hears("stop");
    script.hears("quit");
    let after_shutdown = true;
    assert_eq!(
        client.node.join().unwrap(),
        Ended::Client { after_shutdown }
    );
}

#[test]
fn a_client_that_vanishes_quits_the_engine() {
    let (script, client) = started(FULL);
    let Client { says, node, .. } = client;
    drop(says);
    script.hears("quit");
    let after_shutdown = false;
    assert_eq!(node.join().unwrap(), Ended::Client { after_shutdown });
}
