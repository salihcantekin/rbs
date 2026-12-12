//! The host's picture limit and the sharing side's picture info on the check channel
//! (ADR-0244 decisions 1, 2 and 6).

use super::*;
use crate::compact::{CheckExchange, OnAir, PictureInfo, PictureLimit};
use ring::rand::SystemRandom;

const LIMIT: PictureLimit = PictureLimit {
    width: 1280,
    height: 720,
    fps: 30,
};

const INFO: PictureInfo = PictureInfo {
    width: 1280,
    height: 720,
    fps_num: 30,
    fps_den: 1,
    kbps: 2500,
};

#[test]
fn the_limit_arrives_before_either_side_confirms_and_the_info_after_the_sharer_does() {
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, false, false, true);
    w.engine(h).set_picture_limit(Some(LIMIT));
    w.engine(a).set_picture_info(Some(INFO));
    connect(&mut w, a, h);
    w.run(Duration::from_millis(200));
    // Sent once the host's check exchange has a result, before anyone confirms.
    assert_eq!(w.engine(a).peer_picture_limit(), Some(LIMIT));
    assert_eq!(
        w.engine(h).peer_picture_info(),
        None,
        "the sharer is not confirmed"
    );
    w.engine(a).confirm().unwrap();
    w.run(Duration::from_millis(200));
    assert_eq!(w.engine(h).peer_picture_info(), Some(INFO));
    // Each side reads only the other's message.
    assert_eq!(w.engine(h).peer_picture_limit(), None);
    assert_eq!(w.engine(a).peer_picture_info(), None);
}

#[test]
fn a_message_in_the_same_input_as_the_exchanges_last_one_is_not_lost() {
    let mut w = World::new();
    let (a, h) = pair_as(&mut w, false, false, true);
    connect(&mut w, a, h);
    w.run(Duration::from_millis(200));
    // A finished exchange still held, as between its last message and the clean-up.
    let rng = SystemRandom::new();
    let id = SessionId::new([5; 16]).unwrap();
    let mut x = CheckExchange::new(true, id, [1; 32], [2; 32], &rng);
    let mut y = CheckExchange::new(false, id, [1; 32], [2; 32], &rng);
    for _ in 0..4 {
        while let Some(m) = y.take_outgoing() {
            x.receive(&m);
        }
        while let Some(m) = x.take_outgoing() {
            y.receive(&m);
        }
    }
    assert!(x.result().is_some());
    let now = w.now;
    w.engine(a)
        .deliver_after_finished_check_for_test(x, &LIMIT.message(), now);
    assert_eq!(w.engine(a).peer_picture_limit(), Some(LIMIT));
    let mut x = CheckExchange::new(true, id, [1; 32], [2; 32], &rng);
    let mut y = CheckExchange::new(false, id, [1; 32], [2; 32], &rng);
    for _ in 0..4 {
        while let Some(m) = y.take_outgoing() {
            x.receive(&m);
        }
        while let Some(m) = x.take_outgoing() {
            y.receive(&m);
        }
    }
    w.engine(a)
        .deliver_after_finished_check_for_test(x, &OnAir::Live.message(), now);
    assert_eq!(w.engine(a).peer_on_air(), Some(OnAir::Live));
}
