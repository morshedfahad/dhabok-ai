//! Matching agents to the capabilities a piece of work needs.
//!
//! Before the Agent Factory configures a new agent, it looks for an existing
//! one: agents offering every needed capability come first, then those
//! offering the most; ties go to the closer role description, then to
//! permanent agents, then to agents with fewer other capabilities (more
//! specialised), then by name. Agents that share no capability and no role
//! word are left out.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// An agent that might do the work.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub id: Uuid,
    pub name: String,
    pub role: String,
    pub capability_keys: Vec<String>,
    pub permanent: bool,
    /// Its active departments, e.g. "Marketing — Content Writer".
    pub departments: Vec<String>,
}

/// How well an agent fits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgentMatch {
    pub agent_id: Uuid,
    pub name: String,
    pub role: String,
    /// Needed capabilities the agent offers.
    pub covered: Vec<String>,
    /// Needed capabilities it doesn't offer.
    pub missing: Vec<String>,
    /// Offers every needed capability.
    pub complete: bool,
    /// Word overlap between the wanted and the agent's role, 0–100.
    pub role_score: u8,
    pub permanent: bool,
}

fn words(text: &str) -> Vec<String> {
    let mut w: Vec<String> = text
        .split(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect();
    w.sort_unstable();
    w.dedup();
    w
}

/// Shared words over all words (Jaccard), 0–100. Splits on spaces and ASCII
/// punctuation only, so Bangla words (with their vowel signs) stay whole.
#[must_use]
pub fn role_score(wanted: &str, role: &str) -> u8 {
    let a = words(wanted);
    let b = words(role);
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let shared = a.iter().filter(|w| b.contains(w)).count();
    let all = a.len() + b.len() - shared;
    u8::try_from(shared * 100 / all).unwrap_or(100)
}

/// Ranks `candidates` for work needing `needed` capabilities (and, when
/// given, a role like `wanted_role`). Best first; at most `limit`.
#[must_use]
pub fn rank(
    needed: &[String],
    wanted_role: Option<&str>,
    candidates: &[Candidate],
    limit: usize,
) -> Vec<AgentMatch> {
    let mut scored: Vec<(AgentMatch, usize)> = candidates
        .iter()
        .filter_map(|c| {
            let (covered, missing): (Vec<String>, Vec<String>) = needed
                .iter()
                .cloned()
                .partition(|k| c.capability_keys.contains(k));
            let role_score = wanted_role.map_or(0, |w| role_score(w, &c.role));
            if covered.is_empty() && role_score == 0 {
                return None;
            }
            let extra = c.capability_keys.len().saturating_sub(covered.len());
            Some((
                AgentMatch {
                    agent_id: c.id,
                    name: c.name.clone(),
                    role: c.role.clone(),
                    complete: missing.is_empty() && !needed.is_empty(),
                    covered,
                    missing,
                    role_score,
                    permanent: c.permanent,
                },
                extra,
            ))
        })
        .collect();
    scored.sort_by(|(a, ae), (b, be)| {
        b.complete
            .cmp(&a.complete)
            .then(b.covered.len().cmp(&a.covered.len()))
            .then(b.role_score.cmp(&a.role_score))
            .then(b.permanent.cmp(&a.permanent))
            .then(ae.cmp(be))
            .then(a.name.cmp(&b.name))
    });
    scored.into_iter().take(limit).map(|(m, _)| m).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str, role: &str, keys: &[&str], permanent: bool) -> Candidate {
        Candidate {
            departments: Vec::new(),
            id: Uuid::now_v7(),
            name: name.to_owned(),
            role: role.to_owned(),
            capability_keys: keys.iter().map(|k| (*k).to_owned()).collect(),
            permanent,
        }
    }

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn complete_matches_come_first() {
        let agents = [
            agent("Writer", "Copywriter", &["content.write"], true),
            agent(
                "Marketer",
                "Marketing Manager",
                &["content.write", "research.web"],
                true,
            ),
            agent("Unrelated", "Accountant", &["analysis.data"], true),
        ];
        let ranked = rank(&keys(&["content.write", "research.web"]), None, &agents, 10);
        let names: Vec<&str> = ranked.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Marketer", "Writer"]);
        assert!(ranked[0].complete && ranked[0].missing.is_empty());
        assert_eq!(ranked[1].missing, ["research.web"]);
    }

    #[test]
    fn ties_prefer_role_then_permanent_then_specialists() {
        let agents = [
            agent("Temp", "Marketing Manager", &["content.write"], false),
            agent(
                "Broad",
                "Marketing Manager",
                &["content.write", "analysis.data"],
                true,
            ),
            agent("Narrow", "Marketing Manager", &["content.write"], true),
            agent("Other", "Teacher", &["content.write"], true),
        ];
        let ranked = rank(
            &keys(&["content.write"]),
            Some("marketing manager"),
            &agents,
            10,
        );
        let names: Vec<&str> = ranked.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Narrow", "Broad", "Temp", "Other"]);
        assert_eq!(ranked[0].role_score, 100);
        assert_eq!(ranked[3].role_score, 0);
    }

    #[test]
    fn role_alone_can_match_and_limit_applies() {
        let agents = [
            agent("A", "IELTS Writing Coach", &[], true),
            agent("B", "Sales Lead", &[], true),
        ];
        let ranked = rank(&[], Some("ielts coach"), &agents, 10);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].name, "A");
        assert!(!ranked[0].complete);
        assert!(rank(&[], Some("ielts coach"), &agents, 0).is_empty());
    }

    #[test]
    fn role_score_keeps_bangla_words_whole() {
        assert_eq!(role_score("মার্কেটিং ম্যানেজার", "মার্কেটিং ম্যানেজার"), 100);
        assert_eq!(role_score("মার্কেটিং ম্যানেজার", "সেলস ম্যানেজার"), 33);
        assert_eq!(role_score("", "anything"), 0);
    }
}
