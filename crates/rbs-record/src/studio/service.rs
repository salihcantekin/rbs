//! Control-thread service loop and runtime event handling for `Studio`.

use super::*;

impl Studio {
    /// Drives the engine's fault and recovery machinery and records what it sees: a
    /// bypassed source is marked in [`Studio::sources`] until it runs again; a studio
    /// node that fails for good sets [`Studio::failure`], a node of an output or of an
    /// encoder it uses [`Studio::output_failure`] of every output using it.
    /// Call it again after `wait` (at most about 100 ms).
    pub fn service(&mut self) -> Serviced {
        self.restart_browser_pages();
        // The pause release of paused or cued media (ADR-0108 decision 10).
        for control in self.media_controls.values() {
            control.service();
        }
        self.service_text();
        self.slideshows.service();
        let mut serviced = self.engine.service();
        let mut extra: Option<Duration> = None;
        // A live text on air wakes the control loop on its whole second.
        if let Some(due) = self.text.as_ref().and_then(TextWorker::next_due) {
            extra = Some(due);
            serviced.wait = Some(serviced.wait.map_or(due, |w| w.min(due)));
        }
        // A `Once` scroll wakes it when its picture leaves (ADR-0150 decision 11).
        if let Some(due) = self.service_scrolls() {
            extra = Some(extra.map_or(due, |e| e.min(due)));
            serviced.wait = Some(serviced.wait.map_or(due, |w| w.min(due)));
        }
        self.control_extra = extra;
        if self.step_transitions() {
            self.transition_done = true;
        }
        self.note_cursor_animation();
        if !self.hold_scenes.is_empty() {
            let failed: BTreeSet<NodeId> = serviced
                .events
                .iter()
                .filter_map(|(_, e)| match e {
                    RuntimeEvent::Failed { node, .. } => Some(*node),
                    _ => None,
                })
                .collect();
            if self.check_hold_scenes(&failed) {
                self.hold_fell_back = true;
            }
        }
        if !self.pending_takes.is_empty() {
            let engine = &mut self.engine;
            self.pending_takes.retain(|(a, _)| !take(engine, *a));
        }
        self.settle_owners();
        self.note_runtime_events(&serviced.events);
        serviced
    }

    /// Text and scroll deadlines from the last [`Studio::service`].
    pub fn control_extra(&self) -> Option<Duration> {
        self.control_extra
    }

    /// Binds the calling thread as the one a bypass unparks (ADR-0154).
    pub fn bind_control_thread(&self) {
        self.engine.bind_control_thread();
    }

    /// The cell command senders unpark.
    pub fn control_wake(&self) -> Arc<ControlWake> {
        self.engine.control_wake()
    }

    /// A bypass landed since the last engine collect. Do not park.
    pub fn bypass_pending(&self) -> bool {
        self.engine.bypass_pending()
    }

    /// Collects the engine after the host's last settle in this round. Notes runtime
    /// events that arrived since [`Studio::service`]. The returned wait is the engine's
    /// alone; text and scroll stay in [`Studio::control_extra`].
    pub fn collect_engine(&mut self) -> Option<Duration> {
        let serviced = self.engine.service();
        self.note_runtime_events(&serviced.events);
        serviced.wait
    }

    fn note_runtime_events(&mut self, events: &[(PartitionId, RuntimeEvent)]) {
        for (_, event) in events {
            match event {
                RuntimeEvent::Failed {
                    node,
                    cause,
                    retry_at,
                    ..
                } => {
                    if let Some(role) = self.essential.get(node) {
                        if retry_at.is_none() && self.failure.is_none() {
                            self.failure = Some(format!("{role}: {cause:?}"));
                        }
                    } else if let Some(role) = self.output_role(*node) {
                        // An encoder chain's node fails every output that uses it;
                        // an output node only its own (ADR-0047 decision 7).
                        if retry_at.is_none() {
                            // A native chain failed for good: later chains read back
                            // until the studio restarts (ADR-0147 decision 9).
                            if self.encoders.chains.video.iter().flatten().any(|c| {
                                c.owners.is_some()
                                    && (c.export.node == *node || c.encoder.node == *node)
                            }) {
                                self.encoders.native_off = true;
                            }
                            let users = self.users(*node);
                            for r in self
                                .outputs
                                .running
                                .iter_mut()
                                .filter(|r| users.contains(&r.id))
                            {
                                if r.failure.is_none() {
                                    r.failure = Some(format!("{role}: {cause:?}"));
                                }
                            }
                        }
                    } else if let Some(p) = self.canvases.pictures.iter_mut().find(|p| {
                        p.node == *node || p.normalise == Some(*node) || p.producer == Some(*node)
                    }) {
                        // Not essential (ADR-0125 decision 2): the owner removes it.
                        if retry_at.is_none() && p.failure.is_none() {
                            p.failure = Some(format!("{cause:?}"));
                        }
                    } else if self.is_main_picture(*node) {
                        // Not essential (ADR-0223 decision 5): the window says so.
                        self.picture_failure = Some(source_fault_message(cause));
                    } else if let Some(c) = self.camera.as_mut().filter(|c| c.node.node == *node) {
                        // Not essential: the studio and its outputs run on (ADR-0066).
                        c.failure = Some(source_fault_message(cause));
                    } else if let Some(m) = self.monitor.as_mut().filter(|m| m.node() == *node) {
                        // Not essential: the mix and the encoders never wait for the
                        // monitor (ADR-0097 decision 4).
                        m.failure = Some(source_fault_message(cause));
                    } else if let Some(d) = self.device_send_of(*node) {
                        // Not essential either (ADR-0246 decision 4).
                        d.failure = Some(source_fault_message(cause));
                    } else if let Some(e) = self.entries.iter_mut().find(|e| e.state.node == *node)
                    {
                        e.state.failed = Some(source_fault_message(cause));
                    }
                }
                RuntimeEvent::Restarted { node, .. } | RuntimeEvent::Recovered { node } => {
                    if let Some(c) = self.camera.as_mut().filter(|c| c.node.node == *node) {
                        c.failure = None;
                    }
                    if let Some(m) = self.monitor.as_mut().filter(|m| m.node() == *node) {
                        m.failure = None;
                    }
                    if let Some(d) = self.device_send_of(*node) {
                        d.failure = None;
                    }
                    if let Some(e) = self.entries.iter_mut().find(|e| e.state.node == *node) {
                        e.state.failed = None;
                    }
                }
                _ => {}
            }
        }
    }

    /// Why the studio cannot go on: its compositor, mixer, preview or sink failed for good.
    pub fn failure(&self) -> Option<String> {
        self.failure.clone()
    }
}
