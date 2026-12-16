//! Draft games wire compatibility, typed round trips and bounds.
use cnp::{Request, Response, games, lifecycle};
use serde_json::json;

fn game() -> games::Game {
    games::Game {
        id: "5f0c2a9e-game".into(),
        version: 3,
        white: "Player".into(),
        black: "cb2026 0.1.0".into(),
        result: games::GameResult::Unfinished,
        plies: 2,
        pgn: "[Event \"Solrac game\"]\n\n1. e4 e5 *\n".into(),
        players: Some(games::Players {
            white: games::Player::Human,
            black: games::Player::Engine,
        }),
        clock: Some(games::Clock {
            control: "5+3".into(),
            times_ms: vec![[300_000, 300_000], [302_000, 300_000], [302_000, 298_500]],
        }),
        source: None,
        story: None,
    }
}

#[test]
fn the_capability_names_its_contract_and_older_nodes_have_none() {
    let value = json!({"protocol":"1.0","node":{"name":"chessdb","version":"0.1","license":"LicenseRef-Proprietary"},"capabilities":{"preferences":{"read":true,"write":true},"games":{"read":true,"write":true,"search":true,"delete":true,"import":true,"source":true,"story":true,"contract":"draft-1","future":1}},"limits":{"maxMessageBytes":65536}});
    let result: lifecycle::InitializeResult = serde_json::from_value(value).unwrap();
    let games = result.capabilities.games.unwrap();
    assert!(games.read && games.write && games.search && games.delete && games.import);
    assert!(games.source && games.story);
    assert_eq!(games.contract.as_deref(), Some(games::CONTRACT));
    // A node from before searching doesn't say it searches.
    let unsearched: games::Capabilities =
        serde_json::from_value(json!({"read":true,"write":true,"contract":"draft-1"})).unwrap();
    assert!(!unsearched.search && !unsearched.delete && !unsearched.import && !unsearched.source);
    assert!(!unsearched.story);
    let older: lifecycle::InitializeResult = serde_json::from_value(
        json!({"protocol":"1.0","node":{"name":"chessdb","version":"0.1","license":"x"},"capabilities":{"preferences":{"read":true}}}),
    )
    .unwrap();
    assert!(older.capabilities.games.is_none());
}

#[test]
fn a_game_reads_as_the_spec_writes_it() {
    let value = json!({"id":"5f0c2a9e-game","version":3,"white":"Player","black":"cb2026 0.1.0","result":"*","plies":2,"pgn":"[Event \"Solrac game\"]\n\n1. e4 e5 *\n","players":{"white":"human","black":"engine"},"clock":{"control":"5+3","timesMs":[[300000,300000],[302000,300000],[302000,298500]]},"future":true});
    let read: games::Game = serde_json::from_value(value).unwrap();
    assert_eq!(read, game());
    for (result, text) in [
        (games::GameResult::WhiteWon, "1-0"),
        (games::GameResult::BlackWon, "0-1"),
        (games::GameResult::Drawn, "1/2-1/2"),
        (games::GameResult::Unfinished, "*"),
    ] {
        assert_eq!(serde_json::to_value(result).unwrap(), json!(text));
    }
    // The optional parts may be missing.
    let bare: games::Game = serde_json::from_value(
        json!({"id":"a","version":1,"white":"A","black":"B","result":"1-0","plies":0,"pgn":"1-0"}),
    )
    .unwrap();
    assert!(
        bare.players.is_none()
            && bare.clock.is_none()
            && bare.source.is_none()
            && bare.story.is_none()
    );
    assert_eq!(bare.validate(), Ok(()));
    assert!(!serde_json::to_string(&bare).unwrap().contains("source"));
    assert!(!serde_json::to_string(&bare).unwrap().contains("story"));
}

#[test]
fn a_game_keeps_its_story() {
    let value = json!({"id":"a","version":1,"white":"A","black":"B","result":"1-0","plies":4,
        "pgn":"1. e4 e5 2. Nf3 d6 1-0",
        "story":{"key":"3f2a9c","author":"a model","detail":"short","passages":[
            {"text":"White got the better of it."},
            {"text":"On move 2, Black's pawn went to d6.","at":3}]}});
    let read: games::Game = serde_json::from_value(value.clone()).unwrap();
    let story = read.story.as_ref().unwrap();
    assert_eq!(story.passages[0].at, None);
    assert_eq!(story.passages[1].at, Some(3));
    assert_eq!(read.validate(), Ok(()));
    assert_eq!(serde_json::to_value(&read).unwrap(), value);
}

#[test]
fn a_story_out_of_bounds_is_refused() {
    let story = || games::Story {
        key: "3f2a9c".into(),
        author: "a model".into(),
        detail: "short".into(),
        passages: vec![games::Passage {
            text: "White won.".into(),
            at: Some(1),
        }],
    };
    let mut ok = game();
    ok.story = Some(story());
    assert_eq!(ok.validate(), Ok(()));
    let cases: [fn(&mut games::Story); 11] = [
        |s| s.key = String::new(),
        |s| s.key = "k".repeat(games::MAX_STORY_KEY_BYTES + 1),
        |s| s.key = "a\nb".into(),
        |s| s.author = String::new(),
        |s| s.author = "a".repeat(games::MAX_STORY_AUTHOR_BYTES + 1),
        |s| s.detail = "d".repeat(games::MAX_STORY_DETAIL_BYTES + 1),
        |s| s.passages.clear(),
        |s| s.passages = vec![s.passages[0].clone(); games::MAX_STORY_PASSAGES + 1],
        |s| s.passages[0].text = String::new(),
        |s| s.passages[0].text = "t".repeat(games::MAX_PASSAGE_BYTES + 1),
        // The game has 2 moves, indexes 0 and 1: index 2 is one it hasn't.
        |s| s.passages[0].at = Some(2),
    ];
    for (n, case) in cases.into_iter().enumerate() {
        let mut bad = game();
        let mut story = story();
        case(&mut story);
        bad.story = Some(story);
        assert!(bad.validate().is_err(), "case {n} should be refused");
    }
    // All its passages together are past the story's text, though each is within its own.
    let mut long = story();
    long.passages = (0..8)
        .map(|_| games::Passage {
            text: "t".repeat(games::MAX_PASSAGE_BYTES),
            at: None,
        })
        .collect();
    let mut bad = game();
    bad.story = Some(long);
    assert!(bad.validate().is_err());
}

#[test]
fn the_longest_story_beside_the_longest_pgn_fits_a_game() {
    let mut big = game();
    big.clock = None;
    big.pgn = "e".repeat(games::MAX_PGN_BYTES);
    big.story = Some(games::Story {
        key: "k".repeat(games::MAX_STORY_KEY_BYTES),
        author: "a".repeat(games::MAX_STORY_AUTHOR_BYTES),
        detail: "d".repeat(games::MAX_STORY_DETAIL_BYTES),
        passages: (0..games::MAX_STORY_PASSAGES)
            .map(|_| games::Passage {
                text: "t".repeat(games::MAX_STORY_TEXT_BYTES / games::MAX_STORY_PASSAGES),
                at: Some(0),
            })
            .collect(),
    });
    assert_eq!(big.validate(), Ok(()));
}

#[test]
fn a_game_keeps_the_text_it_came_from() {
    let text = "[Event \"Paris\"]\n\n1. e4 e5 2. Nf3 d6!? (2... Nc6) $1 *\n";
    let value = json!({"id":"a","version":1,"white":"A","black":"B","result":"*","plies":4,"pgn":"[Event \"Paris\"]\n\n1. e4 e5 2. Nf3 d6 *\n","source":text});
    let read: games::Game = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(read.source.as_deref(), Some(text));
    assert_eq!(read.validate(), Ok(()));
    assert_eq!(serde_json::to_value(&read).unwrap(), value);
}

#[test]
fn requests_round_trip_through_their_methods() {
    let save = games::SaveParams { game: game() };
    let request = Request::new::<games::Save>(1, &save);
    assert_eq!(request.method, "games/save");
    assert_eq!(request.params::<games::Save>().unwrap(), save);

    let list: games::ListParams = serde_json::from_value(json!({})).unwrap();
    assert_eq!(list, games::ListParams::default());
    // Without params, the newest page.
    let bare: cnp::Message =
        serde_json::from_str(r#"{"jsonrpc":"2.0","id":9,"method":"games/list"}"#).unwrap();
    let cnp::Message::Request(bare) = bare else {
        panic!("a request");
    };
    assert_eq!(
        bare.params::<games::List>().unwrap(),
        games::ListParams::default()
    );
    let request = Request::new::<games::List>(2, &list);
    assert_eq!(request.method, "games/list");
    let page = games::ListParams {
        limit: Some(5),
        after: Some("cursor".into()),
        query: Some("Carlsen 2019".into()),
        filter: None,
    };
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        json!({"limit":5,"after":"cursor","query":"Carlsen 2019"})
    );
    assert_eq!(
        Request::new::<games::List>(3, &page)
            .params::<games::List>()
            .unwrap(),
        page
    );

    let get = games::GetParams {
        id: "a-game".into(),
    };
    assert_eq!(
        Request::new::<games::Get>(4, &get).method,
        "games/get".to_string()
    );
    let delete = games::DeleteParams {
        id: "a-game".into(),
    };
    let request = Request::new::<games::Delete>(5, &delete);
    assert_eq!(request.method, "games/delete");
    assert_eq!(request.params::<games::Delete>().unwrap(), delete);
    let deleted: games::Deleted = serde_json::from_value(json!({"id":"a-game"})).unwrap();
    assert_eq!(deleted.id, "a-game");

    let summary = json!({"id":"a","version":2,"white":"A","black":"B","result":"0-1","plies":40,"createdAt":"2026-10-24T14:05:12.123Z","updatedAt":"2026-10-24T14:31:40.002Z"});
    let listed: games::ListResult =
        serde_json::from_value(json!({"games":[summary.clone()]})).unwrap();
    assert!(listed.next.is_none());
    assert_eq!(listed.games[0].result, games::GameResult::BlackWon);
    let saved: games::Summary = serde_json::from_value(summary).unwrap();
    assert_eq!(saved.updated_at, "2026-10-24T14:31:40.002Z");
}

#[test]
fn a_game_out_of_bounds_is_refused() {
    assert_eq!(game().validate(), Ok(()));
    let cases: [fn(&mut games::Game); 13] = [
        |g| g.id = String::new(),
        |g| g.id = "Upper".into(),
        |g| g.id = "x".repeat(games::MAX_ID_BYTES + 1),
        |g| g.version = 0,
        |g| g.version = games::MAX_VERSION + 1,
        |g| g.white = String::new(),
        |g| g.black = "a\nb".into(),
        |g| g.plies = games::MAX_PLIES + 1,
        |g| g.pgn = String::new(),
        |g| g.clock.as_mut().unwrap().times_ms.pop().map(drop).unwrap(),
        |g| g.clock.as_mut().unwrap().times_ms[0][1] = games::MAX_CLOCK_MS + 1,
        |g| g.source = Some(String::new()),
        |g| g.source = Some("e".repeat(games::MAX_SOURCE_BYTES + 1)),
    ];
    for (n, case) in cases.into_iter().enumerate() {
        let mut bad = game();
        case(&mut bad);
        assert!(bad.validate().is_err(), "case {n}: {bad:?}");
    }
}

#[test]
fn the_largest_game_fits_one_message() {
    // As long a PGN, as many moves and as long clock times as the bounds allow.
    let plies = games::MAX_PLIES;
    let mut big = game();
    big.plies = plies;
    big.pgn = "e".repeat(games::MAX_PGN_BYTES);
    big.white = "w".repeat(games::MAX_NAME_BYTES);
    big.black = "b".repeat(games::MAX_NAME_BYTES);
    big.clock = Some(games::Clock {
        control: "9".repeat(games::MAX_CONTROL_BYTES),
        times_ms: vec![[games::MAX_CLOCK_MS; 2]; plies as usize + 1],
    });
    assert_eq!(big.validate(), Ok(()));
    let stored = games::Stored {
        game: big,
        created_at: "2026-10-24T14:05:12.123Z".into(),
        updated_at: "2026-10-24T14:31:40.002Z".into(),
    };
    let answer = Response::ok::<games::Get>(cnp::Id::Number(i64::MAX), &stored);
    let line = serde_json::to_vec(&cnp::Message::from(answer)).unwrap();
    assert!(
        line.len() < games::MESSAGE_BYTES as usize,
        "{} bytes",
        line.len()
    );

    // A PGN whose escaping makes it longer than the bound is refused, not cut.
    let mut escaped = game();
    escaped.pgn = "\"".repeat(games::MAX_PGN_BYTES);
    escaped.plies = plies;
    escaped.clock = stored.game.clock.clone();
    assert!(escaped.validate().is_err());

    // A source as long as the PGN, beside it, is past the game's bound: a client keeps
    // the source only when the game still fits.
    let mut both = game();
    both.pgn = "e".repeat(games::MAX_PGN_BYTES);
    both.source = Some(both.pgn.clone());
    assert!(both.validate().is_err());
    both.source = Some("e".repeat(games::MAX_GAME_BYTES - games::MAX_PGN_BYTES - 1024));
    assert_eq!(both.validate(), Ok(()));
}

#[test]
fn a_query_has_words_and_keeps_within_its_bounds() {
    assert!(games::valid_query("Carlsen"));
    assert!(games::valid_query(" Carlsen  2019 "));
    assert!(games::valid_query(&"q".repeat(games::MAX_QUERY_BYTES)));
    for bad in ["", "   ", "a\nb", &"q".repeat(games::MAX_QUERY_BYTES + 1)] {
        assert!(!games::valid_query(bad), "{bad:?}");
    }
}

#[test]
fn a_query_matches_names_and_tags_but_not_moves() {
    let pgn = "[Event \"Rapid \\\"Open\\\"\"]\n[Site \"Oslo NOR\"]\n[Date \"2019.06.04\"]\n\
               [White \"Carlsen, Magnus\"]\n\n1. e4 {Najdorf next} c5 *\n";
    assert_eq!(
        games::tag_values(pgn),
        [
            "Rapid \"Open\"",
            "Oslo NOR",
            "2019.06.04",
            "Carlsen, Magnus"
        ]
    );
    let matches = |query| games::matches(query, "Carlsen, Magnus", "Player", pgn);
    // Every word, ignoring case, in a name or a tag's value.
    assert!(matches("carlsen"));
    assert!(matches("MAGNUS oslo"));
    assert!(matches("2019.06 \"open\""));
    assert!(matches("play"));
    // A word nowhere, or only in the moves, doesn't match.
    assert!(!matches("carlsen tal"));
    assert!(!matches("najdorf"));
    assert!(!matches("e4"));
    // Case is Unicode's.
    assert!(games::matches("ÉLODIE", "Élodie", "B", "*"));
    // Tags several to a line, or none, or broken.
    assert_eq!(
        games::tag_values("[Event \"A\"][Site \"B\"] 1. e4 *"),
        ["A", "B"]
    );
    assert!(games::tag_values("1. e4 e5 *").is_empty());
    assert_eq!(
        games::tag_values("[Event \"A\"]\n[Round]\n[Site \"B\"]"),
        ["A"]
    );
}

/// A game of `id` whose PGN is `pgn_bytes` long.
fn imported(id: &str, pgn_bytes: usize) -> games::Game {
    games::Game {
        id: id.into(),
        version: 1,
        white: "Morphy".into(),
        black: "Duke of Brunswick".into(),
        result: games::GameResult::WhiteWon,
        plies: 33,
        pgn: "e".repeat(pgn_bytes),
        players: None,
        clock: None,
        source: None,
        story: None,
    }
}

#[test]
fn an_import_reads_as_the_spec_writes_it() {
    let params: games::ImportParams = serde_json::from_value(json!({"games":[
        {"id":"a","version":1,"white":"A","black":"B","result":"1-0","plies":0,"pgn":"1-0"}
    ]}))
    .unwrap();
    assert_eq!(params.validate(), Ok(()));
    let request = Request::new::<games::Import>(1, &params);
    assert_eq!(request.method, "games/import");
    assert_eq!(request.params::<games::Import>().unwrap(), params);
    let result: games::ImportResult =
        serde_json::from_value(json!({"games":["saved","kept","refused"]})).unwrap();
    assert_eq!(
        result.games,
        [
            games::Imported::Saved,
            games::Imported::Kept,
            games::Imported::Refused
        ]
    );
}

#[test]
fn an_import_out_of_bounds_is_refused() {
    let batch = |games: Vec<games::Game>| games::ImportParams { games };
    assert!(batch(vec![]).validate().is_err(), "no games");
    let many = (0..=games::MAX_IMPORT_GAMES)
        .map(|n| imported(&format!("g{n}"), 10))
        .collect::<Vec<_>>();
    assert!(batch(many[1..].to_vec()).validate().is_ok());
    assert!(batch(many).validate().is_err(), "one game too many");
    assert!(
        batch(vec![imported("a", 10), imported("a", 20)])
            .validate()
            .is_err(),
        "the same identity twice"
    );
    let mut bad = imported("b", 10);
    bad.white.clear();
    assert!(batch(vec![imported("a", 10), bad]).validate().is_err());
    let half = games::MAX_PGN_BYTES - 100;
    assert!(
        batch(vec![imported("a", half), imported("b", half)])
            .validate()
            .is_err(),
        "two long games are more bytes than one message holds"
    );
}

#[test]
fn a_batcher_keeps_the_order_and_each_batch_within_the_bounds() {
    let mut batcher = games::Batcher::default();
    let mut batches = Vec::new();
    let mut sent = Vec::new();
    // Short games fill batches by count, long ones by bytes.
    for n in 0..250 {
        let game = imported(&format!("short-{n}"), 400);
        sent.push(game.id.clone());
        batches.extend(batcher.push(game));
    }
    for n in 0..9 {
        let game = imported(&format!("long-{n}"), games::MAX_PGN_BYTES);
        sent.push(game.id.clone());
        batches.extend(batcher.push(game));
    }
    batches.extend(batcher.finish());
    let sizes: Vec<usize> = batches.iter().map(|b| b.games.len()).collect();
    assert_eq!(&sizes[..2], [games::MAX_IMPORT_GAMES; 2]);
    // The last short games share a batch with the first long one, which fills it by bytes.
    assert_eq!(sizes[2], 51, "{sizes:?}");
    assert!(sizes[3..].iter().all(|n| *n == 1), "{sizes:?}");
    for batch in &batches {
        assert_eq!(batch.validate(), Ok(()));
        let line = serde_json::to_vec(&cnp::Message::from(Request::new::<games::Import>(
            i64::MAX,
            batch,
        )))
        .unwrap();
        assert!(
            line.len() < games::MESSAGE_BYTES as usize,
            "{} bytes",
            line.len()
        );
    }
    let order: Vec<String> = batches
        .into_iter()
        .flat_map(|b| b.games)
        .map(|g| g.id)
        .collect();
    assert_eq!(order, sent);
    assert!(games::Batcher::default().finish().is_none());
}

/// A game's tags for the filter's tests: Najdorf, 1996, Black rated 2700.
const FILTERED_PGN: &str = "[Event \"Linares\"]\n[Date \"1996.02.??\"]\n[White \"Me\"]\n\
    [Black \"Kasparov\"]\n[BlackElo \"2700\"]\n[WhiteElo \"1500\"]\n[ECO \"B90\"]\n\
    [Opening \"Sicilian\"]\n[Variation \"Najdorf\"]\n\n1. e4 c5 1-0\n";

fn human_white() -> games::Players {
    games::Players {
        white: games::Player::Human,
        black: games::Player::Engine,
    }
}

#[test]
fn a_filter_reads_as_the_spec_writes_it_and_keeps_within_its_bounds() {
    let params: games::ListParams = serde_json::from_str(
        r#"{"filter": {"side": "white", "outcome": "win", "fromYear": 1990, "toYear": 1999,
            "opening": "B9", "minOpponentRating": 2400}}"#,
    )
    .unwrap();
    let filter = params.filter.unwrap();
    assert_eq!(filter.side, Some(games::Side::White));
    assert_eq!(filter.outcome, Some(games::Outcome::Win));
    assert_eq!((filter.from_year, filter.to_year), (Some(1990), Some(1999)));
    assert_eq!(filter.opening.as_deref(), Some("B9"));
    assert_eq!(filter.min_opponent_rating, Some(2400));
    assert!(filter.validate().is_ok());
    assert!(games::Filter::default().is_empty());
    // An empty filter is written as nothing of its own.
    assert_eq!(
        serde_json::to_string(&games::Filter::default()).unwrap(),
        "{}"
    );
    for bad in [
        games::Filter {
            from_year: Some(0),
            ..Default::default()
        },
        games::Filter {
            to_year: Some(10_000),
            ..Default::default()
        },
        games::Filter {
            min_opponent_rating: Some(0),
            ..Default::default()
        },
        games::Filter {
            opening: Some("  ".into()),
            ..Default::default()
        },
        games::Filter {
            opening: Some("x".repeat(games::MAX_OPENING_BYTES + 1)),
            ..Default::default()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}

#[test]
fn a_filter_keeps_a_persons_side_its_outcome_and_opponent() {
    let admits = |filter: games::Filter, result, players: Option<&games::Players>| {
        filter.admits(result, players, FILTERED_PGN)
    };
    let won = games::GameResult::WhiteWon;
    let players = human_white();
    let side = |side| games::Filter {
        side: Some(side),
        ..Default::default()
    };
    let outcome = |outcome| games::Filter {
        outcome: Some(outcome),
        ..Default::default()
    };
    assert!(admits(side(games::Side::White), won, Some(&players)));
    assert!(!admits(side(games::Side::Black), won, Some(&players)));
    assert!(admits(outcome(games::Outcome::Win), won, Some(&players)));
    assert!(!admits(outcome(games::Outcome::Loss), won, Some(&players)));
    assert!(admits(
        outcome(games::Outcome::Loss),
        games::GameResult::BlackWon,
        Some(&players)
    ));
    assert!(admits(
        outcome(games::Outcome::Draw),
        games::GameResult::Drawn,
        Some(&players)
    ));
    // A game not over went no way.
    assert!(!admits(
        outcome(games::Outcome::Win),
        games::GameResult::Unfinished,
        Some(&players)
    ));
    // The opponent's rating is the other side's tag: Black's 2700 for the person at White.
    let rated = |least| games::Filter {
        min_opponent_rating: Some(least),
        ..Default::default()
    };
    assert!(admits(rated(2700), won, Some(&players)));
    assert!(!admits(rated(2701), won, Some(&players)));
    // One side passes all three: two people, and the side that won is White.
    let both = games::Players {
        white: games::Player::Human,
        black: games::Player::Human,
    };
    let black_won = games::Filter {
        side: Some(games::Side::Black),
        outcome: Some(games::Outcome::Win),
        ..Default::default()
    };
    assert!(!admits(black_won.clone(), won, Some(&both)));
    assert!(admits(outcome(games::Outcome::Loss), won, Some(&both)));
    // No person's side: a game read from a file, or two engines.
    assert!(!admits(side(games::Side::White), won, None));
    let engines = games::Players {
        white: games::Player::Engine,
        black: games::Player::Engine,
    };
    assert!(!admits(outcome(games::Outcome::Win), won, Some(&engines)));
    // The empty filter, and one only about the tags, keep a game without players.
    assert!(admits(games::Filter::default(), won, None));
}

#[test]
fn a_filter_keeps_a_year_and_an_opening_from_the_tags() {
    let admits = |filter: games::Filter, pgn| filter.admits(games::GameResult::Drawn, None, pgn);
    let years = |from, to| games::Filter {
        from_year: from,
        to_year: to,
        ..Default::default()
    };
    assert!(admits(years(Some(1996), Some(1996)), FILTERED_PGN));
    assert!(admits(years(None, Some(2000)), FILTERED_PGN));
    assert!(!admits(years(Some(1997), None), FILTERED_PGN));
    // A year not known is left out once a year is given.
    assert!(!admits(years(Some(1), None), "[Date \"????.??.??\"]\n\n*"));
    assert!(!admits(years(None, Some(9999)), "1. e4 *"));
    let opening = |text: &str| games::Filter {
        opening: Some(text.into()),
        ..Default::default()
    };
    // An ECO code's start, ignoring case.
    for eco in ["B90", "b9", "B", " B9 "] {
        assert!(admits(opening(eco), FILTERED_PGN), "{eco}");
    }
    assert!(!admits(opening("B91"), FILTERED_PGN));
    assert!(!admits(opening("C"), FILTERED_PGN));
    // Else words of the Opening and the Variation tags.
    assert!(admits(opening("sicilian najdorf"), FILTERED_PGN));
    assert!(admits(opening("NAJD"), FILTERED_PGN));
    assert!(!admits(opening("najdorf dragon"), FILTERED_PGN));
    // A word only in another tag isn't the opening.
    assert!(!admits(opening("linares"), FILTERED_PGN));
    // No ECO tag: no code matches.
    assert!(!admits(opening("B9"), "[Opening \"Sicilian\"]\n\n*"));
}

#[test]
fn the_tags_are_read_with_their_names() {
    assert_eq!(
        games::tags("[Event \"A\"]\n[ECO \"B90\"]\n\n1. e4 *"),
        [
            ("Event".to_string(), "A".to_string()),
            ("ECO".to_string(), "B90".to_string())
        ]
    );
}
