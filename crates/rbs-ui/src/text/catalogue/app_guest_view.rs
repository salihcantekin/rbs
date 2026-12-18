//! Guest pairing page titles, hints, badges and failure reasons.

messages! {
    /// Gr expired.
    app_gr_expired = "app-guest-view.reason.expired": "The code ran out of time. Start again to get new codes.";
    /// Gr no public.
    app_gr_no_public = "app-guest-view.reason.no-public": "No public address was found. Check the network, or share on the same local network.";
    /// Gr unreachable.
    app_gr_unreachable = "app-guest-view.reason.unreachable": "The two computers could not reach each other. A strict network can block this; try another network.";
    /// Gr disconnected.
    app_gr_disconnected = "app-guest-view.reason.disconnected": "The connection was lost. Start again to get new codes.";
    /// Gr return feed.
    app_gr_return_feed = "app-guest-view.reason.return-feed": "Sharing a program that contains a guest needs a return mix, which comes later.";
    /// Gr limits.
    app_gr_limits = "app-guest-view.reason.limits": "No more guests or shares can run now. Stop one first.";
    /// Gr wrong session.
    app_gr_wrong_session = "app-guest-view.reason.wrong-session": "That code belongs to another invite.";
    /// Gr not a code.
    app_gr_not_a_code = "app-guest-view.reason.not-a-code": "That is not a guest code. Paste the whole code.";
    /// Gr damaged.
    app_gr_damaged = "app-guest-view.reason.damaged": "The code is damaged. Copy it again, all of it.";
    /// Gr newer.
    app_gr_newer = "app-guest-view.reason.newer": "This code is from a newer RBS. Update this RBS.";
    /// Gr transport.
    app_gr_transport = "app-guest-view.reason.transport": "This code uses a connection type this RBS does not have.";
    /// Gr wrong kind.
    app_gr_wrong_kind = "app-guest-view.reason.wrong-kind": "That is an invite where an answer is needed, or the other way round.";
    /// Gr output failed.
    app_gr_output_failed = "app-guest-view.reason.output-failed": "The share could not start sending. Start again.";
    /// Gr wrong number.
    app_gr_wrong_number = "app-guest-view.reason.wrong-number": "That number is wrong. Check it with your guest.";
    /// Gr no share.
    app_gr_no_share = "app-guest-view.reason.no-share": "No share with that number was found on this network. Check the number, and that both computers are on the same network.";
    /// Gr several.
    app_gr_several = "app-guest-view.reason.several": "Several shares answered. Ask the guest to stop the others, then try again.";
    /// Gr attacked.
    app_gr_attacked = "app-guest-view.reason.attacked": "Too many wrong numbers, so the share stopped. Share again, or share over the internet.";
    /// Gr retired.
    app_gr_retired = "app-guest-view.reason.retired": "The number was replaced after wrong tries. Use the new one.";
    /// Gr no encoder.
    app_gr_no_encoder = "app-guest-view.reason.no-encoder": "There is no free encoder for a share now. Stop an output first.";
    /// Gr failed.
    app_gr_failed = "app-guest-view.reason.failed": "The pairing failed. Start again to get new codes.";
    /// Gt share.
    app_gt_share = "app-guest-view.view.gt-share": "Share program";
    /// Gt guest.
    app_gt_guest = "app-guest-view.view.gt-guest": "Guest";
    /// Gt add guest.
    app_gt_add_guest = "app-guest-view.view.gt-add-guest": "Add guest";
    /// Gt sharing.
    app_gt_sharing = "app-guest-view.view.gt-sharing": "Sharing";
    /// Gt compare.
    app_gt_compare = "app-guest-view.view.gt-compare": "Compare the check phrase";
    /// Gh share.
    app_gh_share = "app-guest-view.view.gh-share": "Send your program to another RBS over a direct connection.";
    /// Gh host invite.
    app_gh_host_invite = "app-guest-view.view.gh-host-invite": "Paste the invite code your guest sent you.";
    /// Gh host answer.
    app_gh_host_answer = "app-guest-view.view.gh-host-answer": "Send this answer code to your guest.";
    /// Gh compare share.
    app_gh_compare_share = "app-guest-view.view.gh-compare-share": "Connected. Nothing is shared yet.";
    /// Gh compare host.
    app_gh_compare_host = "app-guest-view.view.gh-compare-host": "Connected. The guest stays hidden until you confirm.";
    /// Gh live share.
    app_gh_live_share = "app-guest-view.view.gh-live-share": "Your program is going to the other RBS.";
    /// Gh live host.
    app_gh_live_host = "app-guest-view.view.gh-live-host": "The guest is connected.";
    /// Gh number.
    app_gh_number = "app-guest-view.view.gh-number": "Tell the other person this number. They type it in Add guest.";
    /// Gh looking.
    app_gh_looking = "app-guest-view.view.gh-looking": "Looking for the share on this network.";
    /// Gh type number.
    app_gh_type_number = "app-guest-view.view.gh-type-number": "Type the number the guest sees in Share program, or paste their invite code.";
    /// Gb preparing.
    app_gb_preparing = "app-guest-view.view.gb-preparing": "Preparing…";
    /// Gb waiting answer.
    app_gb_waiting_answer = "app-guest-view.view.gb-waiting-answer": "Waiting for answer";
    /// Gb connecting.
    app_gb_connecting = "app-guest-view.view.gb-connecting": "Connecting…";
    /// Gb not verified.
    app_gb_not_verified = "app-guest-view.view.gb-not-verified": "Not verified";
    /// Gb connected.
    app_gb_connected = "app-guest-view.view.gb-connected": "Connected";
    /// Gb failed.
    app_gb_failed = "app-guest-view.view.gb-failed": "Failed";
    /// Gb closed.
    app_gb_closed = "app-guest-view.view.gb-closed": "Closed";
    /// Gb waiting guest.
    app_gb_waiting_guest = "app-guest-view.view.gb-waiting-guest": "Waiting for the guest";
    /// Gb looking.
    app_gb_looking = "app-guest-view.view.gb-looking": "Looking for the share…";
    /// Gb compare.
    app_gb_compare = "app-guest-view.view.gb-compare": "Waiting for you to compare the check phrase";
}
