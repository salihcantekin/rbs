//! The guest share methods and topic (protocol 1.116, ADR-0139 decision 14).

use super::*;

pub(super) fn guest_requests() -> Vec<Request> {
    let share = GuestShareRef { share: 1 };
    [
        Command::Guest(GuestCommand::Share(GuestShare {
            mode: Some(GuestShareMode::Internet),
            lifetime_s: Some(600),
            check_phrase: Some(true),
            local_only: Some(false),
            canvas: None,
            video: Some(GuestShareVideo {
                width: 1280,
                height: 720,
                bitrate_kbps: 2500,
            }),
            max_short_side: Some(720),
        })),
        Command::Guest(GuestCommand::Share(GuestShare {
            canvas: Some(OutputCanvas::Vertical),
            video: Some(GuestShareVideo {
                width: 2160,
                height: 3840,
                bitrate_kbps: 25_000,
            }),
            ..GuestShare::default()
        })),
        Command::Guest(GuestCommand::ShareCode(share)),
        Command::Guest(GuestCommand::AcceptAnswer(GuestAcceptAnswer {
            share: 1,
            answer: "rbs-guest:1:AAAA".into(),
        })),
        Command::Guest(GuestCommand::Confirm(share)),
        Command::Guest(GuestCommand::Stop(share)),
        Command::Guest(GuestCommand::Status),
        Command::Guest(GuestCommand::SourceAdd(GuestSourceAdd {
            invite: "rbs-guest:1:AAAA".into(),
            number: None,
            scene: Some(2),
            name: Some("Guest".into()),
            check_phrase: Some(true),
            local_only: Some(false),
            jitter_ms: Some(150),
        })),
        Command::Guest(GuestCommand::SourcePair(GuestSourcePair {
            source: 3,
            invite: String::new(),
            number: Some("482913".into()),
        })),
        Command::Guest(GuestCommand::SourceAnswer(GuestSourceRef { source: 3 })),
        Command::Guest(GuestCommand::SourceConfirm(GuestSourceRef { source: 3 })),
        Command::Guest(GuestCommand::SourceDisconnect(GuestSourceRef { source: 3 })),
        Command::Guest(GuestCommand::SourceUse(GuestSourceUse {
            source: 3,
            with: 4,
        })),
        Command::Guest(GuestCommand::ReturnSet(GuestReturnSet {
            source: 3,
            sound: GuestReturnSound::Sources,
            sources: vec![5, 6],
            picture: None,
        })),
        Command::Guest(GuestCommand::ReturnSet(GuestReturnSet {
            source: 3,
            sound: GuestReturnSound::HostMic,
            sources: Vec::new(),
            picture: Some(GuestReturnPicture::Program),
        })),
        Command::Guest(GuestCommand::ReturnStatus),
        Command::Guest(GuestCommand::HostFeedSet(GuestHostFeedSet {
            headphones: Some(true),
            device: Some(String::new()),
            playout_ms: Some(80),
            window: Some(true),
        })),
    ]
    .into_iter()
    .map(Request::Command)
    .collect()
}

#[test]
fn guest_methods_have_their_wire_form_and_never_print_a_code() {
    let decode = |v: Value| match JsonCodec.decode(&v.to_string()).map(|m| m.request) {
        Ok(Request::Command(c)) => Ok(c),
        Ok(other) => panic!("not a command: {other:?}"),
        Err(e) => Err(e.error.kind),
    };
    let share = decode(json!({"jsonrpc": "2.0", "id": 1, "method": "guest.share"})).unwrap();
    assert_eq!(
        share,
        Command::Guest(GuestCommand::Share(GuestShare::default()))
    );
    assert!(
        decode(json!({"jsonrpc": "2.0", "id": 1, "method": "guest.share",
            "params": {"canvas": 1}}))
        .is_err(),
        "unknown keys are refused"
    );
    let answer = GuestAcceptAnswer {
        share: 2,
        answer: "rbs-guest:1:XYZZY".into(),
    };
    assert!(!format!("{answer:?}").contains("XYZZY"));
    let code = GuestCode {
        code: "rbs-guest:1:XYZZY".into(),
        share_number: None,
        expires_at: 5,
    };
    assert!(!format!("{code:?}").contains("XYZZY"));
    // Same network (1.119): only the share number, never printed.
    let number = GuestCode {
        code: String::new(),
        share_number: Some("482913".into()),
        expires_at: 5,
    };
    assert!(!format!("{number:?}").contains("482913"));
    assert_eq!(
        serde_json::to_value(&number).unwrap(),
        json!({"share_number": "482913", "expires_at": 5})
    );
    assert_eq!(
        GuestShare::default().mode,
        None,
        "absent: the server's default, same_network"
    );
    assert!(Command::Guest(GuestCommand::Share(GuestShare::default())).reaches_network());
    assert!(Command::Guest(GuestCommand::AcceptAnswer(answer)).reaches_network());
    assert!(!Command::Guest(GuestCommand::Status).reaches_network());
    let row = GuestShareRow {
        share: 1,
        state: GuestState::WaitingForAnswer,
        mode: GuestShareMode::SameNetwork,
        phrase: None,
        reason: None,
        expires_at: Some(9),
        canvas: OutputCanvas::Main,
        width: 1280,
        height: 720,
        bitrate_kbps: 2500,
        host_on_air: None,
        host_picture: false,
        path: None,
        fps_num: None,
        fps_den: None,
        host_limit: None,
        send_kbps: None,
    };
    assert_eq!(
        serde_json::to_value(&row).unwrap(),
        json!({"share": 1, "state": "waiting_for_answer", "mode": "same_network",
            "expires_at": 9, "canvas": "main", "width": 1280, "height": 720,
            "bitrate_kbps": 2500})
    );
    // 1.147: the rate sent, the host's limit and the send rate (ADR-0244).
    let live = GuestShareRow {
        state: GuestState::Live,
        fps_num: Some(30),
        fps_den: Some(1),
        host_limit: Some(GuestPictureLimit {
            width: 1920,
            height: 1080,
            fps: 30,
        }),
        send_kbps: Some(2400),
        expires_at: None,
        ..row
    };
    assert_eq!(
        serde_json::to_value(&live).unwrap(),
        json!({"share": 1, "state": "live", "mode": "same_network", "canvas": "main",
            "width": 1280, "height": 720, "bitrate_kbps": 2500, "fps_num": 30,
            "fps_den": 1, "host_limit": {"width": 1920, "height": 1080, "fps": 30},
            "send_kbps": 2400})
    );
    // `all` is not a canvas a share takes (ADR-0205 decision 7).
    assert!(serde_json::from_value::<GuestShare>(json!({"canvas": "all"})).is_err());
    // A 1.116 row without `mode` reads as an internet share.
    let old: GuestShareRow = serde_json::from_value(json!({"share": 1, "state": "live",
        "width": 1280, "height": 720, "bitrate_kbps": 2500}))
    .unwrap();
    assert_eq!(old.mode, GuestShareMode::Internet);
    assert_eq!(
        old.canvas,
        OutputCanvas::Main,
        "a 1.120 row is of the main canvas"
    );
}

#[test]
fn guest_source_methods_never_print_a_code_and_reach_the_network() {
    let add = GuestSourceAdd {
        invite: "rbs-guest:1:XYZZY".into(),
        ..GuestSourceAdd::default()
    };
    assert!(!format!("{add:?}").contains("XYZZY"));
    let pair = GuestSourcePair {
        source: 1,
        invite: "rbs-guest:1:XYZZY".into(),
        number: None,
    };
    assert!(!format!("{pair:?}").contains("XYZZY"));
    let by_number = GuestSourceAdd {
        number: Some("482913".into()),
        ..GuestSourceAdd::default()
    };
    assert!(!format!("{by_number:?}").contains("482913"));
    let answer = GuestAnswer {
        answer: "rbs-guest:1:XYZZY".into(),
        expires_at: 5,
    };
    assert!(!format!("{answer:?}").contains("XYZZY"));
    assert!(Command::Guest(GuestCommand::SourceAdd(add)).reaches_network());
    assert!(Command::Guest(GuestCommand::SourcePair(pair)).reaches_network());
    assert!(
        !Command::Guest(GuestCommand::SourceAnswer(GuestSourceRef { source: 1 })).reaches_network()
    );
    // A 1.116 status without `sources` still reads.
    let old: GuestStatus = serde_json::from_value(json!({"shares": []})).unwrap();
    assert!(old.sources.is_empty());
    assert_eq!(old.relay, None, "a 1.143 status has no relay");
    // 1.146: the relay state and the media path; unknown values read as `other`.
    let relay = GuestRelayStatus {
        state: GuestRelayState::NotReached,
        reason: Some("the relay refused the user name or password".into()),
    };
    assert_eq!(
        serde_json::to_value(&relay).unwrap(),
        json!({"state": "not_reached", "reason": "the relay refused the user name or password"})
    );
    assert_eq!(
        serde_json::from_value::<GuestPath>(json!("relayed")).unwrap(),
        GuestPath::Relayed
    );
    assert_eq!(
        serde_json::from_value::<GuestPath>(json!("tunnel")).unwrap(),
        GuestPath::Other
    );
    assert_eq!(
        serde_json::from_value::<GuestRelayState>(json!("busy")).unwrap(),
        GuestRelayState::Other
    );
    assert_eq!(
        serde_json::to_value(GuestSourceState::WaitingForGuest).unwrap(),
        json!("waiting_for_guest")
    );
}

#[test]
fn a_share_row_says_whether_the_host_records_or_streams_only_once_known() {
    // Protocol 1.139 (ADR-0208 rule 9): absent before the host said it.
    let mut row: GuestShareRow = serde_json::from_value(serde_json::json!({
        "share": 1, "state": "live", "mode": "internet", "canvas": "main",
        "width": 1280, "height": 720, "bitrate_kbps": 2500
    }))
    .unwrap();
    assert_eq!(row.host_on_air, None);
    assert!(
        serde_json::to_value(&row)
            .unwrap()
            .get("host_on_air")
            .is_none()
    );
    row.host_on_air = Some(GuestHostOnAir::Live);
    assert_eq!(serde_json::to_value(&row).unwrap()["host_on_air"], "live");
}
