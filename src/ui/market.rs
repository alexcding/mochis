//! The OpenBot Marketplace: its apps, skills and agents, and one of them up close.
use super::{CHART, CHECK, CODE, FILE, FIND, PENCIL, RELOAD, STAR, card, label, open_link};
use crate::market::{Access, Custom, Kind};
use crate::motion::{Still, still};
use crate::state::State;
use rune::{El, Icon, ScrollSpec, TextStyle, col, el, row};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, Switch, TextArea, TextInput, glyphs};

const KINDS: [(Kind, &str, &str); 3] = [(Kind::Apps, "Apps", "apps"), (Kind::Skills, "Skills", "skills"), (Kind::Agents, "Agents", "agents")];
/// The categories, in the order the chips show them.
const CATEGORIES: [&str; 8] = ["productivity", "coding", "data-analytics", "research", "design", "documents", "automation", "other"];
/// How many of a category show before "View all".
const FEW: usize = 6;

/// What a listing's button does.
type Press = Box<dyn Fn(&mut State)>;

/// One listing as the list shows it.
struct Line {
    slug: String,
    name: String,
    about: String,
    category: String,
    featured: bool,
    /// "Connected", "Added" or "On 2 bots".
    done: Option<String>,
}

pub fn view(s: &State, k: &Kit, window: (f32, f32), layer: &mut Vec<El>) {
    let Some(open) = s.market.open else { return };
    let m = &s.market;
    let (width, height) = ((window.0 - 60.0).min(920.0), (window.1 - 60.0).min(720.0));
    let side = if width < 760.0 { 24.0 } else { 32.0 };
    let small = |words: &str| label(words, k.ty.small, k.c.text_muted).wrap();
    let connected = m.catalog.as_ref().map_or(0, |c| c.apps.iter().filter(|a| m.servers.iter().any(|x| a.is(x))).count());
    let count = (open == Kind::Apps && connected > 0).then(|| label(format!("{connected} connected"), k.ty.ui, k.c.text_muted));
    let close = row()
        .key("close-market")
        .size(40.0, 40.0)
        .center()
        .radius(20.0)
        .hover_fill(k.c.hover)
        .role("button")
        .label("Close")
        .on_press(State::close_market)
        .child(rune::icon(&glyphs::CLOSE, 22.0).color(k.c.icon_base));
    let words = match open {
        Kind::Apps => "Search apps",
        Kind::Skills => "Search skills",
        Kind::Agents => "Search agents",
    };
    let search = TextInput::new(&m.query).plain().label(words).placeholder(words).width(None).on_edit(|s: &mut State| &mut s.market.query).build(k).key("market-search");
    let search = row().grow(1.0).min_w(0.0).h(42.0).pl(16.0).pr(6.0).gap(8.0).center_y().radius(21.0).border(0.5, k.c.border_base).child(rune::icon(&FIND, 17.0).color(k.c.icon_muted)).child(search.grow(1.0));
    let forming = !matches!(m.custom, Custom::None);
    let body = match (&m.catalog, &m.picked) {
        _ if forming => own_form(s, k),
        (None, _) => col().w_full().child(small(m.fault.as_deref().unwrap_or("Loading the Marketplace from GitHub"))).key("market-loading"),
        (Some(_), Some(slug)) => detail(s, k, open, slug),
        // What went wrong with a button on the list shows above it.
        (Some(_), None) => match &m.fault {
            Some(fault) => col().w_full().gap(16.0).child(label(fault, k.ty.small, k.c.danger.fg).wrap().key("market-fault")).child(list(s, k, open)),
            None => list(s, k, open),
        },
    };
    let add = match open {
        Kind::Apps => Some("Add App"),
        Kind::Skills => Some("New Skill"),
        Kind::Agents => None,
    };
    let add = add.map(|title| {
        row()
            .key("add-own")
            .h(42.0)
            .pl(12.0)
            .pr(16.0)
            .gap(6.0)
            .center_y()
            .radius(21.0)
            .border(0.5, k.c.border_base)
            .hover_fill(k.c.hover)
            .role("button")
            .label(title)
            .focusable(true)
            .on_press(State::add_own)
            .child(rune::icon(&glyphs::PLUS, 16.0).color(k.c.icon_base))
            .child(label(title, k.ty.ui, k.c.text_base))
    });
    let listing = m.picked.is_none() && !forming;
    let head = match listing {
        true => row().key("market-head").w_full().h(42.0).gap(10.0).center_y().child(search).children(add).children(count).child(close),
        false => {
            // The way back sits where the search does, so the page starts at the same height as the list.
            let back_to = KINDS.iter().find(|(kind, ..)| *kind == open).map_or("", |(_, title, _)| title).to_lowercase();
            let (words, press): (String, fn(&mut State)) = if forming { ("Back".into(), State::close_own) } else { (format!("All {back_to}"), |s| s.pick_listing(None)) };
            let back = row()
                .key("market-back")
                .size(40.0, 40.0)
                .center()
                .radius(20.0)
                .hover_fill(k.c.hover)
                .role("button")
                .label(&words)
                .focusable(true)
                .on_press(press)
                .child(rune::icon(&glyphs::CHEVRON_LEFT, 26.0).color(k.c.icon_base));
            row().key("market-head").w_full().h(42.0).center_y().child(back).child(el().grow(1.0)).child(close)
        }
    };
    let mut top = col().w_full().px(side).pt(22.0).gap(16.0).pb(12.0).child(head);
    if listing {
        top = top.child(chips(s, k, open).key("market-chips"))
    }
    let scroll = col().key(format!("market-{open:?}")).w_full().grow(1.0).min_h(0.0).px(side).pt(8.0).pb(48.0).gap(28.0).scroll(ScrollSpec::default()).child(body);
    // The list fades out at the bottom instead of stopping at an edge.
    let paper = k.c.layer_01;
    // Where it all comes from, small in the corner over the fade.
    let source = format!("https://github.com/{}/tree/{}/{}", crate::market::REPO, crate::market::COMMIT, crate::market::CATALOG);
    let github = row()
        .key("market-github")
        .role("link")
        .label("View on GitHub")
        .focusable(true)
        .on_press(move |s: &mut State, tx: &mut rune::Tx| open_link(s, &source, tx))
        .child(label("View on GitHub", TextStyle::new(11.5, 500.0), k.c.text_muted));
    let fade = row()
        .key("market-fade")
        .h(52.0)
        .px(side)
        .pb(10.0)
        .gap(6.0)
        .items_end()
        .justify_end()
        .gradient(paper.alpha(0.0), paper)
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        // Said on the list only; a page or form just fades.
        .children(listing.then(|| label("Agents, skills and apps from OpenBot's open catalog.", TextStyle::new(11.5, 400.0), k.c.text_faint).key("market-from")))
        .children(listing.then_some(github));
    // Filters, tabs and search swap the list at once, without fading rows in and out.
    let main = col().grow(1.0).min_w(0.0).h_full().instant_changes().child(top).child(scroll).child(fade);
    Dialog::new("market", "Marketplace")
        .width(width)
        .header(false)
        .body_padded(false)
        .fit()
        .open(true)
        .on_close(State::close_market)
        .child(row().w_full().h(height).child(main))
        .build(k, layer);
}

/// All, then a chip for each category that has something.
fn chips(s: &State, k: &Kit, open: Kind) -> El {
    // Apps, Skills and Agents lead, strong; the categories follow, quiet.
    let kinds = KINDS.into_iter().map(|(kind, title, key)| {
        let on = kind == open;
        let chip = row().key(format!("market-{key}")).h(34.0).px(15.0).center_y().radius(17.0).role("tab").label(title).a11y_selected(on).focusable(true).on_press(move |s: &mut State| s.show_market(kind));
        let chip = if on { chip.fill(k.c.text_base) } else { chip.border(0.5, k.c.border_base).hover_fill(k.c.hover) };
        chip.child(label(title, k.ty.ui_medium, if on { k.c.bg_base } else { k.c.text_base }))
    });
    let all = row().gap(8.0).center_y().role("tablist").children(kinds);
    let Some(c) = &s.market.catalog else { return row().w_full().child(all) };
    let has = |category: &str| match open {
        Kind::Apps => c.apps.iter().any(|a| a.category == category),
        Kind::Skills => c.skills.iter().any(|x| x.category == category),
        Kind::Agents => c.agents.iter().any(|a| a.category == category),
    };
    let chip = |title: String, key: String, on: bool, pick: Option<String>| {
        let chip = row().key(key).h(34.0).px(12.0).center_y().radius(17.0).role("button").label(&title).focusable(true).on_press(move |s: &mut State| s.narrow_market(pick.clone()));
        let chip = if on { chip.fill(k.c.layer_03) } else { chip.hover_fill(k.c.hover) };
        chip.child(label(title, k.ty.ui, if on { k.c.text_base } else { k.c.text_muted }))
    };
    let picked = s.market.category.as_deref();
    let first = chip("All".into(), "chip-all".into(), picked.is_none(), None);
    let rest = CATEGORIES.into_iter().filter(|c| has(c)).map(|c| chip(category(c), format!("chip-{c}"), picked == Some(c), Some(c.to_owned())));
    let line = el().key("chip-line").w(1.0).h(20.0).mx(6.0).fill(k.c.border_base);
    row().w_full().gap(4.0).flex_wrap().center_y().child(all).child(line).child(first).children(rest)
}

fn lines(s: &State, open: Kind) -> Vec<Line> {
    let Some(c) = &s.market.catalog else { return vec![] };
    let m = &s.market;
    let mut all: Vec<Line> = match open {
        Kind::Agents => c.agents.iter().map(|a| Line { slug: a.slug.clone(), name: a.name.clone(), about: a.title.clone(), category: a.category.clone(), featured: a.featured, done: s.bots.iter().any(|b| b.name == a.name).then(|| "Added".into()) }).collect(),
        Kind::Skills => c
            .skills
            .iter()
            .map(|x| {
                let on = m.skills_on.as_ref().and_then(|on| on.get(&x.slug)).map_or(0, Vec::len);
                let done = match on {
                    0 => None,
                    1 => Some("On 1 bot".into()),
                    n => Some(format!("On {n} bots")),
                };
                Line { slug: x.slug.clone(), name: x.name.clone(), about: x.description.clone(), category: x.category.clone(), featured: false, done }
            })
            .collect(),
        Kind::Apps => c.apps.iter().map(|a| Line { slug: a.slug.clone(), name: a.name.clone(), about: a.tagline.clone(), category: a.category.clone(), featured: a.featured, done: m.servers.iter().any(|c| a.is(c)).then(|| "Connected".into()) }).collect(),
    };
    let query = m.query.text.trim().to_lowercase();
    all.retain(|l| query.is_empty() || [&l.name, &l.about, &l.category].iter().any(|t| t.to_lowercase().contains(&query)));
    all.retain(|l| m.category.as_ref().is_none_or(|c| *c == l.category));
    all.sort_by(|a, b| b.featured.cmp(&a.featured).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    all
}

fn category(words: &str) -> String {
    match words {
        "data-analytics" => "Data".into(),
        other => super::capital(other),
    }
}

/// A category's glyph and color, for the skills' pictures.
fn mark_of(category: &str) -> (&'static Icon, u32) {
    match category {
        "productivity" => (&CHECK, 0xe8873a),
        "coding" => (&CODE, 0x3b7bf0),
        "data-analytics" => (&CHART, 0x15a37a),
        "research" => (&FIND, 0x0e9fd6),
        "design" => (&PENCIL, 0xe0529c),
        "documents" => (&FILE, 0x8a5cf0),
        "automation" => (&RELOAD, 0xf0a020),
        _ => (&STAR, 0x6b7689),
    }
}

/// A listing's picture: an app's own, an agent's mochi, or a skill's category.
fn picture(s: &State, k: &Kit, open: Kind, line: &Line, size: f32) -> El {
    let tile = el().size(size, size).radius(size * 0.27).continuous_corners().center();
    match open {
        Kind::Apps => match s.market.icons.get(&line.slug) {
            Some(image) => tile.fill(rune::hex("#ffffff").unwrap_or(k.c.surface_raised)).border(0.5, k.c.border_muted).child(el().size(size * 0.72, size * 0.72).pixels(image.pixels())),
            None => tile.fill(k.c.layer_02).border(0.5, k.c.border_muted).child(label(line.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(), TextStyle::new(size * 0.4, 560.0), k.c.text_muted)),
        },
        Kind::Agents => {
            let look = s.market.catalog.as_ref().and_then(|c| c.agents.iter().find(|a| a.slug == line.slug)).map_or(crate::avatar::Look::shaped(crate::avatar::MOCHI, 0), crate::market::look_of);
            tile.child(still(look, size * 0.92, k.dark, Still::Front))
        }
        Kind::Skills => {
            let (glyph, color) = mark_of(&line.category);
            let color = rune::hex(&format!("#{color:06x}")).unwrap_or(k.c.text_accent);
            tile.fill(color).child(rune::icon(glyph, size * 0.45).color(rune::hex("#ffffff").unwrap_or(k.c.bg_base)))
        }
    }
}

/// One listing as a row: its picture and words open it, and its button does the usual thing.
fn row_of(s: &State, k: &Kit, open: Kind, line: &Line) -> El {
    let slug = line.slug.clone();
    let words = col().grow(1.0).min_w(0.0).gap(3.0).child(label(&line.name, k.ty.ui_medium, k.c.text_base).truncate()).child(label(&line.about, k.ty.ui, k.c.text_muted).truncate());
    let main = row()
        .key(format!("listing-{}", line.slug))
        .grow(1.0)
        .min_w(0.0)
        .gap(14.0)
        .center_y()
        .role("button")
        .label(&line.name)
        .focusable(true)
        .on_press(move |s: &mut State| s.pick_listing(Some(slug.clone())))
        .child(picture(s, k, open, line, 52.0))
        .child(words);
    let busy = s.market.busy.is_some();
    let action: El = match (&line.done, open) {
        (Some(done), Kind::Apps | Kind::Agents) => label(done, k.ty.ui, k.c.text_muted),
        (done, _) => {
            let slug = line.slug.clone();
            let (title, press): (String, Press) = match open {
                Kind::Agents => ("Add".into(), Box::new(move |s| s.add_agent(&slug))),
                Kind::Skills => (done.clone().unwrap_or_else(|| "Add".into()), Box::new(move |s| s.pick_listing(Some(slug.clone())))),
                Kind::Apps => {
                    let direct = s.market.catalog.as_ref().and_then(|c| c.apps.iter().find(|a| a.slug == slug)).is_some_and(|a| matches!(a.access(), Access::Open | Access::Browser));
                    ("Connect".into(), Box::new(move |s| if direct { s.connect_app(&slug) } else { s.pick_listing(Some(slug.clone())) }))
                }
            };
            row()
                .key(format!("do-{}", line.slug))
                .h(34.0)
                .px(16.0)
                .center_y()
                .radius(17.0)
                .fill(k.c.layer_02)
                .hover_fill(k.c.hover)
                .role("button")
                .label(&title)
                .focusable(!busy)
                .on_press(move |s: &mut State| if s.market.busy.is_none() { press(s) })
                .child(label(title, k.ty.ui, k.c.text_base))
        }
    };
    row().w_full().min_h(64.0).gap(14.0).center_y().child(main).child(action)
}

/// Rows two by two.
fn grid(s: &State, k: &Kit, open: Kind, lines: &[Line]) -> El {
    let mut grid = col().w_full().gap(18.0);
    for pair in lines.chunks(2) {
        let mut line = row().w_full().gap(48.0);
        for item in pair {
            line = line.child(row_of(s, k, open, item).flex_basis(0.0).grow(1.0).min_w(0.0))
        }
        if pair.len() == 1 {
            line = line.child(el().grow(1.0).flex_basis(0.0))
        }
        grid = grid.child(line)
    }
    grid
}

fn section(k: &Kit, key: String, title: &str, more: Option<String>, body: El) -> El {
    let view_all = more.map(|c| {
        row().key(format!("all-{c}")).role("button").label("View all").focusable(true).on_press(move |s: &mut State| s.narrow_market(Some(c.clone()))).child(label("View all", k.ty.ui, k.c.text_muted))
    });
    let head = row().w_full().center_y().child(label(title, TextStyle::new(17.0, 480.0), k.c.text_base).grow(1.0)).children(view_all);
    col().key(key).w_full().gap(16.0).child(head).child(body)
}

fn list(s: &State, k: &Kit, open: Kind) -> El {
    let all = lines(s, open);
    if all.is_empty() && s.market.query.text.trim().is_empty() && s.market.category.is_none() {
        return own_section(s, k, open).unwrap_or_else(|| col().w_full().child(label("Nothing matches.", k.ty.small, k.c.text_muted))).key("market-list");
    }
    if all.is_empty() {
        return col().w_full().child(label("Nothing matches.", k.ty.small, k.c.text_muted)).key("market-empty");
    }
    // Narrowed, or searched: all of it.
    if s.market.category.is_some() || !s.market.query.text.trim().is_empty() {
        return grid(s, k, open, &all).key("market-list");
    }
    let mut page = col().w_full().gap(36.0).key("market-list");
    if let Some(own) = own_section(s, k, open) {
        page = page.child(own)
    }
    let mine: Vec<&Line> = if open == Kind::Skills { all.iter().filter(|l| l.done.is_some()).collect() } else { vec![] };
    if !mine.is_empty() {
        let mine: Vec<Line> = mine.into_iter().map(|l| Line { slug: l.slug.clone(), name: l.name.clone(), about: l.about.clone(), category: l.category.clone(), featured: false, done: l.done.clone() }).collect();
        page = page.child(section(k, "section-mine".into(), "On your bots", None, grid(s, k, open, &mine)))
    }
    let featured: Vec<Line> = all.iter().filter(|l| l.featured).take(FEW).map(|l| Line { slug: l.slug.clone(), name: l.name.clone(), about: l.about.clone(), category: l.category.clone(), featured: true, done: l.done.clone() }).collect();
    if !featured.is_empty() {
        page = page.child(section(k, "section-featured".into(), "Recommended", None, grid(s, k, open, &featured)))
    }
    for c in CATEGORIES {
        let some: Vec<Line> = all.iter().filter(|l| l.category == c).map(|l| Line { slug: l.slug.clone(), name: l.name.clone(), about: l.about.clone(), category: l.category.clone(), featured: l.featured, done: l.done.clone() }).collect();
        if some.is_empty() {
            continue;
        }
        let more = (some.len() > FEW).then(|| c.to_owned());
        page = page.child(section(k, format!("section-{c}"), &category(c), more, grid(s, k, open, &some[..some.len().min(FEW)])))
    }
    page
}

/// A titled card of rows, as "Skills 4".
fn group(k: &Kit, key: &str, title: &str, count: Option<usize>, rows: Vec<El>) -> El {
    let mut box_ = card(k).py(4.0);
    for (at, row_) in rows.into_iter().enumerate() {
        if at > 0 {
            box_ = box_.child(row().w_full().px(18.0).child(super::theme::hairline(k)))
        }
        box_ = box_.child(row_)
    }
    let head = row().gap(8.0).center_y().px(2.0).child(label(title, k.ty.ui_medium, k.c.text_base)).children(count.map(|n| label(n.to_string(), k.ty.ui, k.c.text_faint)));
    col().key(key.to_owned()).w_full().gap(10.0).child(head).child(box_)
}

/// One row of a group: a glyph, a name, and a line under it.
fn item(k: &Kit, glyph: &'static Icon, name: &str, about: &str) -> El {
    let words = col().grow(1.0).min_w(0.0).gap(2.0).child(label(name, k.ty.ui, k.c.text_base).truncate()).children((!about.is_empty()).then(|| label(about, k.ty.small, k.c.text_muted).truncate()));
    row().w_full().min_h(60.0).px(18.0).py(10.0).gap(14.0).center_y().child(rune::icon(glyph, 18.0).color(k.c.icon_muted)).child(words)
}

/// The facts at the foot of a page, a label and a value to a row.
fn facts(k: &Kit, all: Vec<(&str, String)>) -> El {
    let rows = all.into_iter().filter(|(_, v)| !v.is_empty()).map(|(name, value)| {
        row().w_full().min_h(52.0).px(18.0).py(8.0).gap(16.0).center_y().child(label(name, k.ty.ui, k.c.text_base)).child(label(value, k.ty.ui, k.c.text_muted).wrap().align(rune::Align::End).grow(1.0).min_w(0.0))
    });
    group(k, "market-facts", "Information", None, rows.collect())
}

fn detail(s: &State, k: &Kit, open: Kind, slug: &str) -> El {
    let m = &s.market;
    let Some(c) = &m.catalog else { return el() };
    let small = |words: &str| label(words, k.ty.small, k.c.text_muted).wrap();
    let busy = m.busy.is_some();
    let fault = m.fault.as_ref().map(|f| label(f, k.ty.small, k.c.danger.fg).wrap().key("market-fault"));
    let mut page = col().key("market-detail").w_full().gap(26.0);
    // Its picture and name, with the main button on the right, then what it is.
    let header = |name: &str, category_of: &str, about: &str, button: Option<El>| {
        let line = Line { slug: slug.to_owned(), name: name.to_owned(), about: String::new(), category: category_of.to_owned(), featured: false, done: None };
        let top = row().w_full().gap(16.0).center_y().child(picture(s, k, open, &line, 60.0)).child(label(name, TextStyle::new(21.0, 500.0), k.c.text_base).wrap().max_lines(2).grow(1.0).min_w(0.0)).children(button);
        col().key("listing-words").w_full().gap(16.0).child(top).children((!about.is_empty()).then(|| label(about, TextStyle::new(15.0, 400.0), k.c.text_muted).wrap()))
    };
    let pill = |title: &str, key: &str, ready: bool, press: Box<dyn Fn(&mut State)>| {
        let title = if busy { m.busy.clone().unwrap_or_default() } else { title.to_owned() };
        Button::new(title).variant(ButtonVariant::Submit).disabled(busy || !ready).on_press(move |s: &mut State| press(s)).build(k).key(key.to_owned())
    };
    let count = |n: usize, one: &str, many: &str| match n {
        0 => String::new(),
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    match open {
        Kind::Agents => {
            let Some(a) = c.agents.iter().find(|a| a.slug == slug) else { return page };
            let had = s.bots.iter().any(|b| b.name == a.name);
            let made = a.slug.clone();
            let add = pill(if had { "Add Another" } else { "Add" }, "market-add", true, Box::new(move |s| s.add_agent(&made)));
            page = page.child(header(&a.name, &a.category, &a.title, Some(add)));
            page = page.children(had.then(|| small("You have a bot of this name.").key("agent-had"))).children(fault);
            if !a.skills.is_empty() {
                let rows = a.skills.iter().map(|slug| match c.skill(slug) {
                    Some(x) => item(k, mark_of(&x.category).0, &x.name, &x.description),
                    None => item(k, &FILE, slug, ""),
                });
                page = page.child(group(k, "agent-skills", "Skills", Some(a.skills.len()), rows.collect()))
            }
            if !a.routines.is_empty() {
                let rows = a.routines.iter().map(|routine| {
                    let when = routine.schedule["kind"].as_str().map(super::capital).unwrap_or_default();
                    let time = routine.schedule["time"].as_str().unwrap_or_default();
                    let paused = if routine.active { "" } else { " · Paused until you turn it on" };
                    item(k, &glyphs::CLOCK, &routine.name, &format!("{when} {time}{paused}"))
                });
                page = page.child(group(k, "agent-routines", "Routines", Some(a.routines.len()), rows.collect()))
            }
            let words = col().w_full().px(18.0).py(14.0).child(label(&a.description, k.ty.ui, k.c.text_base).wrap().w_full().min_w(0.0).selectable(true).key("agent-words-text"));
            page = page.child(group(k, "agent-words", "Instructions", None, vec![words]));
            let has = [count(a.skills.len(), "skill", "skills"), count(a.routines.len(), "routine", "routines")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
            page.child(facts(k, vec![("Made by", "OpenBot".into()), ("Category", category(&a.category)), ("Comes with", has), ("License", "Noncommercial use".into())]))
        }
        Kind::Skills => {
            let Some(x) = c.skill(slug) else { return page };
            let changed = m.has.as_ref().is_some_and(|has| s.bots.iter().any(|b| has.contains(&b.id) != m.ticked.contains(&b.id)));
            let saved = x.slug.clone();
            let save = pill("Save", "market-save", changed, Box::new(move |s| s.save_skill(&saved)));
            page = page.child(header(&x.name, &x.category, &x.description, Some(save))).children(fault);
            let bots = match &m.has {
                None => vec![col().key("skill-looking").w_full().min_h(52.0).px(18.0).justify_center().child(small("Looking at your bots"))],
                Some(_) => s
                    .bots
                    .iter()
                    .enumerate()
                    .map(|(at, bot)| {
                        let id = bot.id.clone();
                        let switch = Switch::new(m.ticked.contains(&bot.id)).label(&bot.name).hide_label().disabled(busy).on_toggle(move |s: &mut State| s.tick_bot(&id)).build(k).key(format!("skill-bot-{at}"));
                        row().w_full().min_h(52.0).px(18.0).gap(14.0).center_y().child(avatar_of(s, k, &bot.id)).child(label(&bot.name, k.ty.ui, k.c.text_base).grow(1.0)).child(switch)
                    })
                    .collect(),
            };
            page = page.child(group(k, "skill-bots", "Your bots", Some(s.bots.len()), bots));
            let on = s.bots.iter().filter(|b| m.ticked.contains(&b.id)).count();
            page.child(facts(k, vec![("Category", category(&x.category)), ("On", count(on, "bot", "bots")), ("License", x.license_words())]))
        }
        Kind::Apps => {
            let Some(a) = c.apps.iter().find(|a| a.slug == slug) else { return page };
            let connected = m.servers.iter().any(|c| a.is(c));
            let made = a.slug.clone();
            let button = if connected {
                Button::new("Disconnect").disabled(busy).on_press(move |s: &mut State| s.disconnect_app(&made)).build(k).key("app-disconnect")
            } else {
                pill("Connect", "app-connect", true, Box::new(move |s| s.connect_app(&made)))
            };
            let about = if a.description.trim().is_empty() { &a.tagline } else { &a.description };
            page = page.child(header(&a.name, &a.category, about, Some(button)));
            page = page.children(connected.then(|| small("Connected. Every bot can use it.").key("app-connected"))).children(fault);
            let access = a.access();
            match &access {
                Access::Keys(fields, docs) => {
                    let mut rows = vec![];
                    for (at, field) in fields.iter().enumerate() {
                        let Some((_, text)) = m.keys.get(at) else { continue };
                        let input = TextInput::new(text)
                            .label(&field.label)
                            .placeholder(if field.placeholder.is_empty() { &field.label } else { &field.placeholder })
                            .width(None)
                            .on_edit_opt(move |s: &mut State| s.market.keys.get_mut(at).map(|(_, text)| text))
                            .build(k)
                            .key(format!("app-key-{at}"));
                        rows.push(col().w_full().min_w(0.0).px(18.0).py(12.0).gap(6.0).child(label(&field.label, k.ty.ui, k.c.text_base)).child(input).children((!field.hint.is_empty()).then(|| small(&field.hint))))
                    }
                    if !docs.is_empty() {
                        let url = docs.clone();
                        let link = row().key("app-docs").role("link").label("Get a key").focusable(true).on_press(move |s: &mut State, tx: &mut rune::Tx| open_link(s, &url, tx)).child(label("Get a key", k.ty.ui, k.c.text_accent));
                        rows.push(row().w_full().px(18.0).py(12.0).child(link))
                    }
                    page = page.child(group(k, "app-keys", "Keys", None, rows))
                }
                Access::Local(steps) => page = page.child(group(k, "app-first", "Before you connect", None, steps.iter().map(|step| item(k, &CHECK, step, "")).collect())),
                Access::Browser | Access::Open => {}
            }
            let sign_in = match access {
                Access::Browser => "In the Screen panel",
                Access::Keys(..) => "With a key",
                Access::Local(_) => "On this Mac",
                Access::Open => "None needed",
            };
            let runs = match a.server["command"].as_str().filter(|c| !c.is_empty()) {
                Some(program) => format!("On the Mac that runs your bots · {program}"),
                None => a.server["url"].as_str().and_then(|u| u.split('/').nth(2)).map(|host| format!("Online · {host}")).unwrap_or_default(),
            };
            page.child(facts(k, vec![("Category", category(&a.category)), ("Sign-in", sign_in.into()), ("Runs", runs)]))
        }
    }
}

/// A bot's face, still, for a row.
fn avatar_of(s: &State, k: &Kit, id: &str) -> El {
    let look = crate::avatar::Look::new(s.bot(id).map(|b| b.avatar_seed.as_str()).filter(|seed| !seed.is_empty()).unwrap_or(id));
    still(look, 28.0, k.dark, Still::Front)
}

/// What the user added themselves: tools that aren't from the Marketplace, or skills that aren't.
fn own_section(s: &State, k: &Kit, open: Kind) -> Option<El> {
    let c = s.market.catalog.as_ref()?;
    let mut rows: Vec<El> = vec![];
    let tile = |name: &str| {
        el().size(52.0, 52.0)
            .radius(14.0)
            .continuous_corners()
            .center()
            .fill(k.c.layer_02)
            .border(0.5, k.c.border_muted)
            .child(label(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(), TextStyle::new(20.0, 560.0), k.c.text_muted))
    };
    let line = |key: String, name: &str, about: &str, picture: El, button: El| {
        let words = col().grow(1.0).min_w(0.0).gap(3.0).child(label(name, k.ty.ui_medium, k.c.text_base).truncate()).child(label(about, k.ty.ui, k.c.text_muted).truncate());
        row().key(key).w_full().min_h(64.0).gap(14.0).center_y().child(picture).child(words).child(button)
    };
    let remove = |key: String, press: Box<dyn Fn(&mut State)>| {
        row().key(key).h(34.0).px(16.0).center_y().radius(17.0).fill(k.c.layer_02).hover_fill(k.c.hover).role("button").label("Remove").focusable(true).on_press(move |s: &mut State| press(s)).child(label("Remove", k.ty.ui, k.c.text_base))
    };
    match open {
        Kind::Apps => {
            for server in &s.market.servers {
                if c.apps.iter().any(|a| a.is(server)) || crate::computer::is_ours(server) {
                    continue;
                }
                let (Some(id), name) = (server["id"].as_str(), server["name"].as_str().unwrap_or("Tool")) else { continue };
                let about = server["url"].as_str().filter(|u| !u.is_empty()).map(str::to_owned).unwrap_or_else(|| {
                    let args: Vec<String> = server["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_owned)).collect();
                    format!("{} {}", server["command"].as_str().unwrap_or_default(), crate::market::join_args(&args)).trim().to_owned()
                });
                let id = id.to_owned();
                let gone = id.clone();
                rows.push(line(format!("own-app-{id}"), name, &about, tile(name), remove(format!("remove-app-{id}"), Box::new(move |s| s.remove_own(&gone)))))
            }
        }
        Kind::Skills => {
            // Only those Mochis added, which it can take off again.
            let mut own: Vec<(&String, &Vec<String>)> = s.market.own_skills.iter().filter(|(slug, _)| c.skill(slug).is_none()).collect();
            own.sort();
            for (slug, bots) in own {
                let about = if bots.len() == 1 { "On 1 bot".to_owned() } else { format!("On {} bots", bots.len()) };
                let gone = slug.clone();
                let (glyph, color) = mark_of("other");
                let picture = el().size(52.0, 52.0).radius(14.0).continuous_corners().center().fill(rune::hex(&format!("#{color:06x}")).unwrap_or(k.c.text_accent)).child(rune::icon(glyph, 23.0).color(rune::hex("#ffffff").unwrap_or(k.c.bg_base)));
                rows.push(line(format!("own-skill-{slug}"), slug, &about, picture, remove(format!("remove-skill-{slug}"), Box::new(move |s| s.remove_own_skill(&gone)))))
            }
        }
        Kind::Agents => {}
    }
    if rows.is_empty() {
        return None;
    }
    let mut grid = col().w_full().gap(18.0);
    let mut rows = rows.into_iter().peekable();
    while let Some(first) = rows.next() {
        let second = rows.next().map(|r| r.flex_basis(0.0).grow(1.0).min_w(0.0)).unwrap_or_else(|| el().grow(1.0).flex_basis(0.0));
        grid = grid.child(row().w_full().gap(48.0).child(first.flex_basis(0.0).grow(1.0).min_w(0.0)).child(second))
    }
    Some(section(k, "section-own".into(), "Your own", None, grid))
}

/// The form for an app or a skill of one's own.
fn own_form(s: &State, k: &Kit) -> El {
    let m = &s.market;
    let busy = m.busy.is_some();
    let small = |words: &str| label(words, k.ty.small, k.c.text_muted).wrap();
    let heading = |words: &str| label(words, k.ty.ui_medium, k.c.text_base);
    let fault = m.fault.as_ref().map(|f| label(f, k.ty.small, k.c.danger.fg).wrap().key("own-fault"));
    let title = |words: &str, about: &str| col().gap(4.0).child(label(words, TextStyle::new(19.0, 520.0), k.c.text_base)).child(small(about));
    let pick = |key: &str, items: [(&str, bool); 2], press: [fn(&mut State); 2]| {
        let mut all = row().key(key.to_owned()).gap(2.0).padding(3.0).radius(19.0).fill(k.c.layer_02).role("tablist");
        for ((name, on), press) in items.into_iter().zip(press) {
            let item = row().key(format!("{key}-{}", name.to_lowercase().replace(' ', "-"))).h(32.0).px(14.0).center_y().radius(16.0).role("tab").label(name).a11y_selected(on).focusable(true).on_press(press);
            let item = if on { item.fill(k.c.layer_01) } else { item.hover_fill(k.c.hover) };
            all = all.child(item.child(label(name, if on { k.ty.ui_medium } else { k.ty.ui }, k.c.text_base)))
        }
        row().child(all)
    };
    let field = |name: &str, input: El, hint: Option<&str>| col().w_full().gap(6.0).child(heading(name)).child(input).children(hint.map(small));
    let submit = |title: &str, key: &str, press: fn(&mut State)| {
        let title = if busy { m.busy.clone().unwrap_or_default() } else { title.to_owned() };
        Button::new(title).variant(ButtonVariant::Submit).disabled(busy).on_press(press).build(k).key(key.to_owned())
    };
    let mut page = col().key("own-form").w_full().gap(18.0).max_w(620.0);
    match &m.custom {
        Custom::None => page,
        Custom::App(form) => {
            page = page.child(title("Add an App", "Any MCP server: one online, or a program on this Mac. Every bot can use it."));
            let paste = TextInput::new(&form.paste).label("Paste a config").placeholder("{\"mcpServers\": {…}}").width(None).on_edit_opt(|s: &mut State| s.own_app_mut().map(|f| &mut f.paste)).on_submit(|s: &mut State, _| s.fill_pasted()).build(k).key("own-paste");
            let fill = Button::new("Fill In").variant(ButtonVariant::Ghost).disabled(form.paste.text.trim().is_empty()).on_press(State::fill_pasted).build(k).key("own-fill");
            page = page.child(field("Have a config?", row().w_full().gap(8.0).center_y().child(paste.grow(1.0)).child(fill), Some("Paste the JSON from the app's docs, and Mochis fills in the rest.")));
            page = page.child(pick("own-where", [("Online", !form.local), ("On This Mac", form.local)], [|s| if let Some(f) = s.own_app_mut() { f.local = false }, |s| if let Some(f) = s.own_app_mut() { f.local = true }]));
            let input = |text: &rune::TextEdit, name: &str, hint: &str, key: &str, lens: fn(&mut State) -> Option<&mut rune::TextEdit>| TextInput::new(text).label(name).placeholder(hint).width(None).on_edit_opt(lens).build(k).key(key.to_owned());
            page = page.child(field("Name", input(&form.name, "Name", "Acme", "own-name", |s| s.own_app_mut().map(|f| &mut f.name)), None));
            if form.local {
                page = page.child(field("Command", input(&form.command, "Command", "npx", "own-command", |s| s.own_app_mut().map(|f| &mut f.command)), None));
                page = page.child(field("Arguments", input(&form.args, "Arguments", "-y @acme/mcp-server", "own-args", |s| s.own_app_mut().map(|f| &mut f.args)), None));
            } else {
                page = page.child(field("Server URL", input(&form.url, "Server URL", "https://example.com/mcp", "own-url", |s| s.own_app_mut().map(|f| &mut f.url)), Some("If it needs a sign-in, its page opens in the Screen panel.")));
            }
            let (pairs, one, hint) = if form.local { ("Environment Variables", "Add Variable", "API_KEY") } else { ("Headers", "Add Header", "Authorization") };
            let mut list = col().w_full().gap(8.0);
            for (at, (key, value)) in form.pairs.iter().enumerate() {
                let name = TextInput::new(key).label("Name").placeholder(hint).width(None).on_edit_opt(move |s: &mut State| s.own_app_mut().and_then(|f| f.pairs.get_mut(at)).map(|p| &mut p.0)).build(k).key(format!("own-key-{at}"));
                let value = TextInput::new(value).label("Value").placeholder("Value").width(None).on_edit_opt(move |s: &mut State| s.own_app_mut().and_then(|f| f.pairs.get_mut(at)).map(|p| &mut p.1)).build(k).key(format!("own-value-{at}"));
                let gone = row()
                    .key(format!("own-drop-{at}"))
                    .size(32.0, 32.0)
                    .center()
                    .radius(16.0)
                    .hover_fill(k.c.hover)
                    .role("button")
                    .label("Remove")
                    .on_press(move |s: &mut State| if let Some(f) = s.own_app_mut() { f.pairs.remove(at); })
                    .child(rune::icon(&glyphs::CLOSE, 16.0).color(k.c.icon_muted));
                list = list.child(row().key(format!("own-pair-{at}")).w_full().gap(8.0).center_y().child(name.flex_basis(0.0).grow(1.0)).child(value.flex_basis(0.0).grow(1.5)).child(gone))
            }
            let more = Button::new(one).variant(ButtonVariant::Ghost).on_press(|s: &mut State| if let Some(f) = s.own_app_mut() { f.pairs.push(Default::default()) }).build(k).key("own-more");
            page = page.child(col().w_full().gap(8.0).child(heading(pairs)).child(list).child(row().child(more)));
            page.children(fault).child(row().child(submit("Connect", "own-connect", State::connect_own)))
        }
        Custom::Skill(form) => {
            page = page.child(title("New Skill", "Instructions a bot follows for one kind of task. It goes in the bot's folder as a SKILL.md."));
            page = page.child(pick("own-how", [("From GitHub", !form.written), ("Write One", form.written)], [|s| if let Some(f) = s.own_skill_mut() { f.written = false }, |s| if let Some(f) = s.own_skill_mut() { f.written = true }]));
            if form.written {
                let name = TextInput::new(&form.name).label("Name").placeholder("Weekly notes").width(None).on_edit_opt(|s: &mut State| s.own_skill_mut().map(|f| &mut f.name)).build(k).key("own-skill-name");
                let about = TextInput::new(&form.about).label("When to use it").placeholder("Use when asked to sum up the week's notes").width(None).on_edit_opt(|s: &mut State| s.own_skill_mut().map(|f| &mut f.about)).build(k).key("own-skill-about");
                let words = TextArea::new(&form.words).label("Instructions").placeholder("What the bot should do, step by step").width(None).auto_grow(5, 14).return_inserts_newline(true).on_edit_opt(|s: &mut State| s.own_skill_mut().map(|f| &mut f.words)).build(k).key("own-skill-words");
                page = page.child(field("Name", name, None)).child(field("When to use it", about, Some("The bot reads this to decide when the skill fits."))).child(field("Instructions", words, None));
            } else {
                let link = TextInput::new(&form.link).label("Link").placeholder("https://github.com/owner/repo/tree/main/skills/name").width(None).on_edit_opt(|s: &mut State| s.own_skill_mut().map(|f| &mut f.link)).on_submit(|s: &mut State, _| s.find_own_skill()).build(k).key("own-link");
                let find = Button::new("Find").variant(ButtonVariant::Ghost).disabled(busy || form.link.text.trim().is_empty()).on_press(State::find_own_skill).build(k).key("own-find");
                page = page.child(field("Link to its folder", row().w_full().gap(8.0).center_y().child(link.grow(1.0)).child(find), Some("A public folder on GitHub with a SKILL.md in it.")));
                if let Some(found) = &form.found {
                    let files = if found.files.len() == 1 { "1 file".to_owned() } else { format!("{} files", found.files.len()) };
                    page = page.child(card(k).key("own-found").padding(14.0).gap(4.0).child(label(&found.name, k.ty.ui_medium, k.c.text_base)).child(small(&found.description)).child(label(files, k.ty.small, k.c.text_faint)))
                }
            }
            let mut bots = card(k).key("own-bots");
            for (at, bot) in s.bots.iter().enumerate() {
                if at > 0 {
                    bots = bots.child(row().w_full().px(14.0).child(super::theme::hairline(k)))
                }
                let id = bot.id.clone();
                let switch = Switch::new(form.ticked.contains(&bot.id)).label(&bot.name).hide_label().disabled(busy).on_toggle(move |s: &mut State| s.tick_own(&id)).build(k).key(format!("own-bot-{at}"));
                bots = bots.child(row().w_full().min_h(48.0).px(14.0).gap(12.0).center_y().child(label(&bot.name, k.ty.ui, k.c.text_base).grow(1.0)).child(switch))
            }
            page.child(col().gap(6.0).child(heading("For")).child(bots)).children(fault).child(row().child(submit("Save", "own-save", State::save_own_skill)))
        }
    }
}
