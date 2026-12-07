//! Adding and removing our hook groups in the config's `hooks` object, leaving everyone else's alone.

use serde_json::{Map, Value};

use super::Hooks;

pub(in crate::assistant) type Ours = fn(&Value) -> bool;

/// One hook group under an event. A group that answers holds the agent until we do, so progress alone leaves it out.
pub(in crate::assistant) struct Group {
    pub(super) event: &'static str,
    pub(super) value: Value,
    pub(super) answers: bool,
}

impl Group {
    pub(super) fn answering(event: &'static str, value: Value) -> Self {
        Self { event, value, answers: true }
    }

    pub(super) fn progress(event: &'static str, value: Value) -> Self {
        Self { event, value, answers: false }
    }
}

/// How an agent lays its hooks out in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::assistant) enum Shape {
    /// `hooks.<Event>` is a list of groups, each with a `hooks` list of handlers, as Claude Code does it.
    Nested,
    /// `hooks.<Event>` is a list of handlers.
    Flat,
    /// `hooks` is one list of entries that each name their own event, as Kiro does it.
    List,
}

pub(in crate::assistant) struct Spec {
    pub(super) groups: Vec<Group>,
    pub(super) ours: Ours,
    shape: Shape,
    /// The file is ours alone, so uninstalling removes it once nothing else is in it.
    pub(super) owned: bool,
    /// Keys the file needs, like `"version": 1`. Only added when missing, and in a file of ours dropped again when
    /// nothing else is left.
    seed: Vec<(&'static str, Value)>,
}

impl Spec {
    pub(super) fn new(groups: Vec<Group>, ours: Ours) -> Self {
        Self { groups, ours, shape: Shape::Nested, owned: false, seed: Vec::new() }
    }

    pub(super) fn shaped(mut self, shape: Shape) -> Self {
        self.shape = shape;
        self
    }

    pub(super) fn owned(mut self) -> Self {
        self.owned = true;
        self
    }

    pub(super) fn seeded(mut self, key: &'static str, value: Value) -> Self {
        self.seed.push((key, value));
        self
    }

    pub(super) fn reaching(mut self, hooks: Hooks) -> Self {
        if hooks == Hooks::Progress {
            self.groups.retain(|group| !group.answers);
        }
        self
    }
}

/// Takes out any old handlers of ours, then adds the spec's groups.
pub(super) fn apply(root: &mut Map<String, Value>, spec: &Spec) -> Result<(), String> {
    strip(root, spec)?;
    for (key, value) in &spec.seed {
        root.entry(*key).or_insert_with(|| value.clone());
    }
    if spec.shape == Shape::List {
        let entries = root.entry("hooks").or_insert_with(|| Value::Array(Vec::new()));
        let entries = entries.as_array_mut().ok_or_else(|| "\"hooks\" isn't a list".to_owned())?;
        entries.extend(spec.groups.iter().map(|group| group.value.clone()));
        return Ok(());
    }
    let events = events_of(root, true)?.ok_or_else(not_object)?;
    for Group { event, value, .. } in &spec.groups {
        let groups = events.entry(*event).or_insert_with(|| Value::Array(Vec::new()));
        let groups = groups.as_array_mut().ok_or_else(|| format!("\"hooks.{event}\" isn't a list"))?;
        groups.push(value.clone());
    }
    Ok(())
}

/// Removes our handlers, then any group, event or `hooks` object that this left empty.
pub(super) fn strip(root: &mut Map<String, Value>, spec: &Spec) -> Result<(), String> {
    let ours = spec.ours;
    if spec.shape == Shape::List {
        strip_list(root, ours)?;
    } else {
        strip_events(root, spec)?;
    }
    drop_seed(root, spec);
    Ok(())
}

fn strip_list(root: &mut Map<String, Value>, ours: Ours) -> Result<(), String> {
    let Some(entries) = root.get_mut("hooks") else {
        return Ok(());
    };
    let entries = entries.as_array_mut().ok_or_else(|| "\"hooks\" isn't a list".to_owned())?;
    entries.retain(|entry| !ours(entry));
    if entries.is_empty() {
        root.shift_remove("hooks");
    }
    Ok(())
}

fn strip_events(root: &mut Map<String, Value>, spec: &Spec) -> Result<(), String> {
    let Some(events) = events_of(root, false)? else {
        return Ok(());
    };
    let mut emptied = Vec::new();
    for (event, groups) in events.iter_mut() {
        if let Some(groups) = groups.as_array_mut()
            && strip_groups(groups, spec)
            && groups.is_empty()
        {
            emptied.push(event.clone());
        }
    }
    let nothing_left = !emptied.is_empty() && emptied.len() == events.len();
    for event in &emptied {
        events.shift_remove(event);
    }
    if nothing_left {
        root.shift_remove("hooks");
    }
    Ok(())
}

/// The `hooks` object, made when asked to.
fn events_of(root: &mut Map<String, Value>, create: bool) -> Result<Option<&mut Map<String, Value>>, String> {
    if create {
        root.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    }
    match root.get_mut("hooks") {
        Some(hooks) => hooks.as_object_mut().map(Some).ok_or_else(not_object),
        None => Ok(None),
    }
}

/// Takes the seed back out of a file of ours that has nothing else in it. A file the user keeps keeps its own keys.
fn drop_seed(root: &mut Map<String, Value>, spec: &Spec) {
    let only_seed = spec.owned
        && !spec.seed.is_empty()
        && root.len() == spec.seed.len()
        && spec.seed.iter().all(|(key, value)| root.get(*key) == Some(value));
    if only_seed {
        root.clear();
    }
}

fn strip_groups(groups: &mut Vec<Value>, spec: &Spec) -> bool {
    let ours = spec.ours;
    let mut stripped = false;
    groups.retain_mut(|group| {
        if spec.shape == Shape::Flat {
            let ours = ours(group);
            stripped |= ours;
            return !ours;
        }
        let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = handlers.len();
        handlers.retain(|handler| !ours(handler));
        if handlers.len() == before {
            return true;
        }
        stripped = true;
        !handlers.is_empty()
    });
    stripped
}

fn not_object() -> String {
    "\"hooks\" isn't an object".to_owned()
}
