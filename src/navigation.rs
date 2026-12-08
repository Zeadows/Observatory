#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Route {
    pub section: usize,
    pub page: usize,
}

pub struct Page {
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
                title: "Alerts",
                description: "Evidence-backed diagnostics and warnings",
                tools: &["Severity filter", "Diagnostic details", "Acknowledgements"],
            },
            Page {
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
                title: "Models",
                description: "Installed and loaded model inventory",
                tools: &["Model inventory", "Context capacity", "Inference metrics"],
            },
            Page {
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
                title: "Creative",
                description: "ComfyUI generation queue and output history",
                tools: &["Queue", "Job progress", "Output gallery"],
            },
            Page {
                title: "Timeline",
                description: "Unified workstation flight recorder",
                tools: &["Time range", "Event tracks", "Selected event"],
            },
            Page {
                title: "Traces",
                description: "Inspect hierarchical execution spans",
                tools: &["Trace search", "Span waterfall", "Failure details"],
            },
            Page {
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
                title: "Experiments",
                description: "Design, schedule and compare reproducible trials",
                tools: &["Experiment designer", "Trial queue", "Results comparison"],
            },
            Page {
                title: "Inference Lab",
                description: "Latency, token rates, memory and throughput",
                tools: &["Model selection", "Parameter sweep", "Performance results"],
            },
            Page {
                title: "Model Lab",
                description: "Model capability and quality evaluations",
                tools: &["Dataset selection", "Evaluation cases", "Scores"],
            },
            Page {
                title: "Agent Lab",
                description: "Task success, reliability and recovery",
                tools: &["Agent profiles", "Task suite", "Failure analysis"],
            },
            Page {
                title: "Harness Lab",
                description: "Compare tools, prompts, skills and orchestration",
                tools: &["Baseline", "Candidate profiles", "Configuration diff"],
            },
            Page {
                title: "Prompt Lab",
                description: "Version and compare instructions",
                tools: &["Prompt variants", "Test inputs", "Response comparison"],
            },
            Page {
                title: "Creative Lab",
                description: "Image, video and audio experiments",
                tools: &[
                    "Workflow variants",
                    "Output review",
                    "Resource measurements",
                ],
            },
            Page {
                title: "Software Lab",
                description: "Build, test and benchmark software",
                tools: &["Repository", "Build configuration", "Acceptance tests"],
            },
            Page {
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
                title: "API Playground",
                description: "Inspect HTTP requests and responses",
                tools: &[
                    "Method / endpoint",
                    "Headers and body",
                    "Response inspector",
                ],
            },
            Page {
                title: "MCP Inspector",
                description: "Inspect MCP tools, resources and prompts",
                tools: &["Server selection", "Capabilities", "Tool parameters"],
            },
            Page {
                title: "JSON Editor",
                description: "Inspect and validate structured data",
                tools: &["Editor", "Validation", "Diff"],
            },
            Page {
                title: "Log Explorer",
                description: "Search and correlate logs",
                tools: &["Sources", "Search", "Event details"],
            },
            Page {
                title: "System Doctor",
                description: "Evidence-based diagnostics",
                tools: &["Health checks", "Findings", "Suggested remedies"],
            },
            Page {
                title: "Port Inspector",
                description: "Inspect listeners and conflicts",
                tools: &["Listening ports", "Process association"],
            },
            Page {
                title: "Process Inspector",
                description: "Inspect process trees and resource usage",
                tools: &["Process tree", "Resource details"],
            },
            Page {
                title: "Context Inspector",
                description: "Inspect reported context and token information",
                tools: &["Session selection", "Token accounting", "Compaction events"],
            },
            Page {
                title: "Token Calculator",
                description: "Estimate counts with supported tokenizers",
                tools: &["Text input", "Tokenizer selection", "Estimate"],
            },
            Page {
                title: "Resource Estimator",
                description: "Estimate model memory requirements",
                tools: &["Model metadata", "Context settings", "Estimate"],
            },
            Page {
                title: "Prompt and Skills Editor",
                description: "Author and version instructions",
                tools: &["Editor", "Revisions", "Compatibility"],
            },
            Page {
                title: "Configuration Editor",
                description: "Inspect and edit supported settings",
                tools: &["Configuration source", "Validation", "Diff"],
            },
            Page {
                title: "Git Inspector",
                description: "Review local repository changes",
                tools: &["Repository", "Changes", "Commits"],
            },
            Page {
                title: "Workflow Inspector",
                description: "Inspect runs and verification gates",
                tools: &["Run list", "Stages", "Evidence"],
            },
            Page {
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
                title: "Models",
                description: "Model identifiers and external assets",
                tools: &["Registry", "Metadata", "File references"],
            },
            Page {
                title: "Prompts",
                description: "Versioned prompt templates",
                tools: &["Search", "Revisions", "Usage"],
            },
            Page {
                title: "Skills",
                description: "Reusable agent skills",
                tools: &["Skill registry", "Compatibility", "Revision history"],
            },
            Page {
                title: "Profiles",
                description: "Validated AI and harness profiles",
                tools: &["Drafts", "Validation evidence", "Rollback"],
            },
            Page {
                title: "Datasets",
                description: "Versioned evaluation inputs",
                tools: &["Cases", "Splits", "Revisions"],
            },
            Page {
                title: "Evaluators",
                description: "Versioned grading definitions",
                tools: &["Rubrics", "Assertions", "Versions"],
            },
            Page {
                title: "Projects",
                description: "Registered repositories and related activity",
                tools: &["Project list", "Sessions", "Build records"],
            },
            Page {
                title: "Experiments",
                description: "Saved experiment specifications and outcomes",
                tools: &["Run history", "Configurations", "Results"],
            },
            Page {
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
                title: "Integrations",
                description: "Provider connections and capability discovery",
                tools: &["Ollama", "ComfyUI", "OpenCode / T3", "Prometheus"],
            },
            Page {
                title: "Services",
                description: "Local service health and lifecycle",
                tools: &["Endpoints", "Health", "Service details"],
            },
            Page {
                title: "Machines",
                description: "Local and optional remote hosts",
                tools: &["Workstation", "Remote hosts", "Capabilities"],
            },
            Page {
                title: "Permissions",
                description: "Review recording and action policies",
                tools: &["Read-only policy", "Approval rules", "Tool access"],
            },
            Page {
                title: "Storage",
                description: "Local database, recordings and retention",
                tools: &["Data locations", "Retention", "Exports"],
            },
            Page {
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
}
