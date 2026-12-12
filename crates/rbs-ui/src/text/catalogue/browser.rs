//! Browser sources.

messages! {
    #[doc = "That page is gone."]
    browser_page_gone = "browser.page-gone": "That page is gone.";
    #[doc = "Two pages can be interacted with at a time. Close one first."]
    browser_two_pages_interacted_time_close = "browser.two-pages-interacted-time-close": "Two pages can be interacted with at a time. Close one first.";
    #[doc = "The Interact window has no picture of the page: {e}"]
    browser_interact_window_has_picture_page = "browser.interact-window-has-picture-page": "The Interact window has no picture of the page: {e}", e: Detail;
    #[doc = "No random id could be made for the profile: {detail}."]
    browser_no_random_id = "browser.no-random-id": "No random id could be made for the profile: {detail}.", detail: Detail;
}
