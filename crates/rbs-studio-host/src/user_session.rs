//! The user's output profile and scene collection in use (ADR-0051): opened at start
//! (migrating the files older versions kept), and saved by one writer thread that
//! applies every write in order and keeps only the latest snapshot of each entry.
//! Toolkit-free and tested without a window.

use rbs_ui::text::Message;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_scene::SceneCollection;
use rbs_scene::model::SceneScope;
use rbs_ui::tokens::ThemeBody;
use rbs_user_data::{
    Appearance, Current, DataError, Document, Entry, EntryId, Library, OutputProfile, UserData,
    WriterLock,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::canvas_profile::{self, CanvasProfile};
use crate::record_profile;
use crate::stream_profile;

mod automation_doc;
mod entries;
mod error;
mod later;
mod switch;
pub use error::SessionError;
pub use later::{ObsWritten, Pending};
pub use switch::{LoadedCollection, LoadedProfile};

/// Name of the entries made when there are none, and of the migrated ones.
pub const DEFAULT_NAME: &str = "Default";

/// The profile section of the recording settings ([`record_profile::RecordProfile`]).
pub const RECORDING: &str = "recording";
/// The profile section of the stream settings ([`stream_profile::StreamProfile`]).
pub const STREAM: &str = "stream";
/// The vertical canvas's recording settings in an output profile (ADR-0093 decision
/// 6): the fields of [`RECORDING`]; absent until saved, and then the main ones are used.
pub const RECORDING_VERTICAL: &str = "recording-vertical";
/// The vertical canvas's stream settings in an output profile: the fields of
/// [`STREAM`]; absent until saved, and then the vertical stream has no server.
pub const STREAM_VERTICAL: &str = "stream-vertical";

/// Reports a failed save, on the writer thread. Must not block.
pub type OnError = Arc<dyn Fn(String) + Send + Sync>;

/// Work for the writer thread: library changes (create, rename, delete, ...) that
/// need the writer lock, run in order with the saves.
type Task = Box<dyn FnOnce(&UserData, &WriterLock, &Names) + Send>;

/// The names entries are saved with, kept by the writer thread: a rename changes the
/// name for the saves after it, never for those before.
#[derive(Default)]
pub struct Names {
    profiles: Mutex<HashMap<EntryId, String>>,
    collections: Mutex<HashMap<EntryId, String>>,
    /// The credential store of SRT source secrets, so a copied or imported collection
    /// gets secrets of its own (ADR-0275); `None` until the root sets it.
    srt_keys: Mutex<Option<Arc<dyn crate::stream_key::KeyStore>>>,
}

impl Names {
    fn of(map: &Mutex<HashMap<EntryId, String>>, id: &EntryId) -> String {
        map.lock()
            .ok()
            .and_then(|m| m.get(id).cloned())
            .unwrap_or_else(|| id.as_str().to_owned())
    }

    fn set(map: &Mutex<HashMap<EntryId, String>>, id: &EntryId, name: &str) {
        if let Ok(mut m) = map.lock() {
            m.insert(id.clone(), name.to_owned());
        }
    }
}

/// A save or task the writer thread applies.
enum Job {
    Collection(EntryId, Box<SceneCollection>),
    Profile(EntryId, OutputProfile),
    Current(Current),
    Run(Task),
}

/// What a job writes, for a wait on one entry only ([`Saver::flush_entry`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Collection(EntryId),
    Profile(EntryId),
    Current,
    /// A task may touch anything.
    Run,
}

impl Key {
    /// Whether a wait for `entry` must wait for this job: a save of that entry, or a
    /// task.
    fn touches(&self, entry: &Key) -> bool {
        self == entry || *self == Key::Run
    }
}

impl Job {
    fn key(&self) -> Key {
        match self {
            Job::Collection(id, _) => Key::Collection(id.clone()),
            Job::Profile(id, _) => Key::Profile(id.clone()),
            Job::Current(_) => Key::Current,
            Job::Run(_) => Key::Run,
        }
    }

    /// A newer job of the same entry replaces one still waiting at the end of the queue.
    fn replaces(&self, older: &Job) -> bool {
        match (self, older) {
            (Job::Collection(a, ..), Job::Collection(b, ..)) => a == b,
            (Job::Profile(a, ..), Job::Profile(b, ..)) => a == b,
            (Job::Current(_), Job::Current(_)) => true,
            _ => false,
        }
    }
}

/// A collection save waits this long after the last change before it is written, so
/// a drag, a fader move or a run of nudges is one write instead of one per step (perf
/// audit G-03).
pub const COLLECTION_DELAY: Duration = Duration::from_secs(1);
/// A collection save never waits longer than this after the first change it holds,
/// so a long gesture still reaches the disk.
pub const COLLECTION_MAX_DELAY: Duration = Duration::from_secs(5);

/// A save that failed (a file another program holds for a moment, a full disk, a
/// network folder that dropped) is tried again this long after it failed, and twice as
/// long after each failure in a row, up to [`RETRY_MAX_WAIT`]; until then the newest
/// state of its entry is only in memory.
const RETRY_FIRST_WAIT: Duration = Duration::from_secs(2);
/// The longest wait between two tries of a save that keeps failing.
const RETRY_MAX_WAIT: Duration = Duration::from_secs(30);

/// A save that failed, kept to be tried again until it is written, a newer save of its
/// entry replaces it, or its entry is gone.
struct Retry {
    job: Job,
    /// When it is tried again.
    at: Instant,
    /// A flush or the stop waits for one more try of it now.
    now: bool,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// The job the writer applies now.
    busy: Option<Key>,
    stop: bool,
    /// [`Saver::flush`] waits: a held collection save is written at once.
    hurry: bool,
    /// When the collection save last in the queue is due, when it is held.
    due: Option<Instant>,
    /// When the first change that save holds was asked for.
    since: Option<Instant>,
    /// Failed saves waiting to be tried again, at most one per entry.
    retries: Vec<Retry>,
}

impl Queue {
    /// How long the job at the front still waits: only a collection save that nothing
    /// is queued behind, while no one flushes or stops (anything queued behind it,
    /// a switch, rename, delete or close, writes it first, in order).
    fn hold(&self, now: Instant) -> Option<Duration> {
        let held = self.jobs.len() == 1
            && matches!(self.jobs.front(), Some(Job::Collection(..)))
            && !self.stop
            && !self.hurry;
        if !held {
            return None;
        }
        let wait = self.due?.saturating_duration_since(now);
        (!wait.is_zero()).then_some(wait)
    }

    /// The index of a kept failed save due for another try: at its time, or at once
    /// when a flush or the stop waits for it.
    fn due_retry(&self, now: Instant) -> Option<usize> {
        self.retries.iter().position(|r| r.now || r.at <= now)
    }

    /// When the next kept failed save is due.
    fn next_retry(&self) -> Option<Instant> {
        self.retries.iter().map(|r| r.at).min()
    }

    /// Asks for one more try now of the kept failed saves of `entry` (of all with
    /// `None`); true if there is one.
    fn hurry_retries(&mut self, entry: Option<&Key>) -> bool {
        let mut any = false;
        for r in &mut self.retries {
            if entry.is_none_or(|e| r.job.key().touches(e)) {
                r.now = true;
                any = true;
            }
        }
        any
    }

    /// Whether a kept failed save of `entry` (of any with `None`) still waits for the
    /// try a flush asked for.
    fn retry_waits(&self, entry: Option<&Key>) -> bool {
        self.retries
            .iter()
            .any(|r| r.now && entry.is_none_or(|e| r.job.key().touches(e)))
    }
}

struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
    names: Names,
    /// [`COLLECTION_DELAY`], shorter or longer in tests.
    delay: Duration,
    /// [`RETRY_FIRST_WAIT`], shorter or longer in tests.
    retry: Duration,
}

impl Shared {
    fn push(&self, job: Job) {
        let Ok(mut q) = self.queue.lock() else {
            return;
        };
        let replaced = q.jobs.back().is_some_and(|last| job.replaces(last));
        if replaced {
            q.jobs.pop_back();
        }
        if matches!(job, Job::Collection(..)) {
            let now = Instant::now();
            // A replaced save keeps the time of the first change it held.
            let since = match q.since {
                Some(since) if replaced => since,
                _ => now,
            };
            q.since = Some(since);
            q.due = Some((now + self.delay).min(since + COLLECTION_MAX_DELAY.max(self.delay)));
        }
        // A newer save of an entry replaces its failed one kept for another try.
        q.retries.retain(|r| !job.replaces(&r.job));
        q.jobs.push_back(job);
        self.changed.notify_all();
    }
}

/// The one writer of user data (ADR-0051 decision 8): a thread that applies saves in
/// the order they were asked for. A save still waiting at the end of the queue is
/// replaced by a newer save of the same entry, so a burst of edits is one write. Holds
/// the writer lock. Dropping it writes what is waiting, then stops the thread.
pub struct Saver {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    fn start(data: UserData, lock: WriterLock, on_error: OnError) -> std::io::Result<Self> {
        Self::start_with(data, lock, on_error, COLLECTION_DELAY)
    }

    /// [`Self::start`] with another collection delay (tests).
    fn start_with(
        data: UserData,
        lock: WriterLock,
        on_error: OnError,
        delay: Duration,
    ) -> std::io::Result<Self> {
        Self::start_retrying(data, lock, on_error, delay, RETRY_FIRST_WAIT)
    }

    /// [`Self::start_with`] with another first wait before a failed save is tried
    /// again (tests).
    fn start_retrying(
        data: UserData,
        lock: WriterLock,
        on_error: OnError,
        delay: Duration,
        retry: Duration,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            changed: Condvar::new(),
            names: Names::default(),
            delay,
            retry,
        });
        let thread = std::thread::Builder::new()
            .name("rbs-user-data".into())
            .spawn({
                let shared = Arc::clone(&shared);
                move || write_jobs(&shared, &data, &lock, &*on_error)
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Waits until every save asked for so far is written (or has failed); a held
    /// collection save is written at once, and a kept failed save is tried once more
    /// at once (if it fails again, the flush returns and it stays kept).
    pub fn flush(&self) {
        let Ok(mut q) = self.shared.queue.lock() else {
            return;
        };
        let retries = q.hurry_retries(None);
        if !q.jobs.is_empty() || retries {
            q.hurry = true;
            self.shared.changed.notify_all();
        }
        while !q.jobs.is_empty() || q.busy.is_some() || q.retry_waits(None) {
            q = match self.shared.changed.wait(q) {
                Ok(q) => q,
                Err(_) => return,
            };
        }
    }

    /// Waits until every save of `entry` asked for so far, and every task, is written;
    /// returns at once when none is queued or being written, so loading another entry
    /// does not wait for the disk (docs/architecture/threads.md). A held save of it is
    /// written at once, and a kept failed save of it is tried once more at once.
    fn flush_entry(&self, entry: &Key) {
        let Ok(mut q) = self.shared.queue.lock() else {
            return;
        };
        let waits = |q: &Queue| {
            q.jobs.iter().any(|j| j.key().touches(entry))
                || q.busy.as_ref().is_some_and(|b| b.touches(entry))
        };
        let retries = q.hurry_retries(Some(entry));
        if q.jobs.iter().any(|j| j.key().touches(entry)) || retries {
            q.hurry = true;
            self.shared.changed.notify_all();
        }
        while waits(&q) || q.retry_waits(Some(entry)) {
            q = match self.shared.changed.wait(q) {
                Ok(q) => q,
                Err(_) => return,
            };
        }
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        // Joins the writer: the shutdown thread drops the saver (ADR-0156).
        crate::ui_thread::assert_off_ui("stopping the user data writer");
        if let Ok(mut q) = self.shared.queue.lock() {
            q.stop = true;
            // A kept failed save gets one last try.
            q.hurry_retries(None);
            self.shared.changed.notify_all();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn write_jobs(shared: &Shared, data: &UserData, lock: &WriterLock, on_error: &dyn Fn(String)) {
    // What the saves below wrote, so an autosave over its own last write does not
    // parse that file again (audit F-09). A task's writes are not noted: the next save
    // of a file a task changed checks it in full.
    let mut written = rbs_user_data::document::Written::default();
    // The entries whose last save failed: what was reported and the next wait.
    let mut streaks: HashMap<Key, Streak> = HashMap::new();
    while let Some((job, retried)) = next_job(shared) {
        let key = job.key();
        let kept = match write_job(job, data, lock, &shared.names, &mut written) {
            None => {
                streaks.remove(&key);
                None
            }
            Some(failed) => settle(failed, retried, shared.retry, &mut streaks, on_error),
        };
        if let Ok(mut q) = shared.queue.lock() {
            // Kept unless a newer save of its entry is already queued.
            if let Some(r) = kept.filter(|r| !q.jobs.iter().any(|j| j.replaces(&r.job))) {
                q.retries.push(r);
            }
            q.busy = None;
            shared.changed.notify_all();
        }
    }
}

/// Waits for the next job and marks it busy, with whether it is a kept failed save
/// tried again: such a save when due, else the queue in order. `None` when the writer
/// stops.
fn next_job(shared: &Shared) -> Option<(Job, bool)> {
    let mut q = shared.queue.lock().ok()?;
    loop {
        let now = Instant::now();
        if let Some(i) = q.due_retry(now) {
            let job = q.retries.swap_remove(i).job;
            q.busy = Some(job.key());
            return Some((job, true));
        }
        if let Some(wait) = q.hold(now) {
            // A newer change, a job behind it, a flush or the stop wakes it.
            let wait = q
                .next_retry()
                .map_or(wait, |at| wait.min(at.saturating_duration_since(now)));
            q = shared.changed.wait_timeout(q, wait).ok()?.0;
            continue;
        }
        if let Some(job) = q.jobs.pop_front() {
            if matches!(job, Job::Collection(..)) && q.jobs.is_empty() {
                q.due = None;
                q.since = None;
            }
            q.busy = Some(job.key());
            return Some((job, false));
        }
        q.hurry = false;
        if q.stop {
            return None;
        }
        q = match q.next_retry() {
            Some(at) => {
                let wait = at.saturating_duration_since(now);
                shared.changed.wait_timeout(q, wait).ok()?.0
            }
            None => shared.changed.wait(q).ok()?,
        };
    }
}

/// A save that failed: the job, to try again, and why it failed.
struct Failed {
    job: Job,
    error: DataError,
    why: String,
}

/// The failures in a row of one entry's saves.
struct Streak {
    /// The reason last reported.
    reported: String,
    /// The wait before the next try.
    wait: Duration,
}

/// Applies one job; a save that fails comes back with its reason.
fn write_job(
    job: Job,
    data: &UserData,
    lock: &WriterLock,
    names: &Names,
    written: &mut rbs_user_data::document::Written,
) -> Option<Failed> {
    match job {
        Job::Collection(id, col) => {
            let name = Names::of(&names.collections, &id);
            let entry = Entry::new(name.clone(), *col);
            let error = data
                .scene_collections()
                .save_known(lock, &id, &entry, written)
                .err()?;
            Some(Failed {
                why: format!("The scene collection {name:?} could not be saved: {error}"),
                job: Job::Collection(id, Box::new(entry.document)),
                error,
            })
        }
        Job::Profile(id, p) => {
            let name = Names::of(&names.profiles, &id);
            let entry = Entry::new(name.clone(), p);
            let error = data
                .profiles()
                .save_known(lock, &id, &entry, written)
                .err()?;
            Some(Failed {
                why: format!("The output profile {name:?} could not be saved: {error}"),
                job: Job::Profile(id, entry.document),
                error,
            })
        }
        Job::Current(c) => {
            let error = data.set_current(lock, &c).err()?;
            Some(Failed {
                why: format!(
                    "Which output profile and scene collection are in use could not be saved: {error}"
                ),
                job: Job::Current(c),
                error,
            })
        }
        Job::Run(task) => {
            task(data, lock, names);
            None
        }
    }
}

/// Reports a failed save, once for failures in a row with the same reason, and
/// returns it to be tried again after the streak's wait (`first`, doubled after each
/// failure up to [`RETRY_MAX_WAIT`]). A save of an entry that does not exist is not
/// kept: reported on its first try, dropped quietly on a later one (the entry was
/// deleted meanwhile).
fn settle(
    failed: Failed,
    retried: bool,
    first: Duration,
    streaks: &mut HashMap<Key, Streak>,
    on_error: &dyn Fn(String),
) -> Option<Retry> {
    let key = failed.job.key();
    if matches!(failed.error, DataError::NotFound(_)) {
        streaks.remove(&key);
        if !retried {
            on_error(failed.why);
        }
        return None;
    }
    let streak = streaks.entry(key).or_insert_with(|| Streak {
        reported: String::new(),
        wait: first,
    });
    if streak.reported != failed.why {
        on_error(failed.why.clone());
        streak.reported = failed.why;
    }
    let wait = streak.wait;
    streak.wait = wait.saturating_mul(2).min(RETRY_MAX_WAIT.max(first));
    Some(Retry {
        job: failed.job,
        at: Instant::now() + wait,
        now: false,
    })
}

/// Gives every kept browser profile of the saved collection `id` a new id (a copied
/// or imported collection never shares a sign-in, ADR-0132 decision 10). Writer thread.
/// Also gives every SRT source of it a new `secret_ref` with copies of its secrets
/// (ADR-0275), when the root set the credential store ([`UserSession::set_srt_key_store`]).
fn own_profiles(
    data: &UserData,
    lock: &WriterLock,
    names: &Names,
    id: &EntryId,
) -> Result<(), SessionError> {
    let lib = data.scene_collections();
    let mut entry = lib.load(id).map_err(SessionError::from)?;
    let empty = std::collections::BTreeSet::new();
    let renewed = crate::browser_profiles::renew(&mut entry.document, &empty, true)
        .map_err(SessionError::NoProfileId)?;
    let store = names.srt_keys.lock().ok().and_then(|s| s.clone());
    let rekeyed = store.is_some_and(|store| {
        crate::studio_host::srt_secrets::rekey_collection(&*store, &mut entry.document) > 0
    });
    if renewed > 0 || rekeyed {
        lib.save(lock, id, &entry).map_err(SessionError::from)?;
    }
    Ok(())
}

/// Every kept-profile id a saved collection names, or `None` when any collection
/// cannot be read (the start-up sweep is then skipped, ADR-0132 decision 10).
/// Reads the collection files the same way [`UserSession::all_profile_ids`] does,
/// and does not take the writer lock.
pub fn saved_profile_ids(data: &UserData) -> Option<std::collections::BTreeSet<String>> {
    let lib = data.scene_collections();
    let listing = lib.list().ok()?;
    if !listing.problems.is_empty() {
        return None;
    }
    let mut ids = std::collections::BTreeSet::new();
    for entry in listing.entries {
        ids.extend(crate::browser_profiles::ids(
            &lib.load(&entry.id).ok()?.document,
        ));
    }
    Some(ids)
}

/// Every SRT source `secret_ref` a saved collection names, or `None` when any
/// collection cannot be read (nothing is removed then, ADR-0275).
pub fn saved_srt_refs(data: &UserData) -> Option<std::collections::BTreeSet<String>> {
    let lib = data.scene_collections();
    let listing = lib.list().ok()?;
    if !listing.problems.is_empty() {
        return None;
    }
    let mut refs = std::collections::BTreeSet::new();
    for entry in listing.entries {
        refs.extend(crate::studio_host::srt_secrets::refs_of(
            &lib.load(&entry.id).ok()?.document,
        ));
    }
    Some(refs)
}

/// The output profile and scene collection in use.
pub struct UserSession {
    data: UserData,
    saver: Option<Saver>,
    /// The output profile's id.
    pub profile_id: EntryId,
    /// Its name.
    pub profile_name: String,
    /// Its sections as last saved or loaded.
    pub profile: OutputProfile,
    /// The scene collection's id.
    pub collection_id: EntryId,
    /// Its name.
    pub collection_name: String,
    /// What the user should know: entries that could not be read, read-only mode.
    pub notes: Vec<Message>,
    /// Counts tasks run on the writer thread, so callers can cache what they read
    /// from user data (themes, appearance) until the next write.
    revision: AtomicU64,
}

impl UserSession {
    /// True if this app holds the writer lock and saves changes.
    pub fn writable(&self) -> bool {
        self.saver.is_some()
    }

    /// A profile section; `Err` with the reason if it is there but cannot be used.
    pub fn section<S: DeserializeOwned>(&self, name: &str) -> Result<Option<S>, DataError> {
        self.profile.get(name)
    }

    /// Replaces a profile section and saves the profile. Refused, with the reason,
    /// when the saved section was written by a newer RBS, or when another RBS holds the
    /// user data.
    pub fn set_section<S: Serialize>(&mut self, name: &str, value: &S) -> Result<(), SessionError> {
        let Some(saver) = &self.saver else {
            return Err(read_only_note());
        };
        match self.profile.set(name, value) {
            Ok(()) => {}
            Err(DataError::Newer { .. }) => {
                return Err(SessionError::NewerSection);
            }
            Err(e) => return Err(e.into()),
        }
        saver
            .shared
            .push(Job::Profile(self.profile_id.clone(), self.profile.clone()));
        Ok(())
    }

    /// Removes a profile section (its settings go back to their defaults) and saves
    /// the profile. Refused, with the reason, when another RBS holds the user data.
    pub fn remove_section(&mut self, name: &str) -> Result<(), SessionError> {
        let Some(saver) = &self.saver else {
            return Err(read_only_note());
        };
        self.profile.remove(name);
        saver
            .shared
            .push(Job::Profile(self.profile_id.clone(), self.profile.clone()));
        Ok(())
    }

    /// What saves the scene collection after a change, for the studio's control
    /// thread; `None` when changes are not saved (read-only).
    pub fn collection_saver(&self) -> Option<CollectionSaver> {
        self.saver.as_ref().map(|s| CollectionSaver {
            shared: Arc::clone(&s.shared),
            id: self.collection_id.clone(),
        })
    }

    /// Waits until every save asked for so far is written.
    pub fn flush(&self) {
        if let Some(s) = &self.saver {
            s.flush();
        }
    }

    /// Waits until every save of `entry` and every task is written ([`Saver::flush_entry`]).
    fn flush_entry(&self, entry: &Key) {
        if let Some(s) = &self.saver {
            s.flush_entry(entry);
        }
    }

    /// Hands the writer over for the shutdown thread (ADR-0156 decision 5): the caller
    /// flushes and drops it there, which joins the writer thread and releases the
    /// writer lock. From now on this session saves nothing, as a read-only one.
    pub fn take_saver(&mut self) -> Option<Saver> {
        self.saver.take()
    }

    /// Runs `task` on the writer thread after every save asked for so far, and waits
    /// for its result. Refused when changes are not saved (read-only).
    fn run<R: Send + 'static>(
        &self,
        task: impl FnOnce(&UserData, &WriterLock, &Names) -> R + Send + 'static,
    ) -> Result<R, SessionError> {
        let saver = self.saver.as_ref().ok_or_else(read_only_note)?;
        self.revision.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        saver
            .shared
            .push(Job::Run(Box::new(move |data, lock, names| {
                let _ = tx.send(task(data, lock, names));
            })));
        rx.recv().map_err(|_| SessionError::WriterStopped)
    }

    fn save_current(&self) {
        if let Some(s) = &self.saver {
            s.shared.push(Job::Current(Current::new(
                Some(self.profile_id.clone()),
                Some(self.collection_id.clone()),
            )));
        }
    }

    /// The output profiles, by name.
    pub fn profiles(&self) -> Vec<(EntryId, String)> {
        listed(&self.data.profiles())
    }

    /// The scene collections, by name.
    pub fn collections(&self) -> Vec<(EntryId, String)> {
        listed(&self.data.scene_collections())
    }

    /// Uses the output profile `id` from now on (its sections replace
    /// [`UserSession::profile`]) and saves the choice. Waits for saves of it still
    /// queued; the window uses [`UserSession::load_profile_later`] instead.
    pub fn switch_profile(&mut self, id: &EntryId) -> Result<(), SessionError> {
        self.flush_entry(&Key::Profile(id.clone()));
        let loaded = switch::load_profile(id.clone())(&self.data)?;
        self.use_profile(loaded);
        Ok(())
    }

    /// Makes an output profile named `name` with default settings, or a copy of the
    /// one in use (`copy`), and returns its id. The stream key is not copied: it
    /// belongs to one profile.
    pub fn new_profile(&self, name: &str, copy: bool) -> Result<EntryId, SessionError> {
        self.run(entries::new_profile(
            name,
            copy.then(|| self.profile_id.clone()),
        ))?
    }

    /// Renames the output profile in use.
    pub fn rename_profile(&mut self, name: &str) -> Result<(), SessionError> {
        self.profile_name = self.run(entries::rename(self.profile_id.clone(), name, true))??;
        Ok(())
    }

    /// Deletes the output profile `id`, which must not be the one in use (ADR-0051:
    /// its file is moved to `deleted/`). The caller removes its stream key.
    pub fn delete_profile(&self, id: &EntryId) -> Result<(), SessionError> {
        if *id == self.profile_id {
            return Err(SessionError::ProfileInUse);
        }
        self.run(entries::delete_profile(id.clone()))?
    }

    /// Loads the scene collection `id`, to run it. Waits for saves of it still queued
    /// (and of every collection when it keeps a sign-in); the window uses
    /// [`UserSession::load_collection_later`] instead.
    pub fn load_collection(&self, id: &EntryId) -> Result<(String, SceneCollection), SessionError> {
        self.flush_entry(&Key::Collection(id.clone()));
        let mut entry = self
            .data
            .scene_collections()
            .load(id)
            .map_err(SessionError::from)?;
        self.own_loaded_profiles(id, &mut entry.document);
        Ok((entry.name, entry.document))
    }

    /// [`switch::sign_out_taken`] on this thread, at start and for
    /// [`UserSession::load_collection`]: the saves still waiting are written first.
    fn own_loaded_profiles(&self, id: &EntryId, collection: &mut SceneCollection) {
        if !crate::browser_profiles::keeps_any(collection) {
            return;
        }
        self.flush();
        let shared = self.saver.as_ref().map(|s| &*s.shared);
        switch::sign_out_taken(&self.data, id, collection, shared);
    }

    /// Every kept-profile id a saved collection names, or `None` when any collection
    /// cannot be read (the start-up sweep is then skipped, ADR-0132 decision 10).
    pub fn all_profile_ids(&self) -> Option<std::collections::BTreeSet<String>> {
        saved_profile_ids(&self.data)
    }

    /// What saves the scene collection `id` (named `name`) after a change, once it
    /// runs; `None` when changes are not saved.
    pub fn saver_for(&self, id: &EntryId, name: &str) -> Option<CollectionSaver> {
        self.saver.as_ref().map(|s| {
            Names::set(&s.shared.names.collections, id, name);
            CollectionSaver {
                shared: Arc::clone(&s.shared),
                id: id.clone(),
            }
        })
    }

    /// The scene collection `id` named `name` runs now: saves the choice.
    pub fn collection_switched(&mut self, id: &EntryId, name: &str) {
        self.collection_id = id.clone();
        self.collection_name = name.to_owned();
        self.save_current();
    }

    /// Makes a scene collection named `name`, new (one canvas of `canvas` and one
    /// scene) or a copy of the one in use (`copy`, as last saved), and returns its id.
    pub fn new_collection(
        &self,
        name: &str,
        canvas: &CanvasProfile,
        copy: bool,
    ) -> Result<EntryId, SessionError> {
        let from = copy.then(|| self.collection_id.clone());
        self.run(entries::new_collection(name, from, canvas))?
    }

    /// Renames the scene collection in use.
    pub fn rename_collection(&mut self, name: &str) -> Result<(), SessionError> {
        self.collection_name =
            self.run(entries::rename(self.collection_id.clone(), name, false))??;
        Ok(())
    }

    /// Writes the output profile in use, as last saved, to `to` (one file), without
    /// what belongs to this computer only ([`scrub_profile`]).
    pub fn export_profile(&self, to: &Path) -> Result<(), SessionError> {
        self.flush();
        self.data
            .profiles()
            .export_with(&self.profile_id, to, scrub_profile)
            .map_err(SessionError::from)
    }

    /// Writes the scene collection in use, as last saved, to `to` (one file).
    pub fn export_collection(&self, to: &Path) -> Result<(), SessionError> {
        self.flush();
        self.data
            .scene_collections()
            // A kept sign-in belongs to this computer (ADR-0132 decision 10).
            .export_with(&self.collection_id, to, crate::browser_profiles::strip)
            .map_err(SessionError::from)
    }

    /// Adds the output profile in the file `from` (a clashing name gets a number);
    /// returns its name.
    pub fn import_profile(&self, from: &Path) -> Result<String, SessionError> {
        self.run(later::import_profile(from.to_owned()))?
    }

    /// Adds the scene collection in the file `from` (a clashing name gets a number);
    /// returns its name.
    pub fn import_collection(&self, from: &Path) -> Result<String, SessionError> {
        self.run(later::import_collection(from.to_owned()))?
    }

    /// Writes an OBS import plan (ADR-0131 decision 9) on the writer thread: a new
    /// scene collection, output profile and shortcuts. Returns what was written and
    /// the stream key to save under the new profile's account, if any; the caller
    /// hands that to the studio, which owns the key store.
    pub fn import_obs(
        &self,
        plan: rbs_import_obs::ImportPlan,
    ) -> Result<
        (
            crate::obs_import::Written,
            Option<(String, rbs_transport::Secret)>,
        ),
        SessionError,
    > {
        let saver = self.saver.as_ref().ok_or_else(read_only_note)?;
        import_on(&saver.shared, plan)
    }

    /// Deletes the scene collection `id`, which must not be the one in use (its file
    /// is moved to `deleted/`). Its OBS import report, if any, is removed with it
    /// (ADR-0131 decision 11).
    pub fn delete_collection(&self, id: &EntryId) -> Result<(), SessionError> {
        if *id == self.collection_id {
            return Err(SessionError::CollectionInUse);
        }
        self.run(entries::delete_collection(id.clone()))?
    }
}

/// User themes and the appearance choice (ADR-0057). Writes go through the writer
/// thread like every other user data write.
impl UserSession {
    /// The user data (for reading).
    pub fn data(&self) -> &UserData {
        &self.data
    }

    /// Changes whenever a task ran on the writer thread (every theme and appearance
    /// write goes through it). Cache what you read from user data against it.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    /// The user themes, by name.
    pub fn themes(&self) -> Vec<(EntryId, String)> {
        listed(&self.data.themes())
    }

    /// Adds a theme; its id once written.
    pub fn create_theme(&self, name: &str, theme: ThemeBody) -> Pending<EntryId> {
        let name = name.to_owned();
        self.later(move |data, lock, _| {
            data.themes()
                .create(lock, &name, &theme)
                .map_err(SessionError::from)
        })
    }

    /// Saves a theme under `name` (a rename when it differs).
    pub fn save_theme(&self, id: &EntryId, name: &str, theme: ThemeBody) -> Pending<()> {
        let (id, name) = (id.clone(), name.to_owned());
        self.later(move |data, lock, _| {
            data.themes()
                .save(lock, &id, &Entry::new(name, theme))
                .map_err(SessionError::from)
        })
    }

    /// Renames a theme.
    pub fn rename_theme(&self, id: &EntryId, name: &str) -> Pending<()> {
        let (id, name) = (id.clone(), name.to_owned());
        self.later(move |data, lock, _| {
            data.themes()
                .rename(lock, &id, &name)
                .map_err(SessionError::from)
        })
    }

    /// Moves a theme to `deleted/`.
    pub fn delete_theme(&self, id: &EntryId) -> Pending<()> {
        let id = id.clone();
        self.later(move |data, lock, _| {
            data.themes()
                .delete(lock, &id)
                .map(|_| ())
                .map_err(SessionError::from)
        })
    }

    /// Records the user's shortcut changes (ADR-0060).
    pub fn set_shortcuts(&self, doc: &rbs_ui::shortcut::ShortcutsDoc) -> Pending<()> {
        let doc = doc.clone();
        self.later(move |data, lock, _| data.set_shortcuts(lock, &doc).map_err(SessionError::from))
    }

    /// Records the list filters of the collection in use (ADR-0195).
    pub fn set_view_state(&self, filters: &rbs_user_data::PanelFilters) -> Pending<()> {
        let (filters, id) = (filters.clone(), self.collection_id.clone());
        self.later(move |data, lock, _| {
            data.set_view_state(lock, &id, &filters)
                .map_err(SessionError::from)
        })
    }

    /// Records the appearance choice.
    pub fn set_appearance(&self, appearance: &Appearance) -> Pending<()> {
        let appearance = appearance.clone();
        self.later(move |data, lock, _| {
            data.set_appearance(lock, &appearance)
                .map_err(SessionError::from)
        })
    }
}

/// Removes what belongs to this computer only from a profile being exported
/// (ADR-0051 decision 5): the recording folder, and "a stream key is saved" (the key
/// itself is never in a profile).
pub fn scrub_profile(p: &mut OutputProfile) {
    for name in [RECORDING, RECORDING_VERTICAL] {
        if let Ok(Some(mut rec)) = p.get::<toml::Table>(name) {
            rec.remove("folder");
            let _ = p.set(name, &rec);
        }
    }
    for name in [STREAM, STREAM_VERTICAL] {
        if let Ok(Some(mut st)) = p.get::<toml::Table>(name) {
            st.insert("key_saved".into(), toml::Value::Boolean(false));
            let _ = p.set(name, &st);
        }
    }
}

/// A library's entries by name; nothing when it cannot be listed.
fn listed<T: Document>(lib: &Library<T>) -> Vec<(EntryId, String)> {
    lib.list()
        .map(|l| l.entries.into_iter().map(|e| (e.id, e.name)).collect())
        .unwrap_or_default()
}

/// Saves one scene collection through the writer thread; cheap to clone and send.
#[derive(Clone)]
pub struct CollectionSaver {
    shared: Arc<Shared>,
    id: EntryId,
}

impl std::fmt::Debug for CollectionSaver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollectionSaver")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl CollectionSaver {
    /// [`UserSession::import_obs`] from another thread (the control thread, for
    /// `import.obs.run`): waits for the writer thread.
    pub fn import_obs(
        &self,
        plan: rbs_import_obs::ImportPlan,
    ) -> Result<
        (
            crate::obs_import::Written,
            Option<(String, rbs_transport::Secret)>,
        ),
        SessionError,
    > {
        import_on(&self.shared, plan)
    }

    /// The id of the collection it saves.
    pub fn id(&self) -> &str {
        self.id.as_str()
    }

    /// The credential store of SRT source secrets (the stream key's, ADR-0275): a
    /// copied or imported collection then gets secrets of its own.
    pub fn set_srt_key_store(&self, store: Arc<dyn crate::stream_key::KeyStore>) {
        if let Ok(mut s) = self.shared.names.srt_keys.lock() {
            *s = Some(store);
        }
    }

    /// On the writer thread, after the saves asked for before: removes the SRT source
    /// secrets of `refs` from `store` that no saved collection names (ADR-0275, spec
    /// `srt-source.md` "Life cycle"). Nothing is removed when any collection cannot be
    /// read.
    pub fn forget_srt_secrets(
        &self,
        refs: std::collections::BTreeSet<String>,
        store: Arc<dyn crate::stream_key::KeyStore>,
    ) {
        self.shared
            .push(Job::Run(Box::new(move |data, _lock, _names| {
                let Some(named) = saved_srt_refs(data) else {
                    return;
                };
                for r in refs.difference(&named) {
                    crate::studio_host::srt_secrets::remove_entries(
                        &*store,
                        rbs_sources::srt::SRT_SECRET_KEYS,
                        r,
                    );
                }
            })));
    }

    /// Asks the writer thread to save `collection` (replacing a save of it still
    /// waiting).
    pub fn save(&self, collection: &SceneCollection) {
        self.shared.push(Job::Collection(
            self.id.clone(),
            Box::new(collection.clone()),
        ));
    }
}

/// Runs [`crate::obs_import::write`] on the writer thread and waits for it; the stream
/// key comes back for the caller to hand to the key store's owner.
type ImportResult = Result<ObsWritten, SessionError>;

fn import_on(shared: &Shared, plan: rbs_import_obs::ImportPlan) -> ImportResult {
    let (tx, rx) = mpsc::channel();
    let task = later::import_obs(plan);
    shared.push(Job::Run(Box::new(move |data, lock, names| {
        let _ = tx.send(task(data, lock, names));
    })));
    rx.recv().map_err(|_| SessionError::WriterStopped)?
}

fn read_only_note() -> SessionError {
    SessionError::ReadOnly
}

/// A collection with one canvas of `canvas` and one shared scene on air: what a new
/// user starts with.
pub fn starter_collection(canvas: &CanvasProfile) -> SceneCollection {
    let mut col = SceneCollection::new();
    let made = match col.add_canvas("Main", canvas.size(), canvas.frame_rate()) {
        Ok((c, _)) => Some(c),
        Err(_) => {
            let d = CanvasProfile::new();
            col.add_canvas("Main", d.size(), d.frame_rate())
                .ok()
                .map(|(c, _)| c)
        }
    };
    let scene_name = rbs_ui::text::show(&rbs_ui::text::Message::app_w_new_scene());
    if let (Some(c), Ok((scene, _))) = (made, col.add_scene(&scene_name, SceneScope::Shared)) {
        let _ = col.set_program(c, Some(scene));
    }
    col
}

/// The id of the entry to use: `wanted` if it is listed, else the first one listed,
/// else a new "Default" made by `make` (when writable).
fn pick<T: Document>(
    lib: &Library<T>,
    lock: Option<&WriterLock>,
    wanted: Option<&EntryId>,
    what: LibraryKind,
    make: impl FnOnce() -> T,
    notes: &mut Vec<Message>,
) -> Option<(EntryId, String)> {
    let listing = match lib.list() {
        Ok(l) => l,
        Err(e) => {
            notes.push(what.not_listed(crate::error_text::data_error(&e)));
            return None;
        }
    };
    for (path, why) in &listing.problems {
        notes.push(Message::session_file_not_loaded(&path.display(), why));
    }
    if let Some(found) = wanted
        .and_then(|w| listing.entries.iter().find(|e| &e.id == w))
        .or_else(|| listing.entries.first())
    {
        return Some((found.id.clone(), found.name.clone()));
    }
    let lock = lock?;
    match lib.create(lock, DEFAULT_NAME, &make()) {
        Ok(id) => Some((id, DEFAULT_NAME.to_owned())),
        Err(e) => {
            notes.push(what.not_made(crate::error_text::data_error(&e)));
            None
        }
    }
}

/// Which library a note is about.
#[derive(Debug, Clone, Copy)]
enum LibraryKind {
    Profiles,
    Collections,
}

impl LibraryKind {
    fn not_listed(self, why: Message) -> Message {
        match self {
            Self::Profiles => Message::session_profiles_not_listed(why),
            Self::Collections => Message::session_collections_not_listed(why),
        }
    }

    fn not_made(self, why: Message) -> Message {
        match self {
            Self::Profiles => Message::session_new_profile_not_made(why),
            Self::Collections => Message::session_new_collection_not_made(why),
        }
    }
}

/// The output profile made from the files RBS kept before profiles existed
/// (`recording.toml`, `stream.toml`): a section for each file that exists and loads.
fn migrated_profile(config: &Path, notes: &mut Vec<Message>) -> OutputProfile {
    let mut p = OutputProfile::new();
    if config.join("recording.toml").exists() {
        match record_profile::load(config) {
            (rec, None) => {
                if let Err(e) = p.set(RECORDING, &rec) {
                    notes.push(Message::session_old_recording_settings_not_moved(
                        crate::error_text::data_error(&e),
                    ));
                }
            }
            (_, Some(w)) => notes.push(Message::session_old_recording_settings_not_moved(w)),
        }
    }
    if config.join("stream.toml").exists() {
        match stream_profile::load(config) {
            (st, None) => {
                if let Err(e) = p.set(STREAM, &st) {
                    notes.push(Message::session_old_stream_settings_not_moved(
                        crate::error_text::data_error(&e),
                    ));
                }
            }
            (_, Some(w)) => notes.push(Message::session_old_stream_settings_not_moved(w)),
        }
    }
    p
}

/// Opens the user data in `config`: takes the writer lock (else read-only, with a
/// note), picks the entries named in `current.toml` (else the first listed, else new
/// "Default" ones; when the library's folder does not exist yet, they are made from
/// the files older versions kept: `recording.toml` and `stream.toml` for the profile,
/// `video.toml` for the collection's canvas; those files stay) and loads them.
/// A nested-scene document is refused without replacing it (ADR-0188); other
/// unreadable collections use a starter with a note (ADR-0051).
/// `on_error` reports failed saves later, on the writer thread.
pub fn open(
    config: &Path,
    on_error: OnError,
) -> Result<(UserSession, SceneCollection), SessionError> {
    let data = UserData::new(config);
    let mut notes = Vec::new();
    let lock = match data.try_lock() {
        Ok(Some(l)) => Some(l),
        Ok(None) => {
            notes.push(Message::session_profiles_and_collections_read_only(
                &read_only_note(),
            ));
            None
        }
        Err(e) => {
            notes.push(Message::session_library_cannot_save(
                crate::error_text::data_error(&e),
            ));
            None
        }
    };
    let (legacy_canvas, _) = canvas_profile::load(config);
    let profiles = data.profiles();
    let collections = data.scene_collections();
    // The old files are used only for a library that never existed (ADR-0051 decision
    // 9): a user who deleted every profile gets a new, default one.
    let fresh_profiles = !profiles.dir().exists();
    let fresh_collections = !collections.dir().exists();
    let new_canvas = if fresh_collections {
        legacy_canvas
    } else {
        CanvasProfile::new()
    };
    let (current, why) = data.current();
    if let Some(e) = why {
        notes.push(Message::session_current_not_used(&e));
    }
    let profile_entry = pick(
        &profiles,
        lock.as_ref(),
        current.profile.as_ref(),
        LibraryKind::Profiles,
        || {
            if fresh_profiles {
                migrated_profile(config, &mut notes_sink())
            } else {
                OutputProfile::new()
            }
        },
        &mut notes,
    );
    let collection_entry = pick(
        &collections,
        lock.as_ref(),
        current.scene_collection.as_ref(),
        LibraryKind::Collections,
        || starter_collection(&new_canvas),
        &mut notes,
    );
    let fallback = || (EntryId::from_name(DEFAULT_NAME), DEFAULT_NAME.to_owned());
    let (profile_id, profile_name) = profile_entry.unwrap_or_else(fallback);
    let (collection_id, collection_name) = collection_entry.unwrap_or_else(fallback);
    let profile = match profiles.load(&profile_id) {
        Ok(e) => e.document,
        Err(DataError::NotFound(_)) => OutputProfile::new(),
        Err(e) => {
            notes.push(Message::session_profile_not_loaded(
                &profile_name,
                crate::error_text::data_error(&e),
            ));
            OutputProfile::new()
        }
    };
    let collection = match collections.load(&collection_id) {
        Ok(e) => e.document,
        Err(DataError::NotFound(_)) => starter_collection(&new_canvas),
        Err(
            e @ DataError::Invalid(rbs_user_data::BodyError::Scene(
                rbs_scene::SceneError::NestingUnsupported,
            )),
        ) => return Err(e.into()),
        Err(e) => {
            notes.push(Message::session_collection_not_loaded(
                &collection_name,
                crate::error_text::data_error(&e),
            ));
            starter_collection(&new_canvas)
        }
    };
    let saver = lock.and_then(|lock| {
        let data = data.clone();
        let wanted = Current::new(Some(profile_id.clone()), Some(collection_id.clone()));
        match Saver::start(data, lock, on_error) {
            Ok(s) => {
                Names::set(&s.shared.names.profiles, &profile_id, &profile_name);
                Names::set(
                    &s.shared.names.collections,
                    &collection_id,
                    &collection_name,
                );
                if wanted != current {
                    s.shared.push(Job::Current(wanted));
                }
                Some(s)
            }
            Err(e) => {
                notes.push(Message::session_changes_cannot_be_saved(&e));
                None
            }
        }
    });
    let session = UserSession {
        data,
        saver,
        profile_id,
        profile_name,
        profile,
        collection_id,
        collection_name,
        notes,
        revision: AtomicU64::new(0),
    };
    let mut collection = collection;
    session.own_loaded_profiles(&session.collection_id, &mut collection);
    Ok((session, collection))
}

/// Migration notes are about files the user cannot act on any more; they go nowhere.
fn notes_sink() -> Vec<Message> {
    Vec::new()
}

/// The first canvas's size and rate; the starter canvas's when there is none.
pub fn first_canvas(collection: &SceneCollection) -> (Size, FrameRate) {
    collection.canvases().next().map_or_else(
        || {
            let d = CanvasProfile::new();
            (d.size(), d.frame_rate())
        },
        |c| (c.size, c.frame_rate),
    )
}

#[cfg(test)]
mod tests {
    pub(super) fn open(
        config: &std::path::Path,
        on_error: super::OnError,
    ) -> (super::UserSession, rbs_scene::SceneCollection) {
        super::open(config, on_error).unwrap()
    }
    use super::*;
    use crate::record_profile::RecordProfile;
    use crate::stream_profile::StreamProfile;
    use rbs_core::media::Size;

    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let d = std::env::temp_dir()
                .join(format!("rbs-app-session-{name}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn quiet() -> OnError {
        Arc::new(|_| {})
    }

    /// ADR-0275: the secrets of an SRT source that left go once no saved collection
    /// names its handle; a handle a saved collection names keeps its secrets.
    #[test]
    fn srt_secrets_go_only_when_no_saved_collection_names_them() {
        use crate::stream_key::{KeyStore, MemoryKeyStore};
        use crate::studio_host::srt_secrets::{account, reveal};
        use rbs_scene::model::{SettingValue, Settings};
        let kept = "0123456789abcdef0123456789abcdef";
        let left = "fedcba9876543210fedcba9876543210";
        let d = Dir::new("srt-secrets");
        let (s, mut collection) = open(&d.0, quiet());
        let mut settings = Settings::new();
        settings.insert("secret_ref".into(), SettingValue::Text(kept.into()));
        settings.insert("has_passphrase".into(), SettingValue::Bool(true));
        collection
            .add_source(
                "Phone",
                rbs_graph::node::NodeTypeId::new_static(rbs_sources::types::SRT_SOURCE),
                settings,
            )
            .unwrap();
        let store = Arc::new(MemoryKeyStore::new());
        for r in [kept, left] {
            store
                .write(
                    &account(r, "passphrase").unwrap(),
                    &rbs_transport::Secret::new("0123456789ab"),
                )
                .unwrap();
        }
        let saver = s.collection_saver().unwrap();
        saver.save(&collection);
        let refs = [kept.to_owned(), left.to_owned()].into_iter().collect();
        saver.forget_srt_secrets(refs, Arc::clone(&store) as Arc<dyn KeyStore>);
        s.flush();
        assert!(reveal(&*store, kept, "passphrase").unwrap().is_some());
        assert!(reveal(&*store, left, "passphrase").unwrap().is_none());
    }

    #[test]
    fn startup_refuses_nested_collection_without_touching_it() {
        let d = Dir::new("nested-startup");
        let (s, _) = open(&d.0, quiet());
        let path = s.data().scene_collections().path(&s.collection_id);
        s.flush();
        drop(s);
        let nested = "format = 30\nkind = \"scene-collection\"\nname = \"Default\"\n\
            [[scenes]]\nid = 1\nname = \"Parent\"\n\
            [[scenes.items]]\nid = 1\nscene = 1\n";
        std::fs::write(&path, nested).unwrap();
        let before: std::collections::BTreeSet<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let err = match super::open(&d.0, quiet()) {
            Ok(_) => panic!("nested collection was opened"),
            Err(err) => err,
        };
        assert!(matches!(
            err,
            SessionError::Data(DataError::Invalid(rbs_user_data::BodyError::Scene(
                rbs_scene::SceneError::NestingUnsupported
            )))
        ));
        assert_eq!(
            err.to_string(),
            "Scenes cannot be placed inside other scenes."
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), nested);
        let after: std::collections::BTreeSet<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(before, after);
    }

    #[test]
    fn a_first_start_makes_default_entries_from_the_old_files() {
        let d = Dir::new("migrate");
        let mut rec = RecordProfile::new();
        rec.folder = d.0.join("videos-old");
        record_profile::save(&d.0, &rec).unwrap();
        let mut st = StreamProfile::new();
        st.server = "rtmp://127.0.0.1/live".into();
        stream_profile::save(&d.0, &st).unwrap();
        let mut canvas = CanvasProfile::new();
        canvas.width = 1280;
        canvas.height = 720;
        canvas_profile::save(&d.0, &canvas).unwrap();

        let (s, col) = open(&d.0, quiet());
        assert!(s.writable());
        assert_eq!(s.profile_name, "Default");
        assert_eq!(s.profile_id.as_str(), "default");
        assert_eq!(s.section::<RecordProfile>(RECORDING).unwrap().unwrap(), rec);
        assert_eq!(s.section::<StreamProfile>(STREAM).unwrap().unwrap(), st);
        assert_eq!(first_canvas(&col).0, Size::new(1280, 720));
        let canvas_id = col.canvases().next().unwrap().id;
        assert!(col.canvas(canvas_id).unwrap().program.is_some());
        s.flush();
        drop(s);
        // The old files stay; the next start uses the entries, not the files.
        assert!(d.0.join("recording.toml").exists());
        std::fs::remove_file(d.0.join("video.toml")).unwrap();
        let (s, col2) = open(&d.0, quiet());
        assert_eq!(col2, col);
        assert_eq!(s.section::<RecordProfile>(RECORDING).unwrap().unwrap(), rec);
        assert!(s.notes.is_empty(), "{:?}", s.notes);
    }

    #[test]
    fn deleting_a_collection_removes_its_obs_import_report() {
        let d = Dir::new("import-report");
        let (s, _) = open(&d.0, quiet());
        let id = s
            .new_collection("From OBS", &CanvasProfile::new(), false)
            .unwrap();
        let report = crate::obs_import::report_path(&d.0, &id);
        std::fs::create_dir_all(report.parent().unwrap()).unwrap();
        std::fs::write(&report, "kind = \"obs-import-report\"\n").unwrap();
        s.delete_collection(&id).unwrap();
        assert!(!report.exists());
        assert!(!s.collections().iter().any(|(c, _)| *c == id));
    }

    #[test]
    fn old_files_are_not_used_again_once_the_libraries_exist() {
        let d = Dir::new("no-remigrate");
        let mut rec = RecordProfile::new();
        rec.folder = d.0.join("videos-old");
        record_profile::save(&d.0, &rec).unwrap();
        let (s, _) = open(&d.0, quiet());
        s.flush();
        drop(s);
        // The user deletes the only profile: the next one is new, not the old file.
        std::fs::remove_file(d.0.join("profiles").join("default.toml")).unwrap();
        let (s, _) = open(&d.0, quiet());
        assert!(s.section::<RecordProfile>(RECORDING).unwrap().is_none());
    }

    /// ADR-0111: the with-main choice is kept in the output profile across a restart.
    #[test]
    fn the_vertical_output_choice_is_saved_with_the_profile() {
        use crate::vertical_outputs::{SECTION, VerticalFlags};
        use rbs_api::types::OutputKind;
        let d = Dir::new("vertical-flags");
        let (mut s, _) = open(&d.0, quiet());
        let off = VerticalFlags::default().set(OutputKind::Record, false);
        s.set_section(SECTION, &off).unwrap();
        s.flush();
        drop(s);
        let (s, _) = open(&d.0, quiet());
        assert_eq!(VerticalFlags::from_section(s.section(SECTION)), off);
    }

    #[test]
    fn changes_are_saved_and_a_second_app_is_read_only() {
        let d = Dir::new("save");
        let (mut s, mut col) = open(&d.0, quiet());
        let mut rec = RecordProfile::new();
        rec.folder = d.0.join("videos-new");
        s.set_section(RECORDING, &rec).unwrap();
        let saver = s.collection_saver().unwrap();
        let canvas = col.canvases().next().unwrap().id;
        col.rename_canvas(canvas, "Horizontal").unwrap();
        for _ in 0..5 {
            saver.save(&col);
        }

        // A second app while the first runs: loads, saves nothing.
        let (mut other, seen) = open(&d.0, quiet());
        assert!(!other.writable());
        assert!(other.collection_saver().is_none());
        assert!(other.set_section(RECORDING, &rec).is_err());
        assert_eq!(other.notes.len(), 1, "{:?}", other.notes);
        let _ = seen;
        drop(other);

        s.flush();
        drop(s);
        let (s, loaded) = open(&d.0, quiet());
        assert_eq!(loaded, col);
        assert_eq!(s.section::<RecordProfile>(RECORDING).unwrap().unwrap(), rec);
    }

    fn collection_job() -> Job {
        Job::Collection(EntryId::parse("c").unwrap(), Box::default())
    }

    /// A held save, as the writer sees it: waits until due, then not at all; never
    /// while a job is queued behind it, a flush waits or the writer stops (G-03).
    #[test]
    fn only_a_lone_collection_save_is_held_until_due() {
        let now = Instant::now();
        let mut q = Queue {
            due: Some(now + COLLECTION_DELAY),
            ..Queue::default()
        };
        q.jobs.push_back(collection_job());
        assert_eq!(q.hold(now), Some(COLLECTION_DELAY));
        assert_eq!(q.hold(now + COLLECTION_DELAY), None);
        q.jobs.push_back(Job::Current(Current::new(None, None)));
        assert_eq!(q.hold(now), None, "a job behind it writes it first");
        q.jobs.pop_back();
        q.hurry = true;
        assert_eq!(q.hold(now), None, "a flush writes it");
        q.hurry = false;
        q.stop = true;
        assert_eq!(q.hold(now), None, "closing writes it");
        q.stop = false;
        q.jobs.clear();
        q.jobs.push_back(Job::Current(Current::new(None, None)));
        assert_eq!(q.hold(now), None, "other jobs never wait");
    }

    /// Changes in a burst move the due time, up to the longest delay after the first.
    #[test]
    fn a_burst_of_saves_is_due_after_the_last_change_within_a_bound() {
        let d = Dir::new("burst");
        let data = UserData::new(&d.0);
        let lock = data.try_lock().unwrap().unwrap();
        let saver = Saver::start_with(data, lock, quiet(), Duration::from_secs(3600)).unwrap();
        saver.shared.push(collection_job());
        let first = saver.shared.queue.lock().unwrap().due.unwrap();
        saver.shared.push(collection_job());
        let q = saver.shared.queue.lock().unwrap();
        assert_eq!(q.jobs.len(), 1, "the newer save replaced the waiting one");
        let since = q.since.unwrap();
        // With a delay longer than the bound, the bound is the delay itself.
        assert!(q.due.unwrap() >= first);
        assert!(q.due.unwrap() <= since + Duration::from_secs(3600));
    }

    /// A held save is written by a flush at once, not after its delay.
    #[test]
    fn a_flush_writes_a_held_collection_save_at_once() {
        let d = Dir::new("held");
        let data = UserData::new(&d.0);
        let lock = data.try_lock().unwrap().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let on_error: OnError = Arc::new(move |why| sink.lock().unwrap().push(why));
        let saver = Saver::start_with(data, lock, on_error, Duration::from_secs(3600)).unwrap();
        let id = EntryId::parse("held").unwrap();
        Names::set(&saver.shared.names.collections, &id, "Held");
        saver
            .shared
            .push(Job::Collection(id.clone(), Box::default()));
        saver.flush();
        // The entry was never created, so the write that ran reports that: it ran
        // within the flush, an hour before its delay ended.
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert!(seen[0].contains("does not exist"), "{seen:?}");
    }

    /// A wait for one entry passes a held save of another one, and writes its own.
    #[test]
    fn a_flush_of_one_entry_skips_saves_of_others() {
        let d = Dir::new("entry");
        let data = UserData::new(&d.0);
        let lock = data.try_lock().unwrap().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let on_error: OnError = Arc::new(move |why| sink.lock().unwrap().push(why));
        let saver = Saver::start_with(data, lock, on_error, Duration::from_secs(3600)).unwrap();
        let held = EntryId::parse("held").unwrap();
        let other = EntryId::parse("other").unwrap();
        Names::set(&saver.shared.names.collections, &held, "Held");
        saver
            .shared
            .push(Job::Collection(held.clone(), Box::default()));
        // Nothing of `other` waits: returns with the held save still queued.
        saver.flush_entry(&Key::Collection(other));
        assert_eq!(saver.shared.queue.lock().unwrap().jobs.len(), 1);
        assert!(seen.lock().unwrap().is_empty());
        // A wait for the held entry writes it at once (it was never created, so the
        // write reports that).
        saver.flush_entry(&Key::Collection(held));
        assert!(saver.shared.queue.lock().unwrap().jobs.is_empty());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert!(seen[0].contains("does not exist"), "{seen:?}");
    }

    #[test]
    fn a_task_is_waited_for_by_any_entry() {
        let k = Key::Collection(EntryId::parse("a").unwrap());
        assert!(Key::Run.touches(&k));
        assert!(k.touches(&k));
        assert!(!Key::Current.touches(&k));
        assert!(!Key::Profile(EntryId::parse("a").unwrap()).touches(&k));
    }

    #[test]
    fn a_collection_that_does_not_load_is_kept_and_replaced() {
        let d = Dir::new("broken");
        let (s, _) = open(&d.0, quiet());
        let path = d.0.join("scenes").join("default.toml");
        s.flush();
        drop(s);
        let broken = "format = 1\nkind = \"scene-collection\"\nname = \"Default\"\ntypo = 1\n";
        std::fs::write(&path, broken).unwrap();
        let (s, col) = open(&d.0, quiet());
        assert!(
            s.notes
                .iter()
                .any(|n| n.english().contains("could not be loaded"))
        );
        assert_eq!(col.canvases().count(), 1);
        s.collection_saver().unwrap().save(&col);
        s.flush();
        assert_eq!(
            std::fs::read_to_string(d.0.join("scenes").join("default.toml.unreadable.bak"))
                .unwrap(),
            broken
        );
    }

    #[test]
    fn failed_saves_are_reported() {
        let d = Dir::new("fail");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let (s, col) = open(&d.0, Arc::new(move |why| sink.lock().unwrap().push(why)));
        s.flush();
        // A directory where the file should be: the save fails.
        let path = d.0.join("scenes").join("default.toml");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(&path).unwrap();
        s.collection_saver().unwrap().save(&col);
        s.flush();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].contains("could not be saved"), "{seen:?}");
    }

    /// A collection file a newer RBS wrote: never overwritten, so every save of it
    /// fails until the file changes (a stand-in for a file another program holds).
    const NEWER: &str = "format = 9999\nkind = \"scene-collection\"\nname = \"Kept\"\n";

    /// A writer over a library with the collection "Kept", whose failed saves wait
    /// `retry` before their next try; returns its id, its file and what was reported.
    fn kept(
        d: &Dir,
        retry: Duration,
    ) -> (Saver, EntryId, std::path::PathBuf, Arc<Mutex<Vec<String>>>) {
        let data = UserData::new(&d.0);
        let lock = data.try_lock().unwrap().unwrap();
        let lib = data.scene_collections();
        let id = lib.create(&lock, "Kept", &SceneCollection::new()).unwrap();
        let path = lib.path(&id);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let on_error: OnError = Arc::new(move |why| sink.lock().unwrap().push(why));
        let saver =
            Saver::start_retrying(data, lock, on_error, Duration::from_secs(3600), retry).unwrap();
        Names::set(&saver.shared.names.collections, &id, "Kept");
        (saver, id, path, seen)
    }

    fn load_kept(d: &Dir, id: &EntryId) -> SceneCollection {
        UserData::new(&d.0)
            .scene_collections()
            .load(id)
            .unwrap()
            .document
    }

    /// A failed save is kept (S-08): a flush tries it again at once, not after its
    /// wait, and returns when it fails again; the failure is reported once; when the
    /// file can be written, a flush writes the newest state with no further change.
    #[test]
    fn a_failed_save_is_kept_and_a_flush_tries_it_again() {
        let d = Dir::new("retry-flush");
        let (saver, id, path, seen) = kept(&d, Duration::from_secs(3600));
        let good = std::fs::read(&path).unwrap();
        std::fs::write(&path, NEWER).unwrap();
        let newest = starter_collection(&CanvasProfile::default());
        saver
            .shared
            .push(Job::Collection(id.clone(), Box::new(newest.clone())));
        saver.flush();
        assert_eq!(saver.shared.queue.lock().unwrap().retries.len(), 1);
        // Fails again: the flush returns, the save stays kept, nothing new is reported.
        saver.flush();
        assert_eq!(saver.shared.queue.lock().unwrap().retries.len(), 1);
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1, "{seen:?}");
            assert!(seen[0].contains("could not be saved"), "{seen:?}");
        }
        // The file can be written again: the flush writes it an hour before its wait ends.
        std::fs::write(&path, &good).unwrap();
        saver.flush();
        assert!(saver.shared.queue.lock().unwrap().retries.is_empty());
        assert_eq!(load_kept(&d, &id), newest);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    /// A kept failed save is tried again on its own after its wait: no change, flush
    /// or close is needed for the newest state to reach the disk (S-08).
    #[test]
    fn a_failed_save_is_written_later_without_another_change() {
        let d = Dir::new("retry-later");
        let (saver, id, path, seen) = kept(&d, Duration::from_millis(1));
        let good = std::fs::read(&path).unwrap();
        std::fs::write(&path, NEWER).unwrap();
        let newest = starter_collection(&CanvasProfile::default());
        saver
            .shared
            .push(Job::Collection(id.clone(), Box::new(newest.clone())));
        saver.flush();
        // The queue is held while the file is put back, so no try runs meanwhile.
        let mut q = saver.shared.queue.lock().unwrap();
        while q.busy.is_some() {
            q = saver.shared.changed.wait(q).unwrap();
        }
        assert_eq!(q.retries.len(), 1);
        std::fs::write(&path, &good).unwrap();
        // Hang guard only (twice the longest wait between tries): a passing run waits
        // a few milliseconds.
        let guard = Instant::now() + 2 * RETRY_MAX_WAIT;
        while !q.retries.is_empty() || q.busy.is_some() {
            let left = guard.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the kept save was not tried again");
            q = saver.shared.changed.wait_timeout(q, left).unwrap().0;
        }
        drop(q);
        assert_eq!(load_kept(&d, &id), newest);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    /// A newer save of the entry replaces a kept failed one: the older state is never
    /// written after it (S-08).
    #[test]
    fn a_newer_save_replaces_a_kept_failed_one() {
        let d = Dir::new("retry-replaced");
        let (saver, id, path, seen) = kept(&d, Duration::from_secs(3600));
        let good = std::fs::read(&path).unwrap();
        std::fs::write(&path, NEWER).unwrap();
        let older = starter_collection(&CanvasProfile::default());
        saver
            .shared
            .push(Job::Collection(id.clone(), Box::new(older.clone())));
        saver.flush();
        let mut newer = older.clone();
        let canvas = newer.canvases().next().unwrap().id;
        newer.rename_canvas(canvas, "Horizontal").unwrap();
        saver
            .shared
            .push(Job::Collection(id.clone(), Box::new(newer.clone())));
        // The writer may already have tried the newer save (and kept it): only the
        // older one must be gone.
        let stale = |q: &Queue| {
            q.retries
                .iter()
                .any(|r| matches!(&r.job, Job::Collection(_, c) if **c != newer))
        };
        assert!(!stale(&saver.shared.queue.lock().unwrap()));
        std::fs::write(&path, &good).unwrap();
        saver.flush();
        // Closing writes nothing older after it.
        drop(saver);
        assert_eq!(load_kept(&d, &id), newer);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_rename_applies_to_saves_after_it_only() {
        let d = Dir::new("rename");
        let (mut s, mut col) = open(&d.0, quiet());
        let saver = s.collection_saver().unwrap();
        let canvas = col.canvases().next().unwrap().id;
        col.rename_canvas(canvas, "Before").unwrap();
        saver.save(&col);
        s.rename_collection("  Show  ").unwrap();
        assert_eq!(s.collection_name, "Show");
        col.rename_canvas(canvas, "After").unwrap();
        saver.save(&col);
        s.flush();
        let (name, saved) = s.load_collection(&s.collection_id.clone()).unwrap();
        assert_eq!(name, "Show");
        assert_eq!(saved, col);
        // Names are unique ignoring case.
        let other = s
            .new_collection("Other", &CanvasProfile::new(), false)
            .unwrap();
        assert_ne!(other, s.collection_id);
        assert!(s.rename_collection("other").is_err());
        assert_eq!(s.collection_name, "Show");
    }

    #[test]
    fn output_profiles_are_made_switched_and_deleted() {
        let d = Dir::new("profiles");
        let (mut s, _) = open(&d.0, quiet());
        let mut rec = RecordProfile::new();
        rec.folder = d.0.join("videos-a");
        s.set_section(RECORDING, &rec).unwrap();
        let first = s.profile_id.clone();

        let copy = s.new_profile("Copy", true).unwrap();
        let fresh = s.new_profile("Fresh", false).unwrap();
        s.switch_profile(&copy).unwrap();
        assert_eq!(s.profile_name, "Copy");
        assert_eq!(s.section::<RecordProfile>(RECORDING).unwrap().unwrap(), rec);
        s.switch_profile(&fresh).unwrap();
        assert!(s.section::<RecordProfile>(RECORDING).unwrap().is_none());
        assert_eq!(s.profiles().len(), 3);

        assert!(s.delete_profile(&fresh).is_err(), "the one in use stays");
        s.delete_profile(&first).unwrap();
        let names: Vec<_> = s.profiles().into_iter().map(|(_, n)| n).collect();
        assert_eq!(names, ["Copy", "Fresh"]);
        // The choice is saved: the next start uses it.
        s.flush();
        drop(s);
        let (s, _) = open(&d.0, quiet());
        assert_eq!(s.profile_id, fresh);
        // A new profile never gets the deleted one's id (its stream key is gone).
        assert!(s.new_profile(DEFAULT_NAME, false).unwrap() != first);
    }

    #[test]
    fn a_read_only_app_does_not_change_the_libraries() {
        let d = Dir::new("read-only-library");
        let (s, _) = open(&d.0, quiet());
        let (mut other, _) = open(&d.0, quiet());
        assert!(!other.writable());
        assert!(other.new_profile("New", false).is_err());
        assert!(other.rename_profile("New").is_err());
        assert_eq!(other.profile_name, DEFAULT_NAME);
        drop(s);
    }

    #[test]
    fn an_exported_profile_leaves_this_computer_out_and_imports_with_a_new_name() {
        let d = Dir::new("export");
        let (mut s, _) = open(&d.0, quiet());
        let mut rec = RecordProfile::new();
        rec.folder = d.0.join("my-videos");
        rec.video_kbps = 12_000;
        s.set_section(RECORDING, &rec).unwrap();
        let mut st = StreamProfile::new();
        st.server = "rtmp://127.0.0.1/live".into();
        st.key_saved = true;
        s.set_section(STREAM, &st).unwrap();
        // The vertical canvas's sections are scrubbed the same way.
        let mut vrec = rec.clone();
        vrec.folder = d.0.join("my-shorts");
        s.set_section(RECORDING_VERTICAL, &vrec).unwrap();
        s.set_section(STREAM_VERTICAL, &st).unwrap();
        let file = d.0.join("shared.toml");
        s.export_profile(&file).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("my-videos"), "{text}");
        assert!(!text.contains("my-shorts"), "{text}");

        assert_eq!(s.import_profile(&file).unwrap(), "Default 2");
        let (id, _) = s
            .profiles()
            .into_iter()
            .find(|(_, n)| n == "Default 2")
            .unwrap();
        s.switch_profile(&id).unwrap();
        let got: RecordProfile = s.section(RECORDING).unwrap().unwrap();
        assert_eq!(got.video_kbps, 12_000);
        assert_eq!(got.folder, RecordProfile::new().folder);
        let got: StreamProfile = s.section(STREAM).unwrap().unwrap();
        assert_eq!(got.server, st.server);
        assert!(!got.key_saved);
        let got: StreamProfile = s.section(STREAM_VERTICAL).unwrap().unwrap();
        assert!(!got.key_saved);
        let got: RecordProfile = s.section(RECORDING_VERTICAL).unwrap().unwrap();
        assert_eq!(got.folder, RecordProfile::new().folder);

        // A scene collection goes out and comes back whole.
        let col_file = d.0.join("show.toml");
        s.export_collection(&col_file).unwrap();
        assert_eq!(s.import_collection(&col_file).unwrap(), "Default 2");
    }
}
