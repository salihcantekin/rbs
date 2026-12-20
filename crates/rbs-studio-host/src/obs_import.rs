//! The app's side of the OBS import (ADR-0131, spec `docs/specs/obs-import.md`): the
//! build's catalogue, the profile facts mapped onto this app's recording and stream
//! settings, and the write in the order of decision 9 (collection, output profile,
//! stream key, shortcuts).
//!
//! Replay and audio settings are app-wide files, not part of an output profile; the
//! import changes no existing file but `shortcuts.toml` (decision 9), so they are
//! reported with what to set, never written.

use rbs_ui::text::Message;
use std::path::Path;

use rbs_graph::node::NodeTypeId;
use rbs_import_obs::profile::{
    Codec, EncoderFacts, EncoderKind, OutputFacts, RateControl, RecordFormat, SpeedPreset,
};
use rbs_import_obs::{Area, Catalogue, ImportPlan, ObsProfileFacts, Outcome, ReportEntry};
use rbs_params::Field;
use rbs_transport::Secret;
use rbs_ui::shortcut::Platform;
use rbs_user_data::{EntryId, OutputProfile, UserData, WriterLock};

use crate::record_profile::{
    AUDIO_KBPS, Encoding, Format, MAX_B_FRAMES, OutputSize, Preset, RateMode, RecordProfile,
    VideoCodec, output_size_problem,
};
use crate::stream_key;
use crate::stream_profile::{StreamProfile, parse_server};
use crate::user_session::{RECORDING, STREAM};

/// The RBS types of this build: sources from `rbs_sources::types`, filters from the
/// video and audio filter catalogues.
pub struct AppCatalogue;

impl Catalogue for AppCatalogue {
    fn has(&self, type_id: &NodeTypeId) -> bool {
        let t = type_id.as_str();
        rbs_sources::types::ALL.contains(&t)
            || rbs_filters::registry().find(t).is_some()
            || rbs_audio_filters::registry().find(t).is_some()
    }

    fn fields(&self, type_id: &NodeTypeId) -> Option<&'static [Field]> {
        let t = type_id.as_str();
        rbs_filters::registry()
            .find(t)
            .map(|f| f.fields())
            .or_else(|| rbs_audio_filters::registry().find(t).map(|f| f.fields()))
    }
}

/// The names of the import report's own rows (the profile parts), English, and of the
/// importer's profile rows (`rbs_import_obs` profile settings), which the Check page
/// shows in the window's language ([`CheckRow`]).
pub const NOTE_NAMES: [&str; 19] = [
    "Output size",
    "Recording folder",
    "Recording encoder",
    "Recording settings",
    "Stream server",
    "Stream encoder",
    "Stream settings",
    "Replay buffer",
    "Monitoring device",
    "Output profile",
    "Stream key",
    "Hotkeys",
    "Import report",
    "Recording format",
    "Recording quality",
    "Audio channels",
    "Audio settings",
    "Stream sign-in",
    "Stream service",
];

/// The label context of a row name of [`NOTE_NAMES`].
pub fn note_context(english: &str) -> String {
    format!("import-note.{}", english.replace(' ', "-").to_lowercase())
}

/// A row name of [`NOTE_NAMES`] in the language the window shows.
fn note_name(english: &str) -> String {
    rbs_ui::text::label(&note_context(english), english)
}

fn note(outcome: Outcome, name: &str, reason: impl Into<rbs_ui::text::Message>) -> ReportEntry {
    ReportEntry::new(outcome, Area::Profile, name, "", reason)
}

fn nearest(value: u32, choices: &[u32]) -> u32 {
    choices
        .iter()
        .copied()
        .min_by_key(|c| c.abs_diff(value))
        .unwrap_or(value)
}

/// Applies the OBS encoder facts to `e`; `what` names the part ("Recording encoder").
fn apply(e: &mut Encoding, f: &EncoderFacts, what: &str, notes: &mut Vec<ReportEntry>) {
    if let Some((codec, kind)) = f.encoder {
        e.video_codec = match codec {
            Codec::Hevc => VideoCodec::Hevc,
            Codec::Av1 => VideoCodec::Av1,
            _ => VideoCodec::H264,
        };
        if kind == EncoderKind::Software {
            notes.push(
                note(
                    Outcome::Approximated,
                    what,
                    Message::import_obs_encoded_processor_rbs_picks(),
                )
                .with_hint(Message::import_pick_software_encoder_settings_if()),
            );
        }
    }
    if let Some(rc) = f.rate_control {
        e.rate_control = match rc {
            RateControl::Vbr => RateMode::Vbr,
            RateControl::ConstantQuality => RateMode::ConstantQuality,
            _ => RateMode::Cbr,
        };
    }
    if let Some(k) = f.video_kbps {
        let clamped = k.clamp(500, 200_000);
        if clamped != k {
            notes.push(note(
                Outcome::Approximated,
                what,
                Message::import_video_bitrate_kbit_s_became(&k, &clamped),
            ));
        }
        e.video_kbps = clamped;
    }
    e.max_video_kbps = f.max_video_kbps.map(|m| m.max(e.video_kbps).min(200_000));
    if let Some(q) = f.quality {
        e.quality = q.min(51);
    }
    if let Some(s) = f.keyframe_seconds {
        e.keyframe_seconds = s.clamp(1, 60);
    }
    if let Some(p) = f.preset {
        e.preset = match p {
            SpeedPreset::Quality => Preset::Quality,
            SpeedPreset::Speed => Preset::Speed,
            _ => Preset::Balanced,
        };
    }
    if let Some(b) = f.b_frames {
        e.b_frames = b.min(MAX_B_FRAMES);
    }
    if let Some(a) = f.audio_kbps {
        let n = nearest(a, &AUDIO_KBPS);
        if n != a {
            notes.push(note(
                Outcome::Approximated,
                what,
                Message::import_audio_bitrate_kbit_s_became(&a, n),
            ));
        }
        e.audio_kbps = n;
    }
}

fn output_size(facts: &OutputFacts, notes: &mut Vec<ReportEntry>) -> Option<OutputSize> {
    let (width, height) = facts.output_size?;
    let size = Some(OutputSize { width, height });
    if output_size_problem(size).is_some() {
        notes.push(note(
            Outcome::Approximated,
            &note_name("Output size"),
            Message::import_output_size_x_one_rbs(width, height),
        ));
        return None;
    }
    size
}

/// The new output profile from the OBS profile facts, and a report entry for each
/// setting that did not come across exactly. `has_key`: a stream key is imported
/// with it. `folder_exists` asks this computer about the recording folder.
pub fn output_profile(
    facts: &ObsProfileFacts,
    has_key: bool,
    folder_exists: &dyn Fn(&Path) -> bool,
) -> (OutputProfile, Vec<ReportEntry>) {
    let mut notes = Vec::new();
    let out = &facts.output;
    let size = output_size(out, &mut notes);
    let mut profile = OutputProfile::new();

    if let Some(r) = &out.recording {
        let mut rec = RecordProfile::new();
        match &r.folder {
            Some(f) if f.is_absolute() && folder_exists(f) => rec.folder = f.clone(),
            Some(_) => notes.push(
                note(
                    Outcome::Approximated,
                    &note_name("Recording folder"),
                    Message::import_obs_s_recording_folder_computer(),
                )
                .with_hint(Message::import_pick_folder_settings_recording()),
            ),
            None => {}
        }
        if let Some(f) = r.format {
            rec.format = match f {
                RecordFormat::Mp4 => Format::Mp4,
                RecordFormat::Mov => Format::Mov,
                _ => Format::Mkv,
            };
            rec.video_format = rec.format;
        }
        let mut e = rec.encoding();
        apply(
            &mut e,
            &r.encoder,
            &note_name("Recording encoder"),
            &mut notes,
        );
        rec.set_encoding(e);
        rec.output_size = size;
        if let Some(why) = rec.problem() {
            notes.push(note(
                Outcome::Approximated,
                &note_name("Recording settings"),
                Message::import_rbs_defaults_used_encoder(why),
            ));
            let folder = rec.folder.clone();
            let format = rec.format;
            rec = RecordProfile::new();
            rec.folder = folder;
            rec.format = format;
            rec.video_format = format;
        }
        // The tracks are bus names the planner made, so they never cause the problem.
        if !r.audio_tracks.is_empty() {
            rec.audio_tracks.clone_from(&r.audio_tracks);
        }
        if let Err(e) = profile.set(RECORDING, &rec) {
            notes.push(note(
                Outcome::Skipped,
                &note_name("Recording settings"),
                crate::error_text::data_error(&e),
            ));
        }
    }

    if let Some(s) = &out.stream {
        let mut st = StreamProfile::new();
        if let Some(server) = &s.server {
            match parse_server(server) {
                Ok(_) => st.server = server.clone(),
                Err(_) => notes.push(
                    note(
                        Outcome::Skipped,
                        &note_name("Stream server"),
                        Message::import_server_address_one_rbs_use(),
                    )
                    .with_hint(Message::import_enter_server_address_settings_stream()),
                ),
            }
        } else if let Some(service) = &s.service {
            notes.push(
                note(
                    Outcome::Skipped,
                    &note_name("Stream server"),
                    Message::import_obs_used_service_list_rbs(service),
                )
                .with_hint(Message::import_enter_server_address_settings_stream()),
            );
        }
        st.key_saved = has_key;
        apply(
            &mut st.encoding,
            &s.encoder,
            &note_name("Stream encoder"),
            &mut notes,
        );
        st.output_size = size;
        if let Some(why) = st.problem() {
            notes.push(note(
                Outcome::Approximated,
                &note_name("Stream settings"),
                Message::import_rbs_defaults_used_encoder(why),
            ));
            st.encoding = StreamProfile::new().encoding;
        }
        if let Some(bus) = &s.audio_bus {
            st.audio_bus.clone_from(bus);
        }
        if let Err(e) = profile.set(STREAM, &st) {
            notes.push(note(
                Outcome::Skipped,
                &note_name("Stream settings"),
                crate::error_text::data_error(&e),
            ));
        }
    }

    if let Some(r) = &out.replay
        && r.enabled
    {
        notes.push(
            ReportEntry::new(
                Outcome::Skipped,
                Area::Setting,
                note_name("Replay buffer"),
                "",
                Message::import_obs_kept_last_seconds_replay(r.seconds),
            )
            .with_hint(Message::import_turn_replay_buffer_settings_replay()),
        );
    }
    if let Some(device) = out
        .audio
        .as_ref()
        .and_then(|a| a.monitoring_device.as_ref())
    {
        notes.push(
            ReportEntry::new(
                Outcome::Skipped,
                Area::Setting,
                note_name("Monitoring device"),
                "",
                Message::import_obs_monitored_monitoring_device_all(format!("{:?}", device)),
            )
            .with_hint(Message::import_pick_settings_audio()),
        );
    }
    (profile, notes)
}

/// What [`write()`] wrote.
#[derive(Debug)]
pub struct Written {
    /// The new scene collection's id and name.
    pub collection: (EntryId, String),
    /// The new output profile's id and name, when the profile was imported.
    pub profile: Option<(EntryId, String)>,
    /// Shortcuts added.
    pub shortcuts_added: usize,
    /// Entries for what the write left out or could not do, beside the plan's report.
    pub notes: Vec<ReportEntry>,
}

/// Writes a complete plan in the order of ADR-0131 decision 9: the collection, the
/// output profile, the stream key (`stream-key/<profile id>`), the shortcuts. Only the
/// collection is required; a later step that fails is a note, and the earlier ones
/// stay. The profile takes the OBS profile's name, or the collection's.
pub fn write(
    data: &UserData,
    lock: &WriterLock,
    plan: &ImportPlan,
    save_key: &dyn Fn(&str, Secret) -> Result<(), stream_key::KeyStoreError>,
    platform: Platform,
    folder_exists: &dyn Fn(&Path) -> bool,
) -> Result<Written, rbs_user_data::DataError> {
    let collection = data
        .scene_collections()
        .create_free(lock, &plan.name, &plan.collection)?;
    let mut notes = Vec::new();
    let step =
        |what: &str, why: Message| ReportEntry::new(Outcome::Skipped, Area::Profile, what, "", why);

    let mut profile_written = None;
    if let Some(facts) = &plan.profile {
        let key = plan.secrets.stream_key.as_ref();
        let stream_chosen = facts.output.stream.is_some();
        let (profile, mut more) =
            output_profile(facts, key.is_some() && stream_chosen, folder_exists);
        notes.append(&mut more);
        let wanted = facts.name.clone().unwrap_or_else(|| plan.name.clone());
        let has_sections = profile.sections().next().is_some();
        if has_sections {
            match data.profiles().create_free(lock, &wanted, &profile) {
                Ok(p) => profile_written = Some(p),
                Err(e) => notes.push(step(
                    &note_name("Output profile"),
                    Message::import_output_profile_written_scene_collection(
                        crate::error_text::data_error(&e),
                    ),
                )),
            }
        }
        match (&profile_written, key) {
            (Some((id, _)), Some(k)) if stream_chosen => {
                if let Err(e) = save_key(&stream_key::account(id.as_str()), Secret::new(k.expose()))
                {
                    notes.push(
                        step(
                            &note_name("Stream key"),
                            Message::import_stream_key_saved(&e),
                        )
                        .with_hint(Message::import_enter_settings_stream()),
                    );
                }
            }
            (None, Some(_)) => notes.push(
                step(
                    &note_name("Stream key"),
                    Message::import_stream_key_was_saved_because(),
                )
                .with_hint(Message::import_enter_settings_stream()),
            ),
            _ => {}
        }
    }

    let mut shortcuts_added = 0;
    if !plan.shortcuts.is_empty() {
        let (mut doc, err) = data.shortcuts();
        if err.is_some() {
            notes.push(ReportEntry::new(
                Outcome::Skipped,
                Area::Hotkey,
                note_name("Hotkeys"),
                "",
                Message::import_shortcuts_file_read_so_hotkeys(),
            ));
        } else {
            let left = rbs_import_obs::merge_shortcuts(
                &mut doc,
                &plan.shortcuts,
                collection.0.as_str(),
                platform,
            );
            let added = plan.shortcuts.len() - left.len();
            notes.extend(left);
            if added > 0 {
                match data.set_shortcuts(lock, &doc) {
                    Ok(()) => shortcuts_added = added,
                    Err(e) => notes.push(ReportEntry::new(
                        Outcome::Skipped,
                        Area::Hotkey,
                        note_name("Hotkeys"),
                        "",
                        Message::import_hotkeys_added(&e),
                    )),
                }
            }
        }
    }
    // Last: the report beside the collection (decision 11). Losing it loses nothing
    // that was written, so a failure is one more note.
    let mut all = plan.report.clone();
    all.entries.extend(notes.iter().cloned());
    if let Err(e) = rbs_user_data::document::write_atomic(
        &report_path(data.root(), &collection.0),
        report_text(&plan.name, &all).as_bytes(),
    ) {
        notes.push(ReportEntry::new(
            Outcome::Skipped,
            Area::Setting,
            note_name("Import report"),
            "",
            Message::import_import_report_saved_everything_above(&e),
        ));
    }
    Ok(Written {
        collection,
        profile: profile_written,
        shortcuts_added,
        notes,
    })
}

/// The folder of the saved import reports, in the config directory.
pub const IMPORTS_DIR: &str = "imports";

/// Where the report of the collection `id` is kept: `imports/<id>.report.toml`.
pub fn report_path(root: &Path, id: &EntryId) -> std::path::PathBuf {
    root.join(IMPORTS_DIR)
        .join(format!("{}.report.toml", id.as_str()))
}

#[derive(serde::Serialize)]
struct ReportFile<'a> {
    format: u32,
    kind: &'static str,
    /// The OBS collection's name.
    obs_collection: &'a str,
    exact: ExactCounts,
    entries: Vec<ReportLine<'a>>,
    /// The kept data of each skipped object, for a later "add what is supported now".
    /// Only `obs_type` and `obs_name` until a mapper defines the allow-list of its type
    /// (spec `obs-import.md`).
    skipped: Vec<Kept<'a>>,
}

#[derive(serde::Serialize)]
struct ExactCounts {
    scenes: usize,
    sources: usize,
    items: usize,
    filters: usize,
}

#[derive(serde::Serialize)]
struct ReportLine<'a> {
    outcome: &'static str,
    area: &'static str,
    obs_name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    obs_type: &'a str,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    scenes: &'a [String],
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
}

#[derive(serde::Serialize)]
struct Kept<'a> {
    obs_type: &'a str,
    obs_name: &'a str,
}

/// The saved report (`kind = "obs-import-report"`, format 1). Holds no credential and
/// no full path: the report's sentences never name one (`rbs_import_obs::report`) and
/// skipped objects keep only their type and name.
pub fn report_text(obs_collection: &str, report: &rbs_import_obs::ImportReport) -> String {
    let e = &report.exact;
    let file = ReportFile {
        format: 1,
        kind: "obs-import-report",
        obs_collection,
        exact: ExactCounts {
            scenes: e.scenes,
            sources: e.sources,
            items: e.items,
            filters: e.filters,
        },
        entries: report
            .entries
            .iter()
            .map(|r| ReportLine {
                outcome: r.outcome.as_str(),
                area: r.area.as_str(),
                obs_name: &r.obs_name,
                obs_type: &r.obs_type,
                scenes: &r.scenes,
                reason: r.reason.english(),
                hint: r.hint.as_ref().map(rbs_ui::text::Message::english),
            })
            .collect(),
        skipped: report
            .entries
            .iter()
            .filter(|r| r.outcome == Outcome::Skipped && !r.obs_type.is_empty())
            .map(|r| Kept {
                obs_type: &r.obs_type,
                obs_name: &r.obs_name,
            })
            .collect(),
    };
    // Plain strings and numbers only: serialising cannot fail.
    toml::to_string(&file).unwrap_or_default()
}

/// Files on this computer for the import: PNG sizes and file presence. Devices are not
/// enumerated yet, so device targets keep their defaults and the report says so.
pub struct AppLookup;

impl rbs_import_obs::Lookup for AppLookup {
    fn picture_size(&self, path: &Path) -> Option<(u32, u32)> {
        use std::io::Read as _;
        let mut head = [0u8; 24];
        std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
        if head[..3] == [0xFF, 0xD8, 0xFF] {
            return rbs_sources::jpeg::jpeg_size(path);
        }
        if head[..8] != *b"\x89PNG\r\n\x1a\n" || head[12..16] != *b"IHDR" {
            return None;
        }
        let w = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
        let h = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
        (w > 0 && h > 0).then_some((w, h))
    }
    fn file_exists(&self, path: &Path) -> bool {
        path.is_file()
    }
    fn targets(&self, _: &NodeTypeId) -> Vec<rbs_import_obs::LookupTarget> {
        Vec::new()
    }
}

/// The OBS collections and profiles found in OBS's settings folders on this computer.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// Collections: name and file.
    pub collections: Vec<(String, std::path::PathBuf)>,
    /// Profiles: name and folder.
    pub profiles: Vec<(String, std::path::PathBuf)>,
}

/// Scans OBS's settings folders. Reads only the file names and each collection's
/// `name`; an unreadable folder is left out.
pub fn find_obs() -> Found {
    let mut f = Found::default();
    for dir in rbs_import_obs::discover::default_config_dirs() {
        if let Ok(i) = rbs_import_obs::discover::scan(&dir) {
            f.collections
                .extend(i.collections.into_iter().map(|c| (c.name, c.path)));
            f.profiles
                .extend(i.profiles.into_iter().map(|p| (p.name, p.path)));
        }
    }
    f
}

/// The names of a collection's scenes in OBS's order (`scene_order`, else the order of
/// the scene sources). Empty when the file is not a collection.
pub fn scene_names(json: &[u8]) -> Vec<String> {
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let names = |v: Option<&serde_json::Value>, pick: &dyn Fn(&serde_json::Value) -> bool| {
        v.and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|x| pick(x))
                    .filter_map(|x| x.get("name").and_then(serde_json::Value::as_str))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let order = names(root.get("scene_order"), &|_| true);
    if !order.is_empty() {
        return order;
    }
    names(root.get("sources"), &|x| {
        x.get("id").and_then(serde_json::Value::as_str) == Some("scene")
    })
}

/// "1920 x 1080, 60 fps" from a profile's `[Video]`, or empty.
pub fn canvas_summary(files: &rbs_import_obs::ProfileFiles) -> String {
    let ini = rbs_import_obs::ini::Ini::parse(&String::from_utf8_lossy(&files.basic_ini));
    let v = rbs_import_obs::VideoFacts::read(&ini);
    match (v.base, v.fps) {
        (Some((w, h)), Some((n, d))) if d > 0 => {
            let fps = f64::from(n) / f64::from(d);
            let fps = if (fps - fps.round()).abs() < 0.005 {
                format!("{}", fps.round())
            } else {
                format!("{fps:.2}")
            };
            format!("{w} x {h}, {fps} fps")
        }
        (Some((w, h)), _) => format!("{w} x {h}"),
        _ => String::new(),
    }
}

/// What `import.obs.check` and `import.obs.run` read, chosen by name over the control
/// API (ADR-0131 decision 12): never a path from the caller.
#[derive(Debug, Clone)]
pub struct ApiSource {
    /// The collection's bytes.
    pub json: Vec<u8>,
    /// The profile's files, when one was named.
    pub profile: Option<rbs_import_obs::ProfileFiles>,
}

/// Why a named source could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiSourceError {
    /// No OBS collection or profile has that name here.
    NotFound(String),
    /// It could not be read, or it leads out of OBS's settings folder.
    Unreadable(String),
}

/// `path` resolved (links followed) when it stays inside `root`, also resolved.
fn inside(root: &Path, path: &Path) -> Option<std::path::PathBuf> {
    let root = root.canonicalize().ok()?;
    let p = path.canonicalize().ok()?;
    p.starts_with(&root).then_some(p)
}

/// The names `import.obs.scan` answers: every collection and profile found in OBS's
/// settings folders, deduplicated, in name order.
pub fn api_scan() -> (Vec<String>, Vec<String>) {
    let f = find_obs();
    let names = |v: Vec<(String, std::path::PathBuf)>| {
        let mut n: Vec<String> = v.into_iter().map(|(n, _)| n).collect();
        n.sort();
        n.dedup();
        n
    };
    (names(f.collections), names(f.profiles))
}

/// Reads the collection and profile named as `import.obs.scan` found them. The first
/// OBS settings folder that has the name wins. Every file read is resolved and must
/// stay inside that folder, so a link leading out of it is refused.
pub fn api_source(collection: &str, profile: Option<&str>) -> Result<ApiSource, ApiSourceError> {
    api_source_in(
        &rbs_import_obs::discover::default_config_dirs(),
        collection,
        profile,
    )
}

/// [`api_source`] over the given OBS settings folders.
pub fn api_source_in(
    dirs: &[std::path::PathBuf],
    collection: &str,
    profile: Option<&str>,
) -> Result<ApiSource, ApiSourceError> {
    use rbs_import_obs::discover::{read_limited, read_profile, scan};
    let unreadable = |what: &str| {
        ApiSourceError::Unreadable(format!(
            "the OBS {what} could not be read inside OBS's settings folder"
        ))
    };
    let installs: Vec<_> = dirs
        .iter()
        .filter_map(|d| scan(d).ok().map(|i| (d, i)))
        .collect();
    let (root, file) = installs
        .iter()
        .find_map(|(d, i)| {
            i.collections
                .iter()
                .find(|c| c.name == collection)
                .map(|c| (*d, c.path.clone()))
        })
        .ok_or_else(|| {
            ApiSourceError::NotFound(format!("no OBS scene collection is named {collection:?}"))
        })?;
    let file = inside(root, &file).ok_or_else(|| unreadable("scene collection"))?;
    let json = read_limited(&file).map_err(|e| ApiSourceError::Unreadable(e.to_string()))?;
    let profile = match profile {
        None => None,
        Some(name) => {
            let (root, dir) = installs
                .iter()
                .find_map(|(d, i)| {
                    i.profiles
                        .iter()
                        .find(|p| p.name == name)
                        .map(|p| (*d, p.path.clone()))
                })
                .ok_or_else(|| {
                    ApiSourceError::NotFound(format!("no OBS profile is named {name:?}"))
                })?;
            let dir = inside(root, &dir).ok_or_else(|| unreadable("profile"))?;
            for f in [
                "basic.ini",
                "service.json",
                "streamEncoder.json",
                "recordEncoder.json",
            ] {
                let p = dir.join(f);
                if p.exists() && inside(root, &p).is_none() {
                    return Err(unreadable("profile"));
                }
            }
            Some(read_profile(&dir).map_err(|e| ApiSourceError::Unreadable(e.to_string()))?)
        }
    };
    Ok(ApiSource { json, profile })
}

/// The wizard's choices as `Options`: an absent part is on; parts that need a profile
/// are off without one.
pub fn api_options(
    choose: Option<&rbs_api::request::ObsImportChoice>,
    has_profile: bool,
) -> rbs_import_obs::Options {
    let c = choose.cloned().unwrap_or_default();
    let on = |v: Option<bool>| v.unwrap_or(true);
    rbs_import_obs::Options {
        scenes: match c.scenes {
            None => rbs_import_obs::SceneChoice::All,
            Some(v) => rbs_import_obs::SceneChoice::Only(v.into_iter().collect()),
        },
        global_audio: on(c.global_audio),
        audio_filters: on(c.audio_filters),
        video_filters: on(c.video_filters),
        hotkeys: on(c.hotkeys),
        canvas: has_profile && on(c.canvas),
        recording: has_profile && on(c.recording),
        stream_server: has_profile && on(c.stream_server),
        stream_key: has_profile && on(c.stream_server) && on(c.stream_key),
        ..rbs_import_obs::Options::default()
    }
}

/// A report entry as the control API answers it.
pub fn api_entry(e: &ReportEntry) -> rbs_api::types::ObsReportEntry {
    rbs_api::types::ObsReportEntry {
        outcome: e.outcome.as_str().to_owned(),
        area: e.area.as_str().to_owned(),
        obs_name: e.obs_name.clone(),
        obs_type: e.obs_type.clone(),
        scenes: e.scenes.clone(),
        reason: e.reason.english(),
        hint: e.hint.as_ref().map(rbs_ui::text::Message::english),
        reason_text: serde_json::to_value(&e.reason).ok(),
        hint_text: e.hint.as_ref().and_then(|h| serde_json::to_value(h).ok()),
    }
}

/// `import.obs.check`'s answer for a plan.
pub fn api_check(plan: &ImportPlan) -> rbs_api::types::ObsCheck {
    let n = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    let e = &plan.report.exact;
    rbs_api::types::ObsCheck {
        name: plan.name.clone(),
        exact: rbs_api::types::ObsCounts {
            scenes: n(e.scenes),
            sources: n(e.sources),
            items: n(e.items),
            filters: n(e.filters),
        },
        entries: plan.report.entries.iter().map(api_entry).collect(),
    }
}

/// Plans an import of `source` with this build's catalogue and this computer's files.
pub fn plan_api(
    source: &ApiSource,
    choose: Option<&rbs_api::request::ObsImportChoice>,
) -> Result<ImportPlan, rbs_import_obs::ImportError> {
    rbs_import_obs::plan(
        &source.json,
        source.profile.as_ref(),
        &rbs_import_obs::Mappers::builtin(),
        &AppCatalogue,
        &AppLookup,
        &api_options(choose, source.profile.is_some()),
    )
}

/// One line of the Check page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRow {
    /// The OBS object.
    pub name: String,
    /// The scenes it is in, or empty.
    pub place: String,
    /// Why (a message the window renders, ADR-0215).
    pub reason: rbs_ui::text::Message,
    /// What to do, shown after the reason.
    pub hint: Option<rbs_ui::text::Message>,
}

impl From<&ReportEntry> for CheckRow {
    fn from(e: &ReportEntry) -> Self {
        // A profile row's name is one of ours; an object's name is the user's own.
        let ours = e.area == Area::Profile && NOTE_NAMES.contains(&e.obs_name.as_str());
        Self {
            name: if ours {
                note_name(&e.obs_name)
            } else {
                e.obs_name.clone()
            },
            place: e.scenes.join(", "),
            reason: e.reason.clone(),
            hint: e.hint.clone(),
        }
    }
}

/// The Check page: "4 · 8 · 7" (scenes, sources, items as in OBS), what came across
/// approximately and what did not. Parts the user left out are not listed.
pub fn check_view(report: &rbs_import_obs::ImportReport) -> (String, Vec<CheckRow>, Vec<CheckRow>) {
    let e = &report.exact;
    let exact = format!("{} · {} · {}", e.scenes, e.sources, e.items);
    let rows = |o: Outcome| report.with_outcome(o).map(CheckRow::from).collect();
    (exact, rows(Outcome::Approximated), rows(Outcome::Skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_import_obs::discover::read_profile;
    use rbs_import_obs::mappers::filters::rbs as filter_types;
    use rbs_import_obs::{Lookup, LookupTarget, Mappers, Options, plan};
    use std::path::PathBuf;

    use crate::stream_key::{KeyStore, MemoryKeyStore};

    /// ADR-0131 decision 1: every mapper's RBS type and field key exists in this build.
    #[test]
    fn every_mapper_type_and_key_exists_in_this_build() {
        let mappers = Mappers::builtin();
        for m in mappers.sources() {
            for t in m.rbs_types() {
                assert!(rbs_sources::types::ALL.contains(t), "{}: {t}", m.obs_id());
            }
        }
        for m in mappers.filters() {
            for t in m.rbs_types() {
                assert!(
                    AppCatalogue.has(&NodeTypeId::new(*t)),
                    "{}: {t}",
                    m.obs_id()
                );
            }
        }
        for (t, used) in filter_types::ALL {
            let fields = AppCatalogue
                .fields(&NodeTypeId::new(t))
                .unwrap_or_else(|| panic!("{t} has no schema"));
            for k in used {
                assert!(fields.iter().any(|f| f.key == *k), "{t}: {k}");
            }
        }
    }

    struct Nothing;
    impl Lookup for Nothing {
        fn picture_size(&self, _: &Path) -> Option<(u32, u32)> {
            None
        }
        fn file_exists(&self, _: &Path) -> bool {
            false
        }
        fn targets(&self, _: &NodeTypeId) -> Vec<LookupTarget> {
            Vec::new()
        }
        fn platform(&self) -> Platform {
            Platform::Windows
        }
    }

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../rbs-import-obs/tests/fixtures")
    }

    fn the_plan(profile: &str, options: &Options) -> ImportPlan {
        let json = std::fs::read(fixtures().join("show.json")).unwrap();
        let files = read_profile(&fixtures().join(profile)).unwrap();
        plan(
            &json,
            Some(&files),
            &Mappers::builtin(),
            &AppCatalogue,
            &Nothing,
            options,
        )
        .unwrap()
    }

    #[test]
    fn an_advanced_profile_becomes_recording_and_stream_settings() {
        let p = the_plan("advanced", &Options::default());
        let facts = p.profile.as_ref().unwrap();
        let (profile, notes) = output_profile(facts, true, &|_| true);
        let rec: RecordProfile = profile.get(RECORDING).unwrap().unwrap();
        assert_eq!(rec.format, Format::Mp4);
        assert_eq!(rec.rate_control, RateMode::ConstantQuality);
        assert_eq!(rec.quality, 18);
        assert_eq!(rec.preset, Preset::Speed);
        assert_eq!(rec.audio_kbps, 160);
        // A Windows folder is kept on Windows; elsewhere it is not a full path here.
        let obs_folder = PathBuf::from("C:/Users/someone/Videos");
        let expected = if obs_folder.is_absolute() {
            obs_folder
        } else {
            crate::record_profile::default_folder()
        };
        assert_eq!(rec.folder, expected);
        assert_eq!(
            rec.output_size,
            Some(OutputSize {
                width: 1920,
                height: 1080
            })
        );
        let st: StreamProfile = profile.get(STREAM).unwrap().unwrap();
        assert_eq!(st.server, "rtmp://live.example.com/app");
        assert!(st.key_saved);
        assert_eq!(st.encoding.video_codec, VideoCodec::Hevc);
        assert_eq!(st.encoding.rate_control, RateMode::Vbr);
        assert_eq!(st.encoding.video_kbps, 8000);
        assert_eq!(st.encoding.max_video_kbps, Some(12_000));
        assert_eq!(st.encoding.b_frames, 2);
        assert!(rec.problem().is_none() && st.problem().is_none());
        let text: Vec<String> = notes.iter().map(ToString::to_string).collect();
        assert!(text.iter().any(|t| t.contains("Replay buffer")), "{text:?}");
        assert!(
            text.iter().any(|t| t.contains("Recording encoder")),
            "{text:?}"
        );
    }

    #[test]
    fn a_missing_folder_and_an_odd_audio_rate_are_reported() {
        let p = the_plan("simple", &Options::default());
        let (profile, notes) = output_profile(p.profile.as_ref().unwrap(), false, &|_| false);
        let rec: RecordProfile = profile.get(RECORDING).unwrap().unwrap();
        assert_eq!(rec.folder, crate::record_profile::default_folder());
        assert_eq!(rec.format, Format::Mkv);
        assert_eq!(rec.quality, 23);
        let st: StreamProfile = profile.get(STREAM).unwrap().unwrap();
        assert!(st.server.is_empty() && !st.key_saved);
        assert_eq!(st.encoding.video_kbps, 4500);
        let text: Vec<String> = notes.iter().map(ToString::to_string).collect();
        assert!(
            text.iter().any(|t| t.contains("Recording folder")),
            "{text:?}"
        );
        assert!(text.iter().any(|t| t.contains("Twitch")), "{text:?}");
        assert!(!text.iter().any(|t| t.contains("/Users/")), "{text:?}");
    }

    #[test]
    fn write_puts_collection_profile_key_and_shortcuts_in_order() {
        let dir = std::env::temp_dir().join(format!("rbs-app-obs-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = UserData::new(&dir);
        let lock = data.try_lock().unwrap().unwrap();
        let keys = MemoryKeyStore::new();
        let p = the_plan("advanced", &Options::default());
        let w = write(
            &data,
            &lock,
            &p,
            &|a, k| keys.write(a, &k),
            Platform::Windows,
            &|_| true,
        )
        .unwrap();
        assert_eq!(w.collection.1, "Evening show");
        let (pid, pname) = w.profile.clone().unwrap();
        assert_eq!(pname, "Advanced");
        let saved = keys
            .read(&stream_key::account(pid.as_str()))
            .unwrap()
            .unwrap();
        assert_eq!(saved.expose(), "live_SECRET-KEY-42");
        assert_eq!(w.shortcuts_added, 4);
        let (doc, _) = data.shortcuts();
        assert!(doc.bindings.iter().any(|b| b.command == "stream.toggle"));
        assert!(!format!("{w:?}").contains("SECRET"));

        // The report is beside the collection, typed, and holds no key or full path.
        let text = std::fs::read_to_string(report_path(data.root(), &w.collection.0)).unwrap();
        let table: toml::Table = text.parse().unwrap();
        assert_eq!(table["kind"].as_str(), Some("obs-import-report"));
        assert_eq!(table["format"].as_integer(), Some(1));
        assert_eq!(table["obs_collection"].as_str(), Some("Evening show"));
        let entries = table["entries"].as_array().unwrap();
        assert_eq!(entries.len(), p.report.entries.len() + w.notes.len());
        for skipped in table["skipped"].as_array().unwrap() {
            let keys: Vec<&String> = skipped.as_table().unwrap().keys().collect();
            assert_eq!(keys, ["obs_name", "obs_type"]);
        }
        assert!(!text.contains("SECRET"));
        assert!(!text.contains("live_"));
        assert!(!text.contains(dir.to_string_lossy().as_ref()));

        // A second import gets free names and adds no duplicate shortcut.
        let w2 = write(
            &data,
            &lock,
            &p,
            &|a, k| keys.write(a, &k),
            Platform::Windows,
            &|_| true,
        )
        .unwrap();
        assert_eq!(w2.collection.1, "Evening show 2");
        assert_eq!(w2.profile.unwrap().1, "Advanced 2");
        let (doc2, _) = data.shortcuts();
        assert_eq!(doc2.bindings.len(), doc.bindings.len());
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_the_stream_settings_no_key_is_saved() {
        let dir = std::env::temp_dir().join(format!("rbs-app-obs-nokey-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = UserData::new(&dir);
        let lock = data.try_lock().unwrap().unwrap();
        let keys = MemoryKeyStore::new();
        let options = Options {
            stream_server: false,
            ..Options::default()
        };
        let p = the_plan("advanced", &options);
        let w = write(
            &data,
            &lock,
            &p,
            &|a, k| keys.write(a, &k),
            Platform::Windows,
            &|_| true,
        )
        .unwrap();
        let (pid, _) = w.profile.unwrap();
        assert!(
            keys.read(&stream_key::account(pid.as_str()))
                .unwrap()
                .is_none()
        );
        let profile: OutputProfile = data.profiles().load(&pid).unwrap().document;
        assert!(profile.get::<StreamProfile>(STREAM).unwrap().is_none());
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_wizard_helpers_read_the_fixtures() {
        let json = std::fs::read(fixtures().join("show.json")).unwrap();
        let names = scene_names(&json);
        assert!(names.contains(&"Main".to_owned()), "{names:?}");
        assert!(scene_names(b"not json").is_empty());
        let files = read_profile(&fixtures().join("advanced")).unwrap();
        assert_eq!(canvas_summary(&files), "2560 x 1440, 59.94 fps");
        let p = the_plan("advanced", &Options::default());
        let (exact, approx, skipped) = check_view(&p.report);
        assert_eq!(exact.matches('·').count(), 2);
        assert!(!approx.is_empty() && !skipped.is_empty());
        assert!(
            skipped
                .iter()
                .all(|r| !r.reason.english().contains("SECRET"))
        );
    }

    /// An OBS settings folder with the fixture collection and the advanced profile.
    fn obs_folder(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("rbs-app-obs-api-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let scenes = root.join("basic/scenes");
        let profile = root.join("basic/profiles/Advanced");
        std::fs::create_dir_all(&scenes).unwrap();
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::copy(
            fixtures().join("show.json"),
            scenes.join("Evening_show.json"),
        )
        .unwrap();
        for f in std::fs::read_dir(fixtures().join("advanced")).unwrap() {
            let f = f.unwrap().path();
            std::fs::copy(&f, profile.join(f.file_name().unwrap())).unwrap();
        }
        root
    }

    #[test]
    fn the_api_reads_only_what_scan_found_by_name() {
        let root = obs_folder("names");
        let dirs = [root.clone()];
        let s = api_source_in(&dirs, "Evening show", Some("Advanced")).unwrap();
        assert!(!s.json.is_empty());
        assert!(s.profile.is_some());
        let plan = plan_api(&s, None).unwrap();
        let check = api_check(&plan);
        assert_eq!(check.name, "Evening show");
        assert!(!format!("{check:?}").contains("SECRET"));
        assert!(matches!(
            api_source_in(&dirs, "Nope", None),
            Err(ApiSourceError::NotFound(_))
        ));
        assert!(matches!(
            api_source_in(&dirs, "Evening show", Some("Nope")),
            Err(ApiSourceError::NotFound(_))
        ));
        // A path is a name like any other: it names nothing.
        let path = root.join("basic/scenes/Evening_show.json");
        assert!(matches!(
            api_source_in(&dirs, &path.to_string_lossy(), None),
            Err(ApiSourceError::NotFound(_))
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_obs_folder_is_refused() {
        let root = obs_folder("link");
        let outside = root.with_extension("outside.json");
        std::fs::copy(fixtures().join("show.json"), &outside).unwrap();
        // The file names itself "Evening show"; the link's file stem is used only
        // when the file has no name, so give the link its own collection name.
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&outside).unwrap()).unwrap();
        json["name"] = "Elsewhere".into();
        std::fs::write(&outside, serde_json::to_vec(&json).unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("basic/scenes/Elsewhere.json")).unwrap();
        let ini = root.join("basic/profiles/Advanced/basic.ini");
        let ini_outside = root.with_extension("outside.ini");
        std::fs::rename(&ini, &ini_outside).unwrap();
        std::os::unix::fs::symlink(&ini_outside, &ini).unwrap();
        let dirs = [root.clone()];
        assert!(matches!(
            api_source_in(&dirs, "Elsewhere", None),
            Err(ApiSourceError::Unreadable(_))
        ));
        assert!(matches!(
            api_source_in(&dirs, "Evening show", Some("Advanced")),
            Err(ApiSourceError::Unreadable(_))
        ));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(outside);
        let _ = std::fs::remove_file(ini_outside);
    }

    #[test]
    fn api_choices_map_to_options_and_need_a_profile() {
        let none = api_options(None, false);
        assert!(none.global_audio && none.hotkeys);
        assert!(!none.canvas && !none.recording && !none.stream_server && !none.stream_key);
        let c = rbs_api::request::ObsImportChoice {
            scenes: Some(vec!["Main".into()]),
            stream_server: Some(false),
            ..Default::default()
        };
        let o = api_options(Some(&c), true);
        assert!(o.canvas && o.recording);
        assert!(!o.stream_server && !o.stream_key);
        assert_eq!(
            o.scenes,
            rbs_import_obs::SceneChoice::Only(["Main".to_owned()].into())
        );
    }
}
