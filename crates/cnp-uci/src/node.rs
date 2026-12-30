//! The node: a client's CNP requests on one side, a UCI engine on the other.
//!
//! One thread does everything here, taking in turn what the client sent, what the engine said and
//! the time running out, so nothing needs a lock. A thread each reads the client and the engine.
//!
//! A UCI engine does one search at a time and says nothing to tell them apart, so what the node is
//! doing is one of three things ([`Work`]): nothing, a search, or waiting for the `bestmove` of a
//! search the client has cancelled, perhaps with the next search waiting behind it.

use std::io::{BufRead, Write};
use std::sync::mpsc::RecvTimeoutError;
use std::thread;
use std::time::{Duration, Instant};

use cnp::engine::{
    Bound, Clock, EloRange, EngineCapabilities, EngineProgress, Evaluate, Level, Levels,
    LevelsResult, Line, PonderHit, Progress, Search, SearchLimits, SearchParams, SearchResult,
    SearchStats, SideClock, Stop, Strength, Techniques, Tree, TreeNodePage,
};
use cnp::lifecycle::{
    CancelRequest, Capabilities, Exit, IncompatibleVersionData, Initialize, InitializeResult,
    Limits, NodeInfo, PROTOCOL_VERSION, Ping, Resources, Shutdown, negotiate,
};
use cnp::stdio::{ReadError, read_message, write_message};
use cnp::{Id, Message, Notification, Request, RequestMethod, Response, ResponseError, code};

use crate::OptionKind;
use crate::board::Checked;
use crate::engine::{Engine, Event, set_command};
use crate::uci::{Info, read_info};

/// The deepest search offered, in plies. Engines cap their own depth at about twice this.
const MAX_DEPTH: u32 = 128;
/// The longest one search may take: an hour.
const MAX_TIME_MS: u64 = 60 * 60 * 1000;
/// How long a search takes when the client sets no limit.
const DEFAULT_TIME_MS: u64 = 1000;
/// How much longer than its `movetime` an engine may take before it is told to stop, so that a
/// `stop` doesn't cross with the answer of one that keeps time well.
const MOVETIME_GRACE: Duration = Duration::from_millis(250);
/// How long an engine may take to answer `stop` before it is taken to be stuck. Slow ones have
/// been seen to take most of a second.
const STOP_PATIENCE: Duration = Duration::from_secs(10);
/// The least time an engine is told it has, in milliseconds: some take 0 for no limit.
const LEAST_TIME_MS: u64 = 1;
/// The one level offered beside the ratings: full strength.
const FULL_STRENGTH: u32 = 0;
/// SPDX's word for a licence nobody has stated, since UCI has no way to ask.
const UNSTATED_LICENSE: &str = "NOASSERTION";

/// How a node ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The client said `exit`, or its input ended.
    Client {
        /// Whether it had said `shutdown` first, as it should.
        after_shutdown: bool,
    },
    /// The engine's output ended: it quit or crashed.
    EngineGone,
    /// The engine didn't answer `stop`, so nothing more can be asked of it.
    EngineStuck,
}

impl Engine {
    /// Serves the client at the other end of `reader` and `writer` until it leaves, or the engine
    /// does, and says `quit` to the engine. A thread reads the client until its input ends.
    ///
    /// When it returns, `writer` has been dropped, which is how the client learns that a node
    /// has gone. The engine's process may still be running.
    pub fn serve(
        mut self,
        reader: impl BufRead + Send + 'static,
        writer: impl Write + Send + 'static,
    ) -> Ended {
        let limits = self.limits();
        let max_bytes = usize::try_from(limits.message_bytes()).unwrap_or(usize::MAX);
        let events = self.sender.clone();
        let reading = thread::Builder::new()
            .name("CNP client's messages".to_string())
            .spawn(move || read_client(reader, max_bytes, &events));
        let ended = match reading {
            Ok(_) => {
                let mut node = Node {
                    limits,
                    engine: &mut self,
                    writer: Box::new(writer),
                    state: State::Starting,
                    work: Work::Idle,
                    told: Told::default(),
                };
                node.run()
            }
            // Without its thread the client can't be heard.
            Err(_) => Ended::Client {
                after_shutdown: false,
            },
        };
        let _ = self.say("quit");
        ended
    }

    /// What a client may ask for.
    fn capabilities(&self) -> EngineCapabilities {
        let has = |name: &str| self.about.option(name).is_some();
        EngineCapabilities {
            clock: true,
            progress: true,
            multipv: self.limits().multipv() > 1,
            ponder: has("Ponder"),
            chess960: has("UCI_Chess960"),
            strength: self.about.ratings().is_some(),
            ..EngineCapabilities::default()
        }
    }

    /// How far a client may go.
    fn limits(&self) -> Limits {
        Limits {
            max_depth: Some(MAX_DEPTH),
            max_time_ms: Some(MAX_TIME_MS),
            max_multipv: self.about.range("MultiPV").map(|(_, max)| max.max(1)),
            ..Limits::default()
        }
    }

    /// The threads and the memory the engine was set to, or has by default.
    fn resources(&self) -> Resources {
        let value = |name: &str| -> Option<u64> {
            let set = self.set.iter().rev();
            let mut set = set.filter(|(option, _)| option.eq_ignore_ascii_case(name));
            match (set.next(), &self.about.option(name)?.kind) {
                (Some((_, value)), _) => value.parse().ok(),
                (None, OptionKind::Spin { default, .. }) => u64::try_from(*default).ok(),
                _ => None,
            }
        };
        Resources {
            threads: value("Threads").and_then(|n| u32::try_from(n).ok()),
            hash_mb: value("Hash"),
        }
    }
}

/// Passes on the client's messages until its input ends or nobody wants them.
fn read_client(
    mut reader: impl BufRead,
    max_bytes: usize,
    events: &std::sync::mpsc::SyncSender<Event>,
) {
    loop {
        let event = match read_message(&mut reader, max_bytes) {
            Ok(Some(message)) => Event::Client(Ok(message)),
            Ok(None) | Err(ReadError::Io(_)) => break,
            Err(error) => Event::Client(Err(error)),
        };
        if events.send(event).is_err() {
            return;
        }
    }
    let _ = events.send(Event::ClientGone);
}

/// Where the node is in its lifecycle.
#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Before `initialize`.
    Starting,
    /// Between `initialize` and `shutdown`.
    Running,
    /// After `shutdown`.
    ShutDown,
}

/// What the engine is doing.
enum Work {
    /// Nothing.
    Idle,
    /// A search the client is waiting for.
    Searching(Box<Searching>),
    /// Ending a search the client cancelled. The engine takes nothing new until its `bestmove`.
    Ending {
        since: Instant,
        next: Option<Box<Asked>>,
    },
}

/// A search asked for and found to be in order.
struct Asked {
    id: Id,
    position: Checked,
    limits: SearchLimits,
    /// The rating to play at. `None` is full strength.
    elo: Option<u32>,
    multipv: u32,
    progress: Option<Duration>,
    game: Option<String>,
    ponder: bool,
    at: Instant,
    /// When the ponder hit came.
    hit: Option<Instant>,
    /// Whether the client has said `engine/stop`.
    stopped: bool,
}

impl Asked {
    /// Whether it is on the opponent's time.
    fn pondering(&self) -> bool {
        self.ponder && self.hit.is_none()
    }

    /// When its own time began to run, if it has.
    fn began(&self) -> Option<Instant> {
        if self.ponder { self.hit } else { Some(self.at) }
    }

    /// How long it may take once its time runs, if that is limited.
    fn time(&self) -> Option<Duration> {
        let limits = &self.limits;
        let unlimited = limits.is_empty().then_some(DEFAULT_TIME_MS);
        limits.time_ms.or(unlimited).map(Duration::from_millis)
    }
}

/// A search the engine is on, or has finished before it may answer.
struct Searching {
    asked: Asked,
    /// Whether the engine was told how long it has, and can be left to keep to it.
    keeps_time: bool,
    /// When it was told to stop.
    told_to_stop: Option<Instant>,
    /// The last thing it said of each line, the best first.
    lines: Vec<Option<Info>>,
    nodes: u64,
    stats: SearchStats,
    /// When progress was last sent.
    reported: Option<Instant>,
    /// The engine's `bestmove` line, when it came before the ponder hit.
    answer: Option<Answer>,
}

/// What the engine's `bestmove` said.
struct Answer {
    best: Option<String>,
    ponder: Option<String>,
}

/// What the engine's options were last set to by a search, so they are set only when they change.
#[derive(Default)]
struct Told {
    /// Whether it has had its first search.
    searched: bool,
    game: Option<String>,
    chess960: bool,
    multipv: Option<u32>,
    /// `Some(None)` is full strength.
    elo: Option<Option<u32>>,
    ponder: bool,
}

struct Node<'a> {
    engine: &'a mut Engine,
    limits: Limits,
    writer: Box<dyn Write + Send>,
    state: State,
    work: Work,
    told: Told,
}

impl Node<'_> {
    fn run(&mut self) -> Ended {
        loop {
            let left = self
                .deadline()
                .map(|at| at.saturating_duration_since(Instant::now()));
            let event = match left {
                None => self.engine.events.recv().map_err(RecvTimeoutError::from),
                // Not left to the wait, which takes what is there first: an engine that never
                // stops talking would never be told to stop.
                Some(left) if left.is_zero() => Err(RecvTimeoutError::Timeout),
                Some(left) => self.engine.events.recv_timeout(left),
            };
            match event {
                Ok(Event::Engine(line)) => self.heard(&line),
                Ok(Event::EngineGone) | Err(RecvTimeoutError::Disconnected) => {
                    return Ended::EngineGone;
                }
                Ok(Event::ClientGone) => return self.left(),
                Ok(Event::Client(Ok(message))) => match message {
                    Message::Request(request) => self.request(&request),
                    Message::Notification(told) if told.is::<Exit>() => return self.left(),
                    Message::Notification(told) if told.is::<CancelRequest>() => {
                        if let Ok(cancel) = told.params::<CancelRequest>() {
                            self.cancel(&cancel.id);
                        }
                    }
                    // Unknown notifications are ignored (spec, 4), and nothing here asks the
                    // client anything it could respond to.
                    Message::Notification(_) | Message::Response(_) => {}
                },
                Ok(Event::Client(Err(error))) => {
                    if let Some(response) = error.response() {
                        self.send(response);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.time_is_up() {
                        return Ended::EngineStuck;
                    }
                }
            }
        }
    }

    fn left(&self) -> Ended {
        Ended::Client {
            after_shutdown: self.state == State::ShutDown,
        }
    }

    /// Writes to the client. One that has gone is found out by reading.
    fn send(&mut self, message: impl Into<Message>) {
        let _ = write_message(&mut self.writer, &message.into());
    }

    /// Says a line to the engine. One that has gone is found out by reading.
    fn say(&mut self, line: &str) {
        let _ = self.engine.say(line);
    }

    // The client's requests.

    fn request(&mut self, request: &Request) {
        let id = request.id.clone();
        let answer = match (self.state, request.method.as_str()) {
            (State::Starting, Initialize::NAME) => self.initialize(request),
            (State::Starting, _) => Err(error(code::NOT_INITIALIZED, "initialize first")),
            (_, Initialize::NAME) => Err(error(code::INVALID_REQUEST, "already initialized")),
            (State::ShutDown, _) => Err(error(code::SHUTTING_DOWN, "shutting down")),
            (State::Running, Ping::NAME) => Ok(Response::ok::<Ping>(id.clone(), &())),
            (State::Running, Shutdown::NAME) => {
                self.cancel_all();
                self.state = State::ShutDown;
                Ok(Response::ok::<Shutdown>(id.clone(), &()))
            }
            (State::Running, Levels::NAME) => self.levels(id.clone()),
            (State::Running, Stop::NAME) => request.params::<Stop>().map(|stop| {
                self.stop(&stop.id);
                Response::ok::<Stop>(id.clone(), &())
            }),
            (State::Running, PonderHit::NAME) => request
                .params::<PonderHit>()
                .and_then(|hit| self.ponder_hit(&hit.id, id.clone())),
            (State::Running, Search::NAME) => {
                let asked = request
                    .params::<Search>()
                    .and_then(|params| self.check(id.clone(), params));
                match asked {
                    Ok(asked) => return self.search(asked),
                    Err(e) => Err(e),
                }
            }
            (
                State::Running,
                Techniques::NAME | Evaluate::NAME | Tree::NAME | TreeNodePage::NAME,
            ) => Err(error(code::UNSUPPORTED, "UCI has no way to ask for that")),
            (State::Running, name) => {
                Err(error(code::METHOD_NOT_FOUND, format!("no method {name}")))
            }
        };
        match answer {
            Ok(response) => self.send(response),
            Err(e) => self.send(Response::error(Some(id), e)),
        }
        // A result the ponder hit or the stop let out goes after the answer to it.
        self.answer_if_due();
    }

    fn initialize(&mut self, request: &Request) -> Result<Response, ResponseError> {
        let params = request.params::<Initialize>()?;
        let Some(protocol) = negotiate(params.protocol, PROTOCOL_VERSION) else {
            let major = PROTOCOL_VERSION.major;
            let data = IncompatibleVersionData {
                supported: vec![PROTOCOL_VERSION],
            };
            let words = format!("this node speaks CNP {major}.x");
            return Err(error(code::INCOMPATIBLE_VERSION, words).with_data(&data));
        };
        self.state = State::Running;
        let about = &self.engine.about;
        let result = InitializeResult {
            protocol,
            node: NodeInfo {
                name: about.name.clone(),
                version: about.version.clone(),
                author: about.author.clone(),
                license: UNSTATED_LICENSE.to_string(),
                source: None,
            },
            capabilities: Capabilities {
                engine: Some(self.engine.capabilities()),
                ..Capabilities::default()
            },
            limits: self.limits.clone(),
            resources: Some(self.engine.resources()),
        };
        Ok(Response::ok::<Initialize>(request.id.clone(), &result))
    }

    fn levels(&self, id: Id) -> Result<Response, ResponseError> {
        let Some((min, max)) = self.engine.about.ratings() else {
            return Err(error(code::UNSUPPORTED, "it only plays at full strength"));
        };
        let result = LevelsResult {
            // How strong it is unweakened, UCI doesn't say. It is at least its highest rating.
            levels: vec![Level {
                level: FULL_STRENGTH,
                rating: max,
            }],
            rating_scale: format!("{}'s own", self.engine.about.name),
            fractional: false,
            elo: Some(EloRange { min, max }),
        };
        Ok(Response::ok::<Levels>(id, &result))
    }

    /// Whether a search is in order: legal, within the limits, and with nothing that wasn't offered.
    fn check(&self, id: Id, params: SearchParams) -> Result<Asked, ResponseError> {
        let offered = self.engine.capabilities();
        let multipv = params.multipv.unwrap_or(1);
        let needs = [
            (
                !params.techniques.is_empty(),
                offered.techniques,
                "techniques",
            ),
            (
                !params.root_moves.is_empty(),
                offered.root_moves,
                "rootMoves",
            ),
            (params.window.is_some(), offered.window, "window"),
            (params.deterministic, offered.deterministic, "deterministic"),
            (params.root_ms.is_some(), offered.root, "root"),
            (params.limits.mate.is_some(), offered.mate, "mate"),
            (params.strength.is_some(), offered.strength, "strength"),
            (params.position.chess960, offered.chess960, "chess960"),
            (params.ponder, offered.ponder, "ponder"),
            (multipv > 1, offered.multipv, "multipv"),
        ];
        for (asked, has, name) in needs {
            if asked && !has {
                return Err(error(
                    code::UNSUPPORTED,
                    format!("this engine has no {name}"),
                ));
            }
        }
        if multipv == 0 || params.limits.depth == Some(0) {
            return Err(error(code::INVALID_PARAMS, "multipv and depth are from 1"));
        }
        let limits = [
            (
                u64::from(multipv),
                u64::from(self.limits.multipv()),
                "multipv",
            ),
            (
                params.limits.depth.map_or(0, u64::from),
                u64::from(MAX_DEPTH),
                "depth",
            ),
            (params.limits.time_ms.unwrap_or(0), MAX_TIME_MS, "timeMs"),
        ];
        for (asked, most, name) in limits {
            if asked > most {
                return Err(error(
                    code::LIMIT_EXCEEDED,
                    format!("{name} is at most {most}"),
                ));
            }
        }
        let elo = self.rating(params.strength)?;
        let position =
            Checked::new(&params.position).map_err(|why| error(code::INVALID_POSITION, why))?;
        Ok(Asked {
            id,
            position,
            limits: params.limits,
            elo,
            multipv,
            progress: params.progress_ms.map(Duration::from_millis),
            game: params.game,
            ponder: params.ponder,
            at: Instant::now(),
            hit: None,
            stopped: false,
        })
    }

    /// The rating a strength asks for: `None` for full strength.
    fn rating(&self, strength: Option<Strength>) -> Result<Option<u32>, ResponseError> {
        let (Some(strength), Some((min, max))) = (strength, self.engine.about.ratings()) else {
            return Ok(None);
        };
        match (strength.level, strength.elo) {
            (None, Some(elo)) if (min..=max).contains(&elo) => Ok(Some(elo)),
            (Some(level), None) if level == f64::from(FULL_STRENGTH) => Ok(None),
            _ => Err(error(
                code::INVALID_PARAMS,
                format!("strength is an elo from {min} to {max}, or level {FULL_STRENGTH}"),
            )),
        }
    }

    fn search(&mut self, asked: Asked) {
        match &mut self.work {
            Work::Idle => self.start(asked),
            Work::Ending { next, .. } if next.is_none() => *next = Some(Box::new(asked)),
            Work::Searching(_) | Work::Ending { .. } => {
                let busy = error(code::BUSY, "one search at a time");
                self.send(Response::error(Some(asked.id), busy));
            }
        }
    }

    /// `engine/stop`. A search that has gone, or never was, is not an error.
    fn stop(&mut self, id: &Id) {
        match &mut self.work {
            Work::Searching(search) if search.asked.id == *id => {
                // One that has been told to stop already had reached its limit.
                if search.told_to_stop.is_none() {
                    search.asked.stopped = true;
                    self.end_search();
                }
            }
            Work::Ending {
                next: Some(next), ..
            } if next.id == *id => next.stopped = true,
            _ => {}
        }
    }

    fn ponder_hit(&mut self, id: &Id, request: Id) -> Result<Response, ResponseError> {
        // One that has answered already, or was told to stop, has no use for the hit.
        let listening = matches!(&self.work, Work::Searching(search)
            if search.answer.is_none() && search.told_to_stop.is_none());
        let asked = match &mut self.work {
            Work::Searching(search) => Some(&mut search.asked),
            Work::Ending { next, .. } => next.as_deref_mut(),
            Work::Idle => None,
        };
        if let Some(asked) = asked.filter(|asked| asked.id == *id) {
            if !asked.ponder {
                return Err(error(code::INVALID_PARAMS, "that search isn't pondering"));
            }
            let first = asked.hit.is_none();
            asked.hit.get_or_insert_with(Instant::now);
            if first && listening {
                self.say("ponderhit");
            }
        }
        Ok(Response::ok::<PonderHit>(request, &()))
    }

    /// `$/cancelRequest`: the client is answered at once, whatever the engine still has to do.
    fn cancel(&mut self, id: &Id) {
        match &mut self.work {
            Work::Searching(search) if search.asked.id == *id => self.cancel_all(),
            Work::Ending { next, .. } if next.as_ref().is_some_and(|next| next.id == *id) => {
                *next = None;
                self.send_cancelled(id.clone());
            }
            _ => {}
        }
    }

    fn cancel_all(&mut self) {
        match std::mem::replace(&mut self.work, Work::Idle) {
            Work::Idle => {}
            Work::Searching(search) => {
                if search.answer.is_none() {
                    if search.told_to_stop.is_none() {
                        self.say("stop");
                    }
                    self.work = Work::Ending {
                        since: search.told_to_stop.unwrap_or_else(Instant::now),
                        next: None,
                    };
                }
                self.send_cancelled(search.asked.id);
            }
            Work::Ending { since, next } => {
                self.work = Work::Ending { since, next: None };
                if let Some(next) = next {
                    self.send_cancelled(next.id);
                }
            }
        }
    }

    fn send_cancelled(&mut self, id: Id) {
        let cancelled = error(code::CANCELLED, "cancelled");
        self.send(Response::error(Some(id), cancelled));
    }

    // The engine.

    /// Gives the engine a search. It must be idle.
    fn start(&mut self, asked: Asked) {
        let mut search = Searching {
            keeps_time: false,
            told_to_stop: None,
            lines: vec![None; asked.multipv.max(1) as usize],
            nodes: 0,
            stats: SearchStats::default(),
            reported: None,
            answer: None,
            asked,
        };
        if search.asked.position.legal_moves() == 0 {
            // Engines answer a finished game in ways of their own, or not at all.
            search.answer = Some(Answer {
                best: None,
                ponder: None,
            });
        } else {
            self.set_options(&search.asked);
            self.say(search.asked.position.command());
            let (go, keeps_time) = go_command(&search.asked, Instant::now());
            search.keeps_time = keeps_time;
            self.say(&go);
        }
        self.work = Work::Searching(Box::new(search));
        self.answer_if_due();
    }

    /// Sets the options this search wants and the last one didn't.
    fn set_options(&mut self, asked: &Asked) {
        let offered = self.engine.capabilities();
        let mut commands = Vec::new();
        let new_game = asked.game.is_some() && asked.game != self.told.game;
        if !self.told.searched || new_game {
            commands.push("ucinewgame".to_string());
        }
        self.told.searched = true;
        if asked.game.is_some() {
            self.told.game.clone_from(&asked.game);
        }
        let mut set = |name: &str, value: String| commands.push(set_command(name, &value));
        let chess960 = asked.position.chess960();
        if offered.chess960 && self.told.chess960 != chess960 {
            self.told.chess960 = chess960;
            set("UCI_Chess960", chess960.to_string());
        }
        if offered.multipv && self.told.multipv.replace(asked.multipv) != Some(asked.multipv) {
            set("MultiPV", asked.multipv.to_string());
        }
        if offered.strength && self.told.elo.replace(asked.elo) != Some(asked.elo) {
            set("UCI_LimitStrength", asked.elo.is_some().to_string());
            if let Some(elo) = asked.elo {
                set("UCI_Elo", elo.to_string());
            }
        }
        if asked.ponder && !self.told.ponder {
            self.told.ponder = true;
            set("Ponder", true.to_string());
        }
        for command in commands {
            self.say(&command);
        }
    }

    fn heard(&mut self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.split_first() {
            Some((&"info", rest)) => {
                if let Some(info) = read_info(rest) {
                    self.info(info);
                }
            }
            Some((&"bestmove", rest)) => self.best_move(rest),
            _ => {}
        }
    }

    fn info(&mut self, info: Info) {
        let Work::Searching(search) = &mut self.work else {
            return;
        };
        if search.answer.is_some() {
            return;
        }
        search.nodes = search.nodes.max(info.nodes);
        search.stats.hash_full = info.hash_full.or(search.stats.hash_full);
        search.stats.tb_hits = info.tb_hits.or(search.stats.tb_hits);
        let rank = info.multipv as usize;
        let count = search.lines.len();
        let Some(line) = rank.checked_sub(1).and_then(|i| search.lines.get_mut(i)) else {
            return;
        };
        // A bound comes from a search about to be done again with a wider window, so it doesn't
        // take the place of a line whose score is known.
        let known = |info: &Info| info.score.bound == Bound::Exact;
        if known(&info) || !line.as_ref().is_some_and(known) {
            *line = Some(info);
        }
        // Several lines are reported together, once the last has come.
        let last = count.min(search.asked.position.legal_moves());
        let due = search.asked.progress.is_some_and(|every| {
            rank == last && search.reported.is_none_or(|last| last.elapsed() >= every)
        });
        if due {
            self.report();
        }
    }

    /// Sends the search's progress so far.
    fn report(&mut self) {
        let Work::Searching(search) = &mut self.work else {
            return;
        };
        search.reported = Some(Instant::now());
        let several = search.lines.len() > 1;
        let position = &search.asked.position;
        let messages: Vec<Progress> = search
            .lines
            .iter()
            .flatten()
            .map(|info| Progress {
                id: search.asked.id.clone(),
                depth: info.depth,
                sel_depth: info.sel_depth,
                score: info.score,
                pv: position.line(info.pv.iter().map(String::as_str)),
                multipv: several.then_some(info.multipv),
                nodes: search.nodes,
                nps: info.nps,
                time_ms: millis(search.asked.at.elapsed()),
                hash_full: info.hash_full,
                tb_hits: info.tb_hits,
            })
            .collect();
        for progress in &messages {
            self.send(Notification::new::<EngineProgress>(progress));
        }
    }

    fn best_move(&mut self, words: &[&str]) {
        match std::mem::replace(&mut self.work, Work::Idle) {
            // Nobody asked. An engine may say it for a `stop` that came too late.
            Work::Idle => {}
            Work::Ending { next: None, .. } => {}
            Work::Ending {
                next: Some(next), ..
            } => self.start(*next),
            Work::Searching(mut search) => {
                let ponder = match words {
                    [_, "ponder", ponder, ..] => Some(ponder.to_string()),
                    _ => None,
                };
                search.answer.get_or_insert(Answer {
                    best: Some(words.first().unwrap_or(&"").to_string()),
                    ponder,
                });
                self.work = Work::Searching(search);
                self.answer_if_due();
            }
        }
    }

    /// Answers the client if the engine has answered, unless it may not yet: a ponder search waits
    /// for the hit, however soon the engine was done.
    fn answer_if_due(&mut self) {
        let Work::Searching(search) = &self.work else {
            return;
        };
        let held = search.asked.pondering() && !search.asked.stopped;
        if search.answer.is_none() || (held && search.asked.at.elapsed() < max_time()) {
            return;
        }
        // Progress is owed for a completed depth, and may not come after the result.
        let scored = search.lines.iter().any(Option::is_some);
        if search.asked.progress.is_some() && search.reported.is_none() && scored {
            self.report();
        }
        let Work::Searching(search) = std::mem::replace(&mut self.work, Work::Idle) else {
            return;
        };
        let id = search.asked.id.clone();
        self.send(match search.result() {
            Ok(result) => Response::ok::<Search>(id, &result),
            Err(e) => Response::error(Some(id), e),
        });
    }

    // Time.

    /// When something has to be done though nothing is said.
    fn deadline(&self) -> Option<Instant> {
        match &self.work {
            Work::Idle => None,
            Work::Ending { since, .. } => Some(*since + STOP_PATIENCE),
            Work::Searching(search) => Some(search.deadline()),
        }
    }

    /// The deadline has passed. Returns whether the engine is stuck.
    fn time_is_up(&mut self) -> bool {
        match &self.work {
            Work::Idle => false,
            Work::Ending { .. } => true,
            Work::Searching(search) if search.answer.is_some() => {
                self.answer_if_due();
                false
            }
            Work::Searching(search) if search.told_to_stop.is_some() => true,
            Work::Searching(_) => {
                self.end_search();
                false
            }
        }
    }

    /// Tells the engine to answer with what it has.
    fn end_search(&mut self) {
        if let Work::Searching(search) = &mut self.work
            && search.answer.is_none()
        {
            search.told_to_stop = Some(Instant::now());
            self.say("stop");
        }
    }
}

impl Searching {
    /// When the engine has to be told to stop, or if it has been, when it is taken to be stuck.
    fn deadline(&self) -> Instant {
        if let Some(told) = self.told_to_stop {
            return told + STOP_PATIENCE;
        }
        let longest = self.asked.at + max_time();
        let grace = if self.keeps_time {
            MOVETIME_GRACE
        } else {
            Duration::ZERO
        };
        match (self.asked.began(), self.asked.time()) {
            (Some(began), Some(time)) => longest.min(began + time + grace),
            _ => longest,
        }
    }

    /// The client's result, from what the engine said.
    fn result(&self) -> Result<SearchResult, ResponseError> {
        let asked = &self.asked;
        let position = &asked.position;
        let answer = self.answer.as_ref();
        let best = match answer.and_then(|answer| answer.best.as_deref()) {
            None => None,
            Some(said) => match position.line([said]).pop() {
                Some(best) => Some(best),
                None => {
                    let words = format!("the engine answered {said:?}, which isn't a legal move");
                    return Err(error(code::INTERNAL_ERROR, words));
                }
            },
        };
        let mut lines: Vec<Line> = Vec::new();
        for (rank, info) in (1..).zip(self.lines.iter().flatten()) {
            lines.push(Line {
                multipv: rank,
                score: info.score,
                pv: position.line(info.pv.iter().map(String::as_str)),
                depth: info.depth,
                sel_depth: info.sel_depth,
            });
        }
        let first = lines.first();
        // An engine playing below its strength picks a move that isn't its best line's.
        let pv = match (first, &best) {
            (Some(line), Some(best)) if line.pv.first() == Some(best) => line.pv.clone(),
            _ => best.iter().cloned().collect(),
        };
        let ponder = match (&best, answer.and_then(|answer| answer.ponder.as_deref())) {
            (Some(best), Some(reply)) => position.line([best.as_str(), reply]).into_iter().nth(1),
            _ => None,
        };
        let took = asked.at.elapsed();
        let pondered = asked.hit.map_or(took, |hit| hit - asked.at);
        Ok(SearchResult {
            ponder: ponder.or_else(|| pv.get(1).cloned()),
            score: first.map(|line| line.score),
            pv,
            depth: first.map_or(0, |line| line.depth),
            sel_depth: first.map_or(0, |line| line.sel_depth),
            nodes: self.nodes,
            time_ms: millis(took),
            ponder_ms: asked.ponder.then(|| millis(pondered)),
            stopped: asked.stopped,
            lines: if asked.multipv > 1 { lines } else { Vec::new() },
            stats: (self.stats != SearchStats::default()).then(|| self.stats.clone()),
            best_move: best,
        })
    }
}

/// UCI's `go` for a search starting `now`, and whether it tells the engine how long it has.
fn go_command(asked: &Asked, now: Instant) -> (String, bool) {
    if asked.stopped {
        // It was stopped while it waited its turn. A legal move is owed, and this is the quickest.
        return ("go depth 1".to_string(), false);
    }
    let limits = &asked.limits;
    let mut go = String::from("go");
    // Time that ran while it waited its turn is gone.
    let waited = asked
        .began()
        .map_or(0, |began| millis(now.saturating_duration_since(began)));
    let left = |ms: u64| ms.saturating_sub(waited).max(LEAST_TIME_MS);
    if asked.pondering() {
        go.push_str(" ponder");
    }
    if let Some(clock) = &limits.clock {
        let Clock {
            white,
            black,
            moves_to_go,
        } = clock;
        let white_moves = asked.position.white_to_move();
        let time = |side: &SideClock, moves: bool| {
            if moves {
                left(side.time_ms)
            } else {
                side.time_ms.max(LEAST_TIME_MS)
            }
        };
        go.push_str(&format!(
            " wtime {} btime {} winc {} binc {}",
            time(white, white_moves),
            time(black, !white_moves),
            white.increment_ms,
            black.increment_ms
        ));
        if let Some(moves) = moves_to_go {
            go.push_str(&format!(" movestogo {moves}"));
        }
    }
    if let Some(depth) = limits.depth {
        go.push_str(&format!(" depth {depth}"));
    }
    if let Some(nodes) = limits.nodes {
        go.push_str(&format!(" nodes {nodes}"));
    }
    // Beside a clock, engines differ on which of the two they keep to. While pondering, they count
    // from now. The node keeps the time itself then.
    let keeps_time = !asked.pondering() && limits.clock.is_none();
    if let Some(time) = asked.time().filter(|_| keeps_time) {
        go.push_str(&format!(" movetime {}", left(millis(time))));
        return (go, true);
    }
    let only_infinite = SearchLimits {
        infinite: true,
        ..SearchLimits::default()
    };
    if *limits == only_infinite {
        go.push_str(" infinite");
    }
    (go, false)
}

/// The longest one search may take.
fn max_time() -> Duration {
    Duration::from_millis(MAX_TIME_MS)
}

fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

fn error(code: i64, message: impl Into<String>) -> ResponseError {
    ResponseError::new(code, message)
}
