//! Proposed draft-1 games extension: a library of games a node keeps, for review alongside
//! chessdb's implementation (`spec/games.md`). It doesn't change the CNP 1.0 transport.
//!
//! A client saves each game under an identity of its own choosing, with a version that grows
//! with every save ([`Save`]), lists them newest first ([`List`]), reads one back whole
//! ([`Get`]), and deletes one it no longer wants ([`Delete`], on a node that offers it). A
//! client importing a file of many games saves them in batches, each one commit
//! ([`Import`], on a node that offers it). A game travels as its PGN, with the few facts a list shows beside it (the
//! players' names, the result, how many moves) and, for carrying on with an unfinished game,
//! who played each side and the clock's times. The node keeps no chess rules: it checks
//! shapes and sizes ([`Game::validate`]), and the client is responsible for the chess.
//!
//! **Versions make saves safe to repeat.** A save with a version above the stored one replaces
//! it; the same version and the same game changes nothing (a retry after a lost answer); a
//! lower version changes nothing either, and the answer's higher version tells the client
//! that what is stored is newer than what it sent. The same version with a different game is
//! refused ([`VERSION_REUSED`]).
//!
//! **Searching.** A node that can search ([`Capabilities::search`]) lists only the games that
//! match a query ([`ListParams::query`]): each of its words, ignoring case, in a player's name
//! or in one of the values of the PGN's tags, such as its event, site or date ([`matches()`]).
//! The moves aren't searched.
//!
//! **Filtering.** A node that filters ([`Capabilities::filter`]) also lists only the games a
//! [`Filter`] admits ([`ListParams::filter`]): by the side a person played and how it went for
//! them, by the year and the opening the PGN's tags give, and by the rating of the person's
//! opponent ([`Filter::admits`]). It reads [`Game::players`] and the PGN's tags only, so a
//! node needs no chess for it.
//!
//! **Importing.** A file of games can hold thousands, and a node commits each save durably
//! (chessdb waits for the disk), so a save each would take minutes. [`Import`] saves up to
//! [`MAX_IMPORT_GAMES`] in one commit, each as [`Save`] would, and answers what it did with
//! each ([`Imported`]). A [`Batcher`] gathers a client's games into batches that keep within
//! the bounds.
//!
//! **The text a game came from.** A client that reads a game from a file, such as an
//! imported PGN, may save that text too, unchanged, beside the PGN it writes ([`Game::source`],
//! on a node that keeps it: [`Capabilities::source`]). A client whose reader drops what it
//! doesn't understand (a variation, an annotation) can then read the text again when its
//! reader improves, and nothing the file held is lost. The node only keeps it.
//!
//! **A story of the game.** A client may save a prose account of a game beside it ([`Game::story`],
//! on a node that keeps it: [`Capabilities::story`]): a few passages, each optionally about one
//! of the game's moves, with a fingerprint of what the client wrote it from, the name of what
//! wrote it and how long it was asked to be. The node only keeps it and gives it back; the
//! client compares the fingerprint with the game it holds now to tell a story that still
//! fits from one the game has since outgrown. It is bounded ([`MAX_STORY_PASSAGES`],
//! [`MAX_STORY_TEXT_BYTES`]) within the game's size.
//!
//! **Pitfall: one message holds a whole game.** A node serving games reads messages of at
//! least [`MESSAGE_BYTES`] (64 KiB, chessdb's limit), so a game is bounded
//! ([`MAX_GAME_BYTES`], [`MAX_PGN_BYTES`], [`MAX_PLIES`]) with room left for the envelope of
//! a [`Get`] answer. A client checks a game before sending it, as a node does on receiving it.
use crate::RequestMethod;
use serde::{Deserialize, Serialize};

/// Review identifier, in [`Capabilities::contract`]. Clients must check it before sending
/// games requests.
pub const CONTRACT: &str = "draft-1";
/// The message size the bounds are made for: a node serving games reads messages of at least
/// this many bytes (`limits.maxMessageBytes`).
pub const MESSAGE_BYTES: u64 = 64 * 1024;
/// The longest game identity, in bytes.
pub const MAX_ID_BYTES: usize = 64;
/// The longest player's name, in bytes.
pub const MAX_NAME_BYTES: usize = 128;
/// The longest PGN, in bytes.
pub const MAX_PGN_BYTES: usize = 32 * 1024;
/// The longest [`Game::source`], in bytes: as long as a PGN. With both that long, a game is
/// past [`MAX_GAME_BYTES`], so a client saves the source only when the game still fits.
pub const MAX_SOURCE_BYTES: usize = MAX_PGN_BYTES;
/// The longest [`Story::key`], in bytes.
pub const MAX_STORY_KEY_BYTES: usize = 64;
/// The longest [`Story::author`], in bytes.
pub const MAX_STORY_AUTHOR_BYTES: usize = MAX_NAME_BYTES;
/// The longest [`Story::detail`], in bytes.
pub const MAX_STORY_DETAIL_BYTES: usize = 32;
/// The most passages a [`Story`] may have.
pub const MAX_STORY_PASSAGES: usize = 64;
/// The longest [`Passage::text`], in bytes.
pub const MAX_PASSAGE_BYTES: usize = 2 * 1024;
/// The most text a [`Story`] may hold, its passages together, in bytes: with a PGN at its
/// longest, a game still keeps within [`MAX_GAME_BYTES`] when the story is this long.
pub const MAX_STORY_TEXT_BYTES: usize = 12 * 1024;
/// The most moves (plies) a saved game may have.
pub const MAX_PLIES: u32 = 1000;
/// The longest time control, in bytes.
pub const MAX_CONTROL_BYTES: usize = 32;
/// The most time a clock may show, in milliseconds: 100 hours.
pub const MAX_CLOCK_MS: u64 = 100 * 60 * 60 * 1000;
/// The highest version: the largest whole number JSON keeps exactly everywhere (2^53 − 1).
pub const MAX_VERSION: u64 = (1 << 53) - 1;
/// The longest game as JSON, in bytes: under [`MESSAGE_BYTES`], with room for the envelope
/// and timestamps of a [`Get`] answer.
pub const MAX_GAME_BYTES: usize = 60 * 1024;
/// How many games [`List`] returns when the request doesn't say.
pub const DEFAULT_LIST_LIMIT: u32 = 20;
/// The most games one [`List`] returns.
pub const MAX_LIST_LIMIT: u32 = 100;
/// The longest query, in bytes.
pub const MAX_QUERY_BYTES: usize = 128;
/// The longest [`Filter::opening`], in bytes.
pub const MAX_OPENING_BYTES: usize = 64;
/// The years a [`Filter`] may name, `from` and `to`: four digits, as a PGN's `Date` writes them.
pub const FILTER_YEARS: std::ops::RangeInclusive<u32> = 1..=9999;
/// The ratings a [`Filter::min_opponent_rating`] may name.
pub const FILTER_RATINGS: std::ops::RangeInclusive<u32> = 1..=4000;
/// The most games one [`Import`] saves.
pub const MAX_IMPORT_GAMES: usize = 100;
/// The most bytes an [`Import`]'s games take together, each counted as JSON as
/// [`Game::validate`] counts it: as many as one game may take, so a batch fits the message
/// a single game does.
pub const MAX_IMPORT_BYTES: usize = MAX_GAME_BYTES;
/// No change: the version was already saved with a different game.
pub const VERSION_REUSED: i64 = -32021;
/// Storage failed; the outcome can be uncertain, so retry the exact save.
pub const STORAGE_FAILURE: i64 = -32022;
/// No game has the identity asked for.
pub const NOT_FOUND: i64 = -32025;

/// The optional games domain. Missing switches mean false.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// `games/list` and `games/get` are available.
    #[serde(default)]
    pub read: bool,
    /// `games/save` is available.
    #[serde(default)]
    pub write: bool,
    /// `games/list` takes a [`ListParams::query`]. A node without it ignores the query and
    /// lists every game, so a client sends one only to a node that searches.
    #[serde(default)]
    pub search: bool,
    /// `games/delete` is available ([`Delete`]).
    #[serde(default)]
    pub delete: bool,
    /// `games/import` is available ([`Import`]).
    #[serde(default)]
    pub import: bool,
    /// The node keeps a game's [`Game::source`] and gives it back with [`Get`]. A node
    /// without it ignores the field, as it ignores any unknown field.
    #[serde(default)]
    pub source: bool,
    /// The node keeps a game's [`Game::story`] and gives it back with [`Get`]. A node
    /// without it ignores the field, as it ignores any unknown field.
    #[serde(default)]
    pub story: bool,
    /// `games/list` takes a [`ListParams::filter`]. A node without it ignores the filter and
    /// lists every game, so a client sends one only to a node that filters.
    #[serde(default)]
    pub filter: bool,
    /// The contract the node implements, [`CONTRACT`]; absent means don't send games
    /// requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
}

/// A game's result, as PGN writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameResult {
    /// White won.
    #[serde(rename = "1-0")]
    WhiteWon,
    /// Black won.
    #[serde(rename = "0-1")]
    BlackWon,
    /// A draw.
    #[serde(rename = "1/2-1/2")]
    Drawn,
    /// Not over (yet).
    #[serde(rename = "*")]
    Unfinished,
}

/// Who played a side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Player {
    /// Someone at the board.
    Human,
    /// An engine.
    Engine,
}

/// Who played each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Players {
    /// White.
    pub white: Player,
    /// Black.
    pub black: Player,
}

/// A game's clock: its time control and each side's time in every position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clock {
    /// The time control, as the client writes it, like `5+3`.
    pub control: String,
    /// White's and Black's time left, in milliseconds, in each position from the start: one
    /// pair more than the game has moves.
    pub times_ms: Vec<[u64; 2]>,
}

/// One passage of a game's [`Story`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passage {
    /// What it says: 1 to [`MAX_PASSAGE_BYTES`] bytes.
    pub text: String,
    /// The move it is about, as its ply's index in the game: 0 is White's first move. Below
    /// the game's [`Game::plies`]. Missing for a passage about the game as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u32>,
}

/// A prose account of a game, kept beside it ([`Game::story`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Story {
    /// A fingerprint of what the client wrote the story from, as the client makes it: the
    /// node keeps it and gives it back, and the client compares it with the game it holds
    /// later to tell whether the story still fits. 1 to [`MAX_STORY_KEY_BYTES`] bytes, no
    /// control characters.
    pub key: String,
    /// What wrote it, as the client names it. 1 to [`MAX_STORY_AUTHOR_BYTES`] bytes, no
    /// control characters.
    pub author: String,
    /// How long it was asked to be, as the client writes it, like `short`. 1 to
    /// [`MAX_STORY_DETAIL_BYTES`] bytes, no control characters.
    pub detail: String,
    /// Its passages, in the order they are read: 1 to [`MAX_STORY_PASSAGES`], at most
    /// [`MAX_STORY_TEXT_BYTES`] bytes of text together.
    pub passages: Vec<Passage>,
}

impl Story {
    /// Whether the story keeps within the contract's shapes and sizes for a game of `plies`
    /// moves, and why not.
    pub fn validate(&self, plies: u32) -> Result<(), String> {
        for (what, text, max) in [
            ("key", &self.key, MAX_STORY_KEY_BYTES),
            ("author", &self.author, MAX_STORY_AUTHOR_BYTES),
            ("detail", &self.detail, MAX_STORY_DETAIL_BYTES),
        ] {
            if !valid_text(text, max) {
                return Err(format!(
                    "a story's {what} is 1 to {max} bytes, without control characters"
                ));
            }
        }
        if !(1..=MAX_STORY_PASSAGES).contains(&self.passages.len()) {
            return Err(format!("a story has 1 to {MAX_STORY_PASSAGES} passages"));
        }
        let mut total = 0;
        for passage in &self.passages {
            if passage.text.is_empty() || passage.text.len() > MAX_PASSAGE_BYTES {
                return Err(format!("a passage is 1 to {MAX_PASSAGE_BYTES} bytes"));
            }
            if passage.at.is_some_and(|at| at >= plies) {
                return Err("a passage is about a move the game has".into());
            }
            total += passage.text.len();
        }
        if total > MAX_STORY_TEXT_BYTES {
            return Err(format!(
                "a story holds at most {MAX_STORY_TEXT_BYTES} bytes of text"
            ));
        }
        Ok(())
    }
}

/// A game as a client saves it, and as [`Get`] gives it back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    /// The game's identity, chosen by the client: 1 to [`MAX_ID_BYTES`] lowercase letters,
    /// digits and hyphens.
    pub id: String,
    /// The client's count of this game's saves: 1 to [`MAX_VERSION`], higher with every save.
    pub version: u64,
    /// White's name, as a list shows it.
    pub white: String,
    /// Black's name.
    pub black: String,
    /// The result, or [`GameResult::Unfinished`].
    pub result: GameResult,
    /// How many moves (plies) have been played.
    pub plies: u32,
    /// The whole game, in PGN.
    pub pgn: String,
    /// Who played each side, if the client says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub players: Option<Players>,
    /// The clock, if the game had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<Clock>,
    /// The text the game was read from, if the client read it from one, such as a PGN
    /// file's: unchanged, so a later reader can read it again ([`Capabilities::source`]).
    /// 1 to [`MAX_SOURCE_BYTES`] bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// A prose account of the game, if the client keeps one ([`Capabilities::story`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story: Option<Story>,
}

impl Game {
    /// Whether the game keeps within the contract's shapes and sizes, and why not. It checks
    /// no chess: the PGN is the client's.
    pub fn validate(&self) -> Result<(), String> {
        if !valid_id(&self.id) {
            return Err(format!(
                "a game's id is 1 to {MAX_ID_BYTES} lowercase letters, digits and hyphens"
            ));
        }
        if !(1..=MAX_VERSION).contains(&self.version) {
            return Err(format!("a version is 1 to {MAX_VERSION}"));
        }
        for name in [&self.white, &self.black] {
            if !valid_text(name, MAX_NAME_BYTES) {
                return Err(format!(
                    "a player's name is 1 to {MAX_NAME_BYTES} bytes, without control characters"
                ));
            }
        }
        if self.plies > MAX_PLIES {
            return Err(format!("a saved game has at most {MAX_PLIES} moves"));
        }
        if self.pgn.is_empty() || self.pgn.len() > MAX_PGN_BYTES {
            return Err(format!("a game's PGN is 1 to {MAX_PGN_BYTES} bytes"));
        }
        if let Some(source) = &self.source
            && (source.is_empty() || source.len() > MAX_SOURCE_BYTES)
        {
            return Err(format!("a game's source is 1 to {MAX_SOURCE_BYTES} bytes"));
        }
        if let Some(story) = &self.story {
            story.validate(self.plies)?;
        }
        if let Some(clock) = &self.clock {
            if !valid_text(&clock.control, MAX_CONTROL_BYTES) {
                return Err(format!(
                    "a time control is 1 to {MAX_CONTROL_BYTES} bytes, without control \
                     characters"
                ));
            }
            if clock.times_ms.len() != self.plies as usize + 1 {
                return Err("a clock has one pair of times more than the game has moves".into());
            }
            if clock.times_ms.iter().flatten().any(|ms| *ms > MAX_CLOCK_MS) {
                return Err(format!("a clock shows at most {MAX_CLOCK_MS} ms"));
            }
        }
        let bytes = json_bytes(self);
        if bytes > MAX_GAME_BYTES {
            return Err(format!(
                "a game is at most {MAX_GAME_BYTES} bytes as JSON, and this one is {bytes}"
            ));
        }
        Ok(())
    }
}

/// Whether `id` is a valid game identity.
pub fn valid_id(id: &str) -> bool {
    (1..=MAX_ID_BYTES).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `query` is a valid [`ListParams::query`]: 1 to [`MAX_QUERY_BYTES`] bytes, without
/// control characters, with at least one word.
pub fn valid_query(query: &str) -> bool {
    valid_text(query, MAX_QUERY_BYTES) && query.split_whitespace().next().is_some()
}

/// Whether a game matches `query`, as a node that searches decides it: each of the query's
/// words (split at whitespace), ignoring case, is part of White's or Black's name or of one of
/// the values of the PGN's tags ([`tag_values`]). The moves aren't searched.
pub fn matches(query: &str, white: &str, black: &str, pgn: &str) -> bool {
    let texts: Vec<String> = [white.to_string(), black.to_string()]
        .into_iter()
        .chain(tag_values(pgn))
        .map(|text| text.to_lowercase())
        .collect();
    query.split_whitespace().all(|word| {
        let word = word.to_lowercase();
        texts.iter().any(|text| text.contains(&word))
    })
}

/// The values of the tag pairs at the head of `pgn`, such as `Solrac game` from
/// `[Event "Solrac game"]`, unescaped (`\"` and `\\`). They end where the moves start; a
/// malformed pair ends them too.
pub fn tag_values(pgn: &str) -> Vec<String> {
    tags(pgn).into_iter().map(|(_, value)| value).collect()
}

/// The tag pairs at the head of `pgn`, each its name and its value as [`tag_values`] reads
/// it: `("Event", "Solrac game")` from `[Event "Solrac game"]`.
pub fn tags(pgn: &str) -> Vec<(String, String)> {
    let mut values = Vec::new();
    let mut chars = pgn.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.next_if_eq(&'[').is_none() {
            return values;
        }
        // The tag's name, up to its value's opening quote.
        let mut name = String::new();
        loop {
            match chars.next() {
                Some('"') => break,
                Some(']') | None => return values,
                Some(c) if !c.is_whitespace() => name.push(c),
                Some(_) => {}
            }
        }
        let mut value = String::new();
        loop {
            match chars.next() {
                Some('\\') => value.extend(chars.next()),
                Some('"') => break,
                Some(c) => value.push(c),
                None => return values,
            }
        }
        values.push((name, value));
        // Up to the pair's closing bracket.
        if !chars.by_ref().any(|c| c == ']') {
            return values;
        }
    }
}

/// A side of the board, for a [`Filter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    /// White.
    White,
    /// Black.
    Black,
}

/// How a game went for one side, for a [`Filter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// The side won.
    Win,
    /// A draw.
    Draw,
    /// The side lost.
    Loss,
}

/// What a filtered list keeps ([`ListParams::filter`]): each field is optional, and a game is
/// listed when it passes every one given. An empty filter keeps every game.
///
/// **A person's side.** `side`, `outcome` and `minOpponentRating` are about a side a person
/// played: one whose [`Game::players`] is [`Player::Human`]. A game passes them when one such
/// side passes all three: it is `side`, its outcome is `outcome`, and its opponent's rating
/// (the other side's `WhiteElo` or `BlackElo` tag, a whole number) is at least
/// `minOpponentRating`. A game without `players`, such as one imported from a file, has no
/// person's side, so a filter that names any of the three leaves it out.
///
/// **The PGN's tags.** `fromYear` and `toYear` read the year that starts the `Date` tag (four
/// digits; `????` is unknown): a game whose year is unknown is left out once either is given.
/// `opening` is an ECO code or its start (a letter A to E and up to two digits, such as `B9`),
/// which the `ECO` tag must start with, ignoring case; or else words, each of which, ignoring
/// case, is part of the `Opening` tag or the `Variation` tag.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Filter {
    /// Only the games where a person played this side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    /// Only the games that went this way for a person's side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// Only the games played in this year or later ([`FILTER_YEARS`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_year: Option<u32>,
    /// Only the games played in this year or earlier ([`FILTER_YEARS`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_year: Option<u32>,
    /// Only the games of this opening: an ECO code's start, or words of its name
    /// (1 to [`MAX_OPENING_BYTES`] bytes, no control characters, at least one word).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening: Option<String>,
    /// Only the games where a person's opponent was rated at least this ([`FILTER_RATINGS`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_opponent_rating: Option<u32>,
}

impl Filter {
    /// Whether the filter keeps every game: no field is given.
    pub fn is_empty(&self) -> bool {
        *self == Filter::default()
    }

    /// Checks the filter's bounds: a node answers one out of them with Invalid params.
    pub fn validate(&self) -> Result<(), String> {
        for year in [self.from_year, self.to_year].into_iter().flatten() {
            if !FILTER_YEARS.contains(&year) {
                return Err(format!(
                    "a filter's year is {} to {}",
                    FILTER_YEARS.start(),
                    FILTER_YEARS.end()
                ));
            }
        }
        if let Some(rating) = self.min_opponent_rating
            && !FILTER_RATINGS.contains(&rating)
        {
            return Err(format!(
                "a filter's rating is {} to {}",
                FILTER_RATINGS.start(),
                FILTER_RATINGS.end()
            ));
        }
        if let Some(opening) = &self.opening
            && !(valid_text(opening, MAX_OPENING_BYTES)
                && opening.split_whitespace().next().is_some())
        {
            return Err(format!(
                "a filter's opening is 1 to {MAX_OPENING_BYTES} bytes, with a word"
            ));
        }
        Ok(())
    }

    /// Whether a game whose result is `result`, played by `players`, with `pgn`, passes the
    /// filter ([`Filter`] says how).
    pub fn admits(&self, result: GameResult, players: Option<&Players>, pgn: &str) -> bool {
        let tags = tags(pgn);
        let tag = |name: &str| {
            tags.iter()
                .find(|(tag, _)| tag == name)
                .map(|(_, value)| value.as_str())
        };
        if self.from_year.is_some() || self.to_year.is_some() {
            let year = tag("Date").and_then(year_of);
            let Some(year) = year else {
                return false;
            };
            if self.from_year.is_some_and(|from| year < from)
                || self.to_year.is_some_and(|to| year > to)
            {
                return false;
            }
        }
        if let Some(opening) = &self.opening
            && !opening_matches(opening, tag("ECO"), [tag("Opening"), tag("Variation")])
        {
            return false;
        }
        if self.side.is_none() && self.outcome.is_none() && self.min_opponent_rating.is_none() {
            return true;
        }
        let Some(players) = players else {
            return false;
        };
        [
            (Side::White, players.white, tag("BlackElo")),
            (Side::Black, players.black, tag("WhiteElo")),
        ]
        .into_iter()
        .any(|(side, player, opponent_elo)| {
            player == Player::Human
                && self.side.is_none_or(|wanted| wanted == side)
                && self
                    .outcome
                    .is_none_or(|wanted| outcome_for(result, side) == Some(wanted))
                && self.min_opponent_rating.is_none_or(|least| {
                    opponent_elo
                        .and_then(|elo| elo.trim().parse::<u32>().ok())
                        .is_some_and(|elo| elo >= least)
                })
        })
    }
}

/// The year that starts a PGN date, `1993` from `1993.09.??`, if its four digits are known.
fn year_of(date: &str) -> Option<u32> {
    let digits = date.get(..4)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// How `result` went for `side`; `None` for a game not over.
fn outcome_for(result: GameResult, side: Side) -> Option<Outcome> {
    Some(match (result, side) {
        (GameResult::Drawn, _) => Outcome::Draw,
        (GameResult::WhiteWon, Side::White) | (GameResult::BlackWon, Side::Black) => Outcome::Win,
        (GameResult::WhiteWon, Side::Black) | (GameResult::BlackWon, Side::White) => Outcome::Loss,
        (GameResult::Unfinished, _) => return None,
    })
}

/// The longest ECO code: a letter and two digits.
const ECO_LENGTH: usize = 3;

/// Whether `wanted` is an ECO code or its start: a letter A to E, then up to two digits.
fn is_eco(wanted: &str) -> bool {
    let mut chars = wanted.chars();
    chars
        .next()
        .is_some_and(|letter| ('A'..='E').contains(&letter.to_ascii_uppercase()))
        && wanted.len() <= ECO_LENGTH
        && chars.all(|c| c.is_ascii_digit())
}

/// Whether a game whose `ECO` tag is `eco` and whose opening's names are `names` is the
/// opening `wanted` ([`Filter::opening`]).
fn opening_matches(wanted: &str, eco: Option<&str>, names: [Option<&str>; 2]) -> bool {
    let wanted = wanted.trim();
    if is_eco(wanted) {
        return eco.is_some_and(|eco| {
            eco.trim()
                .to_ascii_uppercase()
                .starts_with(&wanted.to_ascii_uppercase())
        });
    }
    let names: Vec<String> = names.into_iter().flatten().map(str::to_lowercase).collect();
    wanted.split_whitespace().all(|word| {
        let word = word.to_lowercase();
        names.iter().any(|name| name.contains(&word))
    })
}

fn valid_text(text: &str, max: usize) -> bool {
    (1..=max).contains(&text.len()) && !text.chars().any(char::is_control)
}

/// A stored game, as a list shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Its identity.
    pub id: String,
    /// The version stored.
    pub version: u64,
    /// White's name.
    pub white: String,
    /// Black's name.
    pub black: String,
    /// Its result.
    pub result: GameResult,
    /// How many moves it has.
    pub plies: u32,
    /// When the node first stored it: UTC, RFC 3339 with milliseconds, like
    /// `2026-10-24T14:05:12.123Z`.
    pub created_at: String,
    /// When the node last changed it, the same way.
    pub updated_at: String,
}

/// `games/save`'s params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveParams {
    /// The game.
    pub game: Game,
}

/// Saves a game: stores it, replaces an older version of it, or, for a version already
/// stored or older, changes nothing. Answers with what is stored, after its commit.
pub enum Save {}
impl RequestMethod for Save {
    const NAME: &'static str = "games/save";
    type Params = SaveParams;
    type Result = Summary;
}

/// `games/list`'s params. Each is optional, and so are the params themselves: a request
/// without them asks for the newest page of every game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Option<ListFields>")]
pub struct ListParams {
    /// How many games, 1 to [`MAX_LIST_LIMIT`]; [`DEFAULT_LIST_LIMIT`] if missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Where the last page ended: its [`ListResult::next`], passed back unchanged with the
    /// same query. Missing for the newest games.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Only the games that match these words ([`matches()`], [`valid_query`]). Missing for
    /// every game. Sent only to a node that searches ([`Capabilities::search`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// Only the games this admits ([`Filter::admits`], [`Filter::validate`]), with the query
    /// if there is one too. Missing for every game. Sent only to a node that filters
    /// ([`Capabilities::filter`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Filter>,
}

/// [`ListParams`] as they are read, from an object or from nothing.
#[derive(Default, Deserialize)]
struct ListFields {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    filter: Option<Filter>,
}

impl From<Option<ListFields>> for ListParams {
    fn from(fields: Option<ListFields>) -> ListParams {
        let fields = fields.unwrap_or_default();
        ListParams {
            limit: fields.limit,
            after: fields.after,
            query: fields.query,
            filter: fields.filter,
        }
    }
}

/// `games/list`'s result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListResult {
    /// The games, the most recently changed first.
    pub games: Vec<Summary>,
    /// Where to carry on, if there are more: an opaque cursor for [`ListParams::after`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// Lists the stored games, the most recently changed first, a page at a time.
pub enum List {}
impl RequestMethod for List {
    const NAME: &'static str = "games/list";
    type Params = ListParams;
    type Result = ListResult;
}

/// `games/get`'s params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetParams {
    /// The game's identity.
    pub id: String,
}

/// A stored game, whole: `games/get`'s result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stored {
    /// The game, as it was last saved.
    pub game: Game,
    /// When the node first stored it.
    pub created_at: String,
    /// When the node last changed it.
    pub updated_at: String,
}

/// Reads one stored game whole, or answers [`NOT_FOUND`].
pub enum Get {}
impl RequestMethod for Get {
    const NAME: &'static str = "games/get";
    type Params = GetParams;
    type Result = Stored;
}

/// `games/delete`'s params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteParams {
    /// The game's identity.
    pub id: String,
}

/// `games/delete`'s result: the game that is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deleted {
    /// The deleted game's identity.
    pub id: String,
}

/// Deletes one stored game, every version of it, and answers after the commit; a game the
/// node doesn't keep is [`NOT_FOUND`], which a client retrying after a lost answer can take
/// as done. Offered by a node whose capabilities say [`Capabilities::delete`].
pub enum Delete {}
impl RequestMethod for Delete {
    const NAME: &'static str = "games/delete";
    type Params = DeleteParams;
    type Result = Deleted;
}

/// `games/import`'s params: the games to save, in one commit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportParams {
    /// 1 to [`MAX_IMPORT_GAMES`] games, each a different identity, [`MAX_IMPORT_BYTES`] in
    /// all.
    pub games: Vec<Game>,
}

impl ImportParams {
    /// Whether the batch keeps within the contract, and why not: 1 to [`MAX_IMPORT_GAMES`]
    /// games, each valid ([`Game::validate`]), no identity twice, and [`MAX_IMPORT_BYTES`]
    /// in all.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_IMPORT_GAMES).contains(&self.games.len()) {
            return Err(format!("an import is 1 to {MAX_IMPORT_GAMES} games"));
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut bytes = 0;
        for game in &self.games {
            game.validate()?;
            if !ids.insert(game.id.as_str()) {
                return Err(format!("an import has the game {} twice", game.id));
            }
            bytes += json_bytes(game);
        }
        if bytes > MAX_IMPORT_BYTES {
            return Err(format!(
                "an import's games are at most {MAX_IMPORT_BYTES} bytes as JSON, and these are \
                 {bytes}"
            ));
        }
        Ok(())
    }
}

/// What an import did with one of its games.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Imported {
    /// Stored: it wasn't there, or an older version was, which it replaced.
    Saved,
    /// Nothing changed: this version of the same game, or a newer version, was there.
    Kept,
    /// Nothing changed: this version was saved with a different game ([`VERSION_REUSED`],
    /// for a save).
    Refused,
}

/// `games/import`'s result: what it did with each game, in the order they were sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportResult {
    /// One for each game sent.
    pub games: Vec<Imported>,
}

/// Saves several games in one commit, each as [`Save`] would, and answers after the commit
/// with what it did with each. A batch outside the bounds saves nothing (Invalid params).
/// Offered by a node whose capabilities say [`Capabilities::import`].
pub enum Import {}
impl RequestMethod for Import {
    const NAME: &'static str = "games/import";
    type Params = ImportParams;
    type Result = ImportResult;
}

/// Gathers games, in order, into [`Import`] batches within its bounds: push each game and
/// send each batch that comes back, then the last one, from [`Batcher::finish`]. It checks
/// no game: push only valid ones ([`Game::validate`]), each identity once.
#[derive(Clone, Debug, Default)]
pub struct Batcher {
    /// The batch being gathered.
    games: Vec<Game>,
    /// Its games' bytes, as [`MAX_IMPORT_BYTES`] counts them.
    bytes: usize,
}

impl Batcher {
    /// Adds `game`, and returns the batch gathered before it when `game` doesn't fit
    /// beside it.
    pub fn push(&mut self, game: Game) -> Option<ImportParams> {
        let bytes = json_bytes(&game);
        let full = self.games.len() == MAX_IMPORT_GAMES || self.bytes + bytes > MAX_IMPORT_BYTES;
        let batch = (full && !self.games.is_empty()).then(|| self.take());
        self.games.push(game);
        self.bytes += bytes;
        batch
    }

    /// The last batch, if any game is left.
    pub fn finish(mut self) -> Option<ImportParams> {
        (!self.games.is_empty()).then(|| self.take())
    }

    /// The batch gathered so far, leaving the batcher empty.
    fn take(&mut self) -> ImportParams {
        self.bytes = 0;
        ImportParams {
            games: std::mem::take(&mut self.games),
        }
    }
}

/// How many bytes `game` takes as JSON.
fn json_bytes(game: &Game) -> usize {
    // A game is plain data, which JSON always writes.
    serde_json::to_vec(game).map_or(usize::MAX, |json| json.len())
}
