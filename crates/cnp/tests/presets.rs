//! Draft presets wire compatibility, typed round trips and bounds.
use std::collections::BTreeMap;

use cnp::preferences::Setting;
use cnp::{Request, Response, lifecycle, presets};
use serde_json::json;

/// The spec's example preset.
fn preset() -> presets::Preset {
    presets::Preset {
        id: "night-match-3f9a".into(),
        version: 4,
        name: "Night match".into(),
        settings: BTreeMap::from([
            ("board.theme".into(), Setting::Text("night".into())),
            ("light.level".into(), Setting::Number(2000.0)),
            ("sound.moves".into(), Setting::Boolean(true)),
        ]),
        picture: Some(presets::Picture {
            media_type: presets::MediaType::Jpeg,
            data: "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBD".into(),
        }),
    }
}

/// Base64 text holding `bytes` bytes.
fn base64_of(bytes: usize) -> String {
    let groups = bytes.div_ceil(3);
    let padding = groups * 3 - bytes;
    let mut text = "A".repeat(groups * 4 - padding);
    text.push_str(&"=".repeat(padding));
    text
}

#[test]
fn the_capability_names_its_contract_and_older_nodes_have_none() {
    let value = json!({"protocol":"1.0","node":{"name":"example-node","version":"0.1","license":"LicenseRef-Proprietary"},"capabilities":{"presets":{"read":true,"write":true,"delete":true,"contract":"draft-1","future":1}},"limits":{"maxMessageBytes":65536}});
    let result: lifecycle::InitializeResult = serde_json::from_value(value).unwrap();
    let presets = result.capabilities.presets.unwrap();
    assert!(presets.read && presets.write && presets.delete);
    assert_eq!(presets.contract.as_deref(), Some(presets::CONTRACT));
    let bare: presets::Capabilities = serde_json::from_value(json!({})).unwrap();
    assert!(!bare.read && !bare.write && !bare.delete && bare.contract.is_none());
    let older: lifecycle::InitializeResult = serde_json::from_value(
        json!({"protocol":"1.0","node":{"name":"example-node","version":"0.1","license":"x"},"capabilities":{"games":{"read":true}}}),
    )
    .unwrap();
    assert!(older.capabilities.presets.is_none());
}

#[test]
fn a_preset_reads_as_the_spec_writes_it() {
    let value = json!({"id":"night-match-3f9a","version":4,"name":"Night match","settings":{"board.theme":{"type":"text","value":"night"},"light.level":{"type":"number","value":2000},"sound.moves":{"type":"boolean","value":true}},"picture":{"mediaType":"image/jpeg","data":"/9j/4AAQSkZJRgABAQAAAQABAAD/2wBD"},"future":true});
    let read: presets::Preset = serde_json::from_value(value).unwrap();
    assert_eq!(read, preset());
    assert_eq!(read.validate(), Ok(()));
    assert_eq!(
        serde_json::to_value(presets::MediaType::Png).unwrap(),
        json!("image/png")
    );
    // The picture may be missing, and is then left out.
    let mut bare = preset();
    bare.picture = None;
    let written = serde_json::to_value(&bare).unwrap();
    assert!(written.get("picture").is_none());
    assert_eq!(bare.validate(), Ok(()));
}

#[test]
fn requests_round_trip_through_their_methods() {
    let save = presets::SaveParams { preset: preset() };
    let request = Request::new::<presets::Save>(1, &save);
    assert_eq!(request.method, "presets/save");
    assert_eq!(request.params::<presets::Save>().unwrap(), save);

    // Without params, the first page.
    let bare: cnp::Message =
        serde_json::from_str(r#"{"jsonrpc":"2.0","id":9,"method":"presets/list"}"#).unwrap();
    let cnp::Message::Request(bare) = bare else {
        panic!("a request");
    };
    assert_eq!(
        bare.params::<presets::List>().unwrap(),
        presets::ListParams::default()
    );
    let page = presets::ListParams {
        limit: Some(50),
        after: Some("cursor".into()),
    };
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        json!({"limit":50,"after":"cursor"})
    );
    let request = Request::new::<presets::List>(2, &page);
    assert_eq!(request.method, "presets/list");
    assert_eq!(request.params::<presets::List>().unwrap(), page);

    let get = presets::GetParams {
        id: "night-match-3f9a".into(),
    };
    assert_eq!(Request::new::<presets::Get>(3, &get).method, "presets/get");
    let delete = presets::DeleteParams {
        id: "night-match-3f9a".into(),
    };
    let request = Request::new::<presets::Delete>(4, &delete);
    assert_eq!(request.method, "presets/delete");
    assert_eq!(request.params::<presets::Delete>().unwrap(), delete);
    let deleted: presets::Deleted =
        serde_json::from_value(json!({"id":"night-match-3f9a"})).unwrap();
    assert_eq!(deleted.id, "night-match-3f9a");

    let summary = json!({"id":"night-match-3f9a","version":4,"name":"Night match","createdAt":"2026-12-02T19:05:12.123Z","updatedAt":"2026-12-02T19:31:40.002Z"});
    let listed: presets::ListResult =
        serde_json::from_value(json!({"presets":[summary.clone()],"next":"more"})).unwrap();
    assert_eq!(listed.next.as_deref(), Some("more"));
    assert_eq!(listed.presets[0].name, "Night match");
    let stored: presets::Stored = serde_json::from_value(json!({"preset":serde_json::to_value(preset()).unwrap(),"createdAt":"2026-12-02T19:05:12.123Z","updatedAt":"2026-12-02T19:31:40.002Z"})).unwrap();
    assert_eq!(stored.preset, preset());
}

#[test]
fn a_preset_out_of_bounds_is_refused() {
    let cases: [fn(&mut presets::Preset); 15] = [
        |p| p.id = String::new(),
        |p| p.id = "Upper".into(),
        |p| p.id = "x".repeat(presets::MAX_ID_BYTES + 1),
        |p| p.version = 0,
        |p| p.version = presets::MAX_VERSION + 1,
        |p| p.name = String::new(),
        |p| p.name = "a\nb".into(),
        |p| p.name = "n".repeat(presets::MAX_NAME_BYTES + 1),
        |p| p.settings.clear(),
        |p| {
            p.settings = (0..=presets::MAX_SETTINGS)
                .map(|n| (format!("k{n}"), Setting::Boolean(true)))
                .collect();
        },
        |p| drop(p.settings.insert(String::new(), Setting::Boolean(true))),
        |p| drop(p.settings.insert("a\tb".into(), Setting::Boolean(true))),
        |p| {
            let text = "t".repeat(presets::MAX_TEXT_BYTES + 1);
            drop(p.settings.insert("long".into(), Setting::Text(text)));
        },
        |p| p.picture.as_mut().unwrap().data = "not base64!".into(),
        |p| p.picture.as_mut().unwrap().data = base64_of(presets::MAX_PICTURE_BYTES + 1),
    ];
    for (n, case) in cases.into_iter().enumerate() {
        let mut bad = preset();
        case(&mut bad);
        assert!(bad.validate().is_err(), "case {n}: {bad:?}");
    }
    // An empty picture is no picture, and is refused rather than kept.
    let mut empty = preset();
    empty.picture.as_mut().unwrap().data = String::new();
    assert!(empty.validate().is_err());
}

#[test]
fn base64_is_read_by_its_shape() {
    assert_eq!(presets::base64_len(""), Some(0));
    assert_eq!(presets::base64_len("TWFu"), Some(3));
    assert_eq!(presets::base64_len("TWE="), Some(2));
    assert_eq!(presets::base64_len("TQ=="), Some(1));
    assert_eq!(presets::base64_len("ab+/"), Some(3));
    for bad in ["TWF", "TQ=", "T===", "TW-_", "TW E", "=TWE"] {
        assert_eq!(presets::base64_len(bad), None, "{bad}");
    }
    for bytes in [1, 2, 3, 40, 41, 42] {
        assert_eq!(presets::base64_len(&base64_of(bytes)), Some(bytes));
    }
}

#[test]
fn the_largest_picture_fits_one_message_with_a_look_s_settings() {
    // A picture as large as the bound, with as many settings as a whole look has (about
    // thirty) and the longest name.
    let mut big = preset();
    big.name = "n".repeat(presets::MAX_NAME_BYTES);
    big.settings = (0..32)
        .map(|n| {
            (
                format!("look.part_{n:02}.setting"),
                Setting::Text("a-value-of-a-usual-length".into()),
            )
        })
        .collect();
    big.picture.as_mut().unwrap().data = base64_of(presets::MAX_PICTURE_BYTES);
    assert_eq!(big.validate(), Ok(()));
    let stored = presets::Stored {
        preset: big,
        created_at: "2026-12-02T19:05:12.123Z".into(),
        updated_at: "2026-12-02T19:31:40.002Z".into(),
    };
    let answer = Response::ok::<presets::Get>(cnp::Id::Number(i64::MAX), &stored);
    let line = serde_json::to_vec(&cnp::Message::from(answer)).unwrap();
    assert!(
        line.len() < presets::MESSAGE_BYTES as usize,
        "{} bytes",
        line.len()
    );

    // With the most settings at their longest beside it, the preset is past its bound:
    // refused, not cut.
    let mut over = stored.preset.clone();
    over.settings = (0..presets::MAX_SETTINGS)
        .map(|n| {
            let key = format!("{n:03}{}", "k".repeat(presets::MAX_KEY_BYTES - 3));
            let text = "t".repeat(presets::MAX_TEXT_BYTES);
            (key, Setting::Text(text))
        })
        .collect();
    assert!(over.validate().is_err());
}
