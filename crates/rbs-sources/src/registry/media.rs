//! Media and sound file sources (ADR-0108, ADR-0277): their settings, probes and
//! instances. A child of `registry`, so it reads the registry's adapters.

use super::*;

impl SourceTypes {
    /// What a media or sound file source plays: its checked file, the adapters to try
    /// (best first) and how it plays (ADR-0108, ADR-0277 decision 1).
    fn media_play(&self, source: &Source, sound_only: bool) -> Result<MediaPlay, SourceError> {
        // The file is its identity and checked; the rest is read leniently
        // (ADR-0213 decision 4).
        crate::media_settings::check_media_path(&source.settings)?;
        text(&source.settings, keys::ADAPTER)?;
        let path_text = text(&source.settings, keys::PATH)?.ok_or(SourceError::InvalidSetting {
            key: keys::PATH,
            expected: "a local absolute path",
        })?;
        let v = crate::schema::read_logged(
            &source.type_id,
            &source.settings,
            rbs_core::log::Area::Engine,
        );
        let path =
            rbs_media_decode::accept_local_media_path(path_text).map_err(|error| match error {
                rbs_media_decode::PathError::Invalid(expected) => SourceError::InvalidSetting {
                    key: keys::PATH,
                    expected,
                },
                rbs_media_decode::PathError::Media(text) => SourceError::Media(text),
            })?;
        let named = text(&source.settings, keys::ADAPTER)?;
        let mut candidates = self.media_candidates(named);
        if sound_only {
            candidates.retain(|factory| self.opens_sound_only(factory.as_ref()));
        }
        if candidates.is_empty() {
            return Err(match named {
                Some(name) => SourceError::AdapterUnavailable(AdapterId::new(name)),
                None => SourceError::NoAdapter(source.type_id.clone()),
            });
        }
        let loop_playback = v.toggle(keys::LOOP).unwrap_or(true);
        // The return edge comes from the activity policy (ADR-0152 decision 6); the
        // old `restart_when_shown` key is mapped into it by the document upgrade and
        // the host.
        let restart = activity_traits(&source.type_id)
            .effective(Some(&source.activity))
            .on_return
            == Some(rbs_scene::activity::OnReturn::Restart);
        // An end at or before the start plays the whole file.
        let start = v
            .int(keys::START_MS)
            .and_then(|ms| u64::try_from(ms).ok())
            .map_or(Duration::ZERO, Duration::from_millis);
        let end = v
            .int(keys::END_MS)
            .and_then(|ms| u64::try_from(ms).ok())
            .map(Duration::from_millis)
            .filter(|end| *end > start);
        // An adapter that reads the file may take seconds to open it (a cloud
        // placeholder, a sleeping disk, a network drive): the probe and every open then
        // run on the source's worker thread and the control path never waits
        // (ADR-0108 decisions 3 and 7). Only when every candidate opens at once
        // (`media.open.instant`) does the probe run here and refuse the file now.
        let instant = candidates.iter().all(|factory| {
            self.media.capabilities(&factory.id()).is_some_and(|caps| {
                caps.get(&rbs_media_decode::caps::OPEN_INSTANT)
                    == Some(&CapabilityValue::Flag(true))
            })
        });
        Ok(MediaPlay {
            path,
            candidates,
            loop_playback,
            restart,
            range: (start, end),
            instant,
        })
    }

    /// Whether `factory` declares `media.decode.sound_only` (ADR-0277 decision 3).
    pub(super) fn opens_sound_only(
        &self,
        factory: &dyn rbs_media_decode::MediaDecoderFactory,
    ) -> bool {
        self.media.capabilities(&factory.id()).is_some_and(|caps| {
            caps.get(&rbs_media_decode::caps::SOUND_ONLY) == Some(&CapabilityValue::Flag(true))
        })
    }

    /// A sound file source (ADR-0277): the media worker in sound-only mode, one sound
    /// node and its control.
    pub(super) fn instantiate_audio_file(
        &self,
        source: &Source,
        ctx: &InstanceContext,
    ) -> Result<SourceInstance, SourceError> {
        let play = self.media_play(source, true)?;
        let first = play
            .candidates
            .first()
            .map(|factory| factory.id())
            .ok_or_else(|| SourceError::NoAdapter(source.type_id.clone()))?;
        let (candidates, adapter, probed) = if play.instant {
            let (factory, decoder) =
                probe_sound(&play.candidates, &play.path).map_err(|refusal| {
                    refusal.unwrap_or_else(|| SourceError::NoAdapter(source.type_id.clone()))
                })?;
            let id = factory.id();
            let decoder = factory.reusable_after_probe().then_some(decoder);
            (vec![factory], id, decoder)
        } else {
            (play.candidates, first, None)
        };
        let probing = !play.instant;
        let parts = rbs_nodes::media_sound_only(
            candidates,
            probing,
            play.path,
            play.loop_playback,
            play.restart,
            Arc::clone(&ctx.clock),
            ctx.audio,
        )
        .ok_or_else(|| SourceError::NoAdapter(source.type_id.clone()))?;
        if let Some(decoder) = probed
            && !parts.control.keep_probe_decoder(decoder)
        {
            rbs_core::debug!(
                rbs_core::log::Area::Engine,
                "media probe decoder not kept: {} already kept",
                rbs_nodes::MEDIA_MAX_SPARES
            );
        }
        let (start, end) = play.range;
        parts
            .control
            .set_range(start, end)
            .map_err(|_| SourceError::InvalidSetting {
                key: keys::END_MS,
                expected: "greater than start_ms",
            })?;
        Ok(SourceInstance::AudioFile(Box::new(AudioFileSource {
            sound: parts.sound,
            control: parts.control,
            adapter,
        })))
    }

    pub(super) fn instantiate_media(
        &self,
        source: &Source,
        ctx: &InstanceContext,
    ) -> Result<SourceInstance, SourceError> {
        let MediaPlay {
            path,
            candidates,
            loop_playback,
            restart,
            range: (start, end),
            instant,
        } = self.media_play(source, false)?;
        let (pair, adapter) = if instant {
            self.media_pair_probed(source, ctx, &candidates, path, loop_playback, restart)?
        } else {
            // Until the first run's probe chose one, the source names the adapter it
            // tries first; the studio shows the chosen one once it opened.
            let adapter = candidates
                .first()
                .map(|factory| factory.id())
                .ok_or_else(|| SourceError::NoAdapter(source.type_id.clone()))?;
            let pair = rbs_nodes::media_pair_probing(
                candidates,
                path,
                loop_playback,
                restart,
                Arc::clone(&ctx.clock),
                ctx.audio,
            );
            (pair, adapter)
        };
        // Plays when shown. A file the user adds while the studio runs stays stopped
        // until Play (owner, 2026-11-20): the studio holds that one, not every load.
        pair.control
            .set_range(start, end)
            .map_err(|_| SourceError::InvalidSetting {
                key: keys::END_MS,
                expected: "greater than start_ms",
            })?;
        let stats = pair.picture.stats();
        Ok(SourceInstance::Media(Box::new(MediaSource {
            picture: pair.picture,
            sound: pair.sound,
            control: pair.control,
            stats,
            adapter,
        })))
    }

    /// The probe on the calling thread, for candidates that all open at once
    /// (`media.open.instant`, ADR-0108 decision 3): the first adapter that opens the
    /// file and yields a picture wins; when all refuse, the most specific error is
    /// returned. Its decoder is kept for the first run when the adapter allows it
    /// (ADR-0218 decision 3), else dropped here.
    fn media_pair_probed(
        &self,
        source: &Source,
        ctx: &InstanceContext,
        candidates: &[Arc<dyn rbs_media_decode::MediaDecoderFactory>],
        path: std::path::PathBuf,
        loop_playback: bool,
        restart: bool,
    ) -> Result<(rbs_nodes::MediaPair, AdapterId), SourceError> {
        let mut refusal: Option<(u8, SourceError)> = None;
        let mut other_failure = false;
        let mut refused_alpha = Vec::new();
        let mut chosen = None;
        let mut probed = None;
        let mut opaque = false;
        let keep = rbs_media_decode::DecodeTarget::none().with_keep_alpha();
        for factory in candidates {
            match probe_media(factory.as_ref(), &path, &keep) {
                Ok(decoder) => {
                    chosen = Some(Arc::clone(factory));
                    probed = factory.reusable_after_probe().then_some(decoder);
                    break;
                }
                Err(refused) => {
                    other_failure |= refused.rank == 3;
                    if refused.alpha {
                        refused_alpha.push(Arc::clone(factory));
                    }
                    if refusal
                        .as_ref()
                        .is_none_or(|(best, _)| refused.rank < *best)
                    {
                        refusal = Some((refused.rank, refused.error));
                    }
                }
            }
        }
        // No adapter keeps the file's alpha: play it opaque with the first that
        // refused only the alpha, and keep no decoder for the first run (ADR-0280
        // decision 2).
        if chosen.is_none() {
            let plain = rbs_media_decode::DecodeTarget::none();
            for factory in &refused_alpha {
                if probe_media(factory.as_ref(), &path, &plain).is_ok() {
                    chosen = Some(Arc::clone(factory));
                    opaque = true;
                    break;
                }
            }
        }
        let Some(factory) = chosen else {
            return Err(match refusal {
                // A codec this build cannot play is a refused setting, unless another
                // adapter failed for a reason that may pass (ADR-0280 decision 3).
                Some((1, SourceError::Media(text))) => {
                    rbs_core::warn!(rbs_core::log::Area::Engine, "media file: {text}");
                    if other_failure {
                        SourceError::Media(text)
                    } else {
                        SourceError::InvalidSetting {
                            key: keys::PATH,
                            expected: rbs_nodes::MEDIA_NEEDS_DECODER,
                        }
                    }
                }
                Some((_, error)) => error,
                None => SourceError::NoAdapter(source.type_id.clone()),
            });
        };
        let pair = rbs_nodes::media_pair(
            factory.clone(),
            path,
            loop_playback,
            restart,
            Arc::clone(&ctx.clock),
            ctx.audio,
        );
        if opaque {
            pair.control.mark_opened_opaque();
        }
        if let Some(decoder) = probed {
            // At most a few are kept process-wide; past that it is dropped here.
            if !pair.control.keep_probe_decoder(decoder) {
                rbs_core::debug!(
                    rbs_core::log::Area::Engine,
                    "media probe decoder not kept: {} already kept",
                    rbs_nodes::MEDIA_MAX_SPARES
                );
            }
        }
        // The candidates after the chosen one, tried in order when it cannot keep
        // the file's alpha as the stinger (ADR-0140 decision 2).
        let after: Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>> = candidates
            .iter()
            .skip_while(|f| !Arc::ptr_eq(f, &factory))
            .skip(1)
            .cloned()
            .collect();
        if !after.is_empty() {
            pair.control.set_alpha_alternates(after);
        }
        Ok((pair, factory.id()))
    }
}

/// What [`SourceTypes::media_play`] read from a media or sound file source.
struct MediaPlay {
    path: std::path::PathBuf,
    candidates: Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>>,
    loop_playback: bool,
    restart: bool,
    range: (Duration, Option<Duration>),
    instant: bool,
}

/// A decoder factory and the decoder it opened, kept for the player.
type OpenedDecoder = (
    Arc<dyn rbs_media_decode::MediaDecoderFactory>,
    Box<dyn rbs_media_decode::MediaDecoder>,
);

/// The probe of a sound file on the calling thread (ADR-0277 decision 3), for
/// candidates that all open at once: the first that opens `path` sound-only and yields
/// a sound block wins. When all refuse, the most specific refusal (a file with no sound
/// first, then a named missing codec) is returned; `None` when there was no candidate.
fn probe_sound(
    candidates: &[Arc<dyn rbs_media_decode::MediaDecoderFactory>],
    path: &std::path::Path,
) -> Result<OpenedDecoder, Option<SourceError>> {
    use rbs_media_decode::{DecodeError, DecodeTarget};
    let no_sound = || SourceError::InvalidSetting {
        key: keys::PATH,
        expected: rbs_nodes::MEDIA_NEEDS_SOUND,
    };
    let refused = |error: DecodeError| match error {
        DecodeError::NoSound | DecodeError::NoPicture => (0, no_sound()),
        DecodeError::Unsupported(_) => (1, SourceError::Media(error.to_string())),
        _ => (2, SourceError::Media(error.to_string())),
    };
    let mut refusal: Option<(u8, SourceError)> = None;
    for factory in candidates {
        let opened = factory
            .open_for(path, &DecodeTarget::none().with_sound_only())
            .map_err(refused)
            .and_then(|mut decoder| match decoder.next_sound() {
                Ok(Some(_)) => Ok(decoder),
                Ok(None) => Err((0, no_sound())),
                Err(error) => Err(refused(error)),
            });
        match opened {
            Ok(decoder) => return Ok((Arc::clone(factory), decoder)),
            Err((rank, error)) => {
                if refusal.as_ref().is_none_or(|(best, _)| rank < *best) {
                    refusal = Some((rank, error));
                }
            }
        }
    }
    Err(refusal.map(|(_, error)| error))
}

/// A refused probe: a rank (lower is more specific: `InvalidSetting`, then a codec
/// with no decoder in this build, then a missing codec or alpha, then any other
/// failure, ADR-0280 decision 3), the error, and whether only the alpha was refused.
struct ProbeRefusal {
    rank: u8,
    error: SourceError,
    alpha: bool,
}

/// Opens `path` with `factory` for `target` and reads one picture. Returns the decoder,
/// which the caller keeps for the first run only when the factory allows it (ADR-0218
/// decision 3) and drops otherwise.
fn probe_media(
    factory: &dyn rbs_media_decode::MediaDecoderFactory,
    path: &std::path::Path,
    target: &rbs_media_decode::DecodeTarget,
) -> Result<Box<dyn rbs_media_decode::MediaDecoder>, ProbeRefusal> {
    use rbs_media_decode::DecodeError;
    let refused = |error: DecodeError| ProbeRefusal {
        rank: match error {
            DecodeError::CodecNotAvailable(_) => 1,
            DecodeError::Unsupported(_) | DecodeError::AlphaUnsupported => 2,
            _ => 3,
        },
        alpha: matches!(error, DecodeError::AlphaUnsupported),
        error: SourceError::Media(error.to_string()),
    };
    let no_picture = || ProbeRefusal {
        rank: 0,
        error: SourceError::InvalidSetting {
            key: keys::PATH,
            expected: rbs_nodes::MEDIA_NEEDS_PICTURE,
        },
        alpha: false,
    };
    let mut decoder = factory
        .open_for(path, target)
        .map_err(|error| match error {
            // A sound file: the Audio file source plays it (ADR-0277 decision 6).
            DecodeError::NoPicture => no_picture(),
            _ => refused(error),
        })?;
    let sample = decoder.next_picture().map_err(refused)?;
    let picture = sample.map(|sample| sample.picture).ok_or_else(no_picture)?;
    if let Some(why) =
        rbs_media_decode::refuse_picture(picture.width, picture.height, picture.system_bytes())
    {
        return Err(ProbeRefusal {
            rank: 0,
            error: SourceError::InvalidSetting {
                key: keys::WIDTH,
                expected: why.expected(),
            },
            alpha: false,
        });
    }
    Ok(decoder)
}
