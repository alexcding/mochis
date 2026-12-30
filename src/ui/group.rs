//! Starting a group: who it is with, its name, and its first message.
use super::{avatar, bar, chat, label, notice, round, sidebar, wash};
use crate::forms::group_name;
use crate::state::State;
use rune::{El, Key, ScrollSpec, col, row};
use rune_kit::{IconButton, IconButtonVariant, Kit, TextInput, glyphs};

pub fn view(s: &State, k: &Kit) -> El {
    let Some(form) = &s.group else { return col() };
    let names: Vec<String> = form.members.iter().map(|id| s.name(id)).collect();
    let chosen = form.members.iter().map(|id| {
        let gone = id.clone();
        row()
            .key(format!("member-{id}"))
            .h(28.0)
            .pl(4.0)
            .gap(4.0)
            .center_y()
            .radius(14.0)
            .fill(wash(k))
            .child(avatar(s, k, id, 18.0))
            .child(label(s.name(id), k.ty.ui, k.c.text_base))
            .child(
                IconButton::new(&glyphs::CLOSE)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(rune_kit::ControlSize::Small)
                    .label(format!("Remove {}", s.name(id)))
                    .on_press(move |s: &mut State| s.group.as_mut().map_or((), |f| f.members.retain(|m| *m != gone)))
                    .build(k),
            )
    });
    let to = TextInput::new(&form.to)
        .plain()
        .label("To")
        .placeholder(if form.members.is_empty() { "Add two or more bots" } else { "Add another" })
        .width(None)
        .on_edit_opt(|s: &mut State| s.group.as_mut().map(|f| &mut f.to))
        .on_key_preview(|s: &mut State, event, _| {
            // Delete in an empty field takes back the last bot.
            let Some(form) = s.group.as_mut().filter(|f| event.key == Key::Backspace && f.to.text.is_empty()) else { return false };
            form.members.pop().is_some()
        })
        .on_submit(|s: &mut State, _| {
            if let Some(id) = s.candidates().first().map(|b| b.id.clone()) {
                s.add_member(&id)
            }
        })
        .build(k)
        .key("to");
    let line = |title: &str| row().w_full().min_h(44.0).px(20.0).py(8.0).gap(8.0).center_y().child(label(title, k.ty.ui, k.c.text_faint));
    let name = TextInput::new(&form.name)
        .plain()
        .label("Name")
        .placeholder(if names.len() > 1 { group_name(&names) } else { "Named after its bots".into() })
        .width(None)
        .on_edit_opt(|s: &mut State| s.group.as_mut().map(|f| &mut f.name))
        .build(k)
        .key("group-name");
    let people = s.candidates().into_iter().map(|bot| {
        let id = bot.id.clone();
        sidebar::person(s, k, &bot.id)
            .key(format!("add-{}", bot.id))
            .hover_fill(k.c.hover)
            .role("button")
            .label(format!("Add {}", bot.name))
            .focusable(true)
            .on_press(move |s: &mut State| s.add_member(&id))
    });
    let close = round(&glyphs::CLOSE, "Cancel", |s: &mut State| s.group = None, k).key("cancel-group");
    let hint = if form.members.len() > 1 { "Message the group" } else { "Add at least two bots" };
    col()
        .key("new-group")
        .w_full()
        .h_full()
        .child(bar().child(row().px(8.0).child(label("New Group Chat", k.ty.body_medium, k.c.text_base))).child(row().grow(1.0)).child(close))
        .children(notice(s, k))
        .child(line("To:").flex_wrap().children(chosen).child(col().grow(1.0).min_w(140.0).child(to)))
        .child(line("Name:").child(col().grow(1.0).min_w(0.0).child(name)))
        .child(col().key("people").w_full().grow(1.0).min_h(0.0).px(12.0).py(8.0).gap(2.0).scroll(ScrollSpec::default()).children(people))
        .child(row().w_full().justify_center().child(col().w_full().max_w(776.0).px(16.0).pb(16.0).child(chat::composer(s, k, hint))))
}
