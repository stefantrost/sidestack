use std::path::{Path, PathBuf};
use std::{env, fs, io};

use anyhow::{Context, Result};
use jiff::civil::{Time, Weekday, time};
use serde::{Deserialize, Deserializer, de};
use serde_json::Value;

use crate::project::Places;
use crate::store;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Folders in which every folder is a project. A leading `~/` is the home folder.
    pub folders: Vec<String>,
    /// Folders that are a project themselves.
    pub projects: Vec<String>,
    pub llm: Llm,
    pub reminder: Reminder,
    /// Whether to download public lists of known holes in packages. That tells which languages the projects are in.
    pub known_holes: bool,
    /// Whether to read licenses in `~/.cargo` and `~/go`, where Cargo and Go keep the packages that they download.
    pub package_folders: bool,
    /// In whose name agents may approve pull requests.
    pub agent_approvals: Approvals,
}

/// Who approves a pull request when an agent is told to. See decision 83.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Approvals {
    /// Nobody: only a click of the user does it.
    #[default]
    Never,
    /// The user's app. An agent can't merge because of that.
    App,
    /// The user, with a note that it was an agent. An agent can merge it then.
    User,
}

/// The weekly reminder of projects left hanging, in local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reminder {
    pub enabled: bool,
    pub day: Day,
    /// Written as `16:00`.
    #[serde(deserialize_with = "hours_and_minutes")]
    pub time: Time,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Day {
    pub const ALL: [Day; 7] =
        [Day::Monday, Day::Tuesday, Day::Wednesday, Day::Thursday, Day::Friday, Day::Saturday, Day::Sunday];

    pub fn label(self) -> &'static str {
        match self {
            Day::Monday => "Monday",
            Day::Tuesday => "Tuesday",
            Day::Wednesday => "Wednesday",
            Day::Thursday => "Thursday",
            Day::Friday => "Friday",
            Day::Saturday => "Saturday",
            Day::Sunday => "Sunday",
        }
    }
}

impl From<Day> for Weekday {
    fn from(day: Day) -> Weekday {
        match day {
            Day::Monday => Weekday::Monday,
            Day::Tuesday => Weekday::Tuesday,
            Day::Wednesday => Weekday::Wednesday,
            Day::Thursday => Weekday::Thursday,
            Day::Friday => Weekday::Friday,
            Day::Saturday => Weekday::Saturday,
            Day::Sunday => Weekday::Sunday,
        }
    }
}

const TIME: &str = "%H:%M";

fn hours_and_minutes<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Time, D::Error> {
    let text = String::deserialize(deserializer)?;
    Time::strptime(TIME, &text).map_err(|_| de::Error::custom(format!("{text:?} is not a time like 16:00")))
}

impl Reminder {
    pub fn time_label(&self) -> String {
        self.time.strftime(TIME).to_string()
    }
}

impl Default for Reminder {
    fn default() -> Reminder {
        Reminder { enabled: true, day: Day::Friday, time: time(16, 0, 0, 0) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// No LLM is used until the user chooses one of the others.
    #[serde(rename = "none")]
    Nobody,
    /// Any OpenAI-compatible endpoint, such as LM Studio.
    Openai,
    /// The `claude` command with the user's own login. Always remote.
    ClaudeCode,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Llm {
    pub provider: Provider,
    pub model: String,
    /// `openai`: the endpoint, up to and including `/v1`.
    pub base_url: String,
    /// `openai`: sent when set. Qwen in LM Studio answers in the wrong field unless this is `none`.
    pub reasoning_effort: Option<String>,
    /// `openai`: environment variable holding the API key.
    pub api_key_env: Option<String>,
    /// `claude-code`: name or path of the command.
    pub command: String,
    /// `claude-code`: run the command through the user's login shell. Apps started from the Dock
    /// need it: they don't get the search path and login token set in the shell's profile.
    #[serde(skip)]
    pub login_shell: bool,
    /// Project data only leaves this computer when this is true.
    pub allow_remote: bool,
}

impl Default for Llm {
    fn default() -> Llm {
        Llm {
            provider: Provider::Nobody,
            model: "qwen/qwen3.6-35b-a3b".into(),
            base_url: "http://localhost:1234/v1".into(),
            reasoning_effort: Some("none".into()),
            api_key_env: None,
            command: "claude".into(),
            login_shell: false,
            allow_remote: false,
        }
    }
}

impl Config {
    /// Whether the user has yet to say where their projects are.
    pub fn has_no_places(&self) -> bool {
        self.folders.is_empty() && self.projects.is_empty()
    }

    /// Where the projects are. Fails when one of these places is inside another one.
    pub(crate) fn places(&self, home: &Path) -> Result<Places> {
        Places::new(&self.folders, &self.projects, home)
    }

    pub fn load(file: &Path) -> Result<Config> {
        let text = match fs::read_to_string(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
            text => text.with_context(|| format!("can't read {}", file.display()))?,
        };
        serde_json::from_str(&text).with_context(|| format!("{} is not valid", file.display()))
    }

    /// Changes `file` and returns the result. Everything else in the file stays; `null` removes a
    /// setting, which brings back its default. Nothing is written when the result is not valid.
    pub fn change(file: &Path, changes: Value, home: &Path) -> Result<Config> {
        // The file may be a link into a folder of dotfiles: change the file behind it.
        let file = fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
        let mut json = store::read(&file)?.unwrap_or_else(|| Value::Object(Default::default()));
        merge(&mut json, changes);
        let config: Config = serde_json::from_value(json.clone()).context("these settings are not valid")?;
        config.places(home)?;
        store::write_pretty(&file, &json)?;
        Ok(config)
    }
}

fn merge(into: &mut Value, changes: Value) {
    match (into, changes) {
        (Value::Object(into), Value::Object(changes)) => {
            for (key, change) in changes {
                if change.is_null() {
                    into.shift_remove(&key);
                } else {
                    merge(into.entry(key).or_insert(Value::Null), change);
                }
            }
        }
        // An object replacing anything else starts empty, so that its nulls are dropped too.
        (into, Value::Object(changes)) => {
            *into = Value::Object(Default::default());
            merge(into, Value::Object(changes));
        }
        (into, change) => *into = change,
    }
}

/// `$SIDESTACK_CONFIG`, or [`default_file`].
pub fn config_file(home: &Path) -> PathBuf {
    env::var_os("SIDESTACK_CONFIG").map(PathBuf::from).unwrap_or_else(|| default_file(home))
}

pub fn default_file(home: &Path) -> PathBuf {
    home.join(".config/sidestack/config.json")
}

pub fn data_dir(home: &Path) -> PathBuf {
    if let Some(dir) = env::var_os("SIDESTACK_DATA") {
        return PathBuf::from(dir);
    }
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/sidestack");
    }
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"))
        .join("sidestack")
}
