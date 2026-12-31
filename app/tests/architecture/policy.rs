use std::collections::BTreeSet;

use super::scan::Graph;

// These are the direct module dependencies we have reviewed, including existing
// cycles. Removing an import must also retire its permission.
pub const DEPENDENCIES: &[(&str, &[&str])] = &[
    ("action_picker", &["theme"]),
    ("arxiv", &["paper", "provider", "search"]),
    (
        "assistant",
        &[
            "conversation_storage",
            "loading",
            "markdown",
            "page_graphics",
            "paper",
            "pdf",
            "scrollbar",
            "theme",
        ],
    ),
    ("catalog", &["provider"]),
    ("citation", &["paper", "pdf", "provider"]),
    (
        "citation_index",
        &["arxiv", "citation", "paper", "provider", "search"],
    ),
    ("conversation_storage", &["paper", "paper_files"]),
    (
        "discovery",
        &[
            "arxiv",
            "citation_index",
            "openalex",
            "pdf",
            "provider",
            "search",
        ],
    ),
    ("library", &["paper", "paper_files"]),
    ("loading", &[]),
    ("markdown", &["math", "theme"]),
    ("math", &[]),
    (
        "openalex",
        &[
            "catalog",
            "citation_index",
            "paper",
            "pdf",
            "provider",
            "provider_access",
            "search",
            "taxonomy",
        ],
    ),
    (
        "page_graphics",
        &[
            "action_picker",
            "library",
            "paper",
            "paper_files",
            "pdf",
            "theme",
        ],
    ),
    ("paper", &["provider"]),
    ("paper_files", &["paper"]),
    (
        "paper_notes",
        &["library", "markdown", "paper", "paper_files"],
    ),
    ("paper_source", &["paper", "pdf"]),
    (
        "pdf",
        &[
            "library",
            "paper",
            "paper_files",
            "provider",
            "provider_access",
            "search",
        ],
    ),
    ("projects", &["paper"]),
    ("provider", &[]),
    ("provider_access", &["provider", "search"]),
    ("scrollbar", &["theme"]),
    ("search", &["catalog", "paper", "provider", "taxonomy"]),
    ("taxonomy", &["catalog", "provider"]),
    ("theme", &[]),
    (
        "workspace",
        &[
            "action_picker",
            "arxiv",
            "assistant",
            "citation",
            "conversation_storage",
            "discovery",
            "library",
            "loading",
            "markdown",
            "math",
            "openalex",
            "page_graphics",
            "paper",
            "paper_files",
            "paper_notes",
            "paper_source",
            "pdf",
            "projects",
            "scrollbar",
            "taxonomy",
            "theme",
        ],
    ),
];

pub fn violations(graph: &Graph, policy: &[(&str, &[&str])]) -> Vec<String> {
    let mut errors = Vec::new();
    for (module, dependencies) in graph {
        let Some((_, allowed)) = policy.iter().find(|(name, _)| name == module) else {
            errors.push(format!(
                "Classify new module '{module}' in app/tests/architecture/policy.rs."
            ));
            continue;
        };

        for (target, location) in dependencies {
            if !graph.contains_key(target) {
                errors.push(format!(
                    "{location}: '{target}' is not a declared top-level module. \
                     In {module}, import from the defining module directly so the dependency can be checked."
                ));
                continue;
            }

            if allowed.contains(&target.as_str()) {
                continue;
            }

            let mut path = vec![module.as_str()];
            let cycle = if reaches(graph, target, module, &mut BTreeSet::new(), &mut path) {
                format!(" This closes a cycle: {}.", path.join(" -> "))
            } else {
                String::new()
            };
            errors.push(format!(
                "{location}: {module} must not depend on {target}.{cycle} \
                 Pass the required data in or move this operation to their caller."
            ));
        }

        for target in *allowed {
            if !dependencies.contains_key(*target) {
                errors.push(format!(
                    "Remove the unused permission {module} -> {target} from policy.rs."
                ));
            }
        }
    }

    for (module, _) in policy {
        if !graph.contains_key(*module) {
            errors.push(format!(
                "Remove the missing module '{module}' from policy.rs."
            ));
        }
    }
    errors
}

fn reaches<'a>(
    graph: &'a Graph,
    current: &'a str,
    goal: &str,
    visited: &mut BTreeSet<&'a str>,
    path: &mut Vec<&'a str>,
) -> bool {
    if !visited.insert(current) {
        return false;
    }
    path.push(current);

    if let Some(dependencies) = graph.get(current) {
        if let Some((direct, _)) = dependencies.get_key_value(goal) {
            path.push(direct);
            return true;
        }

        for next in dependencies.keys() {
            if reaches(graph, next, goal, visited, path) {
                return true;
            }
        }
    }
    path.pop();
    false
}
