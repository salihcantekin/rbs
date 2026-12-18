//! Sentences of the Automation panel (rbs-app `automation_panel`).

messages! {
    /// The panel's title row while the action limit paused automation.
    app_paused_by_limit = "app-automation.paused-by-limit": "Paused: too many actions in a short time";
    /// The panel's title row while automation is paused.
    app_paused = "app-automation.paused": "Paused";
    /// The panel's title row with no rules.
    app_on = "app-automation.on": "Automation on";
    /// The panel's title row with rules.
    app_on_rules = "app-automation.on-rules": "Automation on · {n} rule" / "Automation on · {n} rules", n: Count;
    /// A rule's last run failed.
    app_failed = "app-automation.failed": "Failed: {why}", why: Detail;
    /// A rule's last firing was skipped.
    app_skipped = "app-automation.skipped": "Skipped: {why}", why: Message;
    /// A rule last ran.
    app_ran = "app-automation.ran": "Ran {when}", when: Message;
    /// Why a rule was skipped: cooldown.
    app_skip_cooldown = "app-automation.skip-cooldown": "it waits out its cooldown";
    /// Why a rule was skipped: still running.
    app_skip_running = "app-automation.skip-running": "its last run had not finished";
    /// Why a rule was skipped: live.
    app_skip_live = "app-automation.skip-live": "it does not run while live";
    /// Why a rule was skipped: manual hold.
    app_skip_manual_hold = "app-automation.skip-manual-hold": "a scene was just changed by hand";
    /// Why a rule was skipped: conditions.
    app_skip_conditions = "app-automation.skip-conditions": "its conditions were not met";
    /// Why a rule was skipped: priority.
    app_skip_priority = "app-automation.skip-priority": "a rule with a higher priority ran";
    /// Why a rule was skipped: chain limit.
    app_skip_chain = "app-automation.skip-chain": "too many rules set each other off";
    /// A time ago: under a minute.
    app_ago_now = "app-automation.ago-now": "just now";
    /// A time ago in minutes.
    app_ago_min = "app-automation.ago-min": "{n} min ago", n: Int;
    /// A time ago in hours.
    app_ago_hours = "app-automation.ago-hours": "{n} h ago", n: Int;
    /// A time ago: one day.
    app_ago_day = "app-automation.ago-day": "1 day ago";
    /// A time ago in days.
    app_ago_days = "app-automation.ago-days": "{n} days ago", n: Int;
    /// A rule's summary: trigger and one action.
    app_summary = "app-automation.summary": "{when}, {action}", when: Message, action: Message;
    /// A rule's summary: trigger, first action and the count of the rest.
    app_summary_more = "app-automation.summary-more": "{when}, {action} and {n} more", when: Message, action: Message, n: Int;
    /// A name that is gone: a scene.
    app_missing_scene = "app-automation.missing-scene": "a missing scene";
    /// A name that is gone: a source.
    app_missing_source = "app-automation.missing-source": "a missing source";
    /// An item whose source is not known.
    app_unknown_source = "app-automation.unknown-source": "a source";
    /// A scene that is not named.
    app_a_scene = "app-automation.a-scene": "a scene";
    /// An app that is not named.
    app_an_app = "app-automation.an-app": "an app";
    /// Trigger: run by hand.
    app_when_manual = "app-automation.when-manual": "When run by hand";
    /// Trigger: an app leaves the front.
    app_when_app_leaves = "app-automation.when-app-leaves": "When {app} leaves the front", app: Name;
    /// Trigger: an app comes to the front.
    app_when_app_comes = "app-automation.when-app-comes": "When {app} comes to the front", app: Name;
    /// Trigger: a source goes quiet.
    app_when_quiet = "app-automation.when-quiet": "When {source} goes quiet", source: Name;
    /// Trigger: a source is heard.
    app_when_heard = "app-automation.when-heard": "When {source} is heard", source: Name;
    /// Trigger: the stream starts.
    app_when_stream_starts = "app-automation.when-stream-starts": "When the stream starts";
    /// Trigger: the stream ends.
    app_when_stream_ends = "app-automation.when-stream-ends": "When the stream ends";
    /// Trigger: recording starts.
    app_when_recording_starts = "app-automation.when-recording-starts": "When recording starts";
    /// Trigger: recording stops.
    app_when_recording_stops = "app-automation.when-recording-stops": "When recording stops";
    /// Trigger: a scene goes on air.
    app_when_scene_on_air = "app-automation.when-scene-on-air": "When {scene} goes on air", scene: Name;
    /// Trigger: the scene on air changes.
    app_when_program_changes = "app-automation.when-program-changes": "When the scene on air changes";
    /// Trigger: a transition to a scene ends.
    app_when_transition_to_ends = "app-automation.when-transition-to-ends": "When a transition to {scene} ends", scene: Name;
    /// Trigger: a transition ends.
    app_when_transition_ends = "app-automation.when-transition-ends": "When a transition ends";
    /// Trigger: a media source ends.
    app_when_media_ends = "app-automation.when-media-ends": "When {source} ends", source: Name;
    /// Trigger of a type this window does not know.
    app_when_other = "app-automation.when-other": "When {trigger} fires", trigger: Detail;
    /// Trigger: a scene has been on air for a while.
    app_when_on_air_for = "app-automation.when-on-air-for": "When {scene} has been on air for {duration}", scene: Name, duration: Message;
    /// Trigger: at a time on some days.
    app_when_at_days = "app-automation.when-at-days": "At {at} on {days}", at: Detail, days: Detail;
    /// Trigger: every day at a time.
    app_when_every_day = "app-automation.when-every-day": "Every day at {at}", at: Detail;
    /// A length: seconds.
    app_len_s = "app-automation.len-s": "{s} s", s: Int;
    /// A length: minutes.
    app_len_min = "app-automation.len-min": "{m} min", m: Int;
    /// A length: minutes and seconds.
    app_len_min_s = "app-automation.len-min-s": "{m} min {s} s", m: Int, s: Int;
    /// A length: hours.
    app_len_h = "app-automation.len-h": "{h} h", h: Int;
    /// A length: hours and minutes.
    app_len_h_min = "app-automation.len-h-min": "{h} h {m} min", h: Int, m: Int;
    /// Action: switch scene.
    app_do_switch = "app-automation.do-switch": "switch to {scene}", scene: Name;
    /// Action: start recording.
    app_do_record_start = "app-automation.do-record-start": "start recording";
    /// Action: stop recording.
    app_do_record_stop = "app-automation.do-record-stop": "stop recording";
    /// Action: go live.
    app_do_go_live = "app-automation.do-go-live": "go live";
    /// Action: end the stream.
    app_do_end_stream = "app-automation.do-end-stream": "end the stream";
    /// Action: save a replay.
    app_do_save_replay = "app-automation.do-save-replay": "save a replay";
    /// Action: unmute a source.
    app_do_unmute = "app-automation.do-unmute": "unmute {source}", source: Name;
    /// Action: mute a source.
    app_do_mute = "app-automation.do-mute": "mute {source}", source: Name;
    /// Action: hide an item.
    app_do_hide = "app-automation.do-hide": "hide {item}", item: Name;
    /// Action: show an item.
    app_do_show = "app-automation.do-show": "show {item}", item: Name;
    /// Action of a method this window does not know.
    app_do_other = "app-automation.do-other": "run {method}", method: Detail;
}
