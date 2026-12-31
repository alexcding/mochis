//! What the user fills in: a bot, a group, a routine, and "are you sure".
use crate::api::encode;
use crate::avatar::Look;
use crate::state::{Chat, Making, Naming, Panel, State};
use crate::types::*;
use rune::TextEdit;
use serde_json::{Value, json};

pub enum Sheet {
    None,
    /// A new bot. A bot that exists is changed in the details panel.
    Bot(BotForm),
    Channel(ChannelForm),
    Routine(RoutineForm),
    Delete(Target),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Bot(String),
    Channel(String),
    Routine(String),
    Thread(String),
}

pub struct BotForm {
    /// None for a new bot.
    pub id: Option<String>,
    pub look: Look,
    pub name: TextEdit,
    pub title: TextEdit,
    pub description: TextEdit,
    /// The provider and model, as `provider/model`.
    pub model: String,
    pub effort: String,
    /// One of `LEVELS`, or empty until the engine has said what the bot may do now.
    pub level: String,
}

/// A group before its first message.
#[derive(Default)]
pub struct GroupForm {
    pub to: TextEdit,
    /// Empty to use the bots' names.
    pub name: TextEdit,
    pub members: Vec<String>,
    /// Whether it is being made.
    pub busy: bool,
}

/// A group's settings.
pub struct ChannelForm {
    pub id: String,
    pub name: TextEdit,
    pub instructions: TextEdit,
    pub members: Vec<String>,
    pub lead: String,
}

pub struct RoutineForm {
    pub id: Option<String>,
    pub name: TextEdit,
    pub instruction: TextEdit,
    pub active: bool,
    pub kind: String,
    /// Minutes past the hour for an hourly routine, or else a time of day.
    pub time: TextEdit,
    /// The weekday (0 is Sunday) or the day of the month.
    pub day: u32,
    /// A schedule made elsewhere that this form can't show. Saving keeps it.
    pub other: Option<Value>,
}

impl RoutineForm {
    pub fn new(routine: Option<&Routine>) -> Self {
        let schedule = routine.map_or_else(|| json!({"kind": "daily", "time": "09:00"}), |r| r.trigger.schedule.clone());
        let kind = schedule["kind"].as_str().unwrap_or_default().to_owned();
        let known = KINDS.iter().any(|(k, _)| *k == kind);
        let time = match schedule["minute"].as_u64() {
            Some(minute) => minute.to_string(),
            None => schedule["time"].as_str().unwrap_or("09:00").to_owned(),
        };
        Self {
            id: routine.map(|r| r.id.clone()),
            name: TextEdit::new(routine.map_or("", |r| &r.name)),
            instruction: TextEdit::new(routine.map_or("", |r| &r.instruction)),
            active: routine.is_none_or(|r| r.active),
            time: TextEdit::new(time),
            day: schedule["weekday"].as_u64().or(schedule["day"].as_u64()).unwrap_or(1) as u32,
            other: (!known).then_some(schedule),
            kind: if known { kind } else { "other".into() },
        }
    }

    pub fn schedule(&self) -> Result<Value, &'static str> {
        if let (Some(other), "other") = (&self.other, self.kind.as_str()) {
            return Ok(other.clone());
        }
        let text = self.time.text.trim();
        if self.kind == "hourly" {
            let minute = text.parse::<u32>().ok().filter(|m| *m < 60).ok_or("Enter a minute from 0 to 59.")?;
            return Ok(json!({"kind": "hourly", "minute": minute}));
        }
        let time = text
            .split_once(':')
            .and_then(|(h, m)| Some((h.parse::<u32>().ok().filter(|h| *h < 24)?, m.parse::<u32>().ok().filter(|m| *m < 60)?)))
            .map(|(h, m)| format!("{h:02}:{m:02}"))
            .ok_or("Enter a time such as 09:00.")?;
        Ok(match self.kind.as_str() {
            "weekly" => json!({"kind": "weekly", "weekday": self.day.min(6), "time": time}),
            "monthly" => json!({"kind": "monthly", "day": self.day.clamp(1, 31), "time": time}),
            kind => json!({"kind": kind, "time": time}),
        })
    }
}

pub const KINDS: [(&str, &str); 5] =
    [("hourly", "Every hour"), ("daily", "Every day"), ("weekdays", "Weekdays"), ("weekly", "Every week"), ("monthly", "Every month")];
pub const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// A schedule in words.
pub fn describe(schedule: &Value) -> String {
    let time = schedule["time"].as_str().unwrap_or_default();
    match schedule["kind"].as_str().unwrap_or_default() {
        "hourly" => format!("Every hour at :{:02}", schedule["minute"].as_u64().unwrap_or(0)),
        "daily" => format!("Every day at {time}"),
        "weekdays" => format!("Weekdays at {time}"),
        "weekly" => format!("Every {} at {time}", WEEKDAYS[schedule["weekday"].as_u64().unwrap_or(0).min(6) as usize]),
        "monthly" => format!("Day {} of each month at {time}", schedule["day"].as_u64().unwrap_or(1)),
        "interval" => format!("Every {} {}", schedule["amount"], schedule["unit"].as_str().unwrap_or_default()),
        _ => "Custom schedule".into(),
    }
}

/// This Mac's time zone name, such as `Europe/Oslo`.
pub fn time_zone() -> String {
    let link = std::fs::read_link("/etc/localtime").unwrap_or_default();
    link.to_string_lossy().split_once("zoneinfo/").map_or_else(|| "UTC".into(), |(_, name)| name.to_owned())
}

/// What a bot may do, from least to most.
pub const LEVELS: [(&str, &str, &str); 3] = [
    ("workspace", "Its own folder", "It asks before it edits files elsewhere, and its commands can't change them. Temporary folders are allowed."),
    ("ask", "Everything, but ask first", "It can use anything on this Mac, and asks before it leaves its folder."),
    ("full", "Everything", "It can change anything on this Mac without asking."),
];

/// A setting that is saved on its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setting {
    Look,
    Description,
    Model,
    /// How much it thinks.
    Thinking,
}

/// Whether a model can ask first while it has full access. The engine allows Claude every tool then.
pub fn can_ask(model: &str) -> bool {
    !model.starts_with("claude/")
}

/// A new bot's first message, which the engine requires. The bot has full access until its limits
/// take hold (see `State::settle`), so this asks for no work.
pub const INTRODUCTION: &str = "Introduce yourself in one short sentence. Don't use any tools.";

/// The limits the engine keeps for a level.
fn limits(id: &str, level: &str) -> Value {
    match level {
        "workspace" => json!({"agentId": id, "access": "workspace", "autoApprove": false}),
        level => json!({"agentId": id, "access": "full", "autoApprove": level == "full"}),
    }
}
const LIMITS: &str = "/v1/admin/agents/settings/update";

impl Access {
    /// Which of `LEVELS` this is.
    fn level(&self) -> &'static str {
        match (self.access.as_str(), self.auto_approve || self.auto_approve_locked) {
            ("workspace", _) => "workspace",
            (_, false) => "ask",
            _ => "full",
        }
    }
}

/// A group's name when the user hasn't given one.
pub fn group_name(names: &[String]) -> String {
    let mut name = match names {
        [all @ .., last] if !all.is_empty() => format!("{} and {last}", all.join(", ")),
        _ => names.concat(),
    };
    if name.chars().count() > 80 {
        name = format!("{} and {} more", names[0].chars().take(60).collect::<String>(), names.len() - 1)
    }
    name
}

impl State {
    /// Opens the dialog for a new bot. The first bot has a screen of its own.
    pub fn new_bot(&mut self) {
        if self.phase != crate::engine::Phase::Ready || self.macs.away.is_some() || self.bots.is_empty() && !self.signed_in() {
            return;
        }
        self.sheet = Sheet::Bot(self.blank_bot());
    }

    pub fn blank_bot(&self) -> BotForm {
        BotForm {
            id: None,
            look: Look::any(),
            name: focused(),
            title: TextEdit::new(""),
            description: TextEdit::new(""),
            // Left out until the bot is made, because the first bot's form can open before the
            // engine has listed its models.
            model: String::new(),
            effort: String::new(),
            level: "workspace".into(),
        }
    }

    /// The bot being made or changed.
    pub fn bot_form(&mut self) -> Option<&mut BotForm> {
        match &mut self.sheet {
            Sheet::Bot(form) => Some(form),
            _ => self.form.as_mut(),
        }
    }

    pub fn edit_bot(&mut self, id: &str) {
        let Some(bot) = self.bot(id) else { return };
        self.form = Some(BotForm {
            id: Some(bot.id.clone()),
            look: Look::new(if bot.avatar_seed.is_empty() { &bot.id } else { &bot.avatar_seed }),
            name: TextEdit::new(&bot.name),
            title: TextEdit::new(&bot.title),
            description: TextEdit::new(&bot.description),
            model: format!("{}/{}", bot.provider, bot.model),
            effort: bot.reasoning_effort.clone(),
            level: String::new(),
        });
        self.load_level(id)
    }

    /// Reads what a bot may do into its open settings. The copy of a gateway that is away doesn't have it.
    pub fn load_level(&self, id: &str) {
        if self.macs.away.is_some() {
            return;
        }
        let (body, id) = (json!({"agentId": id}), id.to_owned());
        self.ask(
            move |api| api.post::<Access>("/v1/admin/agents/settings", body),
            move |s, answer, _| match (answer, &mut s.form) {
                (Ok(now), Some(form)) if form.id == Some(id) => {
                    form.level = now.level().into()
                }
                (Err(e), _) => s.fail(e),
                _ => {}
            },
        );
    }

    pub fn model(&self, key: &str) -> Option<&Model> {
        self.models.iter().find(|m| format!("{}/{}", m.provider, m.id) == key)
    }

    /// Makes the bot in the open form and opens its chat.
    /// The model and effort for a new bot: the open bot's, since that is the one the user last chose, or else
    /// the first of a tool that is signed in.
    pub fn usual_model(&self) -> Option<(String, String)> {
        let current = self.open_bot().map(|b| (format!("{}/{}", b.provider, b.model), b.reasoning_effort.clone()));
        // A tool can be installed and signed out, and its models are listed all the same.
        let ready = |m: &&Model| self.providers.iter().any(|p| p.id == m.provider && p.state == "available");
        current.or_else(|| self.choices().find(ready).or_else(|| self.choices().next()).map(|m| (format!("{}/{}", m.provider, m.id), m.default_reasoning_effort.clone())))
    }

    pub fn create_bot(&mut self) {
        let usual = self.usual_model();
        let Some(form) = self.bot_form() else { return };
        let name = form.name.text.trim().to_owned();
        if name.is_empty() || form.id.is_some() {
            return;
        }
        if form.model.is_empty() {
            let Some((model, effort)) = usual else {
                return self.notice = Some("The engine hasn't listed any models yet. Try again in a moment.".into());
            };
            (form.model, form.effort) = (model, effort)
        }
        let Some((provider, model)) = form.model.split_once('/') else { return };
        let body = json!({
            "name": name, "description": form.description.text.trim(), "provider": provider, "model": model,
            "reasoningEffort": form.effort, "avatarSeed": form.look.seed(), "avatarHue": null, "initialMessage": INTRODUCTION,
        });
        let level = form.level.clone();
        self.creating = Some(Making { name: name.clone(), look: form.look, shown: true });
        (self.sheet, self.form) = (Sheet::None, None);
        self.try_change("POST", "/v1/agents".into(), body, move |s, answer| {
            let shown = s.creating.take().is_none_or(|made| made.shown);
            let bot = match answer {
                Ok(bot) => bot,
                Err(e) => return s.not_made(e),
            };
            let id = bot["id"].as_str().unwrap_or_default().to_owned();
            if let Ok(bot) = serde_json::from_value::<Bot>(bot)
                && s.bot(&id).is_none()
            {
                s.bots.push(bot)
            }
            s.set_level(&id, &level, true);
            if shown {
                s.show(Chat::Bot(id));
                s.show_panel(Panel::Home)
            }
        });
    }

    /// Saves what a bot may do. A session keeps the limits it started with, so tighter ones need a
    /// new session, and nothing is sent to the bot until it has one.
    pub fn set_level(&mut self, id: &str, level: &str, new: bool) {
        let (id, wanted) = (id.to_owned(), level.to_owned());
        if level != "full" {
            self.settling.insert(id.clone());
        }
        let body = limits(&id, level);
        self.try_change("POST", LIMITS.into(), body, move |s, answer| match answer {
            Ok(_) => s.settle(id),
            Err(e) => {
                s.settling.remove(&id);
                s.keep_level(&id, &wanted, new, e)
            }
        });
    }

    /// Limits weren't saved, so the bot has those from before. Shows them, and says so.
    fn keep_level(&mut self, id: &str, wanted: &str, new: bool, e: anyhow::Error) {
        let name = self.name(id);
        self.notice = Some(match new {
            // This is how the engine makes a bot.
            true if wanted != "full" => format!("{name} can change everything on this Mac, because its limits weren't saved. Set them in its settings before you give it work. {e:#}"),
            _ => format!("What {name} can change is as it was, because that wasn't saved. {e:#}"),
        });
        if let Some(form) = self.form.as_mut().filter(|f| f.id.as_deref() == Some(id) && f.level == wanted) {
            form.level.clear();
            self.load_level(id)
        }
    }

    /// Changes what the open bot may do.
    pub fn choose_level(&mut self, level: &str) {
        let Some(form) = &mut self.form else { return };
        let Some(id) = form.id.clone().filter(|_| form.level != level) else { return };
        form.level = level.to_owned();
        self.set_level(&id, level, false)
    }

    /// Saves one of the open bot's settings. The others may be half typed, or changed elsewhere since.
    pub fn update_bot(&mut self, what: Setting) {
        let Some(form) = &self.form else { return };
        let Some(id) = form.id.clone() else { return };
        let Some(bot) = self.bots.iter_mut().find(|b| b.id == id) else { return };
        // It shows now. The engine sends the bots again once it has saved this.
        let body = match what {
            Setting::Look => {
                bot.avatar_seed = form.look.seed();
                json!({"avatarSeed": bot.avatar_seed})
            }
            Setting::Description => {
                bot.description = form.description.text.trim().to_owned();
                json!({"description": bot.description})
            }
            Setting::Thinking => {
                bot.reasoning_effort = form.effort.clone();
                json!({"reasoningEffort": bot.reasoning_effort})
            }
            Setting::Model => {
                let Some((provider, model)) = form.model.split_once('/') else { return };
                (bot.provider, bot.model, bot.reasoning_effort) = (provider.to_owned(), model.to_owned(), form.effort.clone());
                json!({"provider": provider, "model": model, "reasoningEffort": form.effort})
            }
        };
        self.change("PATCH", format!("/v1/agents/{}", encode(&id)), body, |_, _| {});
    }

    pub fn start_naming(&mut self, what: Naming) {
        let Some(bot) = self.open_bot() else { return };
        let mut edit = TextEdit::new(if what == Naming::Name { &bot.name } else { &bot.title });
        (edit.anchor, edit.focus, edit.focused) = (0, edit.text.len(), true);
        self.show_panel(Panel::Home);
        self.naming = Some((what, edit));
    }

    /// Saves the name or label being typed.
    pub fn save_naming(&mut self) {
        let Some((what, edit)) = self.naming.take() else { return };
        let Some(id) = self.open_bot().map(|b| b.id.clone()) else { return };
        let text = edit.text.trim().to_owned();
        if text.is_empty() && what == Naming::Name {
            return;
        }
        let key = if what == Naming::Name { "name" } else { "title" };
        if let Some(form) = &mut self.form {
            *(if what == Naming::Name { &mut form.name } else { &mut form.title }) = TextEdit::new(&text)
        }
        if let Some(bot) = self.bots.iter_mut().find(|b| b.id == id) {
            *(if what == Naming::Name { &mut bot.name } else { &mut bot.title }) = text.clone()
        }
        self.change("PATCH", format!("/v1/agents/{}", encode(&id)), json!({key: text}), |_, _| {});
    }

    pub fn duplicate_bot(&mut self, id: &str) {
        let body = json!({"operationId": uuid::Uuid::new_v4().to_string()});
        self.change("POST", format!("/v1/agents/{}/duplicate", encode(id)), body, |_, _| {});
    }

    pub fn new_group(&mut self) {
        if self.bots.is_empty() {
            return;
        }
        self.group = Some(GroupForm { to: focused(), ..Default::default() });
        self.context = None;
        self.composer.focused = false;
        self.inspector.set_open(false);
        self.watch();
    }

    /// The bots that can still join the new group and match what is typed.
    pub fn candidates(&self) -> Vec<&Bot> {
        let Some(form) = &self.group else { return vec![] };
        let typed = form.to.text.trim().to_lowercase();
        self.bots.iter().filter(|b| !form.members.contains(&b.id) && b.name.to_lowercase().contains(&typed)).collect()
    }

    pub fn add_member(&mut self, id: &str) {
        if let Some(form) = &mut self.group {
            form.members.push(id.to_owned());
            form.to = focused()
        }
    }

    /// Makes the group, opens it, and sends its first message if there is one.
    pub fn start_group(&mut self, text: String) {
        let Some(form) = self.group.as_mut().filter(|f| f.members.len() > 1 && !f.busy) else { return };
        form.busy = true;
        let Some(form) = &self.group else { return };
        let names: Vec<String> = form.members.iter().map(|id| self.name(id)).collect();
        let typed = form.name.text.trim();
        let name = if typed.is_empty() { group_name(&names) } else { typed.to_owned() };
        let members: Vec<Value> = form.members.iter().map(|id| json!({"agentId": id})).collect();
        let id = uuid::Uuid::new_v4().to_string();
        let mut body = json!({"type": "save", "draft": {
            "name": name, "title": "", "instructions": "", "members": members, "leadAgentId": form.members[0],
        }});
        crate::state::address(&mut body, &id);
        let members = form.members.iter().map(|id| Member { agent_id: id.clone() }).collect();
        self.try_change("POST", crate::state::COMMANDS.into(), body, move |s, answer| {
            if let Err(e) = answer {
                if let Some(form) = &mut s.group {
                    form.busy = false
                }
                return s.fail(e);
            }
            let files = std::mem::take(&mut s.attachments);
            s.composer = TextEdit::new("");
            s.show(Chat::Channel(id.clone()));
            s.channel.channel = Channel { id, name, members, ..Default::default() };
            (s.composer, s.attachments) = (TextEdit::new(text), files);
            s.send();
            s.load_channels();
        });
    }

    pub fn edit_channel(&mut self, id: &str) {
        let Some(c) = self.channels.iter().find(|c| c.id == id) else { return };
        self.sheet = Sheet::Channel(ChannelForm {
            id: c.id.clone(),
            name: TextEdit::new(&c.name),
            instructions: TextEdit::new(&c.instructions),
            members: c.members.iter().map(|m| m.agent_id.clone()).collect(),
            lead: c.lead_agent_id.clone(),
        });
    }

    pub fn save_channel(&mut self) {
        let Sheet::Channel(form) = &self.sheet else { return };
        let name = form.name.text.trim().to_owned();
        if name.is_empty() || form.members.is_empty() {
            return;
        }
        let members: Vec<Value> = form.members.iter().map(|id| json!({"agentId": id})).collect();
        let title = self.channel(&form.id).map_or("", |c| &c.title);
        let body = json!({"type": "save", "update": true, "draft": {
            "name": name, "title": title, "instructions": form.instructions.text.trim(), "members": members, "leadAgentId": form.lead,
        }});
        let id = form.id.clone();
        self.command(&id, body);
        self.sheet = Sheet::None;
    }

    pub fn save_routine(&mut self) {
        let Sheet::Routine(form) = &self.sheet else { return };
        let (name, instruction) = (form.name.text.trim(), form.instruction.text.trim());
        if name.is_empty() || instruction.is_empty() {
            return;
        }
        let schedule = match form.schedule() {
            Ok(schedule) => schedule,
            Err(why) => return self.notice = Some(why.into()),
        };
        let mut body = json!({"name": name, "instruction": instruction, "schedule": schedule});
        let id = form.id.clone();
        if id.is_none() {
            body["active"] = json!(form.active);
            body["timezone"] = json!(time_zone());
        }
        let Some(path) = self.routine_path(id.as_deref().unwrap_or_default()) else { return };
        self.change(if id.is_some() { "PATCH" } else { "POST" }, path, body, |s, _| s.load_panel());
        self.sheet = Sheet::None;
    }

    pub fn delete(&mut self) {
        let Sheet::Delete(target) = std::mem::replace(&mut self.sheet, Sheet::None) else { return };
        match target {
            Target::Bot(id) => self.change("DELETE", format!("/v1/agents/{}", encode(&id)), Value::Null, |_, _| {}),
            Target::Channel(id) => {
                if self.open == Some(Chat::Channel(id.clone())) {
                    self.open = None
                }
                self.change("POST", "/v1/channels/delete".into(), json!({"channelId": id}), move |s, _| {
                    s.load_channels();
                    if s.open.is_none()
                        && let Some(first) = s.roster().into_iter().find(|c| *c != Chat::Channel(id.clone()))
                    {
                        s.show(first)
                    }
                })
            }
            Target::Thread(id) => self.delete_thread(&id),
            Target::Routine(id) => {
                if let Some(path) = self.routine_path(&id) {
                    self.change("DELETE", path, Value::Null, |s, _| s.show_panel(Panel::Home))
                }
            }
        }
    }
}

fn focused() -> TextEdit {
    let mut edit = TextEdit::new("");
    edit.focused = true;
    edit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview;

    #[test]
    fn a_new_color_doesnt_save_what_is_half_typed() {
        let mut s = State::new();
        s.bots = vec![Bot { id: "a".into(), name: "Ada".into(), description: "Plans".into(), ..Default::default() }];
        s.edit_bot("a");
        s.form.as_mut().unwrap().description = TextEdit::new("Plans and");
        s.update_bot(Setting::Look);
        let (.., body) = s.sent.last().unwrap();
        assert_eq!(body.as_object().unwrap().keys().collect::<Vec<_>>(), ["avatarSeed"]);
        assert_eq!(s.bots[0].description, "Plans");
        s.update_bot(Setting::Description);
        assert_eq!((&s.sent.last().unwrap().2, s.bots[0].description.as_str()), (&json!({"description": "Plans and"}), "Plans and"))
    }

    #[test]
    fn a_new_bot_uses_a_tool_that_is_signed_in() {
        let mut s = State::new();
        let one = |id: &str, state: &str| Provider { id: id.into(), state: state.into(), ..Default::default() };
        s.providers = vec![one("codex", "missing"), one("claude", "available")];
        s.models = ["codex", "claude"].map(|p| Model { provider: p.into(), id: "m".into(), ..Default::default() }).into();
        let mut form = s.blank_bot();
        form.name = TextEdit::new("Ada");
        s.form = Some(form);
        s.create_bot();
        assert_eq!(s.sent.last().unwrap().2["provider"], "claude")
    }

    #[test]
    fn a_group_is_named_after_its_bots() {
        let names = ["Ada", "Grace", "Linus"].map(str::to_owned);
        assert_eq!(group_name(&names), "Ada, Grace and Linus");
        assert_eq!(group_name(&names[..1]), "Ada");
        let long = vec!["A bot with quite a long name".to_owned(); 5];
        assert_eq!(group_name(&long), "A bot with quite a long name and 4 more");
    }

    #[test]
    fn a_group_needs_two_bots() {
        let mut s = State::new();
        preview::chat(&mut s);
        s.new_group();
        s.add_member("a");
        s.composer = TextEdit::new("Plan the launch");
        s.send();
        assert!(s.sent.is_empty());
        s.group.as_mut().unwrap().to = TextEdit::new("GR");
        assert_eq!(s.candidates().iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["g"]);
        s.add_member("g");
        s.send();
        let (.., body) = s.sent.last().unwrap();
        assert_eq!((&body["type"], &body["draft"]["name"], &body["draft"]["leadAgentId"]), (&json!("save"), &json!("Ada and Grace"), &json!("a")));
        s.send();
        assert_eq!(s.sent.len(), 1, "Return twice makes one group");
    }

    #[test]
    fn tighter_limits_hold_messages_back() {
        let mut s = State::new();
        preview::chat(&mut s);
        s.edit_bot("a");
        s.choose_level("full");
        assert!(s.ready());
        s.choose_level("workspace");
        assert!(!s.ready());
        let (_, path, body) = s.sent.last().unwrap();
        assert_eq!((path.as_str(), &body["access"]), (LIMITS, &json!("workspace")));
    }

    #[test]
    fn limits_that_fail_arent_shown() {
        let mut s = State::new();
        preview::chat(&mut s);
        s.edit_bot("a");
        s.choose_level("workspace");
        s.keep_level("a", "workspace", false, anyhow::anyhow!("No"));
        assert_eq!(s.form.as_ref().unwrap().level, "");
        assert!(s.notice.take().unwrap().contains("as it was"));
        // One picked since stays.
        s.choose_level("full");
        s.keep_level("a", "workspace", true, anyhow::anyhow!("No"));
        assert_eq!(s.form.as_ref().unwrap().level, "full");
        assert!(s.notice.unwrap().contains("everything"));
    }

    #[test]
    fn a_new_name_shows_at_once() {
        let mut s = State::new();
        preview::chat(&mut s);
        s.start_naming(Naming::Name);
        s.naming.as_mut().unwrap().1 = TextEdit::new(" Countess ");
        s.save_naming();
        assert_eq!(s.name("a"), "Countess");
        assert_eq!(s.sent.last().unwrap().2, json!({"name": "Countess"}));
    }
}
