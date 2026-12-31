use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "assert", rename_all = "snake_case")]
pub enum WorkflowAssertion {
    ExpectWindowTitle { contains: String },
    ExpectNodeVisible { label: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WorkflowStep {
    Assert(WorkflowAssertion),
    ClickLabel { label: String },
    TypeText { text: String },
    PressHotkey { keys: Vec<String> },
    WaitMs { ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    pub steps: Vec<WorkflowStep>,
}
