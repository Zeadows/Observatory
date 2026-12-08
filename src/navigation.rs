//! The protected page catalogue: 6 workspaces, 49 pages, each with a typed [`PageId`] and an
//! honest [`Status`].
//!
//! Code decides what to draw from [`Page::id`], never from a title or a position, so titles
//! can be reworded and pages reordered without changing which screen renders.

/// Position of a page in the sidebar: `SECTIONS[section].pages[page]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Route {
    pub section: usize,
    pub page: usize,
}

/// Stable identity of every page. Titles may repeat ("Models", "Experiments"); ids never do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageId {
    MissionControl,
    Alerts,
    RecentActivity,
    Hardware,
    Models,
    Agents,
    Creative,
    Timeline,
    Traces,
    History,
    Experiments,
    InferenceLab,
    ModelLab,
    AgentLab,
    HarnessLab,
    PromptLab,
    CreativeLab,
    SoftwareLab,
    EvolutionLab,
    ApiPlayground,
    McpInspector,
    JsonEditor,
    LogExplorer,
    SystemDoctor,
    PortInspector,
    ProcessInspector,
    ContextInspector,
    TokenCalculator,
    ResourceEstimator,
    PromptSkillsEditor,
    ConfigurationEditor,
    GitInspector,
    WorkflowInspector,
    Terminal,
    ModelRegistry,
    Prompts,
    Skills,
    Profiles,
    Datasets,
    Evaluators,
    Projects,
    ExperimentArchive,
    Artifacts,
    Integrations,
    Services,
    Machines,
    Permissions,
    Storage,
    Settings,
}

impl PageId {
    /// Every page, in catalogue (sidebar) order. `tests/catalogue.rs` checks this list.
    pub const ALL: [PageId; 49] = [
        Self::MissionControl,
        Self::Alerts,
        Self::RecentActivity,
        Self::Hardware,
        Self::Models,
        Self::Agents,
        Self::Creative,
        Self::Timeline,
        Self::Traces,
        Self::History,
        Self::Experiments,
        Self::InferenceLab,
        Self::ModelLab,
        Self::AgentLab,
        Self::HarnessLab,
        Self::PromptLab,
        Self::CreativeLab,
        Self::SoftwareLab,
        Self::EvolutionLab,
        Self::ApiPlayground,
        Self::McpInspector,
        Self::JsonEditor,
        Self::LogExplorer,
        Self::SystemDoctor,
        Self::PortInspector,
        Self::ProcessInspector,
        Self::ContextInspector,
        Self::TokenCalculator,
        Self::ResourceEstimator,
        Self::PromptSkillsEditor,
        Self::ConfigurationEditor,
        Self::GitInspector,
        Self::WorkflowInspector,
        Self::Terminal,
        Self::ModelRegistry,
        Self::Prompts,
        Self::Skills,
        Self::Profiles,
        Self::Datasets,
        Self::Evaluators,
        Self::Projects,
        Self::ExperimentArchive,
        Self::Artifacts,
        Self::Integrations,
        Self::Services,
        Self::Machines,
        Self::Permissions,
        Self::Storage,
        Self::Settings,
    ];
}

/// How much of a page actually works. Shown as a badge next to every page title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Works and is verified; any unfinished parts are labelled on the page.
    Implemented,
    /// Works, but is new or incomplete; results may be wrong or change.
    Experimental,
    /// Not built yet. The page describes what it is intended to do.
    Planned,
    /// Cannot work in this build or on this machine (for example, a missing source).
    Unavailable,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Implemented => "Implemented",
            Self::Experimental => "Experimental",
            Self::Planned => "Planned",
            Self::Unavailable => "Unavailable",
        }
    }
}

pub struct Page {
    pub id: PageId,
    pub status: Status,
    pub title: &'static str,
    pub description: &'static str,
    pub tools: &'static [&'static str],
}
pub struct Section {
    pub title: &'static str,
    pub pages: &'static [Page],
}

pub static SECTIONS: &[Section] = &[
    Section {
        title: "Overview",
        pages: &[
            Page {
                id: PageId::MissionControl,
                status: Status::Implemented,
                title: "Mission Control",
                description: "Workstation health, active workloads and current research activity",
                tools: &[
                    "Resource overview",
                    "Active workloads",
                    "Experiment queue",
                    "Quick links",
                ],
            },
            Page {
                id: PageId::Alerts,
                status: Status::Planned,
                title: "Alerts",
                description: "Evidence-backed diagnostics and warnings",
                tools: &["Severity filter", "Diagnostic details", "Acknowledgements"],
            },
            Page {
                id: PageId::RecentActivity,
                status: Status::Planned,
                title: "Recent Activity",
                description: "Recent workstation and project events",
                tools: &["Event feed", "Recording history", "Related artifacts"],
            },
        ],
    },
    Section {
        title: "Observe",
        pages: &[
            Page {
                id: PageId::Hardware,
                status: Status::Implemented,
                title: "Hardware",
                description: "Native CPU, GPU, RAM, VRAM and process telemetry",
                tools: &[
                    "CPU / GPU",
                    "RAM / VRAM",
                    "Temperature / power",
                    "Process memory",
                ],
            },
            Page {
                id: PageId::Models,
                status: Status::Planned,
                title: "Models",
                description: "Installed and loaded model inventory",
                tools: &["Model inventory", "Context capacity", "Inference metrics"],
            },
            Page {
                id: PageId::Agents,
                status: Status::Planned,
                title: "Agents",
                description: "Agent sessions, tools, workflow execution and verification",
                tools: &[
                    "Session list",
                    "Execution tree",
                    "Tool calls",
                    "Context events",
                ],
            },
            Page {
                id: PageId::Creative,
                status: Status::Planned,
                title: "Creative",
                description: "ComfyUI generation queue and output history",
                tools: &["Queue", "Job progress", "Output gallery"],
            },
            Page {
                id: PageId::Timeline,
                status: Status::Planned,
                title: "Timeline",
                description: "Unified workstation flight recorder",
                tools: &["Time range", "Event tracks", "Selected event"],
            },
            Page {
                id: PageId::Traces,
                status: Status::Planned,
                title: "Traces",
                description: "Inspect hierarchical execution spans",
                tools: &["Trace search", "Span waterfall", "Failure details"],
            },
            Page {
                id: PageId::History,
                status: Status::Experimental,
                title: "History",
                description: "Historical telemetry and recordings",
                tools: &["Metric query", "Time range", "Export"],
            },
        ],
    },
    Section {
        title: "Laboratory",
        pages: &[
            Page {
                id: PageId::Experiments,
                status: Status::Planned,
                title: "Experiments",
                description: "Design, schedule and compare reproducible trials",
                tools: &["Experiment designer", "Trial queue", "Results comparison"],
            },
            Page {
                id: PageId::InferenceLab,
                status: Status::Planned,
                title: "Inference Lab",
                description: "Latency, token rates, memory and throughput",
                tools: &["Model selection", "Parameter sweep", "Performance results"],
            },
            Page {
                id: PageId::ModelLab,
                status: Status::Planned,
                title: "Model Lab",
                description: "Model capability and quality evaluations",
                tools: &["Dataset selection", "Evaluation cases", "Scores"],
            },
            Page {
                id: PageId::AgentLab,
                status: Status::Planned,
                title: "Agent Lab",
                description: "Task success, reliability and recovery",
                tools: &["Agent profiles", "Task suite", "Failure analysis"],
            },
            Page {
                id: PageId::HarnessLab,
                status: Status::Planned,
                title: "Harness Lab",
                description: "Compare tools, prompts, skills and orchestration",
                tools: &["Baseline", "Candidate profiles", "Configuration diff"],
            },
            Page {
                id: PageId::PromptLab,
                status: Status::Planned,
                title: "Prompt Lab",
                description: "Version and compare instructions",
                tools: &["Prompt variants", "Test inputs", "Response comparison"],
            },
            Page {
                id: PageId::CreativeLab,
                status: Status::Planned,
                title: "Creative Lab",
                description: "Image, video and audio experiments",
                tools: &[
                    "Workflow variants",
                    "Output review",
                    "Resource measurements",
                ],
            },
            Page {
                id: PageId::SoftwareLab,
                status: Status::Planned,
                title: "Software Lab",
                description: "Build, test and benchmark software",
                tools: &["Repository", "Build configuration", "Acceptance tests"],
            },
            Page {
                id: PageId::EvolutionLab,
                status: Status::Planned,
                title: "Evolution Lab",
                description: "Budgeted candidate optimisation and held-out validation",
                tools: &["Candidate lineage", "Objectives", "Validation gate"],
            },
        ],
    },
    Section {
        title: "Workbench",
        pages: &[
            Page {
                id: PageId::ApiPlayground,
                status: Status::Planned,
                title: "API Playground",
                description: "Inspect HTTP requests and responses",
                tools: &[
                    "Method / endpoint",
                    "Headers and body",
                    "Response inspector",
                ],
            },
            Page {
                id: PageId::McpInspector,
                status: Status::Planned,
                title: "MCP Inspector",
                description: "Inspect MCP tools, resources and prompts",
                tools: &["Server selection", "Capabilities", "Tool parameters"],
            },
            Page {
                id: PageId::JsonEditor,
                status: Status::Planned,
                title: "JSON Editor",
                description: "Inspect and validate structured data",
                tools: &["Editor", "Validation", "Diff"],
            },
            Page {
                id: PageId::LogExplorer,
                status: Status::Planned,
                title: "Log Explorer",
                description: "Search and correlate logs",
                tools: &["Sources", "Search", "Event details"],
            },
            Page {
                id: PageId::SystemDoctor,
                status: Status::Planned,
                title: "System Doctor",
                description: "Evidence-based diagnostics",
                tools: &["Health checks", "Findings", "Suggested remedies"],
            },
            Page {
                id: PageId::PortInspector,
                status: Status::Planned,
                title: "Port Inspector",
                description: "Inspect listeners and conflicts",
                tools: &["Listening ports", "Process association"],
            },
            Page {
                id: PageId::ProcessInspector,
                status: Status::Planned,
                title: "Process Inspector",
                description: "Inspect process trees and resource usage",
                tools: &["Process tree", "Resource details"],
            },
            Page {
                id: PageId::ContextInspector,
                status: Status::Planned,
                title: "Context Inspector",
                description: "Inspect reported context and token information",
                tools: &["Session selection", "Token accounting", "Compaction events"],
            },
            Page {
                id: PageId::TokenCalculator,
                status: Status::Planned,
                title: "Token Calculator",
                description: "Estimate counts with supported tokenizers",
                tools: &["Text input", "Tokenizer selection", "Estimate"],
            },
            Page {
                id: PageId::ResourceEstimator,
                status: Status::Planned,
                title: "Resource Estimator",
                description: "Estimate model memory requirements",
                tools: &["Model metadata", "Context settings", "Estimate"],
            },
            Page {
                id: PageId::PromptSkillsEditor,
                status: Status::Planned,
                title: "Prompt and Skills Editor",
                description: "Author and version instructions",
                tools: &["Editor", "Revisions", "Compatibility"],
            },
            Page {
                id: PageId::ConfigurationEditor,
                status: Status::Planned,
                title: "Configuration Editor",
                description: "Inspect and edit supported settings",
                tools: &["Configuration source", "Validation", "Diff"],
            },
            Page {
                id: PageId::GitInspector,
                status: Status::Planned,
                title: "Git Inspector",
                description: "Review local repository changes",
                tools: &["Repository", "Changes", "Commits"],
            },
            Page {
                id: PageId::WorkflowInspector,
                status: Status::Planned,
                title: "Workflow Inspector",
                description: "Inspect runs and verification gates",
                tools: &["Run list", "Stages", "Evidence"],
            },
            Page {
                id: PageId::Terminal,
                status: Status::Planned,
                title: "Terminal",
                description: "Optional explicitly authorised command environment",
                tools: &["Session list", "Command preview", "Output"],
            },
        ],
    },
    Section {
        title: "Library",
        pages: &[
            Page {
                id: PageId::ModelRegistry,
                status: Status::Planned,
                title: "Models",
                description: "Model identifiers and external assets",
                tools: &["Registry", "Metadata", "File references"],
            },
            Page {
                id: PageId::Prompts,
                status: Status::Planned,
                title: "Prompts",
                description: "Versioned prompt templates",
                tools: &["Search", "Revisions", "Usage"],
            },
            Page {
                id: PageId::Skills,
                status: Status::Planned,
                title: "Skills",
                description: "Reusable agent skills",
                tools: &["Skill registry", "Compatibility", "Revision history"],
            },
            Page {
                id: PageId::Profiles,
                status: Status::Planned,
                title: "Profiles",
                description: "Validated AI and harness profiles",
                tools: &["Drafts", "Validation evidence", "Rollback"],
            },
            Page {
                id: PageId::Datasets,
                status: Status::Planned,
                title: "Datasets",
                description: "Versioned evaluation inputs",
                tools: &["Cases", "Splits", "Revisions"],
            },
            Page {
                id: PageId::Evaluators,
                status: Status::Planned,
                title: "Evaluators",
                description: "Versioned grading definitions",
                tools: &["Rubrics", "Assertions", "Versions"],
            },
            Page {
                id: PageId::Projects,
                status: Status::Planned,
                title: "Projects",
                description: "Registered repositories and related activity",
                tools: &["Project list", "Sessions", "Build records"],
            },
            Page {
                id: PageId::ExperimentArchive,
                status: Status::Planned,
                title: "Experiments",
                description: "Saved experiment specifications and outcomes",
                tools: &["Run history", "Configurations", "Results"],
            },
            Page {
                id: PageId::Artifacts,
                status: Status::Planned,
                title: "Artifacts",
                description: "Logs, patches, outputs and reports",
                tools: &["Artifact list", "Preview", "Provenance"],
            },
        ],
    },
    Section {
        title: "Systems",
        pages: &[
            Page {
                id: PageId::Integrations,
                status: Status::Planned,
                title: "Integrations",
                description: "Provider connections and capability discovery",
                tools: &["Ollama", "ComfyUI", "OpenCode / T3", "Prometheus"],
            },
            Page {
                id: PageId::Services,
                status: Status::Planned,
                title: "Services",
                description: "Local service health and lifecycle",
                tools: &["Endpoints", "Health", "Service details"],
            },
            Page {
                id: PageId::Machines,
                status: Status::Planned,
                title: "Machines",
                description: "Local and optional remote hosts",
                tools: &["Workstation", "Remote hosts", "Capabilities"],
            },
            Page {
                id: PageId::Permissions,
                status: Status::Planned,
                title: "Permissions",
                description: "Review recording and action policies",
                tools: &["Read-only policy", "Approval rules", "Tool access"],
            },
            Page {
                id: PageId::Storage,
                status: Status::Planned,
                title: "Storage",
                description: "Local database, recordings and retention",
                tools: &["Data locations", "Retention", "Exports"],
            },
            Page {
                id: PageId::Settings,
                status: Status::Planned,
                title: "Settings",
                description: "Appearance and application preferences",
                tools: &["Theme", "Sampling profile", "Recording preferences"],
            },
        ],
    },
];
impl Route {
    pub fn resolve(self) -> Option<&'static Page> {
        SECTIONS.get(self.section)?.pages.get(self.page)
    }

    /// The id of the page at this position, if the route is valid.
    pub fn page_id(self) -> Option<PageId> {
        self.resolve().map(|page| page.id)
    }

    /// Where `id` sits in the sidebar. Every id is in the catalogue (`tests/catalogue.rs`).
    pub fn of(id: PageId) -> Route {
        for (section, s) in SECTIONS.iter().enumerate() {
            if let Some(page) = s.pages.iter().position(|p| p.id == id) {
                return Route { section, page };
            }
        }
        unreachable!("{id:?} is missing from SECTIONS")
    }
}
