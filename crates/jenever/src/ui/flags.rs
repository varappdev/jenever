//! The fast flags page: presets for common settings, then every flag with
//! a switch and an editor that suits its type, plus import, export and a
//! JSON view for pasting lists in bulk.

use std::path::PathBuf;
use std::sync::Arc;

use iced::widget::{
    Column, button, column, container, pick_list, row, text, text_editor, text_input, toggler,
};
use iced::{Center, Element, Fill, Font, Task, Theme};

use super::style::{self, EXTRABOLD};
use super::view::{badge, card, group, item};
use super::{App, Message};
use crate::catalog::{self, Catalog, Lookup};
use crate::fflags::{self, Flag, FlagSet, Kind, PRESETS};

/// More rows than this are not drawn; searching narrows the list.
const MAX_ROWS: usize = 300;
/// Changes that can be undone.
const UNDO_DEPTH: usize = 100;
/// Names offered while typing a new flag.
const SUGGESTIONS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    On,
    Off,
    Problems,
}

impl Filter {
    const ALL: [Filter; 4] = [Filter::All, Filter::On, Filter::Off, Filter::Problems];

    fn keeps(self, flag: &Flag, catalog: Option<&Catalog>) -> bool {
        match self {
            Filter::All => true,
            Filter::On => flag.enabled,
            Filter::Off => !flag.enabled,
            Filter::Problems => issue(flag, catalog).is_some(),
        }
    }
}

impl std::fmt::Display for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Filter::All => "All flags",
            Filter::On => "On",
            Filter::Off => "Off",
            Filter::Problems => "With problems",
        })
    }
}

/// One entry of a preset's list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PresetChoice {
    preset: usize,
    choice: usize,
}

impl std::fmt::Display for PresetChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(PRESETS[self.preset].choices[self.choice].label)
    }
}

const BOOLS: [&str; 2] = ["True", "False"];

#[derive(Default)]
pub struct Flags {
    pub set: FlagSet,
    /// Whether Jenever has its own list yet. Until it does, Studio's file
    /// is left alone.
    managed: bool,
    /// How many flags were found in Studio's file before Jenever had a list.
    found_in_studio: Option<usize>,
    search: String,
    filter: Filter,
    new_name: String,
    new_value: String,
    add_error: Option<String>,
    /// The JSON view, while it is open, and why its text was refused.
    json: Option<text_editor::Content>,
    json_error: Option<String>,
    undo: Vec<FlagSet>,
    /// The flag whose value was edited last, so typing is one undo step.
    last_edit: Option<String>,
    confirm_clear: bool,
    /// Every flag Studio has, to warn about ones it does not.
    catalog: Option<Arc<Catalog>>,
    /// Why the newest list could not be had.
    catalog_error: Option<String>,
    catalog_loading: bool,
    /// The installed Studio the list was last asked for, so it is asked
    /// again only when Studio changes.
    catalog_asked_for: Option<Option<String>>,
    /// Flag names from the list matching the name being typed.
    suggestions: Vec<String>,
}

/// What is wrong with a flag, worst first.
enum Issue {
    /// Studio would ignore it: a bad name or a value of the wrong type.
    Invalid(String),
    /// Not in Studio's list of flags; maybe a flag with another prefix.
    Unknown(Option<String>),
}

fn issue(flag: &Flag, catalog: Option<&Catalog>) -> Option<Issue> {
    if let Some(problem) = flag.problem() {
        return Some(Issue::Invalid(problem));
    }
    match catalog?.lookup(&flag.name) {
        Lookup::Known => None,
        Lookup::Unknown { suggestion } => Some(Issue::Unknown(suggestion)),
    }
}

impl Flags {
    pub fn load() -> (Self, Option<String>) {
        match FlagSet::load() {
            Ok(set) => (
                Flags {
                    managed: set.is_some(),
                    set: set.unwrap_or_default(),
                    ..Flags::default()
                },
                None,
            ),
            Err(e) => (Flags::default(), Some(format!("{e:#}"))),
        }
    }

    /// Before Jenever has a list, shows the flags already in Studio's
    /// folder, so the first change keeps them.
    pub fn adopt_studio(&mut self, deployment_dir: Option<&std::path::Path>) {
        if self.managed || !self.set.flags.is_empty() {
            return;
        }
        if let Some(flags) = deployment_dir.and_then(fflags::read_studio)
            && !flags.is_empty()
        {
            self.found_in_studio = Some(flags.len());
            self.set.flags = flags;
        }
    }
}

#[derive(Debug, Clone)]
pub enum FlagMessage {
    Search(String),
    Filter(Filter),
    NewName(String),
    NewValue(String),
    Add,
    Toggle(String, bool),
    Value(String, String),
    Remove(String),
    Preset(usize, usize),
    SetAll(bool),
    Sort,
    Undo,
    AskClear(bool),
    Clear,
    Import,
    Imported(Option<Result<String, String>>),
    Paste,
    Pasted(Option<String>),
    Export,
    Exported(Result<Option<PathBuf>, String>),
    CopyJson,
    EditJson(bool),
    JsonAction(text_editor::Action),
    ApplyJson,
    /// Gets Studio's list of flags again, even if the cached one is new.
    RefreshCatalog,
    CatalogLoaded(catalog::Loaded),
    /// Renames a flag to the name Studio has, keeping its value.
    Rename(String, String),
    /// Puts a suggested name in the add form.
    Suggestion(String),
}

impl From<FlagMessage> for Message {
    fn from(m: FlagMessage) -> Self {
        Message::Flags(m)
    }
}

impl App {
    pub(super) fn update_flags(&mut self, message: FlagMessage) -> Task<Message> {
        use FlagMessage as M;
        match message {
            M::Search(s) => self.flags.search = s,
            M::Filter(f) => self.flags.filter = f,
            M::NewName(s) => {
                // Pasting `"Name": "value"` or `Name=value` fills both fields.
                // Only for a paste, so typing a name is never split.
                let pasted = s.len() > self.flags.new_name.len() + 1;
                if let Some((name, value)) = split_pair(&s).filter(|_| pasted) {
                    self.flags.new_name = name;
                    self.flags.new_value = value;
                } else {
                    let old_kind = fflags::parse_name(self.flags.new_name.trim()).ok();
                    self.flags.new_name = s;
                    let kind = fflags::parse_name(self.flags.new_name.trim()).ok();
                    if kind.map(|k| k.1) != old_kind.map(|k| k.1) {
                        self.flags.new_value =
                            kind.map_or("", |(_, kind)| kind.default_value()).to_owned();
                    }
                }
                self.flags.add_error = None;
                self.update_suggestions();
            }
            M::NewValue(s) => {
                self.flags.new_value = s;
                self.flags.add_error = None;
            }
            M::Add => self.add_flag(),
            M::Toggle(name, on) => {
                self.snapshot();
                if let Some(flag) = self.flags.set.get_mut(&name) {
                    flag.enabled = on;
                }
                self.commit();
            }
            M::Value(name, value) => {
                if self.flags.last_edit.as_deref() != Some(&name) {
                    self.snapshot();
                    self.flags.last_edit = Some(name.clone());
                }
                if let Some(flag) = self.flags.set.get_mut(&name) {
                    flag.value = value;
                }
                self.commit();
            }
            M::Remove(name) => {
                self.snapshot();
                self.flags.set.remove(&name);
                self.commit();
                self.notice = Some(format!("Removed {name}. Undo brings it back."));
            }
            M::Preset(preset, choice) => {
                self.snapshot();
                PRESETS[preset].apply(&mut self.flags.set, choice);
                self.commit();
            }
            M::SetAll(on) => {
                self.snapshot();
                let (search, filter) = (self.flags.search.clone(), self.flags.filter);
                let catalog = self.flags.catalog.clone();
                for flag in &mut self.flags.set.flags {
                    if filter.keeps(flag, catalog.as_deref()) && matches(flag, &search) {
                        flag.enabled = on;
                    }
                }
                self.commit();
            }
            M::Sort => {
                self.snapshot();
                self.flags
                    .set
                    .flags
                    .sort_by_cached_key(|f| sort_key(&f.name));
                self.commit();
            }
            M::Undo => {
                if let Some(set) = self.flags.undo.pop() {
                    self.flags.set = set;
                    self.flags.last_edit = None;
                    self.commit();
                }
            }
            M::AskClear(ask) => self.flags.confirm_clear = ask,
            M::Clear => {
                self.snapshot();
                self.flags.set.flags.clear();
                self.flags.confirm_clear = false;
                self.commit();
                self.notice = Some("Removed every flag. Undo brings them back.".into());
            }
            M::Import => {
                return Task::perform(
                    async {
                        let file = rfd::AsyncFileDialog::new()
                            .set_title("Import fast flags")
                            .add_filter("JSON", &["json"])
                            .add_filter("All files", &["*"])
                            .pick_file()
                            .await?;
                        Some(
                            tokio::fs::read_to_string(file.path()).await.map_err(|e| {
                                format!("Could not read {}: {e}", file.path().display())
                            }),
                        )
                    },
                    |r| FlagMessage::Imported(r).into(),
                );
            }
            M::Imported(None) => {}
            M::Imported(Some(Err(e))) => self.error = Some(e),
            M::Imported(Some(Ok(text))) => self.import(&text, "the file"),
            M::Paste => return iced::clipboard::read().map(|t| FlagMessage::Pasted(t).into()),
            M::Pasted(None) => self.error = Some("The clipboard has no text.".into()),
            M::Pasted(Some(text)) => self.import(&text, "the clipboard"),
            M::Export => {
                let json = self.flags.set.to_json();
                return Task::perform(
                    async move {
                        let Some(file) = rfd::AsyncFileDialog::new()
                            .set_title("Export fast flags")
                            .set_file_name("ClientAppSettings.json")
                            .add_filter("JSON", &["json"])
                            .save_file()
                            .await
                        else {
                            return Ok(None);
                        };
                        let path = file.path().to_owned();
                        tokio::fs::write(&path, json)
                            .await
                            .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
                        Ok(Some(path))
                    },
                    |r| FlagMessage::Exported(r).into(),
                );
            }
            M::Exported(Ok(None)) => {}
            M::Exported(Ok(Some(path))) => {
                self.notice = Some(format!(
                    "Saved the flags that are on to {}.",
                    path.display()
                ))
            }
            M::Exported(Err(e)) => self.error = Some(e),
            M::CopyJson => {
                self.notice = Some("Copied the flags that are on as JSON.".into());
                return iced::clipboard::write(self.flags.set.to_json());
            }
            M::EditJson(open) => {
                self.flags.json_error = None;
                self.flags.json =
                    open.then(|| text_editor::Content::with_text(&self.flags.set.to_json()));
            }
            M::JsonAction(action) => {
                if let Some(content) = &mut self.flags.json {
                    if action.is_edit() {
                        self.flags.json_error = None;
                    }
                    content.perform(action);
                }
            }
            M::ApplyJson => self.apply_json(),
            M::RefreshCatalog => return self.load_catalog(true),
            M::CatalogLoaded(loaded) => {
                self.flags.catalog_loading = false;
                if loaded.catalog.is_some() {
                    self.flags.catalog = loaded.catalog;
                }
                self.flags.catalog_error = loaded.error;
                self.update_suggestions();
            }
            M::Rename(old, new) => {
                self.snapshot();
                if let Some(flag) = self.flags.set.remove(&old) {
                    match self.flags.set.get_mut(&new) {
                        // Already there: the renamed one's setting wins.
                        Some(existing) => {
                            *existing = Flag {
                                name: new.clone(),
                                ..flag
                            }
                        }
                        None => {
                            let at = self.flags.set.flags.len();
                            self.flags.set.flags.insert(
                                at,
                                Flag {
                                    name: new.clone(),
                                    ..flag
                                },
                            );
                        }
                    }
                }
                self.commit();
                self.notice = Some(format!("Renamed {old} to {new}."));
            }
            M::Suggestion(name) => {
                let kind = fflags::parse_name(&name).ok().map(|(_, k)| k);
                let value_fits =
                    kind.is_some_and(|k| fflags::check_value(k, &self.flags.new_value).is_ok());
                if !value_fits || self.flags.new_value.is_empty() {
                    self.flags.new_value = kind.map_or("", |k| k.default_value()).to_owned();
                }
                self.flags.new_name = name;
                self.flags.add_error = None;
                self.flags.suggestions.clear();
            }
        }
        Task::none()
    }

    /// Gets Studio's list of flags when the installed Studio changed since
    /// it was last asked for: on the first status, and after updates.
    pub(super) fn flags_status_changed(&mut self) -> Task<Message> {
        if matches!(self.mode, super::Mode::Launch(_))
            || self.flags.catalog_asked_for.as_ref() == Some(&self.status.studio)
        {
            return Task::none();
        }
        self.load_catalog(false)
    }

    fn load_catalog(&mut self, force: bool) -> Task<Message> {
        if self.flags.catalog_loading {
            return Task::none();
        }
        self.flags.catalog_loading = true;
        let installed = self.status.studio.clone();
        self.flags.catalog_asked_for = Some(installed.clone());
        Task::perform(catalog::load(installed, force), |loaded| {
            FlagMessage::CatalogLoaded(loaded).into()
        })
    }

    fn update_suggestions(&mut self) {
        let name = self.flags.new_name.trim();
        self.flags.suggestions = match &self.flags.catalog {
            Some(c) if c.lookup(name) != Lookup::Known => c.suggest(name, SUGGESTIONS),
            _ => Vec::new(),
        };
    }

    /// Keeps the list as it is before a change, for Undo.
    fn snapshot(&mut self) {
        if self.flags.undo.len() == UNDO_DEPTH {
            self.flags.undo.remove(0);
        }
        self.flags.undo.push(self.flags.set.clone());
        self.flags.last_edit = None;
    }

    /// Saves the list and gives it to the installed Studio.
    fn commit(&mut self) {
        let result = self
            .flags
            .set
            .save()
            .and_then(|()| match &self.status.studio_dir {
                Some(dir) => self.flags.set.write_to(dir),
                None => Ok(()),
            });
        match result {
            Ok(()) => {
                self.flags.managed = true;
                self.flags.found_in_studio = None;
            }
            Err(e) => self.error = Some(format!("Could not save the fast flags: {e:#}")),
        }
    }

    fn add_flag(&mut self) {
        let name = self.flags.new_name.trim().to_owned();
        let value = self.flags.new_value.clone();
        if name.is_empty() {
            self.flags.add_error =
                Some("Type a flag's name, such as FFlagDebugGraphicsPreferVulkan".into());
            return;
        }
        let kind = match fflags::parse_name(&name) {
            Ok((_, kind)) => kind,
            Err(e) => {
                self.flags.add_error = Some(e);
                return;
            }
        };
        let value = if value.trim().is_empty() && kind != Kind::String {
            kind.default_value().to_owned()
        } else if kind == Kind::String {
            value
        } else {
            value.trim().to_owned()
        };
        if let Err(e) = fflags::check_value(kind, &value) {
            self.flags.add_error = Some(e);
            return;
        }
        self.snapshot();
        let existed = self.flags.set.get(&name).is_some();
        self.flags.set.set(&name, &value);
        self.commit();
        self.notice = Some(if existed {
            format!("{name} was already in the list; it is now {value} and on.")
        } else {
            format!("Added {name}.")
        });
        self.flags.new_name.clear();
        self.flags.new_value.clear();
    }

    fn import(&mut self, text: &str, source: &str) {
        match fflags::parse_json(text) {
            Ok(flags) if flags.is_empty() => {
                self.error = Some(format!("There are no flags in {source}."))
            }
            Ok(flags) => {
                self.snapshot();
                let (added, changed) = self.flags.set.merge(flags);
                self.commit();
                let catalog = self.flags.catalog.as_deref();
                let problems = self
                    .flags
                    .set
                    .flags
                    .iter()
                    .filter(|f| issue(f, catalog).is_some())
                    .count();
                let mut notice = format!("Imported from {source}: {added} new, {changed} changed.");
                if problems > 0 {
                    notice += &format!(
                        " {problems} are invalid or not in Studio; filter by problems to see which."
                    );
                }
                self.notice = Some(notice);
            }
            Err(e) => self.error = Some(format!("Could not import from {source}: {e:#}")),
        }
    }

    /// Makes the flags that are on what the JSON view says, keeping the
    /// flags that are off unless the JSON names them.
    fn apply_json(&mut self) {
        let Some(content) = &self.flags.json else {
            return;
        };
        match fflags::parse_json(&content.text()) {
            Ok(flags) => {
                self.snapshot();
                let off = self
                    .flags
                    .set
                    .flags
                    .drain(..)
                    .filter(|f| !f.enabled && !flags.iter().any(|n| n.name == f.name));
                let mut list: Vec<Flag> = off.collect();
                list.splice(0..0, flags);
                self.flags.set.flags = list;
                self.flags.json = None;
                self.flags.json_error = None;
                self.commit();
                self.notice = Some("Applied the JSON.".into());
            }
            Err(e) => self.flags.json_error = Some(format!("{e:#}")),
        }
    }

    pub(super) fn flags_page(&self) -> Element<'_, Message> {
        let f = &self.flags;
        let total = f.set.flags.len();
        let on = f.set.enabled().count();

        let mut page = column![
            text(
                "Fast flags are Roblox's switches for features and settings, which Studio \
                 reads when it starts. Jenever keeps them and gives them to every new Studio \
                 version. Roblox removes and renames flags often; one that no longer exists \
                 does nothing."
            )
            .size(14)
            .style(style::muted),
        ]
        .spacing(20);

        if self.studio_running {
            page = page.push(note(
                "Studio is running: changes apply the next time it starts.",
                style::warning_banner,
            ));
        }
        if let Some(n) = f.found_in_studio {
            page = page.push(note(
                format!(
                    "Studio's folder already had {n} flags; they are shown here. Jenever \
                     takes care of them from your first change."
                ),
                style::notice,
            ));
        }

        page = page.push(self.catalog_note());
        page = page.push(group("Presets", self.preset_rows()));
        page = page.push(group("Add a flag", vec![self.add_form()]));

        let undo = button("Undo")
            .style(style::secondary)
            .on_press_maybe((!f.undo.is_empty()).then_some(FlagMessage::Undo.into()));
        let header = row![
            column![
                text("Flags").size(17).font(EXTRABOLD),
                text(format!("{total} in the list, {on} on"))
                    .size(12)
                    .style(style::muted),
            ]
            .width(Fill),
            undo,
            button(if f.json.is_some() {
                "Back to the list"
            } else {
                "Edit as JSON"
            })
            .style(style::secondary)
            .on_press(FlagMessage::EditJson(f.json.is_none()).into()),
        ]
        .spacing(8)
        .align_y(Center);
        page = page.push(header);

        page = page.push(match &f.json {
            Some(content) => self.json_view(content),
            None => self.flag_list(),
        });

        page.push(group("Import and export", self.transfer_rows()))
            .push(
                text(format!(
                    "Jenever's list: {}{}",
                    FlagSet::path().display(),
                    match &self.status.studio_dir {
                        Some(dir) =>
                            format!("\nStudio's file: {}", fflags::studio_file(dir).display()),
                        None => "\nStudio is not installed; it gets the flags when it is.".into(),
                    }
                ))
                .size(12)
                .style(style::muted),
            )
            .into()
    }

    /// Where the list of Studio's flags comes from, and how current it is.
    fn catalog_note(&self) -> Element<'_, Message> {
        let f = &self.flags;
        let unknown = match &f.catalog {
            Some(c) => f
                .set
                .flags
                .iter()
                .filter(|flag| flag.problem().is_none() && c.lookup(&flag.name) != Lookup::Known)
                .count(),
            None => 0,
        };
        let (line, style): (String, fn(&Theme) -> text::Style) = match (
            &f.catalog,
            &f.catalog_error,
            f.catalog_loading,
        ) {
            (None, _, true) => ("Getting Studio's list of flags…".into(), style::muted),
            (None, Some(e), false) => (
                format!(
                    "Studio's list of flags could not be downloaded, so unknown flags are not marked: {e}"
                ),
                text::danger,
            ),
            (None, None, false) => (
                "Studio's list of flags has not been downloaded yet.".into(),
                style::muted,
            ),
            (Some(c), error, loading) => {
                let build = match (&c.version, &self.status.studio) {
                    (Some(v), Some(installed)) if v == installed => {
                        "the Studio you have".to_owned()
                    }
                    (Some(v), Some(_)) => format!("{v}, not the Studio you have"),
                    (Some(v), None) => v.clone(),
                    (None, _) => "the newest Studio".into(),
                };
                let mut line = format!("{} flags in {build}.", c.len());
                if unknown > 0 {
                    line += &format!(" {unknown} of yours are not among them.");
                }
                if loading {
                    line += " Checking for a newer list…";
                } else if let Some(e) = error {
                    line += &format!(" A newer list could not be downloaded: {e}");
                }
                (
                    line,
                    if error.is_some() {
                        text::warning
                    } else {
                        style::muted
                    },
                )
            }
        };
        let channel = (self.config.channel != "production").then(|| {
            text(format!(
                "The list follows production; flags only in the {} channel are marked as unknown.",
                self.config.channel
            ))
            .size(12)
            .style(style::muted)
        });
        let mut col = column![text(line).size(13).style(style)].spacing(2);
        if let Some(channel) = channel {
            col = col.push(channel);
        }
        container(
            row![
                column![text("Studio's flags").size(15), col,]
                    .spacing(2)
                    .width(Fill),
                button("Tracker")
                    .style(style::text)
                    .on_press(Message::OpenUrl(catalog::TRACKER_URL)),
                button("Refresh").style(style::secondary).on_press_maybe(
                    (!f.catalog_loading).then_some(FlagMessage::RefreshCatalog.into())
                ),
            ]
            .spacing(8)
            .align_y(Center),
        )
        .padding([14, 16])
        .width(Fill)
        .style(card)
        .into()
    }

    fn preset_rows(&self) -> Vec<Element<'_, Message>> {
        PRESETS
            .iter()
            .enumerate()
            .map(|(p, preset)| {
                let options: Vec<PresetChoice> = (0..preset.choices.len())
                    .map(|choice| PresetChoice { preset: p, choice })
                    .collect();
                let selected = preset
                    .current(&self.flags.set)
                    .map(|choice| PresetChoice { preset: p, choice });
                item(
                    preset.title,
                    preset.description,
                    pick_list(options, selected, |c| {
                        FlagMessage::Preset(c.preset, c.choice).into()
                    })
                    .placeholder("Custom")
                    .style(style::pick)
                    .width(150)
                    .into(),
                )
            })
            .collect()
    }

    fn add_form(&self) -> Element<'_, Message> {
        let f = &self.flags;
        let parsed = fflags::parse_name(f.new_name.trim());
        let value: Element<'_, Message> = match parsed {
            Ok((_, Kind::Bool)) => pick_list(
                BOOLS,
                fflags::parse_bool(&f.new_value).map(|b| if b { "True" } else { "False" }),
                |v| FlagMessage::NewValue(v.to_owned()).into(),
            )
            .placeholder("Value")
            .style(style::pick)
            .width(170)
            .into(),
            _ => text_input("Value", &f.new_value)
                .style(style::input)
                .on_input(|v| FlagMessage::NewValue(v).into())
                .on_submit(FlagMessage::Add.into())
                .font(Font::MONOSPACE)
                .width(170)
                .into(),
        };
        let hint: Element<'_, Message> = match (&f.add_error, parsed, f.new_name.trim()) {
            (Some(e), _, _) => text(e.clone()).size(13).style(text::danger).into(),
            (None, _, "") => text(
                "Its type comes from the name: FFlag is True or False, FInt a number, \
                 FString text. A DF name can change while Studio runs. You can paste \
                 \"Name\": \"value\" here too.",
            )
            .size(13)
            .style(style::muted)
            .into(),
            (None, Ok((scope, kind)), name) => {
                let what = format!("A {} {} flag", scope.label(), kind.label());
                match f.catalog.as_ref().map(|c| c.lookup(name)) {
                    Some(Lookup::Unknown {
                        suggestion: Some(s),
                    }) => text(format!(
                        "{what}, but Studio has no flag by this name. Did you mean {s}?"
                    ))
                    .size(13)
                    .style(text::warning)
                    .into(),
                    Some(Lookup::Unknown { suggestion: None }) => text(format!(
                        "{what}, but Studio has no flag by this name: it was removed, \
                         renamed, or is not out yet."
                    ))
                    .size(13)
                    .style(text::warning)
                    .into(),
                    Some(Lookup::Known) => text(format!("{what}, in Studio"))
                        .size(13)
                        .style(text::success)
                        .into(),
                    None => text(what).size(13).style(style::muted).into(),
                }
            }
            (None, Err(e), _) => text(e).size(13).style(style::muted).into(),
        };
        let existing = f.set.get(f.new_name.trim()).is_some();
        let mut suggestions = iced::widget::Row::new().spacing(6);
        for name in &f.suggestions {
            suggestions = suggestions.push(
                button(text(name.clone()).size(12).font(Font::MONOSPACE))
                    .padding([4, 8])
                    .style(style::secondary)
                    .on_press(FlagMessage::Suggestion(name.clone()).into()),
            );
        }
        let suggestions: Element<'_, Message> = if f.suggestions.is_empty() {
            column![].into()
        } else {
            iced::widget::scrollable(suggestions)
                .direction(iced::widget::scrollable::Direction::Horizontal(
                    iced::widget::scrollable::Scrollbar::new()
                        .width(4)
                        .scroller_width(4),
                ))
                .spacing(4)
                .into()
        };
        container(
            column![
                row![
                    text_input("FFlagName", &f.new_name)
                        .style(style::input)
                        .on_input(|v| FlagMessage::NewName(v).into())
                        .on_submit(FlagMessage::Add.into())
                        .font(Font::MONOSPACE)
                        .width(Fill),
                    value,
                    button(if existing { "Update" } else { "Add" })
                        .style(style::secondary)
                        .on_press(FlagMessage::Add.into()),
                ]
                .spacing(8)
                .align_y(Center),
                suggestions,
                hint,
            ]
            .spacing(8),
        )
        .padding([14, 0])
        .into()
    }

    fn flag_list(&self) -> Element<'_, Message> {
        let f = &self.flags;
        let toolbar = row![
            text_input("Search flags", &f.search)
                .style(style::input)
                .on_input(|s| FlagMessage::Search(s).into())
                .width(Fill),
            pick_list(Filter::ALL, Some(f.filter), |x| FlagMessage::Filter(x)
                .into())
            .style(style::pick),
            button("All on")
                .style(style::secondary)
                .on_press(FlagMessage::SetAll(true).into()),
            button("All off")
                .style(style::secondary)
                .on_press(FlagMessage::SetAll(false).into()),
            button("Sort A–Z")
                .style(style::secondary)
                .on_press(FlagMessage::Sort.into()),
        ]
        .spacing(8)
        .align_y(Center);

        let visible: Vec<&Flag> = f
            .set
            .flags
            .iter()
            .filter(|flag| f.filter.keeps(flag, f.catalog.as_deref()) && matches(flag, &f.search))
            .collect();
        let mut rows: Vec<Element<'_, Message>> = visible
            .iter()
            .take(MAX_ROWS)
            .map(|flag| flag_row(flag, f.catalog.as_deref()))
            .collect();
        if visible.len() > MAX_ROWS {
            rows.push(item(
                "More flags",
                &format!(
                    "Showing {MAX_ROWS} of {}; search to find the rest",
                    visible.len()
                ),
                badge("…", false),
            ));
        }
        if rows.is_empty() {
            let empty = if f.set.flags.is_empty() {
                "No flags yet. Add one, pick a preset or import a list."
            } else {
                "No flag matches."
            };
            rows.push(
                container(text(empty).size(14).style(style::muted))
                    .padding([16, 16])
                    .into(),
            );
        }
        let mut list = Column::new();
        let count = rows.len();
        for (i, r) in rows.into_iter().enumerate() {
            list = list.push(r);
            if i + 1 < count {
                list = list.push(iced::widget::rule::horizontal(1).style(iced::widget::rule::weak));
            }
        }
        column![toolbar, container(list).width(Fill).style(card)]
            .spacing(8)
            .into()
    }

    fn json_view<'a>(&'a self, content: &'a text_editor::Content) -> Element<'a, Message> {
        let f = &self.flags;
        let mut col = column![
            text(
                "The flags that are on, as Studio's ClientAppSettings.json. Apply replaces \
                 them with what is here; flags that are off stay in the list unless named."
            )
            .size(13)
            .style(style::muted),
            text_editor(content)
                .on_action(|a| FlagMessage::JsonAction(a).into())
                .font(Font::MONOSPACE)
                .size(13)
                .height(360),
        ]
        .spacing(10);
        if let Some(e) = &f.json_error {
            col = col.push(text(e.clone()).size(13).style(text::danger));
        }
        col.push(
            row![
                iced::widget::space().width(Fill),
                button("Cancel")
                    .style(style::secondary)
                    .on_press(FlagMessage::EditJson(false).into()),
                button("Apply")
                    .style(style::secondary)
                    .on_press(FlagMessage::ApplyJson.into()),
            ]
            .spacing(8),
        )
        .into()
    }

    fn transfer_rows(&self) -> Vec<Element<'_, Message>> {
        let f = &self.flags;
        let any = !f.set.flags.is_empty();
        let clear: Element<'_, Message> = if f.confirm_clear {
            row![
                button("Cancel")
                    .style(style::secondary)
                    .on_press(FlagMessage::AskClear(false).into()),
                button("Remove all")
                    .style(style::danger)
                    .on_press(FlagMessage::Clear.into()),
            ]
            .spacing(8)
            .into()
        } else {
            button("Remove all…")
                .style(style::danger)
                .on_press_maybe(any.then_some(FlagMessage::AskClear(true).into()))
                .into()
        };
        let studio_folder = self
            .status
            .studio_dir
            .as_ref()
            .map(|dir| Message::OpenFolder(dir.join("ClientSettings")));
        vec![
            item(
                "Import",
                "Add the flags from a ClientAppSettings.json or a Bloxstrap-style list; \
                 ones already here take the new values",
                row![
                    button("From a file…")
                        .style(style::secondary)
                        .on_press(FlagMessage::Import.into()),
                    button("Paste")
                        .style(style::secondary)
                        .on_press(FlagMessage::Paste.into()),
                ]
                .spacing(8)
                .into(),
            ),
            item(
                "Export",
                "The flags that are on, as Studio's JSON",
                row![
                    button("To a file…")
                        .style(style::secondary)
                        .on_press_maybe(any.then_some(FlagMessage::Export.into())),
                    button("Copy")
                        .style(style::secondary)
                        .on_press_maybe(any.then_some(FlagMessage::CopyJson.into())),
                ]
                .spacing(8)
                .into(),
            ),
            item(
                "Studio's ClientSettings folder",
                "Where the installed Studio reads its flags",
                button("Open")
                    .style(style::secondary)
                    .on_press_maybe(studio_folder)
                    .into(),
            ),
            item("Remove every flag", "Undo brings them back", clear),
        ]
    }
}

fn flag_row<'a>(flag: &'a Flag, catalog: Option<&Catalog>) -> Element<'a, Message> {
    let name = flag.name.clone();
    let problem = flag.problem();
    let kind = flag.kind();
    let subtitle: Element<'_, Message> =
        match (issue(flag, catalog), fflags::parse_name(&flag.name)) {
            (Some(Issue::Invalid(p)), _) => text(p).size(12).style(text::danger).into(),
            (Some(Issue::Unknown(Some(s))), _) => row![
                text("Not in Studio. Did you mean")
                    .size(12)
                    .style(text::warning),
                button(text(s.clone()).size(12).font(Font::MONOSPACE))
                    .padding(0)
                    .style(style::text)
                    .on_press(FlagMessage::Rename(name.clone(), s).into()),
            ]
            .spacing(4)
            .align_y(Center)
            .into(),
            (Some(Issue::Unknown(None)), _) => {
                text("Not in Studio: removed, renamed or not out yet, so it does nothing")
                    .size(12)
                    .style(text::warning)
                    .into()
            }
            (None, Ok((scope, kind))) => text(format!("{} {}", scope.label(), kind.label()))
                .size(12)
                .style(style::muted)
                .into(),
            (None, Err(_)) => space_text(),
        };
    let value: Element<'_, Message> = match kind {
        Some(Kind::Bool) => {
            let n = name.clone();
            pick_list(
                BOOLS,
                fflags::parse_bool(&flag.value).map(|b| if b { "True" } else { "False" }),
                move |v| FlagMessage::Value(n.clone(), v.to_owned()).into(),
            )
            .placeholder(flag.value.clone())
            .style(style::pick)
            .width(170)
            .into()
        }
        _ => {
            let n = name.clone();
            let bad = problem.is_some();
            text_input(kind.map_or("", |k| k.default_value()), &flag.value)
                .on_input(move |v| FlagMessage::Value(n.clone(), v).into())
                .font(Font::MONOSPACE)
                .width(170)
                .style(move |theme: &Theme, status| {
                    let mut style = style::input(theme, status);
                    if bad {
                        style.border.color = style::colors(theme).red;
                    }
                    style
                })
                .into()
        }
    };
    let title = text(flag.name.clone())
        .size(14)
        .font(Font::MONOSPACE)
        .style(if flag.enabled {
            text::default
        } else {
            style::muted
        });
    container(
        row![
            toggler(flag.enabled).on_toggle({
                let n = name.clone();
                move |on| FlagMessage::Toggle(n.clone(), on).into()
            }),
            column![title, subtitle].spacing(2).width(Fill),
            value,
            button(text("Remove").size(13))
                .style(style::text)
                .on_press(FlagMessage::Remove(name).into()),
        ]
        .spacing(12)
        .align_y(Center),
    )
    .padding([8, 16])
    .into()
}

fn space_text<'a>() -> Element<'a, Message> {
    text("").size(12).into()
}

fn note<'a>(
    message: impl text::IntoFragment<'a>,
    style: fn(&Theme) -> container::Style,
) -> Element<'a, Message> {
    container(text(message).size(14))
        .padding([10, 16])
        .width(Fill)
        .style(style)
        .into()
}

fn matches(flag: &Flag, search: &str) -> bool {
    let search = search.trim();
    search.is_empty()
        || search.split_whitespace().all(|word| {
            contains_ignore_case(&flag.name, word) || contains_ignore_case(&flag.value, word)
        })
}

fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// Sorts by the name after its scope and type, so `DFIntFoo` and
/// `FFlagFoo` sit together.
fn sort_key(name: &str) -> (String, String) {
    let base = ["DF", "SF", "F"]
        .iter()
        .find_map(|p| name.strip_prefix(p))
        .and_then(|rest| {
            ["Flag", "Int", "String", "Log"]
                .iter()
                .find_map(|t| rest.strip_prefix(t))
        })
        .unwrap_or(name);
    (base.to_lowercase(), name.to_owned())
}

/// `"Name": "value"`, `Name = value` or `Name: value`, as people paste
/// single flags.
fn split_pair(s: &str) -> Option<(String, String)> {
    let s = s.trim().trim_end_matches(',');
    let (name, value) = s.split_once(['=', ':'])?;
    let unquote = |v: &str| v.trim().trim_matches('"').to_owned();
    let name = unquote(name);
    fflags::parse_name(&name).ok()?;
    let value = unquote(value);
    let value = match value.as_str() {
        "true" => "True".into(),
        "false" => "False".into(),
        _ => value,
    };
    Some((name, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs() {
        assert_eq!(
            split_pair(r#""FFlagFoo": "True","#),
            Some(("FFlagFoo".into(), "True".into()))
        );
        assert_eq!(
            split_pair("DFIntX = 60"),
            Some(("DFIntX".into(), "60".into()))
        );
        assert_eq!(
            split_pair(r#""FFlagFoo": true"#),
            Some(("FFlagFoo".into(), "True".into()))
        );
        assert_eq!(split_pair("FFlagFoo"), None);
        assert_eq!(split_pair("hello: world"), None);
    }

    #[test]
    fn sorting() {
        let mut names = vec!["FFlagZeta", "DFIntAlpha", "FFlagAlpha"];
        names.sort_by_cached_key(|n| sort_key(n));
        assert_eq!(names, ["DFIntAlpha", "FFlagAlpha", "FFlagZeta"]);
    }
}
