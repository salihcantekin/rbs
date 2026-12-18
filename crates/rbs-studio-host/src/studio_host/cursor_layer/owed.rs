//! Owed cursor layers and layers asked for by name (ADR-0247 decisions 9 and 11).
//!
//! An owed layer is found, not stored: a recording among the newest in the
//! recordings folder whose manifest's master names a cursor file that is still there
//! and that no `cursor-layer` entry lists ([`rbs_cursor_render::owed`]). The search
//! runs once on its own short-lived thread when Cursor as a separate track is on
//! (at start, since the window hands the saved section over then, or when it is
//! turned on); nothing looks while the feature is off (P13). `recording.render_cursor`
//! asks for one recording's layer, from the window's offer or any client.

use std::path::{Path, PathBuf};

use rbs_api::request::{CursorRenderQueued, RenderCursor};
use rbs_api::{ApiError, ErrorKind};
use rbs_core::log::Area;
use rbs_cursor_render::LayerJob;

use super::super::{Host, Msg, Update};
use super::{CursorLayerUpdate, LayerOrder, Queued, size_factor};

/// The most manifests the search reads: the newest ones by their change time. An
/// owed layer is the last take or one shortly before it (Quit anyway, a crash).
pub(crate) const SEARCH_LIMIT: usize = 30;

impl Host {
    /// Looks for owed layers once after the feature turned on, on a short-lived
    /// thread that reads the recordings folder; the answer comes back as a message.
    pub(in crate::studio_host) fn search_owed_cursor_layers(&mut self) {
        if self.cursor_layers.searched {
            return;
        }
        self.cursor_layers.searched = true;
        let folder = self.recording.profile.folder.clone();
        let inbox = std::sync::Weak::clone(&self.inbox);
        let spawned = std::thread::Builder::new()
            .name("rbs-cursor-owed".into())
            .spawn(move || {
                let owed = owed_in(&folder, SEARCH_LIMIT);
                if let Some(tx) = inbox.upgrade() {
                    let _ = tx.send(Msg::CursorLayersOwed(owed));
                }
            });
        if let Err(e) = spawned {
            rbs_core::warn!(Area::Record, "owed cursor layer search did not start: {e}");
        }
    }

    /// The feature was turned off: the offer goes, and the next turn on looks again.
    pub(in crate::studio_host) fn forget_owed_cursor_layers(&mut self, notify: &dyn Fn(Update)) {
        self.cursor_layers.searched = false;
        if !self.cursor_layers.owed.is_empty() {
            self.cursor_layers.owed.clear();
            notify(Update::CursorLayer(CursorLayerUpdate::Owed(Vec::new())));
        }
    }

    /// The search answered: offer what is not being made or asked for already.
    pub(in crate::studio_host) fn cursor_layers_owed(
        &mut self,
        found: Vec<(String, PathBuf)>,
        notify: &dyn Fn(Update),
    ) {
        let owed: Vec<String> = found
            .into_iter()
            .filter(|(_, out)| !self.cursor_layers.asked(out))
            .map(|(name, _)| name)
            .collect();
        if !owed.is_empty() {
            rbs_core::info!(Area::Record, "owed cursor layers found: {}", owed.len());
        }
        self.cursor_layers.owed = owed;
        notify(Update::CursorLayer(CursorLayerUpdate::Owed(
            self.cursor_layers.offer(),
        )));
    }

    /// `recording.render_cursor` (protocol 1.161): asks for a recording's layer.
    pub(in crate::studio_host) fn render_cursor(
        &mut self,
        p: &RenderCursor,
        notify: &dyn Fn(Update),
    ) -> Result<CursorRenderQueued, ApiError> {
        let size = match p.size {
            None => self.recording.cursor_layer_size,
            Some(s) if crate::record_profile::CURSOR_LAYER_SIZE_RANGE.contains(&s) => s,
            Some(_) => {
                return Err(ApiError::new(
                    ErrorKind::InvalidParams,
                    "size is a percent from 25 to 400",
                ));
            }
        };
        let (job, mut order) = self.layer_job(&p.recording)?;
        if self.cursor_layers.asked(&job.out) {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "this recording's cursor layer is already being made",
            ));
        }
        if !self.has_layer_muxer() {
            return Err(ApiError::new(
                ErrorKind::Failed,
                "this build cannot write a cursor layer (no MOV muxer for PNG)",
            ));
        }
        order.size = size_factor(size);
        let layer = job
            .out
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ahead = u32::try_from(
            self.cursor_layers.queue.len() + usize::from(self.cursor_layers.running.is_some()),
        )
        .unwrap_or(u32::MAX);
        let was_offered = self.cursor_layers.owed.contains(&p.recording);
        self.cursor_layers.owed.retain(|n| *n != p.recording);
        self.cursor_layers.queue.push_back(Queued {
            job,
            order,
            name: Some(p.recording.clone()),
        });
        if was_offered {
            notify(Update::CursorLayer(CursorLayerUpdate::Owed(
                self.cursor_layers.offer(),
            )));
        }
        self.next_cursor_layer(notify);
        Ok(CursorRenderQueued { layer, ahead })
    }

    /// The layer job and order of `recording` in the recordings folder: its
    /// manifest names a cursor file that is still there.
    fn layer_job(&self, recording: &str) -> Result<(LayerJob, LayerOrder), ApiError> {
        let (dir, manifest_name) = self.locate_recording(recording)?;
        let no_data = || {
            ApiError::new(
                ErrorKind::NotFound,
                "the recording has no cursor data: it was recorded without Cursor as a \
                 separate track, or its layer was made and the data removed",
            )
        };
        let manifest = read_manifest(&dir, &manifest_name).ok_or_else(no_data)?;
        let job = LayerJob::of(&dir, &manifest).map_err(|_| no_data())?;
        if !rbs_cursor_render::owed(&manifest) || !job.cursor_file.is_file() {
            return Err(no_data());
        }
        let order = LayerOrder {
            project: existing_project(&dir, &manifest_name),
            pause_markers: self.recording.profile.markers.pause_markers,
            dir,
            manifest_name,
            manifest,
            size: 1.0,
        };
        Ok((job, order))
    }
}

/// The recordings in `folder` whose layer is owed, newest first, as
/// `recording.render_cursor` names them (a take folder by its name, a plain take by
/// its manifest's name), with the layer file each would write. Reads at most `limit`
/// manifests.
pub(crate) fn owed_in(folder: &Path, limit: usize) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(std::time::SystemTime, String, PathBuf, String)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            let path = e.path();
            let (dir, manifest) = if path.is_dir() {
                let own = format!("{name}{}", rbs_manifest::FILE_SUFFIX);
                let m = [rbs_manifest::FOLDER_MANIFEST.to_owned(), own]
                    .into_iter()
                    .find(|m| path.join(m).is_file())?;
                (path, m)
            } else if name.ends_with(rbs_manifest::FILE_SUFFIX) {
                (folder.to_path_buf(), name.clone())
            } else {
                return None;
            };
            let changed = std::fs::metadata(dir.join(&manifest))
                .and_then(|m| m.modified())
                .ok()?;
            Some((changed, name, dir, manifest))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found
        .into_iter()
        .take(limit)
        .filter_map(|(_, name, dir, manifest)| {
            let m = read_manifest(&dir, &manifest)?;
            let job = LayerJob::of(&dir, &m).ok()?;
            (rbs_cursor_render::owed(&m) && job.cursor_file.is_file()).then_some((name, job.out))
        })
        .collect()
}

/// The manifest `name` in `dir`, when it is a readable manifest within the size cap.
fn read_manifest(dir: &Path, name: &str) -> Option<rbs_manifest::RecordingManifest> {
    let path = dir.join(name);
    if std::fs::metadata(&path).ok()?.len() > rbs_manifest::MAX_SIZE {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    rbs_manifest::RecordingManifest::from_toml(&text).ok()
}

/// The editor project format the take already has beside its manifest: an owed
/// layer writes it again with the layer's lane, as a new file beside the old one
/// (`project.export`'s naming).
fn existing_project(dir: &Path, manifest_name: &str) -> Option<rbs_project::Format> {
    let stem = manifest_name
        .strip_suffix(rbs_manifest::FILE_SUFFIX)
        .unwrap_or(manifest_name);
    let stem = if stem == "recording" {
        dir.file_name().and_then(|n| n.to_str()).unwrap_or(stem)
    } else {
        stem
    };
    [rbs_project::Format::Fcpxml, rbs_project::Format::Xmeml]
        .into_iter()
        .find(|f| dir.join(format!("{stem}.{}", f.extension())).is_file())
}

#[cfg(test)]
mod tests;
