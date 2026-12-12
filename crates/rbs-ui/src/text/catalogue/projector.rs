//! Projectors.

messages! {
    #[doc = "The projector could not be replaced while a Program update is pending."]
    projector_projector_replaced_while_program_update = "projector.projector-replaced-while-program-update": "The projector could not be replaced while a Program update is pending.";
    #[doc = "The projector did not start. {why}"]
    projector_not_started = "projector.not-started": "The projector did not start. {why}", why: Message;
    #[doc = "The projector stopped: {detail}."]
    projector_stopped = "projector.stopped": "The projector stopped: {detail}.", detail: Detail;
}
