//! Proposed draft-1 presets extension: named sets of settings a node keeps, each with an
//! optional picture (`spec/presets.md`). It doesn't change the CNP 1.0 transport.
//!
//! A preset is a player's saved look, say: the settings that make it, under a name, with a
//! picture of how it looks. A client saves each preset under an identity of its own choosing,
//! with a version that grows with every save ([`Save`]), lists them in the order they were
//! made ([`List`]), reads one back whole ([`Get`]) and deletes one it no longer wants
//! ([`Delete`], on a node that offers it).
//!
//! **Applying a preset is the client's.** It reads the preset and writes its settings with
//! [`preferences::Set`](crate::preferences::Set), so the node's preferences stay the one record
//! of what is in use. The node keeps presets without interpreting them: it checks their shapes
//! and sizes ([`Preset::validate`]), not whether their keys are ones its preferences accept
//! today, since a preset may outlive a setting or carry one a newer client added. The client
//! that applies it decides what to do with a setting it doesn't know.
//!
//! **Versions make saves safe to repeat**, as for games: a save with a version above the
//! stored one replaces it whole; the same version and the same preset changes nothing (a
//! retry after a lost answer); a lower version changes nothing either, and the answer's
//! higher version tells the client that what is stored is newer. The same version with a
//! different preset is refused ([`VERSION_REUSED`]). A rename is a save of the whole preset,
//! its picture included, with a higher version.
//!
//! **The list keeps its order.** [`List`] answers in the order presets were first stored, not
//! the order they last changed, so a strip of presets a player sees doesn't reorder when one
//! is saved again or renamed.
//!
//! **Pitfall: one message holds a whole preset, picture and all.** A node serving presets
//! reads messages of at least [`MESSAGE_BYTES`] (64 KiB, as for games), so a preset is
//! bounded ([`MAX_PRESET_BYTES`]) with room for the envelope of a [`Get`] answer, and its
//! picture to [`MAX_PICTURE_BYTES`] before base64. A client makes its picture fit (a lower
//! JPEG quality) and checks its preset before sending it, as the node does on receiving it.
use std::collections::BTreeMap;

use crate::RequestMethod;
use crate::preferences::Setting;
use serde::{Deserialize, Serialize};

/// Review identifier, in [`Capabilities::contract`]. Clients must check it before sending
/// presets requests.
pub const CONTRACT: &str = "draft-1";
/// The message size the bounds are made for: a node serving presets reads messages of at
/// least this many bytes (`limits.maxMessageBytes`).
pub const MESSAGE_BYTES: u64 = 64 * 1024;
/// The longest preset identity, in bytes.
pub const MAX_ID_BYTES: usize = 64;
/// The longest name, in bytes.
pub const MAX_NAME_BYTES: usize = 128;
/// The most settings one preset holds.
pub const MAX_SETTINGS: usize = 128;
/// The longest setting key, in bytes: as long as a preference's.
pub const MAX_KEY_BYTES: usize = 128;
/// The longest text value, in bytes: as long as a preference's.
pub const MAX_TEXT_BYTES: usize = 128;
/// The largest picture, in bytes before base64: 40 KiB, a 480 × 300 JPEG at a usual quality.
pub const MAX_PICTURE_BYTES: usize = 40 * 1024;
/// The highest version: the largest whole number JSON keeps exactly everywhere (2^53 − 1).
pub const MAX_VERSION: u64 = (1 << 53) - 1;
/// The longest preset as JSON, in bytes: under [`MESSAGE_BYTES`], with room for the envelope
/// and timestamps of a [`Get`] answer.
pub const MAX_PRESET_BYTES: usize = 60 * 1024;
/// How many presets [`List`] returns when the request doesn't say: all of them, for most
/// players.
pub const DEFAULT_LIST_LIMIT: u32 = 100;
/// The most presets one [`List`] returns.
pub const MAX_LIST_LIMIT: u32 = 100;
/// No change: the version was already saved with a different preset.
pub const VERSION_REUSED: i64 = -32021;
/// Storage failed; the outcome can be uncertain, so retry the exact save.
pub const STORAGE_FAILURE: i64 = -32022;
/// No preset has the identity asked for.
pub const NOT_FOUND: i64 = -32025;

/// The optional presets domain. Missing switches mean false.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// `presets/list` and `presets/get` are available.
    #[serde(default)]
    pub read: bool,
    /// `presets/save` is available.
    #[serde(default)]
    pub write: bool,
    /// `presets/delete` is available ([`Delete`]).
    #[serde(default)]
    pub delete: bool,
    /// The contract the node implements, [`CONTRACT`]; absent means don't send presets
    /// requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
}

/// What kind of image a [`Picture`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaType {
    /// A JPEG.
    #[serde(rename = "image/jpeg")]
    Jpeg,
    /// A PNG.
    #[serde(rename = "image/png")]
    Png,
}

/// A picture of what a preset's settings look like.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
    /// What kind of image it is.
    pub media_type: MediaType,
    /// The image, base64 ([RFC 4648], with padding): at most [`MAX_PICTURE_BYTES`] before
    /// base64.
    ///
    /// [RFC 4648]: https://www.rfc-editor.org/rfc/rfc4648
    pub data: String,
}

/// A preset as a client saves it, and as [`Get`] gives it back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    /// The preset's identity, chosen by the client: 1 to [`MAX_ID_BYTES`] lowercase letters,
    /// digits and hyphens.
    pub id: String,
    /// The client's count of this preset's saves: 1 to [`MAX_VERSION`], higher with every
    /// save.
    pub version: u64,
    /// What the player calls it: 1 to [`MAX_NAME_BYTES`] bytes, without control characters.
    pub name: String,
    /// The settings it puts back, each a key and a typed value as
    /// [`preferences::Set`](crate::preferences::Set) writes them: 1 to [`MAX_SETTINGS`].
    pub settings: BTreeMap<String, Setting>,
    /// What the settings look like, if the client made a picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
}

impl Preset {
    /// Whether the preset keeps within the contract's shapes and sizes, and why not. It
    /// doesn't check its keys against any preferences, nor that its picture is an image.
    pub fn validate(&self) -> Result<(), String> {
        if !valid_id(&self.id) {
            return Err(format!(
                "a preset's id is 1 to {MAX_ID_BYTES} lowercase letters, digits and hyphens"
            ));
        }
        if !(1..=MAX_VERSION).contains(&self.version) {
            return Err(format!("a version is 1 to {MAX_VERSION}"));
        }
        if !valid_text(&self.name, MAX_NAME_BYTES) {
            return Err(format!(
                "a preset's name is 1 to {MAX_NAME_BYTES} bytes, without control characters"
            ));
        }
        if !(1..=MAX_SETTINGS).contains(&self.settings.len()) {
            return Err(format!("a preset has 1 to {MAX_SETTINGS} settings"));
        }
        for (key, setting) in &self.settings {
            if !valid_text(key, MAX_KEY_BYTES) {
                return Err(format!(
                    "a setting's key is 1 to {MAX_KEY_BYTES} bytes, without control characters"
                ));
            }
            match setting {
                Setting::Text(text) if text.len() > MAX_TEXT_BYTES => {
                    return Err(format!(
                        "the setting {key}'s text is at most {MAX_TEXT_BYTES} bytes"
                    ));
                }
                Setting::Number(number) if !number.is_finite() => {
                    return Err(format!("the setting {key}'s number is finite"));
                }
                _ => {}
            }
        }
        if let Some(picture) = &self.picture {
            match base64_len(&picture.data) {
                Some(bytes) if (1..=MAX_PICTURE_BYTES).contains(&bytes) => {}
                Some(_) => {
                    return Err(format!(
                        "a picture is 1 to {MAX_PICTURE_BYTES} bytes before base64"
                    ));
                }
                None => return Err("a picture's data is base64, with padding".into()),
            }
        }
        let bytes = json_bytes(self);
        if bytes > MAX_PRESET_BYTES {
            return Err(format!(
                "a preset is at most {MAX_PRESET_BYTES} bytes as JSON, and this one is {bytes}"
            ));
        }
        Ok(())
    }
}

/// Whether `id` is a valid preset identity.
pub fn valid_id(id: &str) -> bool {
    (1..=MAX_ID_BYTES).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// How many bytes `data` holds before base64 ([RFC 4648]'s standard alphabet, with padding),
/// or `None` if it isn't base64. It reads the text's shape (its alphabet, its length a
/// multiple of four, at most two `=` at the end) without decoding it, since the node only
/// keeps the picture.
///
/// [RFC 4648]: https://www.rfc-editor.org/rfc/rfc4648
pub fn base64_len(data: &str) -> Option<usize> {
    /// Characters in a base64 group, and the bytes they hold.
    const GROUP_CHARS: usize = 4;
    const GROUP_BYTES: usize = 3;
    let bytes = data.as_bytes();
    if !bytes.len().is_multiple_of(GROUP_CHARS) {
        return None;
    }
    let padding = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if padding > 2 {
        return None;
    }
    let body = &bytes[..bytes.len() - padding];
    if !body
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'+' || *b == b'/')
    {
        return None;
    }
    Some(bytes.len() / GROUP_CHARS * GROUP_BYTES - padding)
}

fn valid_text(text: &str, max: usize) -> bool {
    (1..=max).contains(&text.len()) && !text.chars().any(char::is_control)
}

/// How many bytes `preset` takes as JSON.
fn json_bytes(preset: &Preset) -> usize {
    // A preset is plain data, which JSON always writes (a non-finite number is refused
    // before this is asked).
    serde_json::to_vec(preset).map_or(usize::MAX, |json| json.len())
}

/// A stored preset, as a list shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Its identity.
    pub id: String,
    /// The version stored.
    pub version: u64,
    /// Its name.
    pub name: String,
    /// When the node first stored it: UTC, RFC 3339 with milliseconds, like
    /// `2026-12-02T19:05:12.123Z`.
    pub created_at: String,
    /// When the node last changed it, the same way.
    pub updated_at: String,
}

/// `presets/save`'s params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaveParams {
    /// The preset.
    pub preset: Preset,
}

/// Saves a preset: stores it, replaces an older version of it whole, or, for a version
/// already stored or older, changes nothing. Answers with what is stored, after its commit.
pub enum Save {}

impl RequestMethod for Save {
    const NAME: &'static str = "presets/save";
    type Params = SaveParams;
    type Result = Summary;
}

/// `presets/list`'s params. Each is optional, and so are the params themselves: a request
/// without them asks for the first page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Option<ListFields>")]
pub struct ListParams {
    /// How many presets, 1 to [`MAX_LIST_LIMIT`]; [`DEFAULT_LIST_LIMIT`] if missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Where the last page ended: its [`ListResult::next`], passed back unchanged. Missing
    /// for the first page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// [`ListParams`] as they are read, from an object or from nothing.
#[derive(Default, Deserialize)]
struct ListFields {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    after: Option<String>,
}

impl From<Option<ListFields>> for ListParams {
    fn from(fields: Option<ListFields>) -> ListParams {
        let fields = fields.unwrap_or_default();
        ListParams {
            limit: fields.limit,
            after: fields.after,
        }
    }
}

/// `presets/list`'s result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListResult {
    /// The presets, in the order they were first stored.
    pub presets: Vec<Summary>,
    /// Where to carry on, if there are more: an opaque cursor for [`ListParams::after`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// Lists the stored presets in the order they were first stored (by `createdAt`, then `id`),
/// a page at a time.
pub enum List {}

impl RequestMethod for List {
    const NAME: &'static str = "presets/list";
    type Params = ListParams;
    type Result = ListResult;
}

/// `presets/get`'s params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetParams {
    /// The preset's identity.
    pub id: String,
}

/// A stored preset, whole: `presets/get`'s result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stored {
    /// The preset, as it was last saved.
    pub preset: Preset,
    /// When the node first stored it.
    pub created_at: String,
    /// When the node last changed it.
    pub updated_at: String,
}

/// Reads one stored preset whole, or answers [`NOT_FOUND`].
pub enum Get {}

impl RequestMethod for Get {
    const NAME: &'static str = "presets/get";
    type Params = GetParams;
    type Result = Stored;
}

/// `presets/delete`'s params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteParams {
    /// The preset's identity.
    pub id: String,
}

/// `presets/delete`'s result: the preset that is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deleted {
    /// The deleted preset's identity.
    pub id: String,
}

/// Deletes one stored preset and answers after the commit; a preset the node doesn't keep is
/// [`NOT_FOUND`], which a client retrying after a lost answer can take as done. Offered by a
/// node whose capabilities say [`Capabilities::delete`].
pub enum Delete {}

impl RequestMethod for Delete {
    const NAME: &'static str = "presets/delete";
    type Params = DeleteParams;
    type Result = Deleted;
}
