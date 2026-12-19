//! Settings › Audio › Send to a device (ADR-0246): both sends, drawn from the
//! `org.rbs.output.device-send` schema of `device_send.list` with the shared field
//! renderer (the volume apart, as a fader), the sources each can leave out, and the
//! host's [`Update::DeviceSends`]. Edits are `device_send.*` calls; the schema and its
//! option lists are read when the Audio page is shown. Nothing runs while no send is
//! set (P13).

use rbs_api::Command;
use rbs_api::request::{self as req, DeviceSendCommand, DeviceSendStatus, SettingField};
use rbs_app::setting_fields::Lists;
use rbs_app::studio_host::Update;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use rbs_ui::fader;
use serde_json::{Map, Value, json};
use slint::{ModelRc, SharedString, VecModel};

use super::super::StudioUi;
use crate::ui::{DeviceSendData, Globals, SettingFieldData};

const ENABLED: &str = "enabled";
const DEVICE: &str = "device";
const BUS: &str = "bus";
const VOLUME: &str = "volume";
const MONO: &str = "mono";

/// What the card keeps between updates.
#[derive(Debug, Default)]
pub struct DeviceSendUi {
    /// The schema, with the options of its host lists, from `device_send.list`.
    fields: Vec<SettingField>,
    /// How many sends there can be.
    max: u8,
    /// The host's last word on the sends.
    sends: Vec<DeviceSendStatus>,
    /// The `device_send.list` question while it is out.
    listing: Option<u64>,
}

/// The options of the host lists, as the list answer carried them.
struct HostLists<'a>(&'a [SettingField]);

impl Lists for HostLists<'_> {
    fn scenes(&self) -> Vec<(u64, String)> {
        Vec::new()
    }

    fn sources(&self) -> Vec<(u64, String)> {
        Vec::new()
    }

    fn host(&self, list: &str) -> Vec<(String, String)> {
        self.0
            .iter()
            .find(|f| f.list.as_deref() == Some(list))
            .map(|f| {
                f.options
                    .iter()
                    .map(|o| (o.key.clone(), o.label.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// One send as the card shows it (plain values, so it is tested without Slint).
#[derive(Debug, Clone, PartialEq)]
pub struct SendView {
    pub send: u8,
    pub title: String,
    pub set: bool,
    /// The values the schema rows show.
    pub values: Map<String, Value>,
    /// Which schema fields are shown, by key.
    pub shown: Vec<&'static str>,
    pub volume: f32,
    pub volume_text: String,
    /// The sources it can leave out, `(id, name)`, and which are left out.
    pub sources: Vec<(u32, String)>,
    pub left_out: Vec<bool>,
    pub status: String,
    /// 0 neutral, 1 playing, 2 a problem.
    pub tone: i32,
}

fn status_of(s: &DeviceSendStatus, name: &dyn Fn(u32) -> String) -> (String, i32) {
    // Every sentence is one message with its own full stop; they follow each other.
    let extra = s.enabled && (!s.feedback.is_empty() || s.same_as_monitor);
    let (base, tone) = if !s.enabled {
        (Msg::app_ds_off(), 0)
    } else if s.playing {
        let base = match (s.latency_ms, extra) {
            (Some(ms), false) => Msg::app_ds_playing_ms(ms),
            (Some(ms), true) => Msg::app_ds_playing_ms_stop(ms),
            (None, false) => Msg::app_ds_playing(),
            (None, true) => Msg::app_ds_playing_stop(),
        };
        (base, 1)
    } else if let Some(e) = &s.error {
        (Msg::app_ds_not_playing(e.as_str()), 2)
    } else {
        (Msg::app_ds_starting(), 0)
    };
    let mut parts = vec![base];
    if s.enabled && !s.feedback.is_empty() {
        let names: Vec<String> = s.feedback.iter().map(|id| name(*id)).collect();
        parts.push(Msg::app_ds_left_out(names.join(", ")));
    }
    if s.enabled && s.same_as_monitor {
        parts.push(Msg::app_ds_monitor_too());
    }
    (Msg::joined(parts).map(|m| t(&m)).unwrap_or_default(), tone)
}

impl DeviceSendUi {
    /// The sends as the card shows them: every number up to `max`, a send not set
    /// yet with only its switch and device. `heard` names the sources the mix hears,
    /// which it can leave out.
    pub fn view(&self, heard: &[(u32, String)]) -> Vec<SendView> {
        let name = |id: u32| {
            heard
                .iter()
                .find(|(i, _)| *i == id)
                .map_or_else(|| t(&Msg::app_ds_source_n(id)), |(_, n)| n.clone())
        };
        (1..=self.max)
            .map(|n| {
                let title = t(&Msg::app_ds_send_n(n));
                let Some(s) = self.sends.iter().find(|s| s.send == n) else {
                    let mut values = Map::new();
                    values.insert(ENABLED.into(), json!(false));
                    return SendView {
                        send: n,
                        title,
                        set: false,
                        values,
                        shown: vec![ENABLED, DEVICE],
                        volume: 1.0,
                        volume_text: fader::volume_text(1.0),
                        sources: Vec::new(),
                        left_out: Vec::new(),
                        status: String::new(),
                        tone: 0,
                    };
                };
                let mut values = Map::new();
                values.insert(ENABLED.into(), json!(s.enabled));
                values.insert(DEVICE.into(), json!(s.device));
                values.insert(BUS.into(), json!(s.bus));
                values.insert(MONO.into(), json!(s.mono));
                let mut sources = heard.to_vec();
                for id in &s.left_out {
                    if !sources.iter().any(|(i, _)| i == id) {
                        sources.push((*id, name(*id)));
                    }
                }
                let left_out = sources
                    .iter()
                    .map(|(i, _)| s.left_out.contains(i))
                    .collect();
                let (status, tone) = status_of(s, &name);
                SendView {
                    send: n,
                    title,
                    set: true,
                    values,
                    shown: vec![ENABLED, DEVICE, BUS, MONO],
                    volume: fader::position_of(s.volume),
                    volume_text: fader::volume_text(s.volume),
                    sources,
                    left_out,
                    status,
                    tone,
                }
            })
            .collect()
    }

    /// The `device_send.set` for a switch, or `None` when nothing is to be sent.
    fn toggled(&self, send: u8, key: &str, on: bool) -> Option<req::DeviceSendSet> {
        let set = self.sends.iter().any(|s| s.send == send);
        let mut p = req::DeviceSendSet {
            send,
            ..req::DeviceSendSet::default()
        };
        match key {
            ENABLED if set => p.enabled = Some(on),
            // A new send takes the first device until one is chosen.
            ENABLED if on => {
                p.enabled = Some(true);
                p.device = Some(self.option(DEVICE, 0)?);
            }
            MONO if set => p.mono = Some(on),
            _ => return None,
        }
        Some(p)
    }

    /// The `device_send.set` for a choice; a device chosen for a new send makes it,
    /// off until switched on.
    fn chose(&self, send: u8, key: &str, index: i32) -> Option<req::DeviceSendSet> {
        let set = self.sends.iter().any(|s| s.send == send);
        let value = self.option(key, usize::try_from(index).ok()?)?;
        let mut p = req::DeviceSendSet {
            send,
            ..req::DeviceSendSet::default()
        };
        match key {
            DEVICE => {
                p.device = Some(value);
                if !set {
                    p.enabled = Some(false);
                }
            }
            BUS if set => p.bus = Some(value),
            _ => return None,
        }
        Some(p)
    }

    /// The key of option `index` of field `key`.
    fn option(&self, key: &str, index: usize) -> Option<String> {
        self.fields
            .iter()
            .find(|f| f.key == key)?
            .options
            .get(index)
            .map(|o| o.key.clone())
    }

    /// The new left-out list of `send` after source `index` of `heard` (and the
    /// left-out sources the mix does not hear) is picked or not.
    fn left_out(
        &self,
        send: u8,
        index: i32,
        on: bool,
        heard: &[(u32, String)],
    ) -> Option<Vec<u32>> {
        let s = self.sends.iter().find(|s| s.send == send)?;
        let v = self.view(heard).into_iter().find(|v| v.send == send)?;
        let (id, _) = v.sources.get(usize::try_from(index).ok()?)?;
        let mut list: Vec<u32> = s.left_out.iter().copied().filter(|i| i != id).collect();
        if on {
            list.push(*id);
        }
        list.sort_unstable();
        Some(list)
    }
}

fn strings(v: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

impl StudioUi {
    /// Takes the host's device send updates and the list answer. Returns true when it
    /// was one of them.
    pub(in super::super) fn device_send_update(&mut self, u: &Update) -> bool {
        match u {
            Update::DeviceSends(d) => {
                self.monitor.sends.sends.clone_from(&d.sends);
                true
            }
            Update::ApiAnswer { ticket, result } if self.monitor.sends.listing == Some(*ticket) => {
                self.monitor.sends.listing = None;
                if let Ok(rbs_api::Response::DeviceSends(list)) = result {
                    let ui = &mut self.monitor.sends;
                    ui.fields.clone_from(&list.fields);
                    ui.max = list.max;
                    ui.sends.clone_from(&list.sends);
                }
                true
            }
            _ => false,
        }
    }

    /// Reads the schema, its device and bus lists and the sends (the Audio page is
    /// shown).
    pub(in super::super) fn list_device_sends(&mut self) {
        if self.monitor.sends.listing.is_none() {
            let ask = Command::DeviceSend(DeviceSendCommand::List);
            self.monitor.sends.listing = Some(self.ask_quietly(ask));
        }
    }

    /// A switch of a send's row.
    pub fn device_send_toggled(&mut self, send: i32, key: &str, on: bool) {
        let Ok(send) = u8::try_from(send) else {
            return;
        };
        if let Some(p) = self.monitor.sends.toggled(send, key, on) {
            self.call(Command::DeviceSend(DeviceSendCommand::Set(p)));
        }
    }

    /// A choice of a send's row.
    pub fn device_send_chose(&mut self, send: i32, key: &str, index: i32) {
        let Ok(send) = u8::try_from(send) else {
            return;
        };
        if let Some(p) = self.monitor.sends.chose(send, key, index) {
            self.call(Command::DeviceSend(DeviceSendCommand::Set(p)));
        }
    }

    /// A send's volume fader released at `position`.
    pub fn device_send_volume(&mut self, send: i32, position: f32) {
        let Ok(send) = u8::try_from(send) else {
            return;
        };
        let p = req::DeviceSendSet {
            send,
            volume: Some(fader::volume_at(position)),
            ..req::DeviceSendSet::default()
        };
        self.call(Command::DeviceSend(DeviceSendCommand::Set(p)));
    }

    /// A source of a send's Leave out row picked or not.
    pub fn device_send_leave_out(&mut self, send: i32, index: i32, on: bool) {
        let Ok(send) = u8::try_from(send) else {
            return;
        };
        if let Some(sources) = self
            .monitor
            .sends
            .left_out(send, index, on, &self.heard_names)
        {
            self.call(Command::DeviceSend(DeviceSendCommand::SetLeftOut(
                req::DeviceSendLeftOut { send, sources },
            )));
        }
    }

    /// The card's rows, for a window's `Mixer` global.
    pub(in super::super) fn device_send_model(&self) -> ModelRc<DeviceSendData> {
        let ui = &self.monitor.sends;
        let lists = HostLists(&ui.fields);
        let rows: Vec<DeviceSendData> = ui
            .view(&self.heard_names)
            .into_iter()
            .map(|v| {
                let shown: Vec<SettingField> = ui
                    .fields
                    .iter()
                    .filter(|f| v.shown.contains(&f.key.as_str()) && f.key != VOLUME)
                    .map(|f| {
                        let mut f = rbs_app::setting_fields::translated(
                            rbs_sources::device_send::DEVICE_SEND_TYPE,
                            f,
                        );
                        // The switch names its send ("Send 1").
                        if f.key == ENABLED {
                            f.label.clone_from(&v.title);
                        }
                        f
                    })
                    .collect();
                let left_out = SettingFieldData {
                    key: "left_out".into(),
                    label: rbs_ui::text::show(&rbs_ui::text::Message::app_w_leave_out()).into(),
                    help: rbs_ui::text::show(&rbs_ui::text::Message::app_w_left_out_help()).into(),
                    control: 4,
                    options: strings(v.sources.iter().map(|(_, n)| n.clone()).collect()),
                    picked: ModelRc::new(VecModel::from(v.left_out.clone())),
                    ..SettingFieldData::default()
                };
                DeviceSendData {
                    send: i32::from(v.send),
                    title: v.title.into(),
                    set: v.set,
                    fields: crate::automation_rule::field_rows(&shown, &v.values, &lists),
                    volume: v.volume,
                    volume_text: v.volume_text.into(),
                    left_out,
                    status: v.status.into(),
                    tone: v.tone,
                }
            })
            .collect();
        ModelRc::new(VecModel::from(rows))
    }

    /// Pushes the card into a window's `Mixer` global.
    pub(in super::super) fn push_device_sends(&self, g: &Globals<'_>) {
        if let Some(m) = &g.mixer {
            m.set_device_sends(self.device_send_model());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(send: u8) -> DeviceSendStatus {
        DeviceSendStatus {
            send,
            enabled: true,
            device: "play:cable".into(),
            bus: "main".into(),
            volume: 1.0,
            mono: false,
            left_out: Vec::new(),
            playing: true,
            latency_ms: Some(20),
            error: None,
            feedback: Vec::new(),
            same_as_monitor: false,
        }
    }

    fn field(key: &str, options: &[&str]) -> SettingField {
        let mut f: SettingField = serde_json::from_value(json!({
            "key": key, "label": key, "kind": "host_choice", "list": key,
        }))
        .unwrap();
        f.options = options
            .iter()
            .map(|o| req::SettingOption {
                key: (*o).to_owned(),
                label: (*o).to_owned(),
            })
            .collect();
        f
    }

    fn ui(sends: Vec<DeviceSendStatus>) -> DeviceSendUi {
        DeviceSendUi {
            fields: vec![
                field(DEVICE, &["play:a", "play:cable"]),
                field(BUS, &["main", "call"]),
            ],
            max: 2,
            sends,
            listing: None,
        }
    }

    #[test]
    fn both_sends_show_and_a_new_one_has_only_its_switch_and_device() {
        let heard = vec![(3, "Mic".to_owned()), (4, "Discord".to_owned())];
        let mut one = status(1);
        one.left_out = vec![4, 9];
        one.feedback = vec![4];
        let v = ui(vec![one]).view(&heard);
        assert_eq!(v.len(), 2);
        assert!(v[0].set && !v[1].set);
        assert_eq!(v[1].shown, [ENABLED, DEVICE]);
        assert_eq!(
            v[0].left_out,
            [false, true, true],
            "a left-out source not heard stays listed"
        );
        assert_eq!(v[0].sources[2].1, "Source 9");
        assert_eq!(v[0].tone, 1);
        assert!(
            v[0].status
                .starts_with("Playing · 20 ms. Left out on its own"),
            "{}",
            v[0].status
        );
        assert!(v[0].status.contains("records this device: Discord"));
    }

    #[test]
    fn edits_become_the_right_calls() {
        let u = ui(vec![status(1)]);
        // A new send switched on takes the first device.
        let p = u.toggled(2, ENABLED, true).unwrap();
        assert_eq!(
            (p.enabled, p.device.as_deref()),
            (Some(true), Some("play:a"))
        );
        assert!(u.toggled(2, ENABLED, false).is_none());
        // A device chosen for a new send makes it, off.
        let p = u.chose(2, DEVICE, 1).unwrap();
        assert_eq!(
            (p.enabled, p.device.as_deref()),
            (Some(false), Some("play:cable"))
        );
        let p = u.chose(1, BUS, 1).unwrap();
        assert_eq!(p.bus.as_deref(), Some("call"));
        assert_eq!(u.toggled(1, MONO, true).unwrap().mono, Some(true));
        let heard = vec![(3, "Mic".to_owned())];
        assert_eq!(u.left_out(1, 0, true, &heard), Some(vec![3]));
        assert_eq!(
            u.left_out(2, 0, true, &heard),
            None,
            "a send not set leaves nothing out"
        );
    }
}
