//! Every box as data: its sockets, its settings with their defaults and limits, and its help. The
//! page draws boxes from this (`workflow_catalogue`), so nothing about a box is written twice.
//!
//! Adding a box is an entry here and a function in `boxes/`. Sockets are known by id, so a new
//! one moves no wire in a saved workflow.

use super::model::{self, Node};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// What goes through a wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Number,
    Toggle,
    List,
    Data,
    Any,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Toggle => "toggle",
            Self::List => "list",
            Self::Data => "data",
            Self::Any => "any",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "text" | "string" => Self::Text,
            "number" | "integer" => Self::Number,
            "toggle" | "boolean" => Self::Toggle,
            "list" | "array" => Self::List,
            "data" | "object" => Self::Data,
            "any" => Self::Any,
            _ => return None,
        })
    }

    /// Whether an output of this kind may go into an input of kind `to`. Anything can be shown
    /// as text, a list is data, and `any` is checked when the value arrives.
    pub fn fits(self, to: Self) -> bool {
        self == to
            || self == Self::Any
            || matches!(to, Self::Any | Self::Text)
            || (self == Self::List && to == Self::Data)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Socket {
    pub id: String,
    pub label: String,
    pub kind: Kind,
    /// An input that must have a wire before the box can run.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

/// How a setting is edited, with its default and limits.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "field", rename_all = "lowercase")]
pub enum Field {
    Line {
        default: &'static str,
        hint: &'static str,
    },
    Text {
        default: &'static str,
        hint: &'static str,
    },
    Number {
        default: f64,
        min: f64,
        max: f64,
        step: f64,
    },
    Slider {
        default: f64,
        min: f64,
        max: f64,
        step: f64,
    },
    /// Empty means the model's own value from Settings.
    Optional {
        min: f64,
        max: f64,
        step: f64,
    },
    Choice {
        default: &'static str,
        options: &'static [(&'static str, &'static str)],
    },
    Toggle {
        default: bool,
    },
    /// The id of something chosen in the system dialog, never a path.
    File,
    Folder,
    Save,
    /// Empty means the default chat model.
    Model,
    Collections,
    /// Empty means a new chat for each run.
    Chat,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Setting {
    pub id: &'static str,
    pub label: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub help: &'static str,
    #[serde(flatten)]
    pub field: Field,
    /// Shown under "More settings".
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

/// Sockets that depend on a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "rule", content = "setting", rename_all = "lowercase")]
pub enum Dynamic {
    None,
    /// An input for each `{{name}}` in the setting.
    Slots(&'static str),
    /// An output for each line of the setting, then "Other".
    Cases(&'static str),
    /// An output for each field the setting describes.
    Fields(&'static str),
    /// As many inputs as the setting says.
    Count(&'static str),
    /// One output of the kind the setting names.
    Value(&'static str),
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct FixedSocket {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct BoxType {
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub help: &'static str,
    /// Other words to find it by.
    pub words: &'static str,
    pub inputs: &'static [FixedSocket],
    pub outputs: &'static [FixedSocket],
    pub settings: &'static [Setting],
    pub dynamic: Dynamic,
    /// A run works from these backwards.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub output: bool,
    /// It has nothing to run (a note).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub still: bool,
}

const fn needs(id: &'static str, label: &'static str, kind: Kind) -> FixedSocket {
    FixedSocket {
        id,
        label,
        kind,
        required: true,
    }
}

const fn may(id: &'static str, label: &'static str, kind: Kind) -> FixedSocket {
    FixedSocket {
        id,
        label,
        kind,
        required: false,
    }
}

const fn set(id: &'static str, label: &'static str, help: &'static str, field: Field) -> Setting {
    Setting {
        id,
        label,
        help,
        field,
        more: false,
    }
}

const fn more(id: &'static str, label: &'static str, help: &'static str, field: Field) -> Setting {
    Setting {
        id,
        label,
        help,
        field,
        more: true,
    }
}

const fn line(default: &'static str, hint: &'static str) -> Field {
    Field::Line { default, hint }
}

const fn text(default: &'static str, hint: &'static str) -> Field {
    Field::Text { default, hint }
}

const fn number(default: f64, min: f64, max: f64) -> Field {
    Field::Number {
        default,
        min,
        max,
        step: 1.0,
    }
}

const fn optional(min: f64, max: f64, step: f64) -> Field {
    Field::Optional { min, max, step }
}

const fn choice(default: &'static str, options: &'static [(&'static str, &'static str)]) -> Field {
    Field::Choice { default, options }
}

const fn toggle(default: bool) -> Field {
    Field::Toggle { default }
}

/// A box with nothing special about it, to start an entry from.
const PLAIN: BoxType = BoxType {
    id: "",
    title: "",
    category: "",
    help: "",
    words: "",
    inputs: &[],
    outputs: &[],
    settings: &[],
    dynamic: Dynamic::None,
    output: false,
    still: false,
};

pub const CATEGORIES: &[&str] = &["Inputs", "AI", "Logic", "Human", "Outputs", "Notes"];

pub const MAX_CASES: usize = 20;
pub const MAX_FIELDS: usize = 40;
pub const MAX_SLOTS: usize = 40;

const MODEL: Setting = set(
    "model",
    "Model",
    "Empty: your default chat model.",
    Field::Model,
);
const FRESH: Setting = more(
    "fresh",
    "Ask again every run",
    "Off: when nothing changed, the last answer is used again.",
    toggle(false),
);
const THINK: Setting = set(
    "think",
    "Thinking",
    "For models that can think before they answer.",
    choice(
        "model",
        &[("model", "As in Settings"), ("on", "On"), ("off", "Off")],
    ),
);
const TEMPERATURE: Setting = more(
    "temperature",
    "Temperature",
    "Lower is steadier, higher is more varied.",
    optional(0.0, 2.0, 0.05),
);
const TOP_P: Setting = more("top_p", "Top P", "", optional(0.0, 1.0, 0.05));
const TOP_K: Setting = more("top_k", "Top K", "", optional(0.0, 1000.0, 1.0));
const MIN_P: Setting = more("min_p", "Min P", "", optional(0.0, 1.0, 0.01));
const REPEAT: Setting = more(
    "repeat_penalty",
    "Repeat penalty",
    "",
    optional(0.0, 2.0, 0.05),
);
const PRESENCE: Setting = more(
    "presence_penalty",
    "Presence penalty",
    "",
    optional(-2.0, 2.0, 0.1),
);
const LENGTH: Setting = more(
    "num_predict",
    "Most tokens to write",
    "",
    optional(1.0, 131_072.0, 64.0),
);
const CONTEXT: Setting = more(
    "num_ctx",
    "Context length",
    "How much the model can read at once. More needs more graphics memory.",
    optional(512.0, 1_048_576.0, 1024.0),
);

/// The settings above that are sent as Ollama options.
pub const MODEL_OPTIONS: &[&str] = &[
    "temperature",
    "top_p",
    "top_k",
    "min_p",
    "repeat_penalty",
    "presence_penalty",
    "num_predict",
    "num_ctx",
];

pub const BOXES: &[BoxType] = &[
    // ---- Inputs ------------------------------------------------------------------------
    BoxType {
        id: "text",
        title: "Text",
        category: "Inputs",
        help: "Words you type here.",
        words: "string prompt write",
        outputs: &[may("text", "Text", Kind::Text)],
        settings: &[set("text", "Text", "", text("", "Type here"))],
        ..PLAIN
    },
    BoxType {
        id: "number",
        title: "Number",
        category: "Inputs",
        help: "A number. Drag it sideways, or click to type.",
        words: "value amount",
        outputs: &[may("number", "Number", Kind::Number)],
        settings: &[set(
            "number",
            "Number",
            "",
            number(0.0, -1_000_000_000.0, 1_000_000_000.0),
        )],
        ..PLAIN
    },
    BoxType {
        id: "toggle",
        title: "Toggle",
        category: "Inputs",
        help: "On or off.",
        words: "switch boolean yes no",
        outputs: &[may("on", "On", Kind::Toggle)],
        settings: &[set("on", "On", "", toggle(false))],
        ..PLAIN
    },
    BoxType {
        id: "file",
        title: "File",
        category: "Inputs",
        help: "Reads one text file you choose, each time it runs. For PDFs, use Search knowledge.",
        words: "open read document",
        outputs: &[
            may("text", "Text", Kind::Text),
            may("name", "Name", Kind::Text),
        ],
        settings: &[set("file", "File", "", Field::File)],
        ..PLAIN
    },
    BoxType {
        id: "folder",
        title: "Folder",
        category: "Inputs",
        help: "Reads the text files in a folder. Each file has a name and its text.",
        words: "directory files documents list",
        outputs: &[
            may("files", "Files", Kind::List),
            may("names", "Names", Kind::List),
        ],
        settings: &[
            set("folder", "Folder", "", Field::Folder),
            set(
                "endings",
                "Only names ending in",
                "Such as .md .txt. Empty: every text file.",
                line("", "every text file"),
            ),
            set("inside", "Folders inside it too", "", toggle(true)),
            set(
                "most",
                "Most files",
                "The rest are left out, and the run log says so.",
                number(50.0, 1.0, 1000.0),
            ),
        ],
        ..PLAIN
    },
    BoxType {
        id: "variable",
        title: "Variable",
        category: "Inputs",
        help: "Asks you for a value each time you press Run.",
        words: "input ask parameter question",
        settings: &[
            set(
                "name",
                "Name",
                "What it is called when it asks.",
                line("", "Topic"),
            ),
            set(
                "kind",
                "Kind",
                "",
                choice(
                    "text",
                    &[
                        ("text", "Text"),
                        ("number", "Number"),
                        ("toggle", "On or off"),
                    ],
                ),
            ),
            set("value", "Starts as", "", text("", "Empty")),
        ],
        dynamic: Dynamic::Value("kind"),
        ..PLAIN
    },
    // ---- AI ----------------------------------------------------------------------------
    BoxType {
        id: "ask",
        title: "Ask a model",
        category: "AI",
        help: "Sends a prompt to a model. Write {{name}} in the prompt to add an input.",
        words: "llm chat generate prompt ollama",
        inputs: &[may("data", "Data", Kind::Any)],
        outputs: &[may("text", "Text", Kind::Text)],
        settings: &[
            MODEL,
            set(
                "system",
                "System text",
                "How the model should behave.",
                text("", "Optional"),
            ),
            set(
                "prompt",
                "Prompt",
                "",
                text("", "What to ask. {{name}} adds an input"),
            ),
            THINK,
            TEMPERATURE,
            LENGTH,
            CONTEXT,
            TOP_P,
            TOP_K,
            MIN_P,
            REPEAT,
            PRESENCE,
            FRESH,
        ],
        dynamic: Dynamic::Slots("prompt"),
        ..PLAIN
    },
    BoxType {
        id: "fields",
        title: "Fill in fields",
        category: "AI",
        help: "Asks a model to find these fields in a text. One field on each line, as name: type.",
        words: "structured output json schema extract data",
        inputs: &[needs("text", "Text", Kind::Text)],
        outputs: &[may("data", "All fields", Kind::Data)],
        settings: &[
            MODEL,
            set(
                "fields",
                "Fields",
                "Types: text, number, toggle, list, data. A JSON schema works too.",
                text("title: text\nsummary: text", "name: type"),
            ),
            set("about", "What to look for", "", text("", "Optional")),
            THINK,
            TEMPERATURE,
            LENGTH,
            CONTEXT,
            FRESH,
        ],
        dynamic: Dynamic::Fields("fields"),
        ..PLAIN
    },
    BoxType {
        id: "knowledge",
        title: "Search knowledge",
        category: "AI",
        help: "Finds passages for a question in your knowledge collections.",
        words: "rag documents collection pdf retrieve",
        inputs: &[needs("question", "Question", Kind::Text)],
        outputs: &[
            may("passages", "Passages", Kind::Text),
            may("sources", "Sources", Kind::List),
            may("found", "Found any", Kind::Toggle),
        ],
        settings: &[
            set("collections", "Collections", "", Field::Collections),
            set(
                "most",
                "Most characters",
                "How much text the passages may have in all.",
                Field::Slider {
                    default: 6000.0,
                    min: 1000.0,
                    max: 40_000.0,
                    step: 500.0,
                },
            ),
        ],
        ..PLAIN
    },
    BoxType {
        id: "summarise",
        title: "Summarise",
        category: "AI",
        help: "Makes a text shorter with a model.",
        words: "summary shorten summarize",
        inputs: &[needs("text", "Text", Kind::Text)],
        outputs: &[may("text", "Summary", Kind::Text)],
        settings: &[
            MODEL,
            set(
                "length",
                "Length",
                "",
                choice(
                    "short",
                    &[
                        ("line", "One sentence"),
                        ("short", "A short paragraph"),
                        ("points", "Up to seven points"),
                        ("long", "A page"),
                    ],
                ),
            ),
            set("about", "Pay attention to", "", line("", "Optional")),
            THINK,
            TEMPERATURE,
            LENGTH,
            CONTEXT,
            FRESH,
        ],
        ..PLAIN
    },
    BoxType {
        id: "classify",
        title: "Sort into kinds",
        category: "AI",
        help: "A model picks one kind for a text, and the text leaves by that output.",
        words: "classify route category label triage",
        inputs: &[
            needs("text", "Text", Kind::Text),
            may("pass", "Send on", Kind::Any),
        ],
        outputs: &[may("kind", "Kind", Kind::Text)],
        settings: &[
            MODEL,
            set(
                "kinds",
                "Kinds",
                "One on each line. Each gets its own output.",
                text("Work\nPersonal", "One on each line"),
            ),
            set("about", "How to choose", "", text("", "Optional")),
            THINK,
            TEMPERATURE,
            CONTEXT,
            FRESH,
        ],
        dynamic: Dynamic::Cases("kinds"),
        ..PLAIN
    },
    // ---- Logic -------------------------------------------------------------------------
    BoxType {
        id: "if",
        title: "If",
        category: "Logic",
        help: "Sends the value one way or the other. The way not taken is skipped.",
        words: "condition branch compare test",
        inputs: &[
            needs("value", "Value", Kind::Any),
            may("pass", "Send on", Kind::Any),
        ],
        outputs: &[may("yes", "Yes", Kind::Any), may("no", "No", Kind::Any)],
        settings: &[
            set(
                "test",
                "If the value",
                "",
                choice(
                    "filled",
                    &[
                        ("filled", "has something in it"),
                        ("equals", "is"),
                        ("contains", "contains"),
                        ("matches", "matches the pattern"),
                        ("more", "is more than"),
                        ("less", "is less than"),
                    ],
                ),
            ),
            set("than", "Compare with", "", line("", "")),
            set("case", "Match capitals", "", toggle(false)),
        ],
        ..PLAIN
    },
    BoxType {
        id: "switch",
        title: "Switch",
        category: "Logic",
        help: "Sends the value out by the case it equals. One case on each line.",
        words: "case route branch",
        inputs: &[
            needs("value", "Value", Kind::Any),
            may("pass", "Send on", Kind::Any),
        ],
        settings: &[set(
            "cases",
            "Cases",
            "Capitals don’t matter.",
            text("yes\nno", "One on each line"),
        )],
        dynamic: Dynamic::Cases("cases"),
        ..PLAIN
    },
    BoxType {
        id: "loop",
        title: "Loop over a list",
        category: "Logic",
        help: "Runs the boxes after Item once for each thing in a list. Wire the last of them back into Result.",
        words: "for each repeat iterate map",
        inputs: &[
            needs("list", "List", Kind::List),
            may("result", "Result", Kind::Any),
        ],
        outputs: &[
            may("item", "Item", Kind::Any),
            may("number", "Number", Kind::Number),
            may("results", "Results", Kind::List),
        ],
        settings: &[
            set(
                "most",
                "Most times",
                "It stops there, and the run log says so.",
                number(20.0, 1.0, 1000.0),
            ),
            set(
                "failed",
                "If one fails",
                "",
                choice(
                    "stop",
                    &[("stop", "Stop the run"), ("skip", "Leave it out and go on")],
                ),
            ),
        ],
        ..PLAIN
    },
    BoxType {
        id: "merge",
        title: "Merge",
        category: "Logic",
        help: "Brings branches back together.",
        words: "join combine either",
        outputs: &[may("value", "Value", Kind::Any)],
        settings: &[
            set(
                "take",
                "Take",
                "",
                choice(
                    "first",
                    &[
                        ("first", "The first that arrived"),
                        ("list", "All, as a list"),
                        ("text", "All, as one text"),
                    ],
                ),
            ),
            set("count", "Inputs", "", number(2.0, 2.0, 12.0)),
        ],
        dynamic: Dynamic::Count("count"),
        ..PLAIN
    },
    BoxType {
        id: "template",
        title: "Template",
        category: "Logic",
        help: "Fills a text in. Each {{name}} is an input. {{name.part}} takes one part of it.",
        words: "format fill text concat",
        outputs: &[may("text", "Text", Kind::Text)],
        settings: &[set(
            "text",
            "Text",
            "",
            text("Hello {{name}}", "{{name}} adds an input"),
        )],
        dynamic: Dynamic::Slots("text"),
        ..PLAIN
    },
    BoxType {
        id: "split",
        title: "Split text",
        category: "Logic",
        help: "Cuts a text into a list. Empty parts are left out.",
        words: "lines paragraphs separate",
        inputs: &[needs("text", "Text", Kind::Text)],
        outputs: &[
            may("list", "List", Kind::List),
            may("count", "How many", Kind::Number),
        ],
        settings: &[
            set(
                "at",
                "Cut at",
                "",
                choice(
                    "lines",
                    &[
                        ("lines", "Every line"),
                        ("paragraphs", "Empty lines"),
                        ("mark", "This text"),
                    ],
                ),
            ),
            set(
                "mark",
                "Text to cut at",
                "\\n is a new line.",
                line(",", ""),
            ),
        ],
        ..PLAIN
    },
    BoxType {
        id: "join",
        title: "Join text",
        category: "Logic",
        help: "Makes one text from a list.",
        words: "concat combine lines",
        inputs: &[needs("list", "List", Kind::List)],
        outputs: &[may("text", "Text", Kind::Text)],
        settings: &[set(
            "mark",
            "Put between them",
            "\\n is a new line.",
            line("\\n", "nothing"),
        )],
        ..PLAIN
    },
    BoxType {
        id: "extract",
        title: "Find a pattern",
        category: "Logic",
        help: "Finds text that matches a regular expression. With a ( ) group, it takes the group.",
        words: "regex regular expression extract match",
        inputs: &[needs("text", "Text", Kind::Text)],
        outputs: &[
            may("first", "First", Kind::Text),
            may("all", "All", Kind::List),
            may("found", "Found any", Kind::Toggle),
        ],
        settings: &[
            set("pattern", "Pattern", "", line("", "\\d{4}-\\d{2}-\\d{2}")),
            set("case", "Match capitals", "", toggle(true)),
        ],
        ..PLAIN
    },
    BoxType {
        id: "json-get",
        title: "Take from data",
        category: "Logic",
        help: "Takes one part of some data, such as name or items.0.title. JSON text works too.",
        words: "json path field get",
        inputs: &[needs("data", "Data", Kind::Any)],
        outputs: &[
            may("value", "Value", Kind::Any),
            may("found", "Found it", Kind::Toggle),
        ],
        settings: &[set(
            "path",
            "Part",
            "Empty: all of it.",
            line("", "items.0.title"),
        )],
        ..PLAIN
    },
    BoxType {
        id: "json-set",
        title: "Put in data",
        category: "Logic",
        help: "Puts a value into some data, or starts new data with it.",
        words: "json path field set build",
        inputs: &[
            needs("value", "Value", Kind::Any),
            may("data", "Data", Kind::Data),
        ],
        outputs: &[may("data", "Data", Kind::Data)],
        settings: &[set("path", "Part", "", line("", "name"))],
        ..PLAIN
    },
    BoxType {
        id: "delay",
        title: "Wait",
        category: "Logic",
        help: "Waits, then sends the value on.",
        words: "delay pause sleep time",
        inputs: &[needs("value", "Value", Kind::Any)],
        outputs: &[may("value", "Value", Kind::Any)],
        settings: &[set("seconds", "Seconds", "", number(1.0, 0.0, 3600.0))],
        ..PLAIN
    },
    // ---- Human -------------------------------------------------------------------------
    BoxType {
        id: "approve",
        title: "Ask me first",
        category: "Human",
        help: "Stops, shows you the value and waits for yes or no.",
        words: "approve confirm check review human",
        inputs: &[needs("value", "Value", Kind::Any)],
        outputs: &[may("yes", "Yes", Kind::Any), may("no", "No", Kind::Any)],
        settings: &[set(
            "question",
            "Question",
            "",
            line("Go on with this?", ""),
        )],
        ..PLAIN
    },
    BoxType {
        id: "ask-me",
        title: "Ask me for text",
        category: "Human",
        help: "Stops and waits for you to write something.",
        words: "input type human answer edit",
        inputs: &[may("value", "Show me", Kind::Any)],
        outputs: &[may("text", "Text", Kind::Text)],
        settings: &[
            set("question", "Question", "", line("What should it say?", "")),
            set(
                "edit",
                "Start with the shown text",
                "So you can change it instead of writing it again.",
                toggle(false),
            ),
        ],
        ..PLAIN
    },
    // ---- Outputs -----------------------------------------------------------------------
    BoxType {
        id: "show",
        title: "Show",
        category: "Outputs",
        help: "Shows a value in the box.",
        words: "display preview view print result",
        inputs: &[needs("value", "Value", Kind::Any)],
        settings: &[set(
            "as",
            "Show as",
            "",
            choice(
                "markdown",
                &[("markdown", "Formatted text"), ("plain", "Plain text")],
            ),
        )],
        output: true,
        ..PLAIN
    },
    BoxType {
        id: "save",
        title: "Save to file",
        category: "Outputs",
        help: "Writes text to a file you choose here. It can’t write anywhere else.",
        words: "write export disk",
        inputs: &[needs("text", "Text", Kind::Text)],
        settings: &[
            set("file", "File", "", Field::Save),
            set(
                "how",
                "Each run",
                "",
                choice(
                    "replace",
                    &[
                        ("replace", "Replaces the file"),
                        ("add", "Adds to the end"),
                        ("number", "Makes a numbered copy"),
                    ],
                ),
            ),
        ],
        output: true,
        ..PLAIN
    },
    BoxType {
        id: "chat",
        title: "Send to chat",
        category: "Outputs",
        help: "Puts text into a chat, to go on from there.",
        words: "conversation message continue",
        inputs: &[needs("text", "Text", Kind::Text)],
        settings: &[set("chat", "Chat", "", Field::Chat)],
        output: true,
        ..PLAIN
    },
    // ---- Notes -------------------------------------------------------------------------
    BoxType {
        id: "note",
        title: "Note",
        category: "Notes",
        help: "Words for yourself. It does nothing in a run.",
        words: "comment sticky text",
        settings: &[set("text", "Note", "", text("", "Write a note"))],
        still: true,
        ..PLAIN
    },
];

pub fn find(id: &str) -> Option<&'static BoxType> {
    BOXES.iter().find(|b| b.id == id)
}

/// The whole catalogue and a document's limits, for the page.
pub fn to_json() -> Value {
    json!({ "categories": CATEGORIES, "boxes": BOXES, "limits": {
        "boxes": model::MAX_BOXES, "wires": model::MAX_WIRES, "groups": model::MAX_GROUPS,
        "text": model::MAX_TEXT, "name": model::MAX_NAME,
    } })
}

// ---- settings ----------------------------------------------------------------------------

impl Field {
    pub fn default_value(&self) -> Value {
        match *self {
            Self::Line { default, .. }
            | Self::Text { default, .. }
            | Self::Choice { default, .. } => json!(default),
            Self::Number { default, .. } | Self::Slider { default, .. } => json!(default),
            Self::Toggle { default } => json!(default),
            Self::Optional { .. } | Self::File | Self::Folder | Self::Save => Value::Null,
            Self::Model | Self::Chat => json!(""),
            Self::Collections => json!([]),
        }
    }

    /// `value` when it is one this setting can have (a number is brought into its limits).
    fn accept(&self, value: &Value) -> Option<Value> {
        match *self {
            Self::Line { .. } | Self::Text { .. } | Self::Model | Self::Chat => {
                value.is_string().then(|| value.clone())
            }
            Self::Number { min, max, .. }
            | Self::Slider { min, max, .. }
            | Self::Optional { min, max, .. } => value
                .as_f64()
                .filter(|n| n.is_finite())
                .map(|n| json!(n.clamp(min, max))),
            Self::Choice { options, .. } => value
                .as_str()
                .filter(|v| options.iter().any(|(id, _)| id == v))
                .map(|v| json!(v)),
            Self::Toggle { .. } => value.as_bool().map(|b| json!(b)),
            Self::File | Self::Folder | Self::Save => {
                value["pick"].as_str().map(|id| json!({ "pick": id }))
            }
            Self::Collections => value.as_array().map(|list| {
                list.iter()
                    .filter(|v| v.is_string())
                    .take(crate::knowledge::service::MAX_CHOSEN)
                    .cloned()
                    .collect()
            }),
        }
    }
}

/// A box's settings as they count: every one of its type, with the default for one that is
/// missing or can't be right, and nothing its type does not have.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings(Map<String, Value>);

impl Settings {
    pub fn of(node: &Node) -> Self {
        let mut out = Map::new();
        for s in find(&node.kind).map_or(&[][..], |b| b.settings) {
            let value = node
                .settings
                .get(s.id)
                .and_then(|v| s.field.accept(v))
                .unwrap_or_else(|| s.field.default_value());
            out.insert(s.id.to_owned(), value);
        }
        Self(out)
    }

    pub fn text(&self, id: &str) -> &str {
        self.0.get(id).and_then(Value::as_str).unwrap_or_default()
    }

    pub fn number(&self, id: &str) -> f64 {
        self.optional(id).unwrap_or_default()
    }

    /// A number that has no value until I give it one.
    pub fn optional(&self, id: &str) -> Option<f64> {
        self.0.get(id).and_then(Value::as_f64)
    }

    pub fn count(&self, id: &str) -> usize {
        self.number(id).max(0.0) as usize
    }

    pub fn on(&self, id: &str) -> bool {
        self.0.get(id).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn pick(&self, id: &str) -> Option<&str> {
        self.0.get(id)?["pick"].as_str()
    }

    pub fn names(&self, id: &str) -> Vec<String> {
        self.0
            .get(id)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    }

    pub fn to_json(&self) -> Value {
        Value::Object(self.0.clone())
    }
}

// ---- sockets -----------------------------------------------------------------------------

/// `{{name}}` or `{{name.part}}` in a text: where it is, and what it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub start: usize,
    pub end: usize,
    pub name: String,
    /// After the first dot.
    pub path: String,
}

/// Letters and digits of any language, `_`, `-` and spaces inside.
fn plain_name(s: &str, max: usize) -> bool {
    s.chars().count() <= max
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))
}

/// The longest inside of a slot, in characters: a name, a dot, a path and some spaces.
const MAX_SLOT: usize = 130;

/// Where the slot that starts before `text` closes. Looks no further than a slot can be long, so
/// a text full of `{{` takes time in proportion to its length.
fn slot_end(text: &str) -> Option<usize> {
    // A character is at most four bytes.
    let near = &text[..text.floor_char_boundary(4 * MAX_SLOT + 2)];
    near.find("}}")
        .filter(|end| near[..*end].chars().count() <= MAX_SLOT)
}

/// Every slot of a text, in order. What is not a proper name stays plain text.
pub fn slots(text: &str) -> Vec<Slot> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(open) = text[at..].find("{{").map(|i| i + at) {
        let from = open + 2;
        let Some(close) = slot_end(&text[from..]).map(|i| i + from) else {
            at = open + 1;
            continue;
        };
        let inside = text[from..close].trim();
        let (name, path) = inside.split_once('.').unwrap_or((inside, ""));
        let good = name.chars().next().is_some_and(char::is_alphabetic)
            && name.trim() == name
            && plain_name(name, 40)
            && !inside.ends_with('.')
            && path.chars().count() <= 80
            && path.split('.').all(|part| plain_name(part, 80));
        if good {
            out.push(Slot {
                start: open,
                end: close + 2,
                name: name.to_owned(),
                path: path.to_owned(),
            });
            at = close + 2;
        } else {
            // "{{{name}}" still holds a slot one character on.
            at = open + 1;
        }
    }
    out
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty())
}

/// The lines of a setting that has one thing on each line.
pub fn cases(text: &str) -> Vec<String> {
    lines(text).take(MAX_CASES).map(str::to_owned).collect()
}

/// The fields a "Fill in fields" box asks for: names and kinds, and the JSON schema to send.
pub fn fields(text: &str) -> Result<(Vec<(String, Kind)>, Value), String> {
    let mut out: Vec<(String, Kind)> = Vec::new();
    let mut add = |name: &str, kind: Kind| -> Result<(), String> {
        if name.is_empty() || !plain_name(name, 60) {
            return Err(format!("“{name}” can’t be a field’s name."));
        }
        if out.iter().any(|(n, _)| n == name) {
            return Err(format!("The field “{name}” is there twice."));
        }
        if out.len() == MAX_FIELDS {
            return Err(format!("At most {MAX_FIELDS} fields fit in one box."));
        }
        out.push((name.to_owned(), kind));
        Ok(())
    };
    let schema = if text.trim_start().starts_with('{') {
        let schema: Value = serde_json::from_str(text)
            .map_err(|_| "The JSON schema in this box can’t be read.".to_owned())?;
        let properties = schema["properties"]
            .as_object()
            .filter(|_| schema["type"] == "object")
            .ok_or("The JSON schema must be of type object, with properties.")?;
        for (name, property) in properties {
            let kind = property["type"]
                .as_str()
                .and_then(Kind::parse)
                .unwrap_or(Kind::Any);
            add(name, kind)?;
        }
        schema
    } else {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for line in lines(text) {
            let (name, kind) = line.split_once(':').unwrap_or((line, "text"));
            let (name, kind) = (name.trim(), kind.trim().to_lowercase());
            let kind = Kind::parse(&kind)
                .filter(|k| *k != Kind::Any)
                .ok_or_else(|| {
                    format!("“{kind}” is not a type. Use text, number, toggle, list or data.")
                })?;
            add(name, kind)?;
            let schema = match kind {
                Kind::Number => json!({ "type": "number" }),
                Kind::Toggle => json!({ "type": "boolean" }),
                Kind::List => json!({ "type": "array", "items": { "type": "string" } }),
                Kind::Data => json!({ "type": "object" }),
                Kind::Text | Kind::Any => json!({ "type": "string" }),
            };
            properties.insert(name.to_owned(), schema);
            required.push(name.to_owned());
        }
        json!({ "type": "object", "required": required, "properties": properties })
    };
    if out.is_empty() {
        return Err("Write at least one field, such as title: text.".to_owned());
    }
    Ok((out, schema))
}

/// The sockets a box has now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Sockets {
    pub inputs: Vec<Socket>,
    pub outputs: Vec<Socket>,
}

impl Sockets {
    pub fn input(&self, id: &str) -> Option<&Socket> {
        self.inputs.iter().find(|s| s.id == id)
    }

    pub fn output(&self, id: &str) -> Option<&Socket> {
        self.outputs.iter().find(|s| s.id == id)
    }
}

fn socket(id: String, label: &str, kind: Kind, required: bool) -> Socket {
    Socket {
        id,
        label: label.to_owned(),
        kind,
        required,
    }
}

/// `None` for a box type that is not known here. The page has the same rule in
/// `app/ui/js/workflows/wfdoc.js`; `app/ui/tests/fixtures/workflow-sockets.json` tests both.
pub fn sockets(node: &Node) -> Option<Sockets> {
    let kind = find(&node.kind)?;
    let settings = Settings::of(node);
    let fixed = |list: &[FixedSocket]| -> Vec<Socket> {
        list.iter()
            .map(|s| socket(s.id.to_owned(), s.label, s.kind, s.required))
            .collect()
    };
    let mut out = Sockets {
        inputs: fixed(kind.inputs),
        outputs: fixed(kind.outputs),
    };
    match kind.dynamic {
        Dynamic::None => {}
        Dynamic::Slots(from) => {
            let mut seen = HashSet::new();
            let named: Vec<Socket> = slots(settings.text(from))
                .into_iter()
                .filter(|s| seen.insert(s.name.clone()))
                .take(MAX_SLOTS)
                .map(|s| socket(format!("slot.{}", s.name), &s.name, Kind::Any, true))
                .collect();
            out.inputs.splice(0..0, named);
        }
        Dynamic::Cases(from) => {
            for (i, label) in cases(settings.text(from)).iter().enumerate() {
                out.outputs
                    .push(socket(format!("case.{i}"), label, Kind::Any, false));
            }
            out.outputs
                .push(socket("other".to_owned(), "Other", Kind::Any, false));
        }
        Dynamic::Fields(from) => {
            for (name, kind) in fields(settings.text(from)).map_or_else(|_| Vec::new(), |f| f.0) {
                out.outputs
                    .push(socket(format!("field.{name}"), &name, kind, false));
            }
        }
        Dynamic::Count(from) => {
            for n in 1..=settings.count(from) {
                out.inputs
                    .push(socket(format!("in.{n}"), &n.to_string(), Kind::Any, false));
            }
        }
        Dynamic::Value(from) => {
            let kind = Kind::parse(settings.text(from)).unwrap_or(Kind::Text);
            out.outputs
                .push(socket("value".to_owned(), "Value", kind, false));
        }
    }
    Some(out)
}
