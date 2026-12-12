//! The replay buffer.

messages! {
    #[doc = "A clip is being cut already."]
    replay_clip_being_cut_already = "replay.clip-being-cut-already": "A clip is being cut already.";
    #[doc = "The clip folder must be a full path."]
    replay_clip_folder_must_full_path = "replay.clip-folder-must-full-path": "The clip folder must be a full path.";
    #[doc = "Clips are being written already; try again in a moment."]
    replay_clips_being_written_already_try = "replay.clips-being-written-already-try": "Clips are being written already; try again in a moment.";
    #[doc = "The length is {length_secs} s; it must be {min_length_secs} to {max_length_secs} seconds."]
    replay_length_s_must_seconds = "replay.length-s-must-seconds": "The length is {length_secs} s; it must be {min_length_secs} to {max_length_secs} seconds.", length_secs: Detail, min_length_secs: Detail, max_length_secs: Detail;
    #[doc = "The memory limit is {memory_mib} MiB; it must be {min_memory_mib} to {max_memory_mib}."]
    replay_memory_limit_mib_must = "replay.memory-limit-mib-must": "The memory limit is {memory_mib} MiB; it must be {min_memory_mib} to {max_memory_mib}.", memory_mib: Detail, min_memory_mib: Detail, max_memory_mib: Detail;
    #[doc = "The replay buffer is not armed."]
    replay_replay_buffer_armed = "replay.replay-buffer-armed": "The replay buffer is not armed.";
    #[doc = "The replay buffer stopped."]
    replay_replay_buffer_stopped = "replay.replay-buffer-stopped": "The replay buffer stopped.";
    #[doc = "The replay buffer did not start: {e}"]
    replay_replay_buffer_did_start = "replay.replay-buffer-did-start": "The replay buffer did not start: {e}", e: Detail;
    #[doc = "Cannot make the folder {folder}: {e}"]
    replay_make_folder = "replay.make-folder": "Cannot make the folder {folder}: {e}", folder: Detail, e: Detail;
}
