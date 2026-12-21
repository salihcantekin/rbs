//! The `Menus` global's models, shared by every window (`menu_bar`). Split from
//! `main.rs`.

use std::rc::Rc;

use slint::{ModelRc, VecModel};

use crate::menu_wiring::{menu_groups, menu_lists};
use crate::ui::{MenuChoice, MenuGroup, Menus};
use crate::{icons, menu_bar, set_rows};

/// The `Menus` global's models, shared by every window (`menu_bar`).
#[derive(Default)]
pub(crate) struct MenuModels {
    titles: Rc<VecModel<slint::SharedString>>,
    icons: Rc<VecModel<slint::Image>>,
    enabled: Rc<VecModel<bool>>,
    checked: Rc<VecModel<bool>>,
    choices: Rc<VecModel<ModelRc<MenuChoice>>>,
    groups: Rc<VecModel<ModelRc<MenuGroup>>>,
    after: Rc<VecModel<ModelRc<MenuChoice>>>,
    /// Each choice submenu's choices after its divider (Add browser panel…).
    tails: Rc<VecModel<ModelRc<MenuChoice>>>,
    /// The values shown, so an unchanged menu bar is not rebuilt.
    shown: Option<menu_bar::Values>,
}

impl MenuModels {
    pub(crate) fn update(&mut self, v: menu_bar::Values) {
        if self.shown.as_ref() == Some(&v) {
            return;
        }
        set_rows(
            &self.titles,
            v.titles.iter().map(|t| t.as_str().into()).collect(),
        );
        if self.shown.as_ref().map(|s| &s.icons) != Some(&v.icons) {
            set_rows(
                &self.icons,
                v.icons.iter().map(|n| icons::menu_image(n)).collect(),
            );
        }
        set_rows(&self.enabled, v.enabled.clone());
        set_rows(&self.checked, v.checked.clone());
        if self
            .shown
            .as_ref()
            .map(|s| (&s.choices, &s.groups, &s.after, &s.tails))
            != Some((&v.choices, &v.groups, &v.after, &v.tails))
        {
            self.choices.set_vec(menu_lists(&v.choices));
            self.after.set_vec(menu_lists(&v.after));
            self.groups.set_vec(menu_groups(&v.groups));
            self.tails.set_vec(menu_lists(&v.tails));
        }
        self.shown = Some(v);
    }

    /// Forgets what was shown, so the next update builds every list again.
    pub(crate) fn forget(&mut self) {
        self.shown = None;
    }

    pub(crate) fn push(&self, g: &Menus<'_>) {
        g.set_titles(ModelRc::from(self.titles.clone()));
        g.set_icons(ModelRc::from(self.icons.clone()));
        g.set_enabled(ModelRc::from(self.enabled.clone()));
        g.set_checked(ModelRc::from(self.checked.clone()));
        g.set_choices(ModelRc::from(self.choices.clone()));
        g.set_groups(ModelRc::from(self.groups.clone()));
        g.set_after(ModelRc::from(self.after.clone()));
        g.set_tails(ModelRc::from(self.tails.clone()));
    }
}
