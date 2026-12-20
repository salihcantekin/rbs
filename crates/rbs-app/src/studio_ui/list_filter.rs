//! Which rows of the Sources list the panel filter hides (ADR-0195 decision 5). The
//! filter changes only the list: a hidden row stays in the scene and keeps its place.

use std::collections::{HashMap, HashSet};

use rbs_user_data::PanelFilters;

use super::SourceRow;

/// The filter category of a row: its type's, or "other" for a type this build does not
/// know.
fn category(row: &SourceRow) -> &'static str {
    row.kind.map_or("other", |k| {
        rbs_sources::source_category(k.type_id().as_str())
    })
}

/// Which categories (in `SOURCE_CATEGORIES` order) the filter card lists: those with a
/// source in the scene, and those hidden now, so a hidden one can be turned back on.
pub(super) fn categories_present(rows: &[SourceRow], filters: &PanelFilters) -> Vec<bool> {
    rbs_sources::SOURCE_CATEGORIES
        .iter()
        .map(|c| {
            filters.hidden_source_categories.iter().any(|h| h == c)
                || rows.iter().any(|r| category(r) == *c)
        })
        .collect()
}

/// For each row, whether the filter takes it out of the list. A group is listed while
/// any member is, a sound under its picture follows the picture, and a selected row is
/// always listed.
pub(super) fn filtered_out(
    rows: &[SourceRow],
    filters: &PanelFilters,
    selected: &[i32],
) -> Vec<bool> {
    let hides = |r: &SourceRow| {
        filters
            .hidden_source_categories
            .iter()
            .any(|c| c == category(r))
            || (!r.visible && !filters.show_hidden_sources)
    };
    let mut group_listed: HashSet<_> = HashSet::new();
    for r in rows {
        if let Some(g) = r.group
            && !hides(r)
        {
            group_listed.insert(g);
        }
    }
    let own: HashMap<i32, bool> = rows
        .iter()
        .map(|r| {
            let out = match r.group {
                Some(g) => !group_listed.contains(&g),
                None => hides(r),
            };
            (r.id.get() as i32, out)
        })
        .collect();
    rows.iter()
        .map(|r| {
            let id = r.id.get() as i32;
            if selected.contains(&id) {
                return false;
            }
            match r.companion_of {
                Some(p) => own.get(&(p.get() as i32)).copied().unwrap_or(false),
                None => own[&id],
            }
        })
        .collect()
}

impl super::StudioUi {
    /// The Sources list filter category (`rbs_sources::SOURCE_CATEGORIES`) of a
    /// `source.add?kind=` value; `None` for a kind not installed. Add source groups
    /// the `network` kinds, NDI and SRT, in one submenu (owner, 2026-12-20).
    pub fn add_source_category(&self, api_id: &str) -> Option<&'static str> {
        let kind = self.kind_at(self.kind_code_for_api(api_id)?)?;
        Some(rbs_sources::source_category(kind.type_id().as_str()))
    }
}

#[cfg(test)]
mod tests {
    /// The filter card's labels (`names` in `main_window.slint`), in order.
    fn slint_labels() -> Vec<String> {
        let src = include_str!("../../ui/main_window.slint");
        let line = src
            .lines()
            .find(|l| {
                l.trim_start()
                    .starts_with("property <[string]> names: [@tr(\"Screens\")")
            })
            .expect("the category labels are in main_window.slint");
        line.split("@tr(\"")
            .skip(1)
            .filter_map(|p| p.split('"').next())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn every_source_category_has_its_label_in_order() {
        let labels = slint_labels();
        assert_eq!(labels.len(), rbs_sources::SOURCE_CATEGORIES.len());
        let at = |id: &str| {
            rbs_sources::SOURCE_CATEGORIES
                .iter()
                .position(|c| *c == id)
                .expect("a known category")
        };
        // ADR-0275: NDI and SRT are under Network, which comes before Other.
        assert_eq!(labels[at("network")], "Network");
        assert_eq!(labels[at("other")], "Other");
        assert_eq!(labels[at("slideshow")], "Slide shows");
        assert_eq!(
            rbs_sources::source_category(rbs_sources::types::NDI_SOURCE),
            "network"
        );
        assert_eq!(
            rbs_sources::source_category(rbs_sources::types::SRT_SOURCE),
            "network"
        );
    }
}
