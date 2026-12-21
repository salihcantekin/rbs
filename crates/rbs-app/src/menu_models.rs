//! The `Menus` global's models, shared by every window (`menu_bar`). Split from
//! `main.rs`.

use std::rc::Rc;

use rbs_ui::command::CommandId;
use slint::{ModelRc, VecModel};

use crate::ui::{MenuChoice, Menus};
use crate::{icons, menu_bar, set_rows};

/// The `Menus` global's models, shared by every window (`menu_bar`).
#[derive(Default)]
pub(crate) struct MenuModels {
    titles: Rc<VecModel<slint::SharedString>>,
    icons: Rc<VecModel<slint::Image>>,
    enabled: Rc<VecModel<bool>>,
    checked: Rc<VecModel<bool>>,
    choices: Rc<VecModel<ModelRc<MenuChoice>>>,
    /// Each choice submenu's choices after its divider (Add browser panel…).
    tails: Rc<VecModel<ModelRc<MenuChoice>>>,
    /// The values shown, so an unchanged menu bar is not rebuilt.
    shown: Option<menu_bar::Values>,
}

/// One choice submenu's rows.
fn choice_rows(lists: &[Vec<(String, String, bool)>]) -> Vec<ModelRc<MenuChoice>> {
    lists
        .iter()
        .map(|list| {
            let items: Vec<MenuChoice> = list
                .iter()
                .map(|(title, id, checked)| {
                    let icon = CommandId::parse(id)
                        .ok()
                        .and_then(|cid| rbs_ui::command::choice_icon(&cid, *checked))
                        .unwrap_or("");
                    MenuChoice {
                        title: title.as_str().into(),
                        id: id.as_str().into(),
                        checked: *checked,
                        icon: icons::menu_image(icon),
                    }
                })
                .collect();
            ModelRc::from(Rc::new(VecModel::from(items)))
        })
        .collect()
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
        if self.shown.as_ref().map(|s| &s.choices) != Some(&v.choices) {
            self.choices.set_vec(choice_rows(&v.choices));
        }
        if self.shown.as_ref().map(|s| &s.tails) != Some(&v.tails) {
            self.tails.set_vec(choice_rows(&v.tails));
        }
        self.shown = Some(v);
    }

    pub(crate) fn push(&self, g: &Menus<'_>) {
        g.set_titles(ModelRc::from(self.titles.clone()));
        g.set_icons(ModelRc::from(self.icons.clone()));
        g.set_enabled(ModelRc::from(self.enabled.clone()));
        g.set_checked(ModelRc::from(self.checked.clone()));
        g.set_choices(ModelRc::from(self.choices.clone()));
        g.set_tails(ModelRc::from(self.tails.clone()));
    }
}
