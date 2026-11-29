use eframe::egui;

use super::chat_tree::ChatTree;
use super::edit_menu;
use super::icons::Icon;
use super::plan_panel::{chip, hover_chip};
use super::run::Entry;
use super::transcript;
use crate::theme;

const CONTROLS_HEIGHT: f32 = 20.0;

pub enum TurnAction {
    /// Show the previous (-1) or next (+1) branch of a turn.
    Switch(usize, isize),
    Retry(usize),
    /// Let the model keep going after it stopped at the tool turn limit.
    Continue(usize),
    /// Send the edited message as a new branch.
    Edit(usize, String),
}

/// Something drawn inside a reply, e.g. the code plan card where the model proposed it.
pub struct Inline<'a> {
    pub turn: usize,
    /// Index into the turn's entries; the item shows before that entry.
    pub index: usize,
    pub draw: &'a mut dyn FnMut(&mut egui::Ui),
}

/// Draws the latest `shown` turns of the shown branch (at least `PAGE`) with their edit, retry
/// and branch controls; scrolling up to the top shows `PAGE` more.
pub fn show(
    ui: &mut egui::Ui,
    tree: &ChatTree,
    busy: bool,
    editing: &mut Option<(usize, String)>,
    mut inline: Option<Inline>,
    shown: &mut usize,
) -> Option<TurnAction> {
    let path = tree.path();
    let start = first_shown(path.len(), *shown);
    let anchor_key = ui.id().with("earlier_anchor");
    let top = ui.cursor().top();
    if start > 0 && earlier(ui, start) {
        *shown = path.len() - start + PAGE;
        ui.data_mut(|d| d.insert_temp(anchor_key, path[start]));
    }
    let anchor = ui.data(|d| d.get_temp::<usize>(anchor_key));
    let mut action = None;
    for &id in &path[start..] {
        if anchor == Some(id) {
            keep_place(ui, top);
            ui.data_mut(|d| d.remove::<usize>(anchor_key));
        }
        let here = inline.take_if(|i| i.turn == id);
        let turn = ui.push_id(("turn", id), |ui| {
            let mut action = None;
            // An open edit box or the inline plan must draw; they hold input.
            let culled = here.is_none() && editing.as_ref().is_none_or(|(e, _)| *e != id);
            let draw = |ui: &mut egui::Ui| action = turn(ui, tree, id, busy, editing, here);
            if culled {
                transcript::culled(ui, draw);
            } else {
                draw(ui);
            }
            action
        });
        action = action.or(turn.inner);
    }
    action
}

/// Turns drawn at first, and added each time the user scrolls up to the top.
pub const PAGE: usize = 20;

/// The index in the branch of the first turn drawn.
fn first_shown(turns: usize, shown: usize) -> usize {
    turns.saturating_sub(shown.max(PAGE))
}

/// "N earlier turns" at the top; true when the user scrolls up onto it or clicks it.
fn earlier(ui: &mut egui::Ui, hidden: usize) -> bool {
    let text = format!("{hidden} earlier turns · scroll up or click to show more");
    let label = egui::Label::new(theme::muted(text).small()).sense(egui::Sense::click());
    let response = ui.vertical_centered(|ui| ui.add(label)).inner;
    ui.add_space(8.0);
    let scrolling_up = ui.input(|i| i.smooth_scroll_delta.y > 0.0);
    wants_more(
        response.clicked(),
        ui.is_rect_visible(response.rect),
        scrolling_up,
    )
}

/// Only the user's own scrolling loads more, so opening a chat doesn't load it all.
fn wants_more(clicked: bool, visible: bool, scrolling_up: bool) -> bool {
    clicked || (visible && scrolling_up)
}

/// The turns just added pushed the old first turn down; scroll by as much so the view stays put.
fn keep_place(ui: &mut egui::Ui, top: f32) {
    let added = ui.cursor().top() - top;
    ui.scroll_with_delta(egui::vec2(0.0, -added));
}

/// One turn: the message (or its edit box), the reply, then retry. Edit and retry show on hover.
fn turn(
    ui: &mut egui::Ui,
    tree: &ChatTree,
    id: usize,
    busy: bool,
    editing: &mut Option<(usize, String)>,
    inline: Option<Inline>,
) -> Option<TurnAction> {
    let (message_id, reply_id) = (ui.id().with("message_rect"), ui.id().with("reply_rect"));
    let load = |key| ui.data(|d| d.get_temp::<egui::Rect>(key));
    let pointer = ui.ctx().pointer_hover_pos().filter(|_| !busy);
    let (message_hovered, hovered) = hovers(pointer, load(message_id), load(reply_id));
    let top = ui.cursor().top();
    let message = match editing {
        Some((editing_id, text)) if *editing_id == id => edit_box(ui, id, text),
        _ => message(ui, tree, id, message_hovered, editing),
    };
    if matches!(message, Some(Edit::Cancel)) {
        *editing = None;
    }
    let message_area = area_since(ui, top);
    let reply_top = ui.cursor().top();
    reply(ui, &tree.turn(id).entries, inline);
    let halt = halt(tree, id, busy);
    if let Some((text, _)) = halt {
        ui.label(theme::muted(text).small());
    }
    let (retry, resume) = controls_row(ui, |ui| {
        let resume = halt
            .and_then(|(_, label)| label)
            .is_some_and(|label| chip(ui, Some(Icon::ChevronRight), label));
        (
            hover_chip(ui, hovered, Some(Icon::RotateCw), "retry"),
            resume,
        )
    });
    let reply_area = area_since(ui, reply_top);
    ui.data_mut(|d| {
        d.insert_temp(message_id, message_area);
        d.insert_temp(reply_id, reply_area);
    });
    ui.add_space(4.0);
    match message {
        Some(Edit::Action(action)) => Some(action),
        _ if resume => Some(TurnAction::Continue(id)),
        _ => retry.then_some(TurnAction::Retry(id)),
    }
}

/// Why a reply stopped early, and the chip that lets the model carry on (last turn only).
fn halt(tree: &ChatTree, id: usize, busy: bool) -> Option<(&'static str, Option<&'static str>)> {
    let turn = tree.turn(id);
    let last = tree.last() == id;
    if busy && last {
        return None;
    }
    if turn.unfinished {
        let text = "Interrupted: the app closed before the reply finished.";
        return Some((text, last.then_some("resume")));
    }
    (turn.stopped && last && !busy)
        .then_some(("Stopped: tool turn limit reached.", Some("continue")))
}

/// The reply entries (all but the user message), with the inline item at its place.
fn reply(ui: &mut egui::Ui, entries: &[Entry], inline: Option<Inline>) {
    let Some(inline) = inline else {
        transcript::entry_list(ui, entries.get(1..).unwrap_or_default(), 1);
        return;
    };
    let split = split_point(entries, inline.index);
    transcript::entry_list(ui, &entries[1..split], 1);
    (inline.draw)(ui);
    ui.add_space(8.0);
    transcript::entry_list(ui, &entries[split..], split);
}

/// Keeps a tool call and its result together, so the inline item goes after the pair.
fn split_point(entries: &[Entry], index: usize) -> usize {
    let index = index.clamp(1, entries.len().max(1));
    match (entries.get(index - 1), entries.get(index)) {
        (Some(Entry::ToolCall { .. }), Some(Entry::ToolResult { .. })) => index + 1,
        _ => index.min(entries.len()),
    }
}

enum Edit {
    Action(TurnAction),
    Cancel,
}

/// The user message, with the branch switcher and edit under it.
fn message(
    ui: &mut egui::Ui,
    tree: &ChatTree,
    id: usize,
    hovered: bool,
    editing: &mut Option<(usize, String)>,
) -> Option<Edit> {
    let entries = &tree.turn(id).entries;
    transcript::entry_list(ui, &entries[..1.min(entries.len())], 0);
    let (index, count) = tree.branch(id);
    controls_row(ui, |ui| {
        let switched = (count > 1)
            .then(|| switcher(ui, id, index, count))
            .flatten();
        if hover_chip(ui, hovered, Some(Icon::Pencil), "edit") {
            *editing = Some((id, tree.turn(id).text.clone()));
        }
        switched.map(Edit::Action)
    })
}

fn controls_row<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.set_min_height(CONTROLS_HEIGHT);
        add(ui)
    })
    .inner
}

fn switcher(ui: &mut egui::Ui, id: usize, index: usize, count: usize) -> Option<TurnAction> {
    let previous = ui.add_enabled(index > 1, egui::Button::new("<").small());
    ui.label(theme::muted(format!("{index}/{count}")).small());
    let next = ui.add_enabled(index < count, egui::Button::new(">").small());
    if previous.clicked() {
        return Some(TurnAction::Switch(id, -1));
    }
    next.clicked().then_some(TurnAction::Switch(id, 1))
}

fn edit_box(ui: &mut egui::Ui, id: usize, text: &mut String) -> Option<Edit> {
    theme::card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let edit = ui.add(
                egui::TextEdit::multiline(text)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            edit_menu::attach(&edit, text);
            ui.horizontal(|ui| {
                let can_send = !text.trim().is_empty();
                let send = ui.add_enabled(can_send, theme::primary_button("send as new branch"));
                if send.clicked() {
                    return Some(Edit::Action(TurnAction::Edit(id, text.trim().to_string())));
                }
                ui.small_button("cancel").clicked().then_some(Edit::Cancel)
            })
            .inner
        })
        .inner
}

/// Whether the pointer is over the message and over the reply, as last drawn; edit shows for
/// the first, retry for the second.
fn hovers(
    pointer: Option<egui::Pos2>,
    message: Option<egui::Rect>,
    reply: Option<egui::Rect>,
) -> (bool, bool) {
    let over = |rect: Option<egui::Rect>| pointer.zip(rect).is_some_and(|(p, r)| r.contains(p));
    (over(message), over(reply))
}

/// The full width of `ui` from `top` down to where its content ends now.
fn area_since(ui: &egui::Ui, top: f32) -> egui::Rect {
    let width = ui.max_rect();
    egui::Rect::from_min_max(
        egui::pos2(width.left(), top),
        egui::pos2(width.right(), ui.min_rect().bottom()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_turns_draw_until_the_user_scrolls_up() {
        assert_eq!(first_shown(5, 0), 0, "short chats show everything");
        assert_eq!(first_shown(50, 0), 30, "the last 20 of 50");
        assert_eq!(first_shown(50, 40), 10);
        assert_eq!(first_shown(50, 90), 0);
        assert!(
            !wants_more(false, true, false),
            "opening at the top loads nothing"
        );
        assert!(wants_more(false, true, true), "scrolling up onto it");
        assert!(!wants_more(false, false, true), "scrolling elsewhere");
        assert!(wants_more(true, true, false), "a click");
    }

    #[test]
    fn edit_shows_over_the_message_and_retry_over_the_reply() {
        let message = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 40.0));
        let reply = egui::Rect::from_min_max(egui::pos2(0.0, 40.0), egui::pos2(400.0, 200.0));
        let at = |y: f32| hovers(Some(egui::pos2(10.0, y)), Some(message), Some(reply));
        assert_eq!(at(20.0), (true, false), "over the message");
        assert_eq!(at(100.0), (false, true), "over the reply");
        assert_eq!(at(300.0), (false, false), "elsewhere");
    }

    fn call() -> Entry {
        Entry::ToolCall {
            name: "propose_plan".into(),
            arguments: "{}".into(),
        }
    }

    fn result() -> Entry {
        Entry::ToolResult {
            name: "propose_plan".into(),
            output: "approved".into(),
        }
    }

    #[test]
    fn a_cut_off_last_turn_can_be_resumed() {
        let mut tree = ChatTree::default();
        let first = tree.add(0, "one");
        tree.turn_mut(first).unfinished = true;
        let resume = |tree: &ChatTree, id, busy| halt(tree, id, busy).and_then(|(_, chip)| chip);
        assert_eq!(resume(&tree, first, false), Some("resume"));
        assert!(halt(&tree, first, true).is_none());
        let second = tree.add(first, "two");
        assert!(halt(&tree, first, true).is_some());
        assert_eq!(resume(&tree, first, false), None);
        tree.turn_mut(second).stopped = true;
        assert_eq!(resume(&tree, second, false), Some("continue"));
        assert!(halt(&tree, second, true).is_none());
    }

    #[test]
    fn the_inline_item_goes_after_a_tool_call_and_its_result() {
        let user = Entry::Info("user".into());
        let entries = vec![
            user.clone(),
            call(),
            result(),
            Entry::Assistant("ok".into()),
        ];
        assert_eq!(split_point(&entries, 2), 3);
        assert_eq!(split_point(&entries, 1), 1);
        assert_eq!(split_point(&entries[..2], 2), 2);
        assert_eq!(split_point(&entries, 99), 4);
        assert_eq!(split_point(&[user], 0), 1);
    }
}
