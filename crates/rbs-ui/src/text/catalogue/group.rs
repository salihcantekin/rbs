//! Groups.

messages! {
    #[doc = "This canvas edits another scene, so the group cannot be placed here."]
    group_canvas_edits_another_scene_so = "group.canvas-edits-another-scene-so": "This canvas edits another scene, so the group cannot be placed here.";
    #[doc = "Every hidden member needs a show duration. Nothing was shown."]
    group_every_hidden_member_needs_show = "group.every-hidden-member-needs-show": "Every hidden member needs a show duration. Nothing was shown.";
    #[doc = "A group box needs finite values and a positive size."]
    group_group_box_needs_finite_values = "group.group-box-needs-finite-values": "A group box needs finite values and a positive size.";
    #[doc = "The group has no picture to place."]
    group_group_has_picture_place = "group.group-has-picture-place": "The group has no picture to place.";
    #[doc = "The group has no Scroll on this canvas."]
    group_group_has_scroll_canvas = "group.group-has-scroll-canvas": "The group has no Scroll on this canvas.";
    #[doc = "The group has no valid picture area."]
    group_group_has_valid_picture_area = "group.group-has-valid-picture-area": "The group has no valid picture area.";
    #[doc = "A group needs a name."]
    group_group_needs_name = "group.group-needs-name": "A group needs a name.";
    #[doc = "The group's members changed. Read the group again."]
    group_group_s_members_changed_read = "group.group-s-members-changed-read": "The group's members changed. Read the group again.";
    #[doc = "The group's Scroll is not running."]
    group_group_s_scroll_running = "group.group-s-scroll-running": "The group's Scroll is not running.";
    #[doc = "The group is too large to scroll: at most {max_group_pixels} pixels and {max} on a side."]
    group_group_too_large_scroll_most = "group.group-too-large-scroll-most": "The group is too large to scroll: at most {max_group_pixels} pixels and {max} on a side.", max_group_pixels: Detail, max: Int;
    #[doc = "A live group action takes no gesture."]
    group_live_group_action_takes_gesture = "group.live-group-action-takes-gesture": "A live group action takes no gesture.";
    #[doc = "A group opacity is 0 to 1."]
    group_opacity_range = "group.opacity-range": "A group opacity is 0 to 1.";
    #[doc = "A member has no picture, so the group cannot scroll."]
    group_member_has_picture_so_group = "group.member-has-picture-so-group": "A member has no picture, so the group cannot scroll.";
    #[doc = "A member is locked. Unlock it to move the group."]
    group_member_locked_unlock_move_group = "group.member-locked-unlock-move-group": "A member is locked. Unlock it to move the group.";
    #[doc = "Name the group's members."]
    group_name_group_s_members = "group.name-group-s-members": "Name the group's members.";
    #[doc = "The new group is unavailable."]
    group_new_group_unavailable = "group.new-group-unavailable": "The new group is unavailable.";
    #[doc = "A group turns by -360 to 360 degrees."]
    group_rotate_range = "group.rotate-range": "A group turns by -360 to 360 degrees.";
    #[doc = "A show duration is 1 to 600000 milliseconds."]
    group_show_duration_1_600000_milliseconds = "group.show-duration-1-600000-milliseconds": "A show duration is 1 to 600000 milliseconds.";
    #[doc = "A group has either Show and hide or Scroll, not both. Turn the other off first."]
    group_style_or_scroll = "group.style-or-scroll": "A group has either Show and hide or Scroll, not both. Turn the other off first.";
    #[doc = "There is no group {group}."]
    group_there_group = "group.there-group": "There is no group {group}.", group: Int;
    #[doc = "There is no item {id}."]
    group_there_item = "group.there-item": "There is no item {id}.", id: Int;
    #[doc = "There is no scene {scene}."]
    group_there_scene = "group.there-scene": "There is no scene {scene}.", scene: Int;
}
