//! The row of project tabs under the top bar: click to switch, double-click to rename, × on
//! hover to close (not the general tab), + to open a folder as a new tab. A yellow dot marks
//! tabs that are working.

use eframe::egui::{self, Key, RichText, Sense};

use super::icons::{self, Icon};
use crate::theme;

pub struct TabInfo {
    pub title: String,
    pub working: bool,
    pub closable: bool,
}

pub enum TabAction {
    Select(usize),
    Close(usize),
    Rename(usize, String),
    /// Pick a folder and open it as a new tab.
    Add,
}

#[derive(Default)]
pub struct TabBar {
    /// The tab being renamed and the draft name.
    renaming: Option<(usize, String)>,
}

const NAME_WIDTH: f32 = 140.0;

impl TabBar {
    /// Esc then cancels the rename instead of stopping work.
    pub fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        tabs: &[TabInfo],
        active: Option<usize>,
    ) -> Option<TabAction> {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let mut action = None;
            for (index, tab) in tabs.iter().enumerate() {
                let tab_action =
                    ui.push_id(index, |ui| self.tab(ui, index, tab, active == Some(index)));
                action = action.or(tab_action.inner);
            }
            let add = icons::button(ui, Icon::Plus, icons::SMALL, theme::text());
            if add.on_hover_text("open a folder as a project").clicked() {
                action = Some(TabAction::Add);
            }
            action
        })
        .inner
    }

    fn tab(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        tab: &TabInfo,
        active: bool,
    ) -> Option<TabAction> {
        let shown = egui::Frame::none()
            .inner_margin(egui::Margin {
                left: 10.0,
                right: 6.0,
                top: 4.0,
                bottom: 8.0,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| self.tab_contents(ui, index, tab, active))
                    .inner
            });
        if active {
            let rect = shown.response.rect;
            let line = egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.bottom() - 2.0),
                rect.right_bottom(),
            );
            ui.painter().rect_filled(line, 1.0, theme::accent());
        }
        shown.inner
    }

    fn tab_contents(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        tab: &TabInfo,
        active: bool,
    ) -> Option<TabAction> {
        if let Some(done) = self.rename_box(ui, index) {
            return done;
        }
        let color = if active {
            theme::text()
        } else {
            theme::muted_color()
        };
        let title = RichText::new(&tab.title).color(color);
        let label = ui
            .add(egui::Label::new(title).truncate().sense(Sense::click()))
            .on_hover_text("click to open · double-click to rename");
        if tab.working {
            icons::show(ui, Icon::Dot, icons::SMALL, theme::yellow()).on_hover_text("working");
        }
        if label.double_clicked() {
            self.renaming = Some((index, tab.title.clone()));
            return None;
        }
        let hovered = ui.rect_contains_pointer(ui.min_rect().expand(6.0));
        if tab.closable {
            // Space for the button is kept while hidden, so hovering doesn't widen the tab.
            let close = icons::keep_space(ui, hovered, |ui| {
                icons::button(ui, Icon::X, icons::SMALL - 2.0, theme::muted_color())
            });
            if hovered
                && close
                    .on_hover_text("close the tab; its chats stay in history")
                    .clicked()
            {
                return Some(TabAction::Close(index));
            }
        }
        label.clicked().then_some(TabAction::Select(index))
    }

    /// While this tab is being renamed: `Some(action)` once done (Enter or leaving the box saves,
    /// Esc cancels), `Some(None)` while typing, `None` when another tab is being renamed or none.
    fn rename_box(&mut self, ui: &mut egui::Ui, index: usize) -> Option<Option<TabAction>> {
        let (editing, draft) = self.renaming.as_mut()?;
        if *editing != index {
            return None;
        }
        let edit = ui.add(egui::TextEdit::singleline(draft).desired_width(NAME_WIDTH));
        if !edit.has_focus() && !edit.lost_focus() {
            edit.request_focus();
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.renaming = None;
            return Some(None);
        }
        if edit.lost_focus() {
            let name = draft.trim().to_string();
            self.renaming = None;
            return Some(Some(TabAction::Rename(index, name)));
        }
        Some(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Event, Pos2, RawInput, Rect};

    /// Width of the tab row with the pointer over the second tab or away from it.
    fn row_width(hover: bool) -> f32 {
        let ctx = Context::default();
        let mut bar = TabBar::default();
        let tabs = [
            TabInfo {
                title: "general".into(),
                working: false,
                closable: false,
            },
            TabInfo {
                title: "project".into(),
                working: false,
                closable: true,
            },
        ];
        let mut width = 0.0;
        for _ in 0..3 {
            let pointer = if hover {
                Pos2::new(110.0, 14.0)
            } else {
                Pos2::new(700.0, 380.0)
            };
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0))),
                events: vec![Event::PointerMoved(pointer)],
                ..RawInput::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    width = ui
                        .horizontal(|ui| bar.show(ui, &tabs, Some(0)))
                        .response
                        .rect
                        .width();
                });
            });
        }
        width
    }

    #[test]
    fn hovering_a_tab_does_not_change_its_width() {
        assert_eq!(row_width(true), row_width(false));
    }
}
