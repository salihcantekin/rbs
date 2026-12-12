//! `cargo xtask next <adr|protocol|scene-format>`: the highest number of a shared
//! counter on `origin/main` and on every pushed branch, and the next free one
//! (CLAUDE.md "Numbers you do not pick yourself").
//!
//! The coordinator hands out ADR, protocol and scene format numbers. A number taken on
//! a branch that has not merged yet is invisible on main, and the project memory that
//! used to track them lags (two ADR-0230 files, 2026-12-07). This reads every
//! `origin/*` branch after a fetch, so a number already written on any pushed branch
//! is never handed out again. A number promised but not yet pushed is still only in
//! the coordinator's notes.

use std::path::Path;

use crate::bump::{Counter, git};

pub const USAGE: &str = "\
usage: cargo xtask next <adr|protocol|scene-format> [--no-fetch]
  Fetches origin, then prints the highest number on origin/main and on every pushed
  branch (with the branch that holds it) and the next free number.";

/// The counter a `next` run reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Adr,
    Shared(Counter),
}

/// Runs `cargo xtask next` with the arguments after the command name.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let mut iter = args.iter();
    let kind = match iter.next().map(String::as_str) {
        Some("adr") => Kind::Adr,
        Some("protocol") => Kind::Shared(Counter::Protocol),
        Some("scene-format") => Kind::Shared(Counter::SceneFormat),
        _ => return Err(USAGE.to_owned()),
    };
    let mut fetch = true;
    for arg in iter {
        match arg.as_str() {
            "--no-fetch" => fetch = false,
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if fetch {
        git(root, &["fetch", "--quiet", "--prune", "origin"])?;
    }
    let refs = git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/remotes/origin",
        ],
    )?;
    let mut highest: Option<(u32, String)> = None;
    let mut on_main = None;
    // Main first, so a tie names main rather than a branch that merged it.
    let mut names: Vec<&str> = refs
        .lines()
        .filter(|r| !r.ends_with("/HEAD") && *r != "origin")
        .collect();
    names.sort_by_key(|r| *r != "origin/main");
    for name in names {
        let Some(value) = value_at(root, kind, name) else {
            continue;
        };
        if name == "origin/main" {
            on_main = Some(value);
        }
        if highest.as_ref().is_none_or(|(h, _)| value > *h) {
            highest = Some((value, name.to_owned()));
        }
    }
    let (top, holder) = highest.ok_or("no branch of origin holds the counter")?;
    let show = |v: u32| match kind {
        Kind::Adr => format!("ADR-{v:04}"),
        Kind::Shared(Counter::Protocol) => format!("1.{v}"),
        Kind::Shared(Counter::SceneFormat) => v.to_string(),
    };
    if let Some(main) = on_main {
        println!("origin/main: {}", show(main));
    }
    println!("highest pushed: {} on {holder}", show(top));
    println!("next free: {}", show(top + 1));
    Ok(())
}

/// The counter's value on `rev`, `None` when the revision does not hold it.
fn value_at(root: &Path, kind: Kind, rev: &str) -> Option<u32> {
    match kind {
        Kind::Adr => {
            let names = git(root, &["ls-tree", "--name-only", rev, "docs/adr/"]).ok()?;
            highest_adr(&names)
        }
        Kind::Shared(counter) => {
            let text = git(root, &["show", &format!("{rev}:{}", counter.file())]).ok()?;
            counter.read(&text)
        }
    }
}

/// The highest `NNNN` of the `docs/adr/NNNN-title.md` files in an `ls-tree` listing.
fn highest_adr(listing: &str) -> Option<u32> {
    listing
        .lines()
        .filter_map(|path| {
            let name = path.rsplit('/').next()?;
            let (number, rest) = name.split_once('-')?;
            if number.len() != 4 || !rest.ends_with(".md") {
                return None;
            }
            number.parse().ok()
        })
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_adr_file_number_is_found() {
        let listing = "docs/adr/0001-record.md\ndocs/adr/0238-stinger.md\n\
                       docs/adr/0230-second-copy.md\ndocs/adr/README.md\n\
                       docs/adr/implementation.toml\ndocs/adr/template.md\n";
        assert_eq!(highest_adr(listing), Some(238));
        assert_eq!(highest_adr("docs/adr/README.md\n"), None);
    }
}
