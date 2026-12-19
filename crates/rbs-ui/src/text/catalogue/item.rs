//! Items in a scene.

messages! {
    #[doc = "Align and distribute are for source items, not nested scenes."]
    item_align_distribute_source_items_nested = "item.align-distribute-source-items-nested": "Align and distribute are for source items, not nested scenes.";
    #[doc = "Aligning to the selection needs at least two items, and to the canvas one."]
    item_aligning_selection_needs_least_two = "item.aligning-selection-needs-least-two": "Aligning to the selection needs at least two items, and to the canvas one.";
    #[doc = "Chrome is off."]
    item_chrome_off = "item.chrome-off": "Chrome is off.";
    #[doc = "Distributing needs at least three items."]
    item_distributing_needs_least_three_items = "item.distributing-needs-least-three-items": "Distributing needs at least three items.";
    #[doc = "Give either a direction or a place to move to."]
    item_give_either_direction_place_move = "item.give-either-direction-place-move": "Give either a direction or a place to move to.";
    #[doc = "Give exactly one of insets, a preset or a zoom."]
    item_give_exactly_one_insets_preset = "item.give-exactly-one-insets-preset": "Give exactly one of insets, a preset or a zoom.";
    #[doc = "Give a part to change."]
    item_give_part_change = "item.give-part-change": "Give a part to change.";
    #[doc = "Give scope with insets or a preset, or source_part and scene_part, not both."]
    item_give_scope_insets_preset_source = "item.give-scope-insets-preset-source": "Give scope with insets or a preset, or source_part and scene_part, not both.";
    #[doc = "Give a scope, or source_part and scene_part."]
    item_give_scope_source_part_scene = "item.give-scope-source-part-scene": "Give a scope, or source_part and scene_part.";
    #[doc = "Global sources are not on the vertical canvas yet."]
    item_global_sources_vertical_canvas_yet = "item.global-sources-vertical-canvas-yet": "Global sources are not on the vertical canvas yet.";
    #[doc = "Item {id} has no picture."]
    item_item_has_picture = "item.item-has-picture": "Item {id} has no picture.", id: Detail;
    #[doc = "The item is locked. Unlock it to change its transform."]
    item_item_locked_unlock_change_transform = "item.item-locked-unlock-change-transform": "The item is locked. Unlock it to change its transform.";
    #[doc = "An item is locked. Unlock it to move it."]
    item_item_locked_unlock_move = "item.item-locked-unlock-move": "An item is locked. Unlock it to move it.";
    #[doc = "An item is named twice."]
    item_item_named_twice = "item.item-named-twice": "An item is named twice.";
    #[doc = "Item {id} is not in the scene this canvas edits."]
    item_item_scene_canvas_edits = "item.item-scene-canvas-edits": "Item {id} is not in the scene this canvas edits.", id: Detail;
    #[doc = "At most {max_items} items can be arranged at once."]
    item_most_items_arranged_once = "item.most-items-arranged-once": "At most {max_items} items can be arranged at once.", max_items: Detail;
    #[doc = "Only a display source can hide the taskbar or Dock."]
    item_only_display_source_hide_taskbar = "item.only-display-source-hide-taskbar": "Only a display source can hide the taskbar or Dock.";
    #[doc = "The picture or the canvas is empty."]
    item_picture_canvas_empty = "item.picture-canvas-empty": "The picture or the canvas is empty.";
    #[doc = "The picture is empty."]
    item_picture_empty = "item.picture-empty": "The picture is empty.";
    #[doc = "Position and size must be numbers, and the size cannot be 0."]
    item_position_size_must_numbers_size = "item.position-size-must-numbers-size": "Position and size must be numbers, and the size cannot be 0.";
    #[doc = "A preset is not accepted in scene_part. Send insets."]
    item_preset_accepted_scene_part_send = "item.preset-accepted-scene-part-send": "A preset is not accepted in scene_part. Send insets.";
    #[doc = "The region leaves no picture."]
    item_region_leaves_picture = "item.region-leaves-picture": "The region leaves no picture.";
    #[doc = "A sound source has no picture."]
    item_sound_source_has_picture = "item.sound-source-has-picture": "A sound source has no picture.";
    #[doc = "This source does not scroll on that canvas."]
    item_source_does_scroll_canvas = "item.source-does-scroll-canvas": "This source does not scroll on that canvas.";
    #[doc = "This source has no picture yet, so its size is not known."]
    item_source_has_picture_yet_so = "item.source-has-picture-yet-so": "This source has no picture yet, so its size is not known.";
    #[doc = "This source has no picture yet, so its crop cannot keep the scale."]
    item_source_has_picture_yet_so_2 = "item.source-has-picture-yet-so-2": "This source has no picture yet, so its crop cannot keep the scale.";
    #[doc = "This source is not in the scene any more."]
    item_source_scene_any_more = "item.source-scene-any-more": "This source is not in the scene any more.";
    #[doc = "This source is not on a scene a canvas shows, so its scroll is not running."]
    item_source_scene_canvas_shows_so = "item.source-scene-canvas-shows-so": "This source is not on a scene a canvas shows, so its scroll is not running.";
    #[doc = "There is no item {id}."]
    item_there_item = "item.there-item": "There is no item {id}.", id: Detail;
    #[doc = "The vertical canvas shows another scene: its sources are edited while it shows the scene on air outside studio mode."]
    item_vertical_canvas_shows_another_scene = "item.vertical-canvas-shows-another-scene": "The vertical canvas shows another scene: its sources are edited while it shows the scene on air outside studio mode.";
    /// A crop or Visible area that leaves no picture.
    item_no_area = "item.no-area": "The crop must leave at least one pixel of the picture in each direction.";
    /// Corner radius, border width or gradient angle out of range.
    item_style_numbers = "item.style-numbers": "Corner radius and border width must be numbers, not below 0, and a border must be wider than 0 with a gradient angle from -360 to 360.";
    /// Scroll settings out of range.
    item_scroll_numbers = "item.scroll-numbers": "Scroll speed must be 1 to 4000, gap 0 to 16384, edge fade 0 to 2048 and ramp 0 to 5000 ms.";
    #[doc = "radius is only for shape \"rectangle\""]
    item_radius_only_shape_rectangle = "item.radius-only-shape-rectangle": "radius is only for shape \"rectangle\"";
    #[doc = "colour {c} is not #rrggbb or #rrggbbaa"]
    item_colour_rrggbb_rrggbbaa = "item.colour-rrggbb-rrggbbaa": "colour {c} is not #rrggbb or #rrggbbaa", c: Detail;
    #[doc = "duration_ms must be at most {max_glide_ms}."]
    item_duration_ms_must_most = "item.duration-ms-must-most": "duration_ms must be at most {max_glide_ms}.", max_glide_ms: Detail;
    #[doc = "no item {item}"]
    item_no_item = "item.no-item": "no item {item}", item: Int;
    #[doc = "crop is for source items, not nested scenes"]
    item_crop_source_items_nested_scenes = "item.crop-source-items-nested-scenes": "crop is for source items, not nested scenes";
    /// A border motion that is not slide or rotate.
    item_border_anim_values = "item.border-anim-values": "border anim is \"slide\" or \"rotate\", and anim_speed needs it";
    /// Border angle or motion without a second colour.
    item_border_needs_color2 = "item.border-needs-color2": "border angle, anim and anim_speed need color2 (a gradient)";
    /// A background motion that is not slide or rotate (ADR-0274).
    item_background_anim_values = "item.background-anim-values": "background anim is \"slide\" or \"rotate\", and anim_speed needs it";
    /// Background angle or motion without a second colour (ADR-0274).
    item_background_needs_color2 = "item.background-needs-color2": "background angle, anim and anim_speed need color2 (a gradient)";
    #[doc = "canvas, keep_scale and gesture are for the scene scope."]
    item_scene_scope_fields_only = "item.scene-scope-fields-only": "canvas, keep_scale and gesture are for the scene scope.";
    #[doc = "A zoom is not accepted in scene_part. Send insets."]
    item_zoom_accepted_scene_part_send = "item.zoom-accepted-scene-part-send": "A zoom is not accepted in scene_part. Send insets.";
    #[doc = "Item {item} does not place this source (ADR-0189)."]
    item_not_placing_source = "item.not-placing-source": "Item {item} does not place this source.", item: Int;
    #[doc = "Item {item} is not in the scene this edits (ADR-0189)."]
    item_not_in_edited_scene = "item.not-in-edited-scene": "Item {item} is not in the scene this edits.", item: Int;
    #[doc = "The picture size is not known yet, so it cannot be zoomed."]
    item_zoom_needs_picture = "item.zoom-needs-picture": "The picture size is not known yet, so it cannot be zoomed.";
}
