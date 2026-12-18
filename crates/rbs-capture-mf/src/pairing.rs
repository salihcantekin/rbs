//! Which audio input belongs with a camera (ADR-0096 decision 5), the
//! platform-neutral half.
//!
//! Windows groups the functions of one physical device (a USB capture card's video and
//! its HDMI sound, a webcam and its microphone) under one *container id*. A camera's
//! own microphone is the one active capture endpoint whose container is the camera's.
//! Built-in devices share the machine's own container, so that container pairs nothing:
//! a laptop's camera is not "with" every built-in input. Two endpoints in the camera's
//! container are ambiguous and pair nothing either. The name of a device is never used.

/// The container id Windows gives every device built into the machine
/// (`{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`).
pub(crate) const MACHINE_CONTAINER: u128 = 0x0000_0000_0000_0000_ffff_ffff_ffff_ffff;

/// The endpoint id of the one audio input in `camera`'s container, if exactly one is.
/// `endpoints` are (endpoint id, its container id when the OS told it).
pub(crate) fn paired_endpoint(
    camera: Option<u128>,
    endpoints: &[(String, Option<u128>)],
) -> Option<&str> {
    let camera = camera.filter(|c| *c != 0 && *c != MACHINE_CONTAINER)?;
    let mut same = endpoints
        .iter()
        .filter(|(_, container)| *container == Some(camera))
        .map(|(id, _)| id.as_str());
    let first = same.next()?;
    same.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAM_LINK: u128 = 0x5c2f_7a10_1c3e_4b8a_9d00_1122_3344_5566;
    const BRIO: u128 = 0x7d41_0000_aaaa_bbbb_cccc_dddd_eeee_ffff;

    fn endpoints() -> Vec<(String, Option<u128>)> {
        vec![
            (
                "capture:{0.0.1.00000000}.{built-in}".into(),
                Some(MACHINE_CONTAINER),
            ),
            ("capture:{0.0.1.00000000}.{hdmi}".into(), Some(CAM_LINK)),
            ("capture:{0.0.1.00000000}.{usb-mic}".into(), None),
        ]
    }

    #[test]
    fn a_capture_card_pairs_with_the_input_in_its_container() {
        // The SC-PC case: Cam Link 4K and "HDMI (Cam Link 4K)" are one device.
        assert_eq!(
            paired_endpoint(Some(CAM_LINK), &endpoints()),
            Some("capture:{0.0.1.00000000}.{hdmi}")
        );
    }

    #[test]
    fn a_camera_with_no_input_in_its_container_pairs_nothing() {
        assert_eq!(paired_endpoint(Some(BRIO), &endpoints()), None);
        assert_eq!(paired_endpoint(None, &endpoints()), None);
    }

    #[test]
    fn the_machine_container_and_the_nil_id_pair_nothing() {
        assert_eq!(paired_endpoint(Some(MACHINE_CONTAINER), &endpoints()), None);
        let nil = vec![("capture:a".to_owned(), Some(0))];
        assert_eq!(paired_endpoint(Some(0), &nil), None);
    }

    #[test]
    fn two_inputs_in_the_camera_container_are_ambiguous() {
        let mut list = endpoints();
        list.push(("capture:{0.0.1.00000000}.{line}".into(), Some(CAM_LINK)));
        assert_eq!(paired_endpoint(Some(CAM_LINK), &list), None);
    }
}
