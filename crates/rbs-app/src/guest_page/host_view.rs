//! The guest's Host view window: its title, which names it and says what the host
//! does with its picture (ADR-0208 rule 9), since the window has a title bar.

use rbs_api::request::{GuestHostOnAir, GuestShareRow};

/// What the host does with its program across the guest's shares: live wins over
/// recording; `None` while no share has said.
pub(super) fn host_air(shares: &[GuestShareRow]) -> Option<GuestHostOnAir> {
    use GuestHostOnAir as A;
    let all = shares.iter().filter_map(|r| r.host_on_air);
    all.max_by_key(|a| match a {
        A::None => 0,
        A::Recording => 1,
        A::Live => 2,
    })
}

/// The Host view's title: its name, and what the host does with the picture.
pub(super) fn host_view_title(on_air: Option<GuestHostOnAir>) -> String {
    let base = crate::projector::title(rbs_ui::projector::ProjectorCanvas::HostView);
    match super::host_air_text(on_air).as_str() {
        "" => base,
        air => format!("{base} · {}", air.trim_end_matches('.')),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(on_air: Option<GuestHostOnAir>) -> GuestShareRow {
        GuestShareRow {
            share: 1,
            state: rbs_api::request::GuestState::Live,
            mode: rbs_api::request::GuestShareMode::SameNetwork,
            phrase: None,
            reason: None,
            expires_at: None,
            canvas: rbs_api::types::OutputCanvas::Main,
            width: 1280,
            height: 720,
            bitrate_kbps: 2500,
            host_on_air: on_air,
            host_picture: true,
            path: None,
            fps_num: None,
            fps_den: None,
            host_limit: None,
            send_kbps: None,
        }
    }

    #[test]
    fn the_title_says_when_the_host_records_or_is_live() {
        assert_eq!(host_view_title(None), "Host view – RBS");
        assert_eq!(
            host_view_title(Some(GuestHostOnAir::None)),
            "Host view – RBS"
        );
        assert_eq!(
            host_view_title(Some(GuestHostOnAir::Recording)),
            "Host view – RBS · The host is recording"
        );
        assert_eq!(
            host_view_title(Some(GuestHostOnAir::Live)),
            "Host view – RBS · The host is live"
        );
    }

    #[test]
    fn live_wins_over_recording_across_shares() {
        assert_eq!(host_air(&[]), None);
        assert_eq!(host_air(&[row(None)]), None);
        let rows = [
            row(Some(GuestHostOnAir::Recording)),
            row(Some(GuestHostOnAir::Live)),
        ];
        assert_eq!(host_air(&rows), Some(GuestHostOnAir::Live));
        let rows = [
            row(Some(GuestHostOnAir::None)),
            row(Some(GuestHostOnAir::Recording)),
        ];
        assert_eq!(host_air(&rows), Some(GuestHostOnAir::Recording));
    }
}
