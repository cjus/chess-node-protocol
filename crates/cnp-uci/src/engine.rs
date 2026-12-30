//! Meeting a UCI engine: who it is, what it can be set to, and setting it.
//!
//! The exchange is `uci`, answered by `id` and `option` lines and then `uciok`; any number of
//! `setoption`; and `isready`, answered by `readyok` once the engine has done what that took,
//! such as allocating its hash table or loading its network.

use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use cnp::Message;
use cnp::stdio::ReadError;

use crate::uci::{EngineOption, read_option};

/// The longest line read from an engine, in bytes. A real one's longest are principal
/// variations of a few hundred moves; a program that isn't an engine may never end its line.
const MAX_LINE_BYTES: u64 = 64 * 1024;
/// How many lines and messages wait to be read before their writer has to. It bounds what a
/// program that floods its output can take up.
const WAITING_EVENTS: usize = 256;

/// Something either side said.
pub(crate) enum Event {
    /// A line from the engine.
    Engine(String),
    /// The engine's output ended.
    EngineGone,
    /// A message from the client, or why it couldn't be read.
    Client(Result<Message, ReadError>),
    /// The client's input ended.
    ClientGone,
}

/// Who an engine says it is, and what it can be set to.
#[derive(Clone, Debug, PartialEq)]
pub struct About {
    /// Its name without the version, such as `Stockfish`.
    pub name: String,
    /// Its version, such as `16`. Empty if its name has none.
    pub version: String,
    /// Its authors, if it says.
    pub author: Option<String>,
    /// Its settings, in its order.
    pub options: Vec<EngineOption>,
}

impl About {
    /// The option called `name`, in any case.
    pub fn option(&self, name: &str) -> Option<&EngineOption> {
        self.options
            .iter()
            .find(|option| option.name.eq_ignore_ascii_case(name))
    }

    /// The ratings the engine can be weakened to, on its own scale: `UCI_Elo`'s range, if it can
    /// be told to keep to it. `None` for an engine that only plays at full strength.
    pub fn ratings(&self) -> Option<(u32, u32)> {
        self.option("UCI_LimitStrength")?;
        let (min, max) = self.range("UCI_Elo")?;
        (min < max).then_some((min, max))
    }

    /// A number option's range, if it is one of whole numbers from 0.
    pub(crate) fn range(&self, name: &str) -> Option<(u32, u32)> {
        match self.option(name)?.kind {
            crate::OptionKind::Spin { min, max, .. } => Some((
                u32::try_from(min).ok()?,
                u32::try_from(max).unwrap_or(u32::MAX),
            )),
            _ => None,
        }
    }
}

/// Why a program couldn't be spoken to as an engine.
#[derive(Debug)]
pub enum NotAnEngine {
    /// Writing to it failed: it had probably ended.
    Io(io::Error),
    /// It ended before it answered.
    Ended,
    /// It didn't answer in the time given.
    Silent,
}

impl fmt::Display for NotAnEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotAnEngine::Io(e) => write!(f, "it can't be written to: {e}"),
            NotAnEngine::Ended => write!(f, "it ended before it answered"),
            NotAnEngine::Silent => write!(f, "it didn't answer as a UCI engine does"),
        }
    }
}

impl std::error::Error for NotAnEngine {}

/// Why [`Engine::set`] set nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum SetError {
    /// The engine has no option of that name.
    Unknown(String),
    /// The option doesn't take that value.
    Refused {
        /// The option, as the engine describes it.
        option: EngineOption,
        /// The value it doesn't take.
        value: String,
    },
}

impl fmt::Display for SetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SetError::Unknown(name) => write!(f, "the engine has no option {name:?}"),
            SetError::Refused { option, value } => {
                write!(f, "{} can't be {value:?}", option.name)
            }
        }
    }
}

impl std::error::Error for SetError {}

/// A UCI engine that has said who it is.
pub struct Engine {
    /// The engine's standard input.
    pub(crate) input: Box<dyn Write + Send>,
    pub(crate) events: Receiver<Event>,
    pub(crate) sender: SyncSender<Event>,
    pub(crate) about: About,
    /// What [`Engine::set`] set, by the engine's own names.
    pub(crate) set: Vec<(String, String)>,
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("about", &self.about)
            .field("set", &self.set)
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// Meets the engine whose standard input and output these are, waiting at most `patience` for
    /// it to say who it is. A thread reads the engine's output until it ends.
    pub fn greet(
        input: impl Write + Send + 'static,
        output: impl Read + Send + 'static,
        patience: Duration,
    ) -> Result<Engine, NotAnEngine> {
        let (sender, events) = sync_channel(WAITING_EVENTS);
        let lines = sender.clone();
        thread::Builder::new()
            .name("UCI engine's output".to_string())
            .spawn(move || read_lines(output, &lines))
            .map_err(NotAnEngine::Io)?;
        let mut engine = Engine {
            input: Box::new(input),
            events,
            sender,
            about: About {
                name: String::new(),
                version: String::new(),
                author: None,
                options: Vec::new(),
            },
            set: Vec::new(),
        };
        engine.say("uci").map_err(NotAnEngine::Io)?;
        let deadline = Instant::now() + patience;
        loop {
            let line = engine.line(deadline)?;
            let words: Vec<&str> = line.split_whitespace().collect();
            match words.as_slice() {
                ["uciok", ..] => break,
                ["id", "name", name @ ..] => {
                    (engine.about.name, engine.about.version) = name_and_version(name);
                }
                ["id", "author", author @ ..] => engine.about.author = Some(author.join(" ")),
                ["option", rest @ ..] => engine.about.options.extend(read_option(rest)),
                _ => {}
            }
        }
        if engine.about.name.is_empty() {
            engine.about.name = "UCI engine".to_string();
        }
        Ok(engine)
    }

    /// Who the engine is, and what it can be set to.
    pub fn about(&self) -> &About {
        &self.about
    }

    /// Sets one of the engine's options, by its name in any case. The strength, the number of lines,
    /// Chess960 and pondering are set by each search, so a value given here for those doesn't last.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), SetError> {
        let option = self
            .about
            .option(name)
            .ok_or_else(|| SetError::Unknown(name.to_string()))?
            .clone();
        if !option.takes(value) {
            return Err(SetError::Refused {
                option,
                value: value.to_string(),
            });
        }
        // An engine that has gone is found out by the next wait for it.
        let _ = self.say(&set_command(&option.name, value));
        self.set.push((option.name, value.to_string()));
        Ok(())
    }

    /// Waits at most `patience` until the engine has done all it was told, which can take a while
    /// after setting a large hash table or a network file.
    pub fn ready(&mut self, patience: Duration) -> Result<(), NotAnEngine> {
        self.say("isready").map_err(NotAnEngine::Io)?;
        let deadline = Instant::now() + patience;
        while self.line(deadline)?.trim() != "readyok" {}
        Ok(())
    }

    /// Says one line to the engine.
    pub(crate) fn say(&mut self, line: &str) -> io::Result<()> {
        self.input.write_all(format!("{line}\n").as_bytes())?;
        self.input.flush()
    }

    /// The engine's next line.
    fn line(&mut self, deadline: Instant) -> Result<String, NotAnEngine> {
        let left = deadline.saturating_duration_since(Instant::now());
        // With no time left, a wait still takes a line that is there, so a program that never stops
        // talking would never run out of it.
        if left.is_zero() {
            return Err(NotAnEngine::Silent);
        }
        match self.events.recv_timeout(left) {
            Ok(Event::Engine(line)) => Ok(line),
            // There is no client yet, so nothing else can come.
            Ok(_) | Err(RecvTimeoutError::Disconnected) => Err(NotAnEngine::Ended),
            Err(RecvTimeoutError::Timeout) => Err(NotAnEngine::Silent),
        }
    }
}

/// UCI's command to set an option. A button has no value.
pub(crate) fn set_command(name: &str, value: &str) -> String {
    if value.is_empty() {
        format!("setoption name {name}")
    } else {
        format!("setoption name {name} value {value}")
    }
}

/// Splits `Stockfish 16` into the name and the version: the last word, if it starts as a number
/// does (or with a `v` and a number) and isn't the only one.
fn name_and_version(words: &[&str]) -> (String, String) {
    if let [name @ .., last] = words
        && !name.is_empty()
        && last
            .strip_prefix(['v', 'V'])
            .unwrap_or(last)
            .starts_with(|c: char| c.is_ascii_digit())
    {
        return (name.join(" "), last.to_string());
    }
    (words.join(" "), String::new())
}

/// Passes on the engine's lines until its output ends or nobody wants them. An engine's author
/// may have written their name in an old encoding, so what isn't UTF-8 is replaced, not refused.
fn read_lines(output: impl Read, events: &SyncSender<Event>) {
    let mut output = BufReader::new(output);
    let mut line = Vec::new();
    loop {
        line.clear();
        match output
            .by_ref()
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&line).trim_end().to_string();
                if events.send(Event::Engine(text)).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = events.send(Event::EngineGone);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_told_from_a_name() {
        for (said, name, version) in [
            ("Stockfish 16", "Stockfish", "16"),
            ("GNU Chess 6.2.7", "GNU Chess", "6.2.7"),
            ("Toga II 3.0", "Toga II", "3.0"),
            ("Lc0 v0.31.2", "Lc0", "v0.31.2"),
            (
                "Stockfish dev-20260105-abc",
                "Stockfish dev-20260105-abc",
                "",
            ),
            ("Velvet", "Velvet", ""),
            ("2048", "2048", ""),
        ] {
            let words: Vec<&str> = said.split(' ').collect();
            assert_eq!(
                name_and_version(&words),
                (name.to_string(), version.to_string())
            );
        }
    }
}
