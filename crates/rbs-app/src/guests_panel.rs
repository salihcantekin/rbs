//! The Guests panel's model (ADR-0208 rules 3a to 3c, 7): which guests are listed, how
//! each row reads, which empty slots a connected guest can take, and the two questions
//! the live flow asks (which scene goes to Preview, and whether to confirm before a
//! guest replaces a slot that is on air). Pure: the window feeds it the answers of
//! `guest.status` and `scene.sources` and draws what comes back.

use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    crate::host_text::text(message)
}

/// At most this many guests (pairings) per host (ADR-0208 rule 7).
pub const MAX_GUESTS: usize = 4;

/// How a guest source is connected, as the panel needs to know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// Showing the guest.
    Live,
    /// A pairing is being made or checked.
    Connecting,
    /// Ended, or closed by either side: it keeps its slot and can pair again.
    Disconnected,
    /// No pairing yet: a placeholder waiting in the scenes.
    Empty,
}

/// One guest source with what the panel reads from the studio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guest {
    /// The guest source's id.
    pub source: u32,
    /// Its name.
    pub name: String,
    /// How it is connected.
    pub link: Link,
    /// The last picture's size while live: what the guest said it sends, else the
    /// decoded size.
    pub size: Option<(u32, u32)>,
    /// The rate the guest said it sends and the received rate (ADR-0244 decision 9).
    pub connection: Connection,
    /// Its sound is muted.
    pub muted: bool,
    /// The scenes that hold an item of this source, in the Scenes panel's order.
    pub scenes: Vec<u32>,
}

/// The rest of a live guest's connection line (ADR-0244 decision 9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Connection {
    /// The frame rate as a fraction, from what the guest said.
    pub fps: Option<(u32, u32)>,
    /// The received or sent rate in kbit/s.
    pub kbps: Option<u32>,
}

/// A frame rate as people read it: `30 fps`, `29.97 fps`.
pub fn fps_text(num: u32, den: u32) -> String {
    let den = den.max(1);
    if num.is_multiple_of(den) {
        format!("{} fps", num / den)
    } else {
        format!(
            "{} fps",
            rbs_ui::text::decimal(f64::from(num) / f64::from(den), 2)
        )
    }
}

/// A bitrate as people read it: `800 kbit/s`, `4.8 Mbit/s`.
pub fn rate_text(kbps: u32) -> String {
    if kbps < 1000 {
        t(&Msg::app_audio_kbps(kbps))
    } else {
        let tenths = (kbps + 50) / 100;
        let rate = rbs_ui::text::decimal(f64::from(tenths) / 10.0, 1);
        t(&Msg::app_mbps(rate))
    }
}

/// The connection line: `1920×1080 · 30 fps · 4.8 Mbit/s`, each part only when known.
pub fn connection_text(size: Option<(u32, u32)>, connection: Connection) -> String {
    let parts: Vec<String> = size
        .map(|(w, h)| format!("{w}×{h}"))
        .into_iter()
        .chain(connection.fps.map(|(n, d)| fps_text(n, d)))
        .chain(connection.kbps.map(rate_text))
        .collect();
    parts.join(" · ")
}

/// The guest's sending line (ADR-0244 decision 9): `Sending 1280×720 · 30 fps ·
/// 2.4 Mbit/s`, and `· host asks at most 1920×1080, 30 fps` when the picture touches
/// the host's limit (the limit made it smaller, or the canvas is that size).
pub fn sending_text(
    size: (u32, u32),
    connection: Connection,
    host_limit: Option<(u32, u32, u32)>,
) -> String {
    let mut line = t(&Msg::app_g_sending(connection_text(Some(size), connection)));
    if let Some((lw, lh, fps)) = host_limit
        && (size.0 + 2 > lw || size.1 + 2 > lh)
    {
        line.push_str(&t(&Msg::app_g_host_asks(lw, lh, fps)));
    }
    line
}

/// The panel row's short connection line: `1080p30 · 4.8 Mbit/s` for a 16:9 picture,
/// else as [`connection_text`]. The row is narrow beside its controls.
pub fn short_connection_text(size: Option<(u32, u32)>, connection: Connection) -> String {
    match (size, connection.fps) {
        (Some((w, h)), Some((n, d))) if u64::from(w) * 9 == u64::from(h) * 16 => {
            let fps = fps_text(n, d);
            let fps = fps.trim_end_matches(" fps");
            let head = format!("{h}p{fps}");
            match connection.kbps {
                Some(k) => format!("{head} · {}", rate_text(k)),
                None => head,
            }
        }
        _ => connection_text(size, connection),
    }
}

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Connected or connecting: a guest of the show.
    Guest,
    /// Disconnected: it keeps its slot and offers Pair again.
    Gone,
    /// A placeholder in the scenes, free to take a guest.
    Slot,
}

/// One row of the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The guest source's id.
    pub source: u32,
    /// Its name.
    pub name: String,
    /// What the row is.
    pub kind: Kind,
    /// The pairing is live.
    pub live: bool,
    /// Its sound is muted.
    pub muted: bool,
    /// The words after the name: the state and the picture size, or the scene count.
    pub detail: String,
    /// Add to Preview applies: connected and in at least one scene.
    pub can_preview: bool,
    /// Assign applies: a free slot exists for this connected guest.
    pub can_assign: bool,
}

/// The whole panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    /// The rows, top first.
    pub rows: Vec<Row>,
    /// Guests counted against the cap of [`MAX_GUESTS`] (every pairing that is not a
    /// free slot).
    pub count: usize,
    /// Whether Studio mode is off, so the panel shows only its notice (rule 3b).
    pub needs_studio_mode: bool,
}

/// The rows: guests first (connected, then disconnected), the free slots last. A
/// slot is a source with no pairing; a guest can only be assigned while one exists.
pub fn build(guests: &[Guest], studio_mode: bool) -> Model {
    let slots = guests.iter().any(|g| g.link == Link::Empty);
    let mut rows: Vec<Row> = Vec::new();
    for g in guests.iter().filter(|g| g.link != Link::Empty) {
        let live = g.link == Link::Live;
        let connected = matches!(g.link, Link::Live | Link::Connecting);
        let detail = match g.link {
            // With a rate known the line is the connection alone (ADR-0244 decision
            // 9); the row's controls already say it is live.
            Link::Live if g.connection != Connection::default() => {
                short_connection_text(g.size, g.connection)
            }
            Link::Live => g.size.map_or_else(
                || t(&Msg::app_g_live()),
                |(w, h)| t(&Msg::app_g_live_size(w, h)),
            ),
            Link::Connecting => {
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_connecting()).to_string()
            }
            _ => rbs_ui::text::show(&rbs_ui::text::Message::app_w_disconnected()).to_string(),
        };
        rows.push(Row {
            source: g.source,
            name: g.name.clone(),
            kind: if connected { Kind::Guest } else { Kind::Gone },
            live,
            muted: g.muted,
            detail,
            can_preview: live && !g.scenes.is_empty(),
            can_assign: live && slots,
        });
    }
    rows.sort_by_key(|r| r.kind == Kind::Gone);
    let count = rows.len();
    for g in guests.iter().filter(|g| g.link == Link::Empty) {
        rows.push(Row {
            source: g.source,
            name: g.name.clone(),
            kind: Kind::Slot,
            live: false,
            muted: g.muted,
            detail: scene_count(g.scenes.len()),
            can_preview: false,
            can_assign: false,
        });
    }
    Model {
        rows,
        count,
        needs_studio_mode: !studio_mode,
    }
}

fn scene_count(n: usize) -> String {
    match n {
        0 => t(&Msg::app_g_in_no_scene()),
        n => t(&Msg::app_g_in_scenes(n)),
    }
}

/// The free slots a connected guest can take, as `(source, name)`.
pub fn slots(guests: &[Guest]) -> Vec<(u32, String)> {
    guests
        .iter()
        .filter(|g| g.link == Link::Empty)
        .map(|g| (g.source, g.name.clone()))
        .collect()
}

/// The slot to preselect: the only one, when there is exactly one.
pub fn only_slot(slots: &[(u32, String)]) -> Option<u32> {
    match slots {
        [(id, _)] => Some(*id),
        _ => None,
    }
}

/// What Add to Preview does for a guest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
    /// The guest is in no scene: nothing to preview.
    Nothing,
    /// One scene: it goes to Preview at once.
    Scene(u32),
    /// Several: the panel asks which.
    Choose(Vec<u32>),
}

/// What Add to Preview does for a guest that stands in `scenes`.
pub fn preview(scenes: &[u32]) -> Preview {
    match scenes {
        [] => Preview::Nothing,
        [one] => Preview::Scene(*one),
        many => Preview::Choose(many.to_vec()),
    }
}

/// Whether assigning a guest to `slot` is confirmed first: the slot is in the scene
/// on air (ADR-0208 rule 3c), so the replacement changes what the audience sees.
pub fn confirm_assign(slot: &Guest, program: u32) -> bool {
    confirm_assign_scenes(&slot.scenes, program)
}

/// [`confirm_assign`] for the scenes a slot stands in.
pub fn confirm_assign_scenes(scenes: &[u32], program: u32) -> bool {
    scenes.contains(&program)
}

/// Whether one more pairing may be made.
pub fn can_add(count: usize) -> bool {
    count < MAX_GUESTS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(source: u32, link: Link, scenes: &[u32]) -> Guest {
        Guest {
            source,
            name: format!("G{source}"),
            link,
            size: (link == Link::Live).then_some((1920, 1080)),
            connection: Connection::default(),
            muted: false,
            scenes: scenes.to_vec(),
        }
    }

    #[test]
    fn a_live_row_shows_the_connection_line() {
        let mut guest = g(1, Link::Live, &[]);
        assert_eq!(
            build(&[guest.clone()], true).rows[0].detail,
            "Live · 1920×1080"
        );
        guest.connection = Connection {
            fps: Some((30_000, 1_001)),
            kbps: Some(4_830),
        };
        assert_eq!(
            build(&[guest], true).rows[0].detail,
            "1080p29.97 · 4.8 Mbit/s"
        );
        assert_eq!(fps_text(30, 1), "30 fps");
        assert_eq!(rate_text(800), "800 kbit/s");
        assert_eq!(connection_text(None, Connection::default()), "");
        let tall = Connection {
            fps: Some((30, 1)),
            kbps: Some(2_400),
        };
        assert_eq!(
            short_connection_text(Some((606, 1080)), tall),
            "606×1080 · 30 fps · 2.4 Mbit/s"
        );
    }

    #[test]
    fn the_sending_line_names_the_hosts_limit_when_the_picture_touches_it() {
        let c = Connection {
            fps: Some((30, 1)),
            kbps: Some(2_400),
        };
        assert_eq!(
            sending_text((1280, 720), c, Some((1280, 720, 30))),
            "Sending 1280×720 · 30 fps · 2.4 Mbit/s · host asks at most 1280×720, 30 fps"
        );
        assert_eq!(
            sending_text((606, 1080), c, Some((1920, 1080, 30))),
            "Sending 606×1080 · 30 fps · 2.4 Mbit/s · host asks at most 1920×1080, 30 fps"
        );
        assert_eq!(
            sending_text((960, 540), c, Some((1920, 1080, 60))),
            "Sending 960×540 · 30 fps · 2.4 Mbit/s",
            "the guest's own Send at most made it smaller"
        );
        assert_eq!(
            sending_text((1280, 720), c, None),
            "Sending 1280×720 · 30 fps · 2.4 Mbit/s"
        );
    }

    #[test]
    fn guests_come_first_then_gone_then_slots() {
        let m = build(
            &[
                g(1, Link::Empty, &[10, 11, 12]),
                g(2, Link::Disconnected, &[10]),
                g(3, Link::Live, &[10]),
            ],
            true,
        );
        let ids: Vec<_> = m.rows.iter().map(|r| (r.source, r.kind)).collect();
        assert_eq!(ids, [(3, Kind::Guest), (2, Kind::Gone), (1, Kind::Slot)]);
        assert_eq!(m.count, 2);
        assert!(!m.needs_studio_mode);
        assert_eq!(m.rows[2].detail, "In 3 scenes");
    }

    #[test]
    fn a_live_guest_can_be_assigned_only_while_a_slot_is_free() {
        let with = build(&[g(1, Link::Live, &[]), g(2, Link::Empty, &[10])], true);
        assert!(with.rows[0].can_assign);
        let without = build(&[g(1, Link::Live, &[])], true);
        assert!(!without.rows[0].can_assign);
    }

    #[test]
    fn add_to_preview_needs_a_live_guest_in_a_scene() {
        let m = build(
            &[
                g(1, Link::Live, &[]),
                g(2, Link::Live, &[5]),
                g(3, Link::Connecting, &[5]),
            ],
            true,
        );
        let p: Vec<_> = m.rows.iter().map(|r| r.can_preview).collect();
        assert_eq!(p, [false, true, false]);
        assert_eq!(m.rows[0].detail, "Live · 1920×1080");
        assert_eq!(m.rows[2].detail, "Connecting…");
    }

    #[test]
    fn studio_mode_off_is_flagged() {
        assert!(build(&[], false).needs_studio_mode);
    }

    #[test]
    fn preview_choice_follows_the_scene_count() {
        assert_eq!(preview(&[]), Preview::Nothing);
        assert_eq!(preview(&[7]), Preview::Scene(7));
        assert_eq!(preview(&[7, 8]), Preview::Choose(vec![7, 8]));
    }

    #[test]
    fn a_slot_on_air_is_confirmed_first() {
        let slot = g(1, Link::Empty, &[10, 11]);
        assert!(confirm_assign(&slot, 11));
        assert!(!confirm_assign(&slot, 12));
    }

    #[test]
    fn one_free_slot_is_preselected() {
        let one = slots(&[g(1, Link::Empty, &[]), g(2, Link::Live, &[])]);
        assert_eq!(only_slot(&one), Some(1));
        let two = slots(&[g(1, Link::Empty, &[]), g(3, Link::Empty, &[])]);
        assert_eq!(only_slot(&two), None);
    }

    #[test]
    fn the_cap_counts_pairings() {
        assert!(can_add(3));
        assert!(!can_add(4));
    }
}
