//! The Master AI CEO's plan (`PlanV1`) and its checks.
//!
//! The planner model answers with JSON in this shape. Nothing in it is
//! trusted: [`validate`] checks every field against limits and the
//! organization's registry (its capabilities and agents) before anything is
//! saved, and the result is stored in its checked, normalised form. Unknown
//! agents or capabilities, cycles between tasks and plans over budget are
//! refused with a list of [`Issue`]s the planner can be told about.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// Most tasks in one plan.
pub const MAX_TASKS: usize = 30;
const KEY_MAX: usize = 40;
const TITLE_MAX: usize = 120;
const INSTRUCTION_MAX: usize = 4000;
const NOTE_MAX: usize = 500;
const LIST_MAX: usize = 20;
const UNDERSTANDING_MAX: usize = 2000;
const NAME_MAX: usize = 100;
const ROLE_MAX: usize = 100;
const GOAL_MAX: usize = 1000;
const BACKGROUND_MAX: usize = 2000;
/// Most credits one task may be estimated at.
pub const MAX_TASK_CREDITS: f64 = 1_000_000.0;

/// A plan, as the planner writes it and as it is stored once checked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PlanV1 {
    #[serde(default = "one")]
    pub version: u32,
    /// The goal, restated.
    #[serde(default)]
    pub understanding: String,
    #[serde(default)]
    pub requirements: Vec<String>,
    pub tasks: Vec<TaskSpec>,
    #[serde(default)]
    pub deliverables: Vec<String>,
    #[serde(default)]
    pub risks: Vec<String>,
}

const fn one() -> u32 {
    1
}

/// One task of a plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct TaskSpec {
    /// Short id, unique in the plan, used by `depends_on`.
    pub key: String,
    pub title: String,
    /// What the agent is asked to do.
    pub instruction: String,
    pub agent: AgentChoice,
    /// Keys of tasks that must finish first.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Capability keys the task needs.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// The planner's guess of the credits it will use.
    #[serde(default)]
    pub estimated_credits: Option<f64>,
}

/// Which agent does a task: an existing one, or a new configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentChoice {
    /// An existing agent of the workspace, by id.
    Use(Uuid),
    /// A new agent configuration. Before it is created, existing agents
    /// offering the same capabilities are reused (the Agent Factory).
    Create(NewAgent),
}

/// A new agent configuration proposed by the planner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct NewAgent {
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub background: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// What a plan is checked against: the organization's active capability
/// keys and the workspace's agents.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub capabilities: BTreeSet<String>,
    pub agents: BTreeSet<Uuid>,
}

/// Why a plan was refused: where (`tasks[2].depends_on`) and what.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Issue {
    pub at: String,
    pub problem: String,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.at, self.problem)
    }
}

/// Reads a plan from the model's reply: the JSON object in it (text around
/// it, such as a code fence, is ignored).
///
/// # Errors
/// One [`Issue`] when there is no JSON object or it doesn't have the shape.
pub fn parse(reply: &str) -> Result<PlanV1, Issue> {
    parse_with(reply, &[])
}

/// As [`parse`], forgiving one common slip: a task's agent given by name
/// (`{"use": "Content Writer"}`) instead of by id. A name that matches
/// exactly one of `agents` (ignoring case) is replaced by its id; anything
/// else that isn't an id is reported plainly, so the retry can fix it.
///
/// # Errors
/// One [`Issue`], as [`parse`].
pub fn parse_with(reply: &str, agents: &[(Uuid, String)]) -> Result<PlanV1, Issue> {
    let (Some(start), Some(end)) = (reply.find('{'), reply.rfind('}')) else {
        return Err(issue("reply", "no JSON object"));
    };
    if end < start {
        return Err(issue("reply", "no JSON object"));
    }
    let mut value: serde_json::Value = serde_json::from_str(&reply[start..=end])
        .map_err(|e| issue("reply", &format!("not JSON: {e}")))?;
    if let Some(tasks) = value
        .get_mut("tasks")
        .and_then(serde_json::Value::as_array_mut)
    {
        for (i, task) in tasks.iter_mut().enumerate() {
            let Some(used) = task.pointer_mut("/agent/use") else {
                continue;
            };
            let Some(text) = used.as_str().map(str::trim) else {
                continue;
            };
            if Uuid::parse_str(text).is_ok() {
                continue;
            }
            let wanted = text.to_lowercase();
            let found: Vec<&Uuid> = agents
                .iter()
                .filter(|(_, name)| name.trim().to_lowercase() == wanted)
                .map(|(id, _)| id)
                .collect();
            match found.as_slice() {
                [id] => *used = serde_json::Value::String(id.to_string()),
                _ => {
                    return Err(issue(
                        &format!("tasks[{i}].agent.use"),
                        &format!(
                            "\"{text}\" is not an agent id; use an id from the agents list, or \"create\" a new agent"
                        ),
                    ));
                }
            }
        }
    }
    serde_json::from_value(value).map_err(|e| issue("reply", &format!("not a PlanV1: {e}")))
}

fn issue(at: &str, problem: &str) -> Issue {
    Issue {
        at: at.to_owned(),
        problem: problem.to_owned(),
    }
}

fn clean(text: &str, max: usize, multiline: bool) -> Option<String> {
    let text = text.trim();
    let ok = text.chars().count() <= max
        && !text
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')));
    ok.then(|| text.to_owned())
}

fn valid_task_key(key: &str) -> bool {
    let mut chars = key.chars();
    key.len() <= KEY_MAX
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

struct Checker<'a> {
    registry: &'a Registry,
    issues: Vec<Issue>,
}

impl Checker<'_> {
    fn text(
        &mut self,
        at: &str,
        value: &str,
        max: usize,
        required: bool,
        multiline: bool,
    ) -> String {
        match clean(value, max, multiline) {
            Some(v) if required && v.is_empty() => {
                self.issues.push(issue(at, "required"));
                v
            }
            Some(v) => v,
            None => {
                self.issues.push(issue(
                    at,
                    &format!("at most {max} characters, no control characters"),
                ));
                String::new()
            }
        }
    }

    fn list(&mut self, at: &str, items: &[String]) -> Vec<String> {
        if items.len() > LIST_MAX {
            self.issues
                .push(issue(at, &format!("at most {LIST_MAX} items")));
        }
        items
            .iter()
            .take(LIST_MAX)
            .enumerate()
            .map(|(i, s)| self.text(&format!("{at}[{i}]"), s, NOTE_MAX, false, false))
            .filter(|s| !s.is_empty())
            .collect()
    }

    fn capabilities(&mut self, at: &str, keys: &[String]) -> Vec<String> {
        let Some(keys) = crate::normalize_keys(keys, crate::MAX_AGENT_CAPABILITIES) else {
            self.issues
                .push(issue(at, "malformed capability keys, or more than 20"));
            return Vec::new();
        };
        for k in &keys {
            if !self.registry.capabilities.contains(k) {
                self.issues
                    .push(issue(at, &format!("unknown capability {k}")));
            }
        }
        keys
    }
}

/// Checks a plan and returns it normalised (trimmed, keys sorted, empty
/// notes dropped). `budget`: the objective's credit budget, if any.
///
/// # Errors
/// Every problem found, in order.
pub fn validate(
    plan: &PlanV1,
    registry: &Registry,
    budget: Option<f64>,
) -> Result<PlanV1, Vec<Issue>> {
    let mut c = Checker {
        registry,
        issues: Vec::new(),
    };
    if plan.version != 1 {
        c.issues.push(issue("version", "must be 1"));
    }
    let understanding = c.text(
        "understanding",
        &plan.understanding,
        UNDERSTANDING_MAX,
        false,
        true,
    );
    let requirements = c.list("requirements", &plan.requirements);
    let deliverables = c.list("deliverables", &plan.deliverables);
    let risks = c.list("risks", &plan.risks);
    if plan.tasks.is_empty() {
        c.issues.push(issue("tasks", "at least one task"));
    }
    if plan.tasks.len() > MAX_TASKS {
        c.issues
            .push(issue("tasks", &format!("at most {MAX_TASKS} tasks")));
    }
    let keys: Vec<String> = plan.tasks.iter().map(|t| t.key.trim().to_owned()).collect();
    let mut seen = BTreeSet::new();
    let mut total = 0.0_f64;
    let mut tasks = Vec::with_capacity(plan.tasks.len());
    for (i, t) in plan.tasks.iter().enumerate().take(MAX_TASKS) {
        let at = format!("tasks[{i}]");
        let key = keys[i].clone();
        if !valid_task_key(&key) {
            c.issues.push(issue(
                &format!("{at}.key"),
                "lower-case letters, digits, _ or -, at most 40",
            ));
        } else if !seen.insert(key.clone()) {
            c.issues.push(issue(&format!("{at}.key"), "used twice"));
        }
        let title = c.text(&format!("{at}.title"), &t.title, TITLE_MAX, true, false);
        let instruction = c.text(
            &format!("{at}.instruction"),
            &t.instruction,
            INSTRUCTION_MAX,
            true,
            true,
        );
        let mut depends_on: Vec<String> =
            t.depends_on.iter().map(|d| d.trim().to_owned()).collect();
        depends_on.sort_unstable();
        depends_on.dedup();
        for d in &depends_on {
            if *d == key {
                c.issues.push(issue(
                    &format!("{at}.depends_on"),
                    "a task can't depend on itself",
                ));
            } else if !keys.contains(d) {
                c.issues.push(issue(
                    &format!("{at}.depends_on"),
                    &format!("unknown task {d}"),
                ));
            }
        }
        let capabilities = c.capabilities(&format!("{at}.capabilities"), &t.capabilities);
        let agent = match &t.agent {
            AgentChoice::Use(id) => {
                if !registry.agents.contains(id) {
                    c.issues
                        .push(issue(&format!("{at}.agent.use"), "unknown agent"));
                }
                AgentChoice::Use(*id)
            }
            AgentChoice::Create(a) => {
                let at = format!("{at}.agent.create");
                AgentChoice::Create(NewAgent {
                    name: c.text(&format!("{at}.name"), &a.name, NAME_MAX, true, false),
                    role: c.text(&format!("{at}.role"), &a.role, ROLE_MAX, false, false),
                    goal: c.text(&format!("{at}.goal"), &a.goal, GOAL_MAX, false, true),
                    background: c.text(
                        &format!("{at}.background"),
                        &a.background,
                        BACKGROUND_MAX,
                        false,
                        true,
                    ),
                    capabilities: c.capabilities(&format!("{at}.capabilities"), &a.capabilities),
                })
            }
        };
        let estimated_credits = match t.estimated_credits {
            Some(v) if !(0.0..=MAX_TASK_CREDITS).contains(&v) || !v.is_finite() => {
                c.issues.push(issue(
                    &format!("{at}.estimated_credits"),
                    "between 0 and 1000000",
                ));
                None
            }
            other => other,
        };
        total += estimated_credits.unwrap_or(0.0);
        tasks.push(TaskSpec {
            key,
            title,
            instruction,
            agent,
            depends_on,
            capabilities,
            estimated_credits,
        });
    }
    if let Some(budget) = budget
        && total > budget
    {
        c.issues.push(issue(
            "tasks",
            &format!("estimated {total} credits, over the budget of {budget}"),
        ));
    }
    if c.issues.is_empty() && order(&tasks).is_none() {
        c.issues.push(issue("tasks", "dependencies form a cycle"));
    }
    if c.issues.is_empty() {
        Ok(PlanV1 {
            version: 1,
            understanding,
            requirements,
            tasks,
            deliverables,
            risks,
        })
    } else {
        Err(c.issues)
    }
}

/// The tasks' indexes in an order where every task comes after the ones it
/// depends on (stable: plan order among ready tasks). `None` for a cycle or
/// an unknown dependency.
#[must_use]
pub fn order(tasks: &[TaskSpec]) -> Option<Vec<usize>> {
    let index: BTreeMap<&str, usize> = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.key.as_str(), i))
        .collect();
    let mut waiting: Vec<usize> = Vec::with_capacity(tasks.len());
    for t in tasks {
        let mut n = 0;
        for d in &t.depends_on {
            index.get(d.as_str())?;
            n += 1;
        }
        waiting.push(n);
    }
    let mut done = vec![false; tasks.len()];
    let mut out = Vec::with_capacity(tasks.len());
    while out.len() < tasks.len() {
        let next = (0..tasks.len()).find(|&i| !done[i] && waiting[i] == 0)?;
        done[next] = true;
        out.push(next);
        for (j, t) in tasks.iter().enumerate() {
            if t.depends_on.iter().any(|d| d == &tasks[next].key) {
                waiting[j] -= 1;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod name_tests {
    use super::*;

    const PLAN: &str = r#"{"summary":"s","tasks":[{"key":"write","title":"Write","instruction":"Write it","agent":{"use":"content writer"},"capabilities":[],"depends_on":[],"estimated_credits":1}]}"#;

    #[test]
    fn agents_named_instead_of_by_id_are_found() {
        let id = Uuid::now_v7();
        let agents = vec![
            (id, "Content Writer".to_owned()),
            (Uuid::now_v7(), "Designer".to_owned()),
        ];
        let plan = parse_with(PLAN, &agents).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(plan.tasks[0].agent, AgentChoice::Use(id));
        let err = parse_with(PLAN, &[]).err().map(|e| e.at);
        assert_eq!(err.as_deref(), Some("tasks[0].agent.use"));
        assert_eq!(
            parse("no plan here").err().map(|e| e.problem).as_deref(),
            Some("no JSON object")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry(agent: Uuid) -> Registry {
        Registry {
            capabilities: ["content.write", "research.web"].map(str::to_owned).into(),
            agents: [agent].into(),
        }
    }

    fn task(key: &str, deps: &[&str], agent: AgentChoice) -> TaskSpec {
        TaskSpec {
            key: key.into(),
            title: format!("Do {key}"),
            instruction: "Work.".into(),
            agent,
            depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
            capabilities: vec!["content.write".into()],
            estimated_credits: Some(2.0),
        }
    }

    fn new_agent(caps: &[&str]) -> AgentChoice {
        AgentChoice::Create(NewAgent {
            name: " Copywriter ".into(),
            role: "Copywriter".into(),
            goal: String::new(),
            background: String::new(),
            capabilities: caps.iter().map(|c| (*c).to_owned()).collect(),
        })
    }

    fn plan(tasks: Vec<TaskSpec>) -> PlanV1 {
        PlanV1 {
            version: 1,
            understanding: " Launch ".into(),
            requirements: vec!["One".into(), "  ".into()],
            tasks,
            deliverables: vec![],
            risks: vec![],
        }
    }

    fn problems(r: Result<PlanV1, Vec<Issue>>) -> Vec<String> {
        r.err()
            .unwrap_or_default()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_good_plan_is_normalised() {
        let a = Uuid::now_v7();
        let p = plan(vec![
            task("research", &[], AgentChoice::Use(a)),
            task(
                "write",
                &["research", "research"],
                new_agent(&["content.write"]),
            ),
        ]);
        let ok = validate(&p, &registry(a), Some(10.0)).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ok.understanding, "Launch");
        assert_eq!(ok.requirements, ["One"]);
        assert_eq!(ok.tasks[1].depends_on, ["research"]);
        let AgentChoice::Create(n) = &ok.tasks[1].agent else {
            panic!("create")
        };
        assert_eq!(n.name, "Copywriter");
    }

    #[test]
    fn unknown_things_cycles_and_budget_are_refused() {
        let a = Uuid::now_v7();
        let mut bad = task(
            "write",
            &["nope", "write"],
            AgentChoice::Use(Uuid::now_v7()),
        );
        bad.capabilities = vec!["no.such".into()];
        let p = plan(vec![bad, task("write", &[], new_agent(&["Bad Key"]))]);
        let got = problems(validate(&p, &registry(a), Some(1.0)));
        for want in [
            "tasks[0].depends_on: a task can't depend on itself",
            "tasks[0].depends_on: unknown task nope",
            "tasks[0].capabilities: unknown capability no.such",
            "tasks[0].agent.use: unknown agent",
            "tasks[1].key: used twice",
            "tasks[1].agent.create.capabilities: malformed capability keys, or more than 20",
            "tasks: estimated 4 credits, over the budget of 1",
        ] {
            assert!(got.iter().any(|g| g == want), "missing {want}: {got:?}");
        }

        let cycle = plan(vec![
            task("a", &["b"], AgentChoice::Use(a)),
            task("b", &["a"], AgentChoice::Use(a)),
        ]);
        assert_eq!(
            problems(validate(&cycle, &registry(a), None)),
            ["tasks: dependencies form a cycle"]
        );
        assert_eq!(
            problems(validate(&plan(vec![]), &registry(a), None)),
            ["tasks: at least one task"]
        );
    }

    #[test]
    fn order_puts_dependencies_first() {
        let a = AgentChoice::Use(Uuid::now_v7());
        let tasks = vec![
            task("c", &["a", "b"], a.clone()),
            task("a", &[], a.clone()),
            task("b", &["a"], a),
        ];
        assert_eq!(order(&tasks), Some(vec![1, 2, 0]));
    }

    #[test]
    fn parse_finds_the_json_in_a_reply() {
        let a = Uuid::now_v7();
        let reply = format!(
            "Here is the plan:\n```json\n{{\"tasks\": [{{\"key\": \"x\", \"title\": \"T\", \"instruction\": \"I\", \"agent\": {{\"use\": \"{a}\"}}}}]}}\n```"
        );
        let p = parse(&reply).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.version, 1);
        assert_eq!(p.tasks[0].agent, AgentChoice::Use(a));
        assert!(parse("no plan").is_err());
        assert!(parse("{\"tasks\": 3}").is_err());
    }
}
