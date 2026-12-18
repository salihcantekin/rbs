//! The process's input monitor on the source registry (ADR-0165): set by the
//! composition root, lent by the studio to pointer filters, and what the host serves
//! to filters (spec `video-filters.md`, "Pointer types").

use rbs_core::capability::CapabilityValue;

use crate::SourceTypes;

impl SourceTypes {
    /// Sets the process's input monitor (the composition root's, ADR-0165). Pointer
    /// filters are lent it; without one they pass their input through.
    pub fn set_input(&mut self, monitor: rbs_input::InputMonitor) {
        self.input = Some(monitor);
    }

    /// The monitor set with [`Self::set_input`].
    pub fn input(&self) -> Option<&rbs_input::InputMonitor> {
        self.input.as_ref()
    }

    /// Adds host services the composition root provides outside this registry, such as
    /// a person mask backend this computer can run (ADR-0179 decision 7). Every list
    /// that offers filter types (the app's Add filter, `filter.types`) reads
    /// [`Self::serves`], so they agree.
    pub fn add_serves(&mut self, needs: rbs_filters::Needs) {
        self.served = self.served.with(needs);
    }

    /// The host services filters get here (spec `video-filters.md`, "Pointer types"):
    /// the pointer when the monitor reports pointer positions and buttons, plus what
    /// the composition root added with [`Self::add_serves`].
    pub fn serves(&self) -> rbs_filters::Needs {
        self.pointer_serves().with(self.served)
    }

    fn pointer_serves(&self) -> rbs_filters::Needs {
        let Some(monitor) = &self.input else {
            return rbs_filters::Needs::NONE;
        };
        let caps = monitor.capabilities();
        let flag = |key: rbs_core::capability::CapabilityKey| {
            matches!(
                caps.get(&key),
                Some(rbs_core::capability::CapabilityValue::Flag(true))
            )
        };
        if flag(rbs_input::caps::POINTER) && flag(rbs_input::caps::BUTTONS) {
            rbs_filters::Needs::POINTER
        } else {
            rbs_filters::Needs::NONE
        }
    }

    /// Whether a source of `type_id` publishes a picture mapping (ADR-0165 decision
    /// 5): it is a capture type and one of its adapters declares `capture.mapping` for
    /// its target kind. Pointer filters draw only on such a source.
    pub fn publishes_mapping(&self, type_id: &rbs_graph::node::NodeTypeId) -> bool {
        let Some(crate::types::SourceClass::Capture(kind)) = crate::types::class_of(type_id) else {
            return false;
        };
        self.capture_candidates(kind).iter().any(|f| {
            matches!(
                self.capture_capabilities(&f.id()).and_then(|c| c.get(&rbs_capture::caps::MAPPING)),
                Some(rbs_core::capability::CapabilityValue::Set(kinds))
                    if kinds.iter().any(|k| k == kind.as_str())
            )
        })
    }

    /// The input monitor's answer for Input monitoring (ADR-0165 decision 7); none
    /// for another kind or without a monitor.
    pub(crate) fn input_answer(
        &self,
        kind: crate::permissions::PermissionKind,
    ) -> Option<crate::permissions::AdapterAnswer> {
        let monitor = self.input_for(kind)?;
        let caps = monitor.capabilities();
        let flag = |key| matches!(caps.get(&key), Some(CapabilityValue::Flag(true)));
        Some(crate::permissions::AdapterAnswer {
            answer: monitor.permission().into(),
            has_permission: flag(rbs_input::caps::PERMISSION),
            can_prompt: flag(rbs_input::caps::PERMISSION_PROMPT),
            restart: flag(rbs_input::caps::PERMISSION_RESTART),
            consent_per_pick: false,
        })
    }

    /// The monitor to ask when Input monitoring is requested: one that was not asked
    /// yet and can prompt.
    pub(crate) fn input_request(
        &self,
        kind: crate::permissions::PermissionKind,
    ) -> Option<rbs_input::InputMonitor> {
        let answer = self.input_answer(kind)?;
        (answer.can_prompt && answer.answer == crate::permissions::Answer::NotDetermined)
            .then(|| self.input_for(kind).cloned())
            .flatten()
    }

    fn input_for(
        &self,
        kind: crate::permissions::PermissionKind,
    ) -> Option<&rbs_input::InputMonitor> {
        (kind == crate::permissions::PermissionKind::InputMonitoring)
            .then_some(self.input.as_ref())
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use rbs_filters::Needs;

    use crate::SourceTypes;

    /// A person mask backend the composition root reports is served, so `filter.types`
    /// lists Background removal as the app's Add filter does (ADR-0179 decision 7).
    #[test]
    fn services_the_composition_root_adds_are_served() {
        let mut types = SourceTypes::new();
        assert_eq!(types.serves(), Needs::NONE);
        types.add_serves(Needs::PERSON_MASK);
        assert!(types.serves().contains(Needs::PERSON_MASK));
        assert!(
            !types.serves().contains(Needs::POINTER),
            "no input monitor set"
        );
    }
}
