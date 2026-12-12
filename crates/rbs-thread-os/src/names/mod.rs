//! The names of this process's threads, for the diagnostics log's inventory line
//! (code-health C6: "what is running while idle" answered by one log line). A cold
//! call: it allocates and asks the OS; never call it on a hot path.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// The names of this process's threads, sorted, an unnamed thread as `?`. `None` where
/// the platform gives no list or the OS call failed.
pub fn thread_names() -> Option<Vec<String>> {
    #[cfg(target_os = "linux")]
    let names = linux::names();
    #[cfg(target_os = "macos")]
    let names = macos::names();
    #[cfg(windows)]
    let names = windows::names();
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let names: Option<Vec<String>> = None;
    names.map(|mut n| {
        n.sort_unstable();
        n
    })
}

/// One line for the log: the thread count, then each name with its count when more
/// than one thread has it, as `12 threads: main, rbs-log, tokio x4, ?`. `names` sorted.
pub fn summarise(names: &[String]) -> String {
    let mut out = format!("{} threads:", names.len());
    let mut i = 0;
    let mut first = true;
    while i < names.len() {
        let n = names[i..].iter().take_while(|s| **s == names[i]).count();
        out.push_str(if first { " " } else { ", " });
        first = false;
        out.push_str(&names[i]);
        if n > 1 {
            out.push_str(&format!(" x{n}"));
        }
        i += n;
    }
    out
}

/// A name the OS gave as bytes, cut at the first NUL; empty is `?`.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn name_of(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let name = String::from_utf8_lossy(&bytes[..end]).trim().to_owned();
    if name.is_empty() {
        "?".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_counts_repeated_names() {
        let names: Vec<String> = ["?", "main", "rbs-log", "w", "w", "w"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(summarise(&names), "6 threads: ?, main, rbs-log, w x3");
        assert_eq!(summarise(&[]), "0 threads:");
    }

    #[test]
    fn os_names_are_cut_at_nul_and_empty_is_unnamed() {
        assert_eq!(name_of(b"rbs-log\0\0\0"), "rbs-log");
        assert_eq!(name_of(b"\0abc"), "?");
        assert_eq!(name_of(b"  x \n"), "x");
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn this_process_lists_a_thread_it_named() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
        let t = std::thread::Builder::new()
            .name("rbs-names-test".into())
            .spawn(move || {
                let _ = ready_tx.send(());
                let _ = rx.recv();
            })
            .unwrap();
        ready_rx.recv().unwrap();
        let names = thread_names().expect("the OS lists threads");
        let _ = tx.send(());
        t.join().unwrap();
        assert!(
            names.iter().any(|n| n.starts_with("rbs-names-test")),
            "{names:?}"
        );
    }
}
