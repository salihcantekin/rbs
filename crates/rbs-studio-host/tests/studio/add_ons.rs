//! Add-ons through the control API (ADR-0145, add-ons spec "Control API"): list,
//! install with progress on `addon.changed`, a failed install, remove, and the
//! refusals. A fake download and unpack into a temporary folder, no network; waits end
//! when the answer or event arrives, with a bound only as a hang guard (ADR-0032).
//! Needs a GPU adapter (software is fine); skipped without one unless
//! `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::io::{Cursor, Read};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use rbs_add_ons::{
    ArchiveEntry, EntryKind, Fetch, FetchError, Format, Response, Unpack, UnpackError,
};
use rbs_api::request::ClientInfo;
use rbs_api::session::ServerConfig;
use rbs_api::thread::ApiOptions;
use rbs_api::transport::{CloseReason, ConnectionHandle, ConnectionSender, PeerInfo, SendError};
use rbs_api::{ApiServer, TokenStore};
use rbs_core::time::TestClock;
use rbs_engine::{Engine, EngineConfig};
use rbs_gpu::GpuContext;
use rbs_record::RecordAdapters;
use rbs_sources::{
    BROWSER_RUNTIME_MISSING, BrowserFrameSink, BrowserSession, BrowserSound, BrowserTree,
};
use rbs_studio_host::add_ons::AddOnsSetup;
use rbs_studio_host::studio_host::{
    BrowserTrees, EngineSlot, HostBrowserTree, HostConfig, StudioHost, Update,
};
use serde_json::{Value, json};

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(20);
const TARGET: &str = "x86_64-test-none";
/// The fake archive; its SHA-256 is in [`entry`].
const BODY: &[u8] = b"rbs add-on test archive";
const BODY_SHA256: &str = "e10f3014583d3a9068cb636bb6b530996d3f4ad80ef7fc8ad1a708f8177d1977";

fn gpu() -> Option<Arc<GpuContext>> {
    crate::gpu()
}

fn entry(id: &str, file: &str, platform: bool) -> rbs_add_ons::Entry {
    let mut text = format!(
        r#"
id = "{id}"
kind = "runtime"
name = "Test add-on"
summary = "Used by tests."
version = "1.2.3"
hosts = ["dl.example"]
notices = "https://dl.example/notices"
"#
    );
    if platform {
        text.push_str(&format!(
            r#"
[platform.{TARGET}]
url = "https://dl.example/{file}"
size = {size}
sha256 = "{BODY_SHA256}"
unpacked_size = 1000
format = "tar.gz"
strip = 0
library_dir = "lib"
resources_dir = "lib"
required = ["a.bin"]
"#,
            size = BODY.len()
        ));
    }
    rbs_add_ons::parse_entry(&text, TARGET).unwrap().unwrap()
}

/// Serves [`BODY`] for `ok.tar.gz` and fails everything else.
struct FakeFetch;

impl Fetch for FakeFetch {
    fn get(&self, url: &str) -> Result<Response, FetchError> {
        if url.ends_with("/ok.tar.gz") {
            Ok(Response::Body(Box::new(Cursor::new(BODY))))
        } else {
            Err(FetchError::Network("connection refused".into()))
        }
    }
}

/// Reads the archive and hands over `lib/` and `lib/a.bin`.
struct FakeUnpack;

impl Unpack for FakeUnpack {
    fn unpack(
        &self,
        _format: Format,
        input: &mut dyn Read,
        visit: &mut dyn FnMut(ArchiveEntry<'_>) -> ControlFlow<()>,
    ) -> Result<(), UnpackError> {
        let mut all = Vec::new();
        input
            .read_to_end(&mut all)
            .map_err(|e| UnpackError(e.to_string()))?;
        let _ = visit(ArchiveEntry {
            name: b"lib/".to_vec(),
            kind: EntryKind::Dir,
            mode: 0o755,
            link: None,
            data: &mut std::io::empty(),
        });
        let _ = visit(ArchiveEntry {
            name: b"lib/a.bin".to_vec(),
            kind: EntryKind::File,
            mode: 0o644,
            link: None,
            data: &mut Cursor::new(b"content".to_vec()),
        });
        Ok(())
    }
}

struct ChannelSender(Sender<Value>);

impl ConnectionSender for ChannelSender {
    fn try_send(&mut self, text: &Arc<str>) -> Result<(), SendError> {
        self.0
            .send(serde_json::from_str(text).unwrap())
            .map_err(|_| SendError::Closed)
    }

    fn close(&mut self, _reason: CloseReason) {}
}

struct Client {
    handle: ConnectionHandle,
    rx: Receiver<Value>,
    next: i64,
    events: Vec<Value>,
}

impl Client {
    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let text = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.handle.push_message(text.to_string());
        loop {
            let v = self.rx.recv_timeout(LIMIT).expect("an answer");
            if v["id"] == id {
                return v;
            }
            self.events.push(v);
        }
    }

    fn event(&mut self, topic: &str, ok: impl Fn(&Value) -> bool) -> Value {
        if let Some(i) = self
            .events
            .iter()
            .position(|e| e["params"]["topic"] == topic && ok(&e["params"]["data"]))
        {
            return self.events.remove(i);
        }
        loop {
            let v = self.rx.recv_timeout(LIMIT).expect("an event");
            if v["params"]["topic"] == topic && ok(&v["params"]["data"]) {
                return v;
            }
        }
    }
}

fn next<T>(rx: &Receiver<Update>, mut pick: impl FnMut(Update) -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + LIMIT;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if let Some(t) = pick(rx.recv_timeout(left).expect("the host answered")) {
            return t;
        }
    }
}

fn temp_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rbs-add-ons-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn a_control_api_client_installs_and_removes_an_add_on() {
    let Some(gpu) = gpu() else { return };
    let root = temp_root("api");
    let (tx, updates) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.add_ons = Some(AddOnsSetup {
        catalog: vec![
            entry("org.example.good", "ok.tar.gz", true),
            entry("org.example.broken", "missing.tar.gz", true),
            entry("org.example.elsewhere", "", false),
        ],
        root: root.clone(),
        fs: Arc::new(rbs_add_ons_sys::SysFs),
        fetch: Arc::new(FakeFetch),
        unpack: Arc::new(FakeUnpack),
        clock: Arc::new(TestClock::new()),
        shipped_languages: None,
    });
    let host = StudioHost::spawn(
        config,
        || (RecordAdapters::new(), Vec::new()),
        move || Ok(gpu),
        || {
            Engine::with_clock(
                Arc::new(TestClock::new()),
                EngineConfig::default().swap_timeout(LIMIT),
            )
        },
        crate::watch::forward(tx),
    )
    .unwrap();
    next(&updates, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let server = ServerConfig::new(ClientInfo::new("rbs", "test")).unwrap();
    let (api, endpoint) =
        ApiServer::start(server, TokenStore::new(), ApiOptions::new(host.api_waker())).unwrap();
    host.attach_api(endpoint, None);
    let (out_tx, out_rx) = mpsc::channel();
    let handle = api
        .inbox()
        .connect(
            PeerInfo::same_user_ipc(),
            Box::new(ChannelSender(out_tx)),
            Box::new(|| {}),
        )
        .unwrap();
    let mut c = Client {
        handle,
        rx: out_rx,
        next: 1,
        events: Vec::new(),
    };
    c.call(
        "session.hello",
        json!({"protocols": ["1.0"], "client": {"name": "test", "version": "1"}}),
    );

    // The catalog in order, nothing installed, no path in the answer.
    let list = c.call("addon.list", json!({}));
    let rows = list["result"]["add_ons"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{list}");
    assert_eq!(rows[0]["id"], "org.example.good");
    assert_eq!(rows[0]["status"], json!({"state": "not_installed"}));
    assert_eq!(rows[0]["size"], BODY.len());
    assert_eq!(rows[2]["available"], false);
    assert!(!list.to_string().contains(root.to_str().unwrap()));

    let sub = c.call("events.subscribe", json!({"topics": ["addon.changed"]}));
    assert!(sub["result"].is_object(), "{sub}");

    // Install answers at once; the end arrives as an event, and the UI hears it too.
    let r = c.call("addon.install", json!({"id": "org.example.good"}));
    assert!(r["result"].is_object(), "{r}");
    let done = c.event("addon.changed", |d| d["status"]["state"] == "installed");
    assert_eq!(done["params"]["data"]["id"], "org.example.good");
    assert_eq!(done["params"]["object"], 0);
    assert_eq!(done["params"]["data"]["status"]["version"], "1.2.3");
    next(&updates, |u| match u {
        Update::AddOnChanged(c) if c.id == "org.example.good" => {
            matches!(c.status, rbs_api::types::AddOnStatus::Installed { .. }).then_some(())
        }
        _ => None,
    });
    assert!(root.join("org.example.good/1.2.3/lib/a.bin").is_file());
    let list = c.call("addon.list", json!({}));
    assert_eq!(list["result"]["add_ons"][0]["status"]["state"], "installed");
    // Settings › Add-ons asks the same method by ticket (ADR-0168 step 2).
    host.send(rbs_studio_host::studio_host::Command::Api {
        call: Box::new(rbs_api::Command::AddonList),
        reply: rbs_studio_host::studio_host::ApiReply::Ticket(9),
    });
    let window = next(&updates, |u| match u {
        Update::ApiAnswer {
            ticket: 9,
            result: Ok(rbs_api::Response::AddOnList(list)),
        } => Some(list),
        _ => None,
    });
    assert!(matches!(
        window.add_ons[0].status,
        rbs_api::types::AddOnStatus::Installed { .. }
    ));

    // A failed download shows its reason on the row until the next try.
    c.call("addon.install", json!({"id": "org.example.broken"}));
    let failed = c.event("addon.changed", |d| d["status"]["state"] == "failed");
    assert_eq!(failed["params"]["data"]["status"]["reason"], "network");
    let list = c.call("addon.list", json!({}));
    assert_eq!(
        list["result"]["add_ons"][1]["status"],
        json!({"state": "failed", "reason": "network"})
    );

    // An update that fails keeps what was there and leaves no clean for the next
    // start (ADR-0164 decision 6).
    c.call("addon.update", json!({"id": "org.example.broken"}));
    c.event("addon.changed", |d| {
        d["id"] == "org.example.broken" && d["status"]["state"] == "failed"
    });
    assert!(!root.join("org.example.broken/.clean-pending").exists());

    // Refusals: no download for this computer, an unknown id.
    let r = c.call("addon.install", json!({"id": "org.example.elsewhere"}));
    assert_eq!(r["error"]["data"]["kind"], "invalid_params", "{r}");
    assert_eq!(r["error"]["data"]["reason"], "not_available", "{r}");
    let r = c.call("addon.remove", json!({"id": "org.example.nothing"}));
    assert_eq!(r["error"]["data"]["kind"], "not_found", "{r}");
    // Cancel with nothing running changes nothing.
    let r = c.call("addon.cancel", json!({"id": "org.example.good"}));
    assert!(r["result"].is_object(), "{r}");

    // Remove takes every version away.
    let r = c.call("addon.remove", json!({"id": "org.example.good"}));
    assert!(r["result"].is_object(), "{r}");
    c.event("addon.changed", |d| {
        d["id"] == "org.example.good" && d["status"]["state"] == "not_installed"
    });
    assert!(!root.join("org.example.good/1.2.3").exists());
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

/// A collection whose program scene shows one browser source.
fn browser_collection() -> rbs_scene::SceneCollection {
    use rbs_core::media::Size;
    use rbs_core::timing::FrameRate;
    use rbs_graph::node::NodeTypeId;
    use rbs_scene::model::{ItemContent, Layout, SceneScope, SettingValue, Settings};
    use rbs_sources::types::{self, keys};
    let mut col = rbs_scene::SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1280, 720), FrameRate::FPS_30)
        .unwrap();
    let (scene, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
    let mut settings = Settings::new();
    settings.insert(
        keys::URL.into(),
        SettingValue::Text("https://example.com/".into()),
    );
    settings.insert(keys::WIDTH.into(), SettingValue::Int(64));
    settings.insert(keys::HEIGHT.into(), SettingValue::Int(64));
    let (page, _) = col
        .add_source(
            "Page",
            NodeTypeId::new_static(types::BROWSER_SOURCE),
            settings,
        )
        .unwrap();
    col.add_item(
        scene,
        ItemContent::Source(page),
        Layout::new([0.0, 0.0], [64.0, 64.0]),
        None,
    )
    .unwrap();
    col.set_program(canvas, Some(scene)).unwrap();
    col
}

/// The browser engine (add-ons spec "Browser engine consumer", conformance tests for
/// `rbs-app`): without it Add Source › Browser leads to Settings › Add-ons and adds
/// nothing; once it is installed Browser adds a page. The studio's side (the source's
/// reason, no slot, the start after an install) is `rbs-record`'s
/// `a_browser_source_waits_for_its_engine_and_starts_after_the_install`.
#[test]
fn add_source_browser_leads_to_the_engine_until_it_is_installed() {
    use rbs_studio_host::studio_host::Command;
    let Some(gpu) = gpu() else { return };
    let root = temp_root("engine");
    let engine = rbs_studio_host::add_ons::BROWSER_ENGINE;
    let (tx, updates) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.collection = Some(browser_collection());
    config.add_ons = Some(AddOnsSetup {
        catalog: vec![entry(engine, "ok.tar.gz", true)],
        root: root.clone(),
        fs: Arc::new(rbs_add_ons_sys::SysFs),
        fetch: Arc::new(FakeFetch),
        unpack: Arc::new(FakeUnpack),
        clock: Arc::new(TestClock::new()),
        shipped_languages: None,
    });
    // A runner that needs the engine; never started: nothing in this test draws the
    // program.
    config.browser = Some(Arc::new(EngineTrees::default()));
    let host = StudioHost::spawn(
        config,
        || (RecordAdapters::new(), Vec::new()),
        move || Ok(gpu),
        || {
            Engine::with_clock(
                Arc::new(TestClock::new()),
                EngineConfig::default().swap_timeout(LIMIT),
            )
        },
        crate::watch::forward(tx),
    )
    .unwrap();
    next(&updates, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });

    // No engine: Browser leads to the add-on and adds no source.
    let quiet = rbs_studio_host::studio_host::ApiReply::QuietTicket(4);
    host.send(crate::add_browser("https://example.com/", quiet));
    let refused = next(&updates, |u| match u {
        Update::ApiAnswer {
            ticket: 4,
            result: Err(e),
        } => Some(e),
        Update::Sources(rows) => {
            assert_eq!(rows.len(), 1, "no source was added");
            None
        }
        _ => None,
    });
    let data = refused.data.expect("a reason");
    assert_eq!(data["reason"], "needs_addon");
    assert_eq!(data["addon"], engine);

    // Installed: Browser adds a page.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::AddonInstall(rbs_api::request::AddOnRef {
            id: engine.into(),
        })),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    next(&updates, |u| match u {
        Update::AddOnChanged(c) if c.id == engine => {
            matches!(c.status, rbs_api::types::AddOnStatus::Installed { .. }).then_some(())
        }
        _ => None,
    });
    let shown = rbs_studio_host::studio_host::ApiReply::Shown;
    host.send(crate::add_browser("https://example.com/two", shown));
    next(&updates, |u| match u {
        Update::OpenAddOn(_) => panic!("the engine is installed"),
        Update::Sources(rows) => (rows.len() == 2).then_some(()),
        _ => None,
    });
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

/// Browser trees whose runner needs the engine add-on, as the shipped runner does
/// (ADR-0159 decision 4). A start is refused: no test here draws a page.
#[derive(Debug, Default)]
struct EngineTrees {
    /// The slot the host made, for a test to read.
    slot: Arc<std::sync::Mutex<Option<Arc<EngineSlot>>>>,
}

impl BrowserTrees for EngineTrees {
    fn create(
        &self,
        engine: Arc<EngineSlot>,
        _profiles: Option<PathBuf>,
        _gpu: &Arc<GpuContext>,
    ) -> Arc<dyn HostBrowserTree> {
        *self.slot.lock().unwrap() = Some(Arc::clone(&engine));
        Arc::new(EngineTree { engine })
    }
}

#[derive(Debug)]
struct EngineTree {
    engine: Arc<EngineSlot>,
}

impl BrowserTree for EngineTree {
    fn start(
        &self,
        _config: &rbs_browser_ipc::Configure,
        _sink: Arc<BrowserFrameSink>,
        _sound: Option<Arc<BrowserSound>>,
    ) -> Result<Box<dyn BrowserSession>, String> {
        Err("helper_exit".to_owned())
    }

    fn unavailable(&self) -> Option<&'static str> {
        self.needs_engine().then_some(BROWSER_RUNTIME_MISSING)
    }

    fn profile_dir(&self, _profile_id: &str) -> Option<String> {
        None
    }
}

impl HostBrowserTree for EngineTree {
    fn in_use(&self) -> bool {
        false
    }

    fn needs_engine(&self) -> bool {
        self.engine.get().is_none()
    }
}

/// A collection with a browser source that is switched in after a start whose first
/// collection had none finds the installed engine, with no restart of RBS: the slot
/// was resolved only at start, so the pages failed for good on a first run.
#[test]
fn a_collection_switched_in_with_a_browser_source_finds_the_installed_engine() {
    use rbs_studio_host::studio_host::Command;
    let Some(gpu) = gpu() else { return };
    let root = temp_root("engine-switch");
    let engine = rbs_studio_host::add_ons::BROWSER_ENGINE;
    let setup = || AddOnsSetup {
        catalog: vec![entry(engine, "ok.tar.gz", true)],
        root: root.clone(),
        fs: Arc::new(rbs_add_ons_sys::SysFs),
        fetch: Arc::new(FakeFetch),
        unpack: Arc::new(FakeUnpack),
        clock: Arc::new(TestClock::new()),
        shipped_languages: None,
    };
    let spawn = |trees: Arc<EngineTrees>, collection, gpu| {
        let (tx, updates) = mpsc::channel();
        let mut config = HostConfig::desktop();
        config.preview = None;
        config.collection = collection;
        config.add_ons = Some(setup());
        config.browser = Some(trees);
        let host = StudioHost::spawn(
            config,
            || (RecordAdapters::new(), Vec::new()),
            move || Ok(gpu),
            || {
                Engine::with_clock(
                    Arc::new(TestClock::new()),
                    EngineConfig::default().swap_timeout(LIMIT),
                )
            },
            crate::watch::forward(tx),
        )
        .unwrap();
        next(&updates, |u| match u {
            Update::Started { .. } => Some(()),
            Update::Failed(e) => panic!("{e}"),
            _ => None,
        });
        (host, updates)
    };
    // One run installs the engine on disk.
    let (host, updates) = spawn(
        Arc::new(EngineTrees::default()),
        Some(browser_collection()),
        gpu.clone(),
    );
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::AddonInstall(rbs_api::request::AddOnRef {
            id: engine.into(),
        })),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    next(&updates, |u| match u {
        Update::AddOnChanged(c) if c.id == engine => {
            matches!(c.status, rbs_api::types::AddOnStatus::Installed { .. }).then_some(())
        }
        _ => None,
    });
    drop(host);

    // The next run starts with no browser source: the slot stays empty.
    let trees = Arc::new(EngineTrees::default());
    let (host, updates) = spawn(Arc::clone(&trees), None, gpu);
    let slot = trees
        .slot
        .lock()
        .unwrap()
        .clone()
        .expect("the tree is made");
    assert!(slot.get().is_none(), "no browser source, nothing resolved");
    host.send(Command::SwitchCollection {
        seq: 1,
        collection: Box::new(browser_collection()),
        autosave: None,
    });
    // The switch's own answer: it comes after the new collection's apply.
    let switched = next(&updates, |u| match u {
        Update::CollectionSwitched { seq: 1, result } => Some(result),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    assert_eq!(switched, Ok(()));
    assert!(
        slot.get().is_some(),
        "the switch found the installed engine"
    );
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

/// A browser panel finds the installed engine with no browser source in the collection
/// (ADR-0278 decision 6): the engine slot was filled only for a collection with a
/// browser source, so the panel said the engine was missing (SC-PC, 2026-12-21).
#[test]
fn a_browser_panel_finds_the_installed_engine_without_a_browser_source() {
    use rbs_api::request::{BrowserPanelAdd, BrowserPanelCommand as B, BrowserPanelView};
    use rbs_studio_host::studio_host::{ApiReply, Command};
    let Some(gpu) = gpu() else { return };
    let root = temp_root("engine-panel");
    let engine = rbs_studio_host::add_ons::BROWSER_ENGINE;
    let spawn = |trees: Arc<EngineTrees>, gpu| {
        let (tx, updates) = mpsc::channel();
        let mut config = HostConfig::desktop();
        config.preview = None;
        config.add_ons = Some(AddOnsSetup {
            catalog: vec![entry(engine, "ok.tar.gz", true)],
            root: root.clone(),
            fs: Arc::new(rbs_add_ons_sys::SysFs),
            fetch: Arc::new(FakeFetch),
            unpack: Arc::new(FakeUnpack),
            clock: Arc::new(TestClock::new()),
            shipped_languages: None,
        });
        config.browser = Some(trees);
        let host = StudioHost::spawn(
            config,
            || (RecordAdapters::new(), Vec::new()),
            move || Ok(gpu),
            || {
                Engine::with_clock(
                    Arc::new(TestClock::new()),
                    EngineConfig::default().swap_timeout(LIMIT),
                )
            },
            crate::watch::forward(tx),
        )
        .unwrap();
        next(&updates, |u| match u {
            Update::Started { .. } => Some(()),
            Update::Failed(e) => panic!("{e}"),
            _ => None,
        });
        (host, updates)
    };
    // One run installs the engine on disk.
    let (host, updates) = spawn(Arc::new(EngineTrees::default()), gpu.clone());
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::AddonInstall(rbs_api::request::AddOnRef {
            id: engine.into(),
        })),
        reply: ApiReply::Shown,
    });
    next(&updates, |u| match u {
        Update::AddOnChanged(c) if c.id == engine => {
            matches!(c.status, rbs_api::types::AddOnStatus::Installed { .. }).then_some(())
        }
        _ => None,
    });
    drop(host);

    // The next run has no browser source: only the panel needs the engine.
    let trees = Arc::new(EngineTrees::default());
    let (host, updates) = spawn(Arc::clone(&trees), gpu);
    let slot = trees
        .slot
        .lock()
        .unwrap()
        .clone()
        .expect("the tree is made");
    assert!(slot.get().is_none(), "no browser source, nothing resolved");
    let api = |call: B, ticket: u64| {
        host.send(Command::Api {
            call: Box::new(rbs_api::Command::BrowserPanel(call)),
            reply: ApiReply::Ticket(ticket),
        });
        next(&updates, |u| match u {
            Update::ApiAnswer { ticket: t, result } if t == ticket => Some(result),
            _ => None,
        })
    };
    let added = api(
        B::Add(BrowserPanelAdd {
            name: "Chat".into(),
            url: "https://example.com/chat".into(),
            keep_signed_in: Some(false),
        }),
        1,
    );
    let Ok(rbs_api::Response::BrowserPanelAdded(added)) = added else {
        panic!("{added:?}")
    };
    let view = api(
        B::View(BrowserPanelView {
            id: added.id.clone(),
            open: true,
            shown: true,
            width: 400,
            height: 600,
            scale: 1.0,
        }),
        2,
    );
    assert!(view.is_ok(), "{view:?}");
    assert!(
        slot.get().is_some(),
        "the panel's start found the installed engine"
    );
    let list = api(B::List, 3);
    let Ok(rbs_api::Response::BrowserPanels(list)) = list else {
        panic!("{list:?}")
    };
    assert_ne!(
        list.panels[0].state,
        rbs_api::request::BrowserPanelState::EngineMissing
    );
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

/// Turkish, version 2, as the language list serves it (its size and SHA-256 are in
/// [`LANGUAGE_LIST`]).
const TR_PO: &str = "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n\nmsgid \"Open\"\nmsgstr \"Aç\"\n";
/// The repository's language list: Turkish 2 (shipped) and German 1.
const LANGUAGE_LIST: &str = r#"format = 1

[[language]]
tag = "tr"
name = "Türkçe"
version = 2
shipped = true
path = "translations/tr/2.po"
size = 137
sha256 = "d028b642d2d86b41c241f20bc273e737e320347322c6e2ff5216169af4a940fb"

[[language]]
tag = "de"
name = "Deutsch"
version = 1
path = "translations/de/1.po"
size = 141
sha256 = "1ae6a6b08217fd59b93a696ea7076cb3f68edda7256177c2451c7f7779a51e8b"
"#;

/// Serves the language list and Turkish 2 from the repository's raw `main`.
struct LanguageFetch;

impl Fetch for LanguageFetch {
    fn get(&self, url: &str) -> Result<Response, FetchError> {
        let base = rbs_studio_host::add_ons::LANGUAGE_BASE;
        let body: &'static [u8] = if url == format!("{base}/translations/index.toml") {
            LANGUAGE_LIST.as_bytes()
        } else if url == format!("{base}/translations/tr/2.po") {
            TR_PO.as_bytes()
        } else {
            return Err(FetchError::Network(format!("404 {url}")));
        };
        Ok(Response::Body(Box::new(Cursor::new(body))))
    }
}

/// ADR-0273 decision 10: a shipped language is listed at its packaged version with no
/// fetch; install needs the list; `addon.check` fetches it once and reports on
/// `addon.checked`; Update installs the listed version as a pack that then wins; remove
/// goes back to the shipped file and never removes it.
#[test]
fn languages_are_checked_installed_and_removed_through_the_api() {
    let Some(gpu) = gpu() else { return };
    let root = temp_root("languages");
    let shipped = root.join("shipped");
    std::fs::create_dir_all(&shipped).unwrap();
    std::fs::write(
        shipped.join("tr.po"),
        TR_PO.replace(
            "plural=(n != 1);\\n\"\n",
            "plural=(n != 1);\\n\"\n\"X-RBS-Pack-Version: 1\\n\"\n\"X-RBS-Language-Name: Türkçe\\n\"\n",
        ),
    )
    .unwrap();
    let setup = AddOnsSetup {
        catalog: vec![entry("org.example.good", "ok.tar.gz", true)],
        root: root.join("add-ons"),
        fs: Arc::new(rbs_add_ons_sys::SysFs),
        fetch: Arc::new(LanguageFetch),
        unpack: Arc::new(FakeUnpack),
        clock: Arc::new(TestClock::new()),
        shipped_languages: Some(shipped.clone()),
    };
    let (tx, updates) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.add_ons = Some(setup.clone());
    let host = StudioHost::spawn(
        config,
        || (RecordAdapters::new(), Vec::new()),
        move || Ok(gpu),
        || {
            Engine::with_clock(
                Arc::new(TestClock::new()),
                EngineConfig::default().swap_timeout(LIMIT),
            )
        },
        crate::watch::forward(tx),
    )
    .unwrap();
    next(&updates, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let server = ServerConfig::new(ClientInfo::new("rbs", "test")).unwrap();
    let (api, endpoint) =
        ApiServer::start(server, TokenStore::new(), ApiOptions::new(host.api_waker())).unwrap();
    host.attach_api(endpoint, None);
    let (out_tx, out_rx) = mpsc::channel();
    let handle = api
        .inbox()
        .connect(
            PeerInfo::same_user_ipc(),
            Box::new(ChannelSender(out_tx)),
            Box::new(|| {}),
        )
        .unwrap();
    let mut c = Client {
        handle,
        rx: out_rx,
        next: 1,
        events: Vec::new(),
    };
    c.call(
        "session.hello",
        json!({"protocols": ["1.0"], "client": {"name": "test", "version": "1"}}),
    );
    let tr = "org.rbs.language.tr";

    // Shipped and listed with no fetch: after the catalog, at its packaged version.
    let list = c.call("addon.list", json!({}));
    let rows = list["result"]["add_ons"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{list}");
    assert_eq!(rows[1]["id"], tr);
    assert_eq!(rows[1]["kind"], "language");
    assert_eq!(rows[1]["name"], "Türkçe");
    assert_eq!(rows[1]["size"], Value::Null);
    assert_eq!(
        rows[1]["status"],
        json!({"state": "installed", "version": "1"})
    );
    assert_eq!(
        list["result"]["language_list"],
        json!({"state": "not_fetched"})
    );
    // Install needs the list; the shipped file is never removed.
    let r = c.call("addon.update", json!({"id": tr}));
    assert_eq!(r["error"]["data"]["reason"], "list_not_fetched", "{r}");
    let r = c.call("addon.remove", json!({"id": tr}));
    assert_eq!(r["error"]["data"]["reason"], "shipped", "{r}");

    let sub = c.call(
        "events.subscribe",
        json!({"topics": ["addon.changed", "addon.checked"]}),
    );
    assert!(sub["result"].is_object(), "{sub}");
    let r = c.call("addon.check", json!({}));
    assert!(r["result"].is_object(), "{r}");
    let checked = c.event("addon.checked", |d| {
        d["language_list"]["state"] == "fetched"
    });
    assert_eq!(checked["params"]["data"]["language_list"]["languages"], 2);
    let list = c.call("addon.list", json!({}));
    let rows = list["result"]["add_ons"].as_array().unwrap();
    let ids: Vec<&str> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["org.example.good", "org.rbs.language.de", tr]);
    assert_eq!(rows[1]["status"], json!({"state": "not_installed"}));
    assert_eq!(
        rows[2]["status"],
        json!({"state": "update_available", "installed": "1", "available": "2"})
    );
    assert_eq!(rows[2]["size"], 137);

    // Update installs the listed version as a pack, which wins over the shipped file.
    let r = c.call("addon.update", json!({"id": tr}));
    assert!(r["result"].is_object(), "{r}");
    let done = c.event("addon.changed", |d| {
        d["id"] == tr && d["status"]["state"] == "installed"
    });
    assert_eq!(done["params"]["data"]["status"]["version"], "2");
    let pack = root.join("add-ons/org.rbs.language.tr/2/tr.po");
    assert_eq!(std::fs::read_to_string(&pack).unwrap(), TR_PO);
    let files = rbs_studio_host::add_ons::language_files(&setup);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, pack);
    assert!(!files[0].shipped);
    // Nothing newer to update to.
    let r = c.call("addon.update", json!({"id": tr}));
    assert_eq!(r["error"]["data"]["kind"], "conflict", "{r}");

    // Remove takes the pack away and goes back to the shipped file.
    let r = c.call("addon.remove", json!({"id": tr}));
    assert!(r["result"].is_object(), "{r}");
    assert!(shipped.join("tr.po").is_file());
    let files = rbs_studio_host::add_ons::language_files(&setup);
    assert!(files[0].shipped);
    let list = c.call("addon.list", json!({}));
    assert_eq!(
        list["result"]["add_ons"][2]["status"],
        json!({"state": "update_available", "installed": "1", "available": "2"})
    );
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}
