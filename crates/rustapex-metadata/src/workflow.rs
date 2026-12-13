//! Workflow step graph (E09-001, ADR-0023).
//!
//! A workflow is a directed graph of steps. An **approval** step waits for a decision from its
//! assignee; each decision (approve, reject) leads to the next step through a list of routes:
//! the first route whose `when` condition holds on the subject row is taken, and the last route
//! has no condition, so a decision always leads somewhere. A **terminal** step ends the instance
//! with an outcome.
//!
//! Publish refuses graphs that could not run (see `semantic.rs`): unknown or unreachable steps,
//! routes without a default, and loops. Without loops every instance ends in a terminal step
//! after at most `steps.len()` decisions. Returning a request to its initiator and cancelling it
//! (E09-004) leave the graph; they are actions of the engine, not edges.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::model::{Workflow, WorkflowCondition, WorkflowNext, WorkflowStep, WorkflowStepType};

/// A decision on an approval step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    Approve,
    Reject,
}

impl Decision {
    pub const ALL: [Self; 2] = [Self::Approve, Self::Reject];

    /// The metadata key holding this decision's routes.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Approve => "on_approve",
            Self::Reject => "on_reject",
        }
    }
}

impl WorkflowNext {
    /// Routes in the order they are tried: `(condition, next step)`. A plain step id is one
    /// unconditional route.
    #[must_use]
    pub fn routes(&self) -> Vec<(Option<&WorkflowCondition>, &str)> {
        match self {
            Self::Step(next) => vec![(None, next.as_str())],
            Self::Routes(routes) => routes
                .iter()
                .map(|r| (r.when.as_ref(), r.next.as_str()))
                .collect(),
        }
    }
}

impl WorkflowStep {
    #[must_use]
    pub fn is_terminal(&self) -> bool {
        self.kind == WorkflowStepType::Terminal
    }

    /// Where a decision on this step can lead.
    #[must_use]
    pub fn next(&self, decision: Decision) -> Option<&WorkflowNext> {
        match decision {
            Decision::Approve => self.on_approve.as_ref(),
            Decision::Reject => self.on_reject.as_ref(),
        }
    }

    /// Every step this one can lead to, by any decision and route.
    #[must_use]
    pub fn successors(&self) -> Vec<&str> {
        Decision::ALL
            .iter()
            .filter_map(|d| self.next(*d))
            .flat_map(WorkflowNext::routes)
            .map(|(_, next)| next)
            .collect()
    }
}

impl Workflow {
    #[must_use]
    pub fn step(&self, id: &str) -> Option<&WorkflowStep> {
        self.steps.iter().find(|s| s.id == id)
    }

    /// Ids of the steps an instance can reach from the start step (the start step included).
    #[must_use]
    pub fn reachable(&self) -> HashSet<&str> {
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        if let Some(start) = self.step(&self.start.step) {
            seen.insert(start.id.as_str());
            queue.push_back(start);
        }
        while let Some(step) = queue.pop_front() {
            for next in step.successors() {
                if let Some(s) = self.step(next)
                    && seen.insert(s.id.as_str())
                {
                    queue.push_back(s);
                }
            }
        }
        seen
    }

    /// A loop in the step graph, as the step ids along it with the first repeated at the end
    /// (`["a", "b", "a"]`), or `None`. Edges to unknown steps are ignored.
    #[must_use]
    pub fn find_cycle(&self) -> Option<Vec<&str>> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Open,
            Done,
        }
        fn visit<'w>(
            wf: &'w Workflow,
            id: &'w str,
            marks: &mut HashMap<&'w str, Mark>,
            path: &mut Vec<&'w str>,
        ) -> Option<Vec<&'w str>> {
            match marks.get(id) {
                Some(Mark::Done) => return None,
                Some(Mark::Open) => {
                    let from = path.iter().position(|p| *p == id).unwrap_or(0);
                    let mut cycle = path[from..].to_vec();
                    cycle.push(id);
                    return Some(cycle);
                }
                None => {}
            }
            marks.insert(id, Mark::Open);
            path.push(id);
            if let Some(step) = wf.step(id) {
                for next in step.successors() {
                    if let Some(s) = wf.step(next)
                        && let Some(cycle) = visit(wf, s.id.as_str(), marks, path)
                    {
                        return Some(cycle);
                    }
                }
            }
            path.pop();
            marks.insert(id, Mark::Done);
            None
        }

        let mut marks = HashMap::new();
        let mut path = Vec::new();
        self.steps
            .iter()
            .find_map(|s| visit(self, s.id.as_str(), &mut marks, &mut path))
    }
}
