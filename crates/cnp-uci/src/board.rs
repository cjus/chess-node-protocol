//! Positions and moves, checked: what stands between a client's request and an engine that
//! trusts what it is told.
//!
//! UCI has no way to refuse a position. An engine given one that can't be, or a move that isn't
//! legal, may ignore it, play in the position before it, or crash. CNP asks for
//! `InvalidPosition` instead (spec, 7.1), so the translator needs the rules of chess itself. They
//! come from [`cozy_chess`].
//!
//! ## Pitfalls
//!
//! - **Castling is written two ways** (spec, 2): the king's move (`e1g1`), and in Chess960 the king
//!   onto its own rook (`e1h1`). `cozy_chess` always uses the second. Every move is read in either
//!   and written in the one its position asks for, whatever the engine used.
//! - **A Chess960 FEN's castling rights are written two ways too:** Shredder-FEN names the rooks'
//!   files (`HAha`), and X-FEN says `KQkq` and means the outermost rooks. `cozy_chess` reads
//!   the first, so the second is turned into it.
//! - **A halfmove clock over 100 is legal**, since the fifty-move rule has to be claimed, but
//!   `cozy_chess` refuses it. It is read as 100, which changes no legal move, and the engine is
//!   sent the FEN as the client wrote it.

use cnp::engine::{Position, is_move_text};
use cozy_chess::{Board, Color, File, Move, Piece, Rank, Square, util};

/// The highest halfmove clock [`cozy_chess`] reads.
const MAX_HALFMOVE_CLOCK: u32 = 100;
/// Where a FEN's fields are: the castling rights, and the halfmove clock.
const CASTLING_FIELD: usize = 2;
const HALFMOVE_FIELD: usize = 4;

/// A position a client asked about, known to be legal.
#[derive(Clone, Debug)]
pub(crate) struct Checked {
    /// The position after its moves.
    board: Board,
    /// Whether castling is written king onto rook.
    chess960: bool,
    /// What UCI's `position` command says for it.
    command: String,
}

impl Checked {
    /// Checks a request's position. The error says what is wrong with it, for people.
    pub(crate) fn new(position: &Position) -> Result<Checked, String> {
        let mut board = read_fen(&position.fen)?;
        let mut command = format!("position fen {}", position.fen);
        if !position.moves.is_empty() {
            command.push_str(" moves");
        }
        for text in &position.moves {
            let mv = read_move(&board, text).ok_or_else(|| format!("{text:?} isn't legal here"))?;
            command.push(' ');
            command.push_str(&write_move(&board, mv, position.chess960));
            board.play_unchecked(mv);
        }
        Ok(Checked {
            board,
            chess960: position.chess960,
            command,
        })
    }

    /// UCI's `position` command for it.
    pub(crate) fn command(&self) -> &str {
        &self.command
    }

    /// Whether castling is written king onto rook.
    pub(crate) fn chess960(&self) -> bool {
        self.chess960
    }

    /// Whether White is to move.
    pub(crate) fn white_to_move(&self) -> bool {
        self.board.side_to_move() == Color::White
    }

    /// How many legal moves there are. None is checkmate or stalemate.
    pub(crate) fn legal_moves(&self) -> usize {
        let mut count = 0;
        self.board.generate_moves(|moves| {
            count += moves.len();
            false
        });
        count
    }

    /// The moves of `line`, as CNP writes them, up to the first that isn't legal.
    pub(crate) fn line<'a>(&self, line: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut board = self.board.clone();
        line.into_iter()
            .map_while(|text| {
                let mv = read_move(&board, text)?;
                let written = write_move(&board, mv, self.chess960);
                board.play_unchecked(mv);
                Some(written)
            })
            .collect()
    }
}

/// Reads a FEN, in any of the ways CNP allows.
fn read_fen(fen: &str) -> Result<Board, String> {
    let wrong = |why: &dyn std::fmt::Display| format!("not a legal position: {why}");
    let mut fields: Vec<String> = fen.split(' ').map(str::to_string).collect();
    if let Some(clock) = fields.get_mut(HALFMOVE_FIELD)
        && clock
            .parse::<u32>()
            .is_ok_and(|moves| moves > MAX_HALFMOVE_CLOCK)
    {
        *clock = MAX_HALFMOVE_CLOCK.to_string();
    }
    let read = fields.join(" ");
    let error = match read.parse::<Board>() {
        Ok(board) => return Ok(board),
        Err(error) => error,
    };
    // The rights may be X-FEN's, for rooks that aren't in the corners.
    let Some(rights) = fields
        .get(CASTLING_FIELD)
        .and_then(|rights| shredder_rights(&fields[0], rights))
    else {
        return Err(wrong(&error));
    };
    fields[CASTLING_FIELD] = rights;
    Board::from_fen(&fields.join(" "), true).map_err(|_| wrong(&error))
}

/// X-FEN's castling rights as Shredder-FEN's: each `K` or `Q` is the file of the outermost rook
/// on that side of the king, on the king's rank. `None` if a right has no such rook.
fn shredder_rights(pieces: &str, rights: &str) -> Option<String> {
    let mut ranks = pieces.split('/');
    let black = files(ranks.next()?);
    let white = files(ranks.next_back()?);
    rights
        .chars()
        .map(|right| {
            let is_white = right.is_ascii_uppercase();
            let (rank, king, rook) = if is_white {
                (&white, 'K', 'R')
            } else {
                (&black, 'k', 'r')
            };
            let king = rank.iter().position(|piece| *piece == king)?;
            let file = match right.to_ascii_lowercase() {
                'k' => rank.iter().rposition(|p| *p == rook).filter(|r| *r > king),
                'q' => rank.iter().position(|p| *p == rook).filter(|r| *r < king),
                _ => None,
            }?;
            let file = char::from(b'a' + u8::try_from(file).ok()?);
            Some(if is_white {
                file.to_ascii_uppercase()
            } else {
                file
            })
        })
        .collect()
}

/// One rank of a FEN's pieces, square by square, with a space for an empty one.
fn files(rank: &str) -> Vec<char> {
    rank.chars()
        .flat_map(|c| match c.to_digit(10) {
            Some(empty) => vec![' '; empty as usize],
            None => vec![c],
        })
        .collect()
}

/// Reads a move that is legal on `board`, with castling written either way. Some engines write a
/// promotion in upper case.
fn read_move(board: &Board, text: &str) -> Option<Move> {
    let text = text.to_ascii_lowercase();
    if !is_move_text(&text) {
        return None;
    }
    let plain: Move = text.parse().ok()?;
    if board.is_legal(plain) {
        return Some(plain);
    }
    let castling = util::parse_uci_move(board, &text).ok()?;
    board.is_legal(castling).then_some(castling)
}

/// Writes a legal move as CNP does: castling as the king's move, or king onto rook in Chess960.
fn write_move(board: &Board, mv: Move, chess960: bool) -> String {
    let side = board.side_to_move();
    let castles =
        board.piece_on(mv.from) == Some(Piece::King) && board.color_on(mv.to) == Some(side);
    if chess960 || !castles {
        return mv.to_string();
    }
    let file = if mv.to.file() > mv.from.file() {
        File::G
    } else {
        File::C
    };
    let to = Square::new(file, Rank::First.relative_to(side));
    format!("{}{to}", mv.from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CASTLING: &str = "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1";

    fn chess960(fen: &str) -> Position {
        Position {
            chess960: true,
            ..Position::fen(fen)
        }
    }

    #[test]
    fn castling_is_read_both_ways_and_written_the_positions_way() {
        let normal = Checked::new(&Position::fen(CASTLING)).unwrap();
        assert_eq!(normal.line(["e1g1", "e8a8"]), ["e1g1", "e8c8"]);
        assert_eq!(normal.line(["e1h1"]), ["e1g1"]);
        let other = Checked::new(&chess960(CASTLING)).unwrap();
        assert_eq!(other.line(["e1g1", "e8a8"]), ["e1h1", "e8a8"]);
        // The engine is told the moves in the notation its own setting expects.
        let played = Checked::new(&Position::fen(CASTLING).with_moves(["e1h1"])).unwrap();
        assert_eq!(
            played.command(),
            format!("position fen {CASTLING} moves e1g1")
        );
    }

    #[test]
    fn a_king_beside_its_corner_is_not_castling() {
        let board = Checked::new(&Position::fen("4k3/8/8/8/8/8/8/4K2R w K - 0 1")).unwrap();
        assert_eq!(
            board.line(["e1f1", "e8d8", "f1g1"]),
            ["e1f1", "e8d8", "f1g1"]
        );
    }

    #[test]
    fn a_chess960_fen_may_name_files_or_sides() {
        // The outermost rook on each side, with another rook between.
        for rights in ["HFhf", "KQkq"] {
            let fen = format!("bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR w {rights} - 0 1");
            Checked::new(&chess960(&fen)).unwrap_or_else(|e| panic!("{rights}: {e}"));
        }
        let castles = Checked::new(&chess960("4k3/8/8/8/8/8/8/R5KR w KQ - 0 1")).unwrap();
        assert_eq!(castles.line(["g1h1"]), ["g1h1"]);
        assert_eq!(castles.line(["g1a1"]), ["g1a1"]);
        assert!(Checked::new(&chess960("4k3/8/8/8/8/8/8/6K1 w KQ - 0 1")).is_err());
    }

    #[test]
    fn a_position_that_cannot_be_is_refused() {
        for fen in [
            "",
            "rubbish",
            "8/8/8/8/8/8/8/8 w - - 0 1",
            // Black, not to move, is in check.
            "4k3/8/8/8/8/8/8/4RK2 w - - 0 1",
            // A second command can't be slipped to the engine.
            "4k3/8/8/8/8/8/8/4K3 w - - 0 1\nquit",
        ] {
            assert!(Checked::new(&Position::fen(fen)).is_err(), "{fen:?}");
        }
        let illegal = Position::start().with_moves(["e2e4", "e2e4"]);
        assert!(Checked::new(&illegal).unwrap_err().contains("e2e4"));
        for text in ["e2e5", "e7e5", "e2", "e2e4\n", "0000"] {
            let position = Position::start().with_moves([text]);
            assert!(Checked::new(&position).is_err(), "{text:?}");
        }
    }

    #[test]
    fn a_long_game_without_a_capture_is_still_a_position() {
        let fen = "4k3/8/8/8/8/8/8/R3K3 w - - 120 90";
        let board = Checked::new(&Position::fen(fen)).unwrap();
        assert_eq!(board.command(), format!("position fen {fen}"));
    }

    #[test]
    fn a_finished_game_has_no_moves() {
        let mated = "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3";
        assert_eq!(
            Checked::new(&Position::fen(mated)).unwrap().legal_moves(),
            0
        );
        assert_eq!(Checked::new(&Position::start()).unwrap().legal_moves(), 20);
    }

    #[test]
    fn a_line_stops_at_its_first_illegal_move() {
        let start = Checked::new(&Position::start()).unwrap();
        assert_eq!(
            start.line(["e2e4", "e7e5", "e2e4", "d7d5"]),
            ["e2e4", "e7e5"]
        );
        assert!(start.line(["(none)"]).is_empty());
        let promotes = Checked::new(&Position::fen("8/P6k/8/8/8/8/8/K7 w - - 0 1")).unwrap();
        assert_eq!(promotes.line(["a7a8Q"]), ["a7a8q"]);
    }
}
