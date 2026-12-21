//! Studio-allocated shared memory for a browser panel's page (ADR-0278 decision 11):
//! the browser process of a panel's tree writes the address of a pop-up the page
//! opened with a user gesture, which the studio hands to the system browser, and the
//! site (scheme, host and port) of the page it shows, which the panel's title row
//! names when it differs from the saved address's.
//!
//! A dedicated section, not the helper's standard error: every engine child process
//! shares that pipe, so a page's renderer could write to it. Only the browser process
//! opens this section by name (sandboxed renderers cannot).
//!
//! ```text
//! offset  size  field
//! 0       4     magic "RBSP" (0x5053_4252, little-endian u32)
//! 4       4     layout version (2)
//! 8       4     pop-up sequence: the helper adds one after it wrote an address (release)
//! 12      4     length of the pop-up address in bytes, at most MAX_ADDRESS
//! 16      4     site sequence, as the pop-up one
//! 20      4     length of the site in bytes, at most MAX_SITE
//! 24      2048  the pop-up address's UTF-8 bytes
//! 2072    320   the site's UTF-8 bytes
//! ```
//!
//! One text of each kind at a time: a newer one replaces an unread one. The helper
//! never waits. The studio copies the bytes with a raw copy, reads the sequence
//! again, and drops a copy the helper changed meanwhile; it checks the length and the
//! text itself, and the caller checks the text (the helper is untrusted).

use std::io;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::os;

/// `RBSP`.
pub const POPUP_MAGIC: u32 = 0x5053_4252;
/// Layout version.
pub const POPUP_VERSION: u32 = 2;
/// The longest address the section carries, in bytes.
pub const MAX_ADDRESS: usize = 2048;
/// The longest site (`scheme://host[:port]`) the section carries, in bytes.
pub const MAX_SITE: usize = 320;
const BYTES: usize = 24;
const SECTION: usize = BYTES + MAX_ADDRESS + MAX_SITE;

/// One text area of the section: its sequence and length words, where its bytes
/// start and how many it holds at most.
#[derive(Clone, Copy)]
struct Area {
    sequence: usize,
    length: usize,
    start: usize,
    max: usize,
}

const POPUP: Area = Area {
    sequence: 8,
    length: 12,
    start: BYTES,
    max: MAX_ADDRESS,
};
const SITE: Area = Area {
    sequence: 16,
    length: 20,
    start: BYTES + MAX_ADDRESS,
    max: MAX_SITE,
};

/// One mapped pop-up section. The studio [`PopupBox::create`]s it; the helper
/// [`PopupBox::open`]s it by name.
pub struct PopupBox {
    map: os::Mapping,
}

impl std::fmt::Debug for PopupBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PopupBox")
            .field("name", &self.map.name())
            .finish()
    }
}

impl PopupBox {
    /// Creates a new section with a unique name (studio side), before the helper is
    /// spawned.
    pub fn create() -> io::Result<Self> {
        let map = os::Mapping::create(SECTION)?;
        let popup = Self { map };
        popup.word(4).store(POPUP_VERSION, Ordering::Relaxed);
        popup.word(0).store(POPUP_MAGIC, Ordering::Release);
        Ok(popup)
    }

    /// Opens a section the studio created (helper side) and checks its header.
    pub fn open(name: &str) -> io::Result<Self> {
        let map = os::Mapping::open(name, SECTION)?;
        let popup = Self { map };
        if popup.word(0).load(Ordering::Acquire) != POPUP_MAGIC
            || popup.word(4).load(Ordering::Relaxed) != POPUP_VERSION
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "pop-up section layout",
            ));
        }
        Ok(popup)
    }

    /// The name the helper opens.
    pub fn name(&self) -> &str {
        self.map.name()
    }

    /// Helper side: offers `address`. False (nothing written) when it is longer than
    /// [`MAX_ADDRESS`]. Never waits or allocates.
    pub fn offer(&self, address: &str) -> bool {
        self.write(POPUP, address)
    }

    /// Studio side: the address offered since sequence `seen`, if any, as text the
    /// helper did not change while it was copied. Moves `seen` on either way, so a
    /// torn or malformed offer is dropped, not read again. Allocates the text only.
    pub fn take(&self, seen: &mut u32) -> Option<String> {
        self.read(POPUP, seen)
    }

    /// Helper side: the site of the page the panel now shows (`scheme://host[:port]`,
    /// never a path or query). False when it is longer than [`MAX_SITE`]. Never waits
    /// or allocates.
    pub fn show_site(&self, site: &str) -> bool {
        self.write(SITE, site)
    }

    /// Studio side: the site written since sequence `seen`, as [`PopupBox::take`].
    pub fn take_site(&self, seen: &mut u32) -> Option<String> {
        self.read(SITE, seen)
    }

    fn write(&self, area: Area, text: &str) -> bool {
        let bytes = text.as_bytes();
        if bytes.len() > area.max {
            return false;
        }
        // SAFETY: `bytes.len() <= area.max`, so the copy stays inside the area of the
        // mapping; the source is our own string, not shared memory.
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                self.map.as_ptr().add(area.start),
                bytes.len(),
            );
        }
        self.word(area.length)
            .store(bytes.len() as u32, Ordering::Relaxed);
        self.word(area.sequence).fetch_add(1, Ordering::Release);
        true
    }

    fn read(&self, area: Area, seen: &mut u32) -> Option<String> {
        let sequence = self.word(area.sequence).load(Ordering::Acquire);
        if sequence == *seen {
            return None;
        }
        *seen = sequence;
        let len = self.word(area.length).load(Ordering::Relaxed) as usize;
        if len == 0 || len > area.max {
            return None;
        }
        let mut copy = vec![0u8; len];
        // SAFETY: `len <= area.max`, so the read stays inside the area; a raw copy,
        // never a reference into memory the helper may write.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.map.as_ptr().add(area.start),
                copy.as_mut_ptr(),
                len,
            );
        }
        if self.word(area.sequence).load(Ordering::Acquire) != sequence {
            return None;
        }
        String::from_utf8(copy).ok()
    }

    fn word(&self, offset: usize) -> &AtomicU32 {
        debug_assert!(offset + 4 <= BYTES && offset.is_multiple_of(4));
        // SAFETY: `offset` is a multiple of 4 inside the header of the page-aligned
        // mapping, and both processes touch these words only through atomics, so an
        // `AtomicU32` view is valid for the mapping's life.
        unsafe { &*self.map.as_ptr().add(offset).cast::<AtomicU32>() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offered_address_is_taken_once() {
        let studio = PopupBox::create().unwrap();
        let helper = PopupBox::open(studio.name()).unwrap();
        let mut seen = 0;
        assert_eq!(studio.take(&mut seen), None);
        assert!(helper.offer("https://example.com/a"));
        assert_eq!(
            studio.take(&mut seen).as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(studio.take(&mut seen), None);
        // A newer offer replaces an unread one.
        assert!(helper.offer("https://example.com/b"));
        assert!(helper.offer("https://example.com/c"));
        assert_eq!(
            studio.take(&mut seen).as_deref(),
            Some("https://example.com/c")
        );
    }

    #[test]
    fn a_long_or_malformed_offer_is_refused() {
        let studio = PopupBox::create().unwrap();
        let helper = PopupBox::open(studio.name()).unwrap();
        assert!(!helper.offer(&"a".repeat(MAX_ADDRESS + 1)));
        let mut seen = 0;
        // A hostile helper: a length past the area, then bytes that are not UTF-8.
        helper.word(12).store(u32::MAX, Ordering::Relaxed);
        helper.word(8).fetch_add(1, Ordering::Release);
        assert_eq!(studio.take(&mut seen), None);
        assert!(helper.offer("ok"));
        // SAFETY: test-only write inside the address area.
        unsafe { helper.map.as_ptr().add(BYTES).write(0xff) };
        helper.word(8).fetch_add(1, Ordering::Release);
        assert_eq!(studio.take(&mut seen), None);
    }

    #[test]
    fn the_site_has_its_own_area() {
        let studio = PopupBox::create().unwrap();
        let helper = PopupBox::open(studio.name()).unwrap();
        let (mut popup_seen, mut site_seen) = (0, 0);
        assert!(helper.offer("https://example.com/a"));
        assert!(helper.show_site("https://accounts.example.org"));
        assert_eq!(
            studio.take_site(&mut site_seen).as_deref(),
            Some("https://accounts.example.org")
        );
        assert_eq!(studio.take_site(&mut site_seen), None);
        assert_eq!(
            studio.take(&mut popup_seen).as_deref(),
            Some("https://example.com/a")
        );
        assert!(!helper.show_site(&"a".repeat(MAX_SITE + 1)));
        assert_eq!(studio.take_site(&mut site_seen), None);
    }

    #[test]
    fn the_helper_refuses_a_section_that_is_not_a_popup_box() {
        let sound = crate::SoundRing::create().unwrap();
        assert!(PopupBox::open(sound.name()).is_err());
    }
}
