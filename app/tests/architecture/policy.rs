use std::collections::BTreeSet;

use super::scan::Graph;

// Permissions cover direct imports only. The full graph must stay acyclic.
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
    ("markdown", &["math", "mermaid", "theme"]),
    ("math", &[]),
    ("mermaid", &[]),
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
    ("terminal_input", &[]),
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
    let mut finished = BTreeSet::new();
    for module in graph.keys() {
        check_cycles(graph, module, &mut Vec::new(), &mut finished, &mut errors);
    }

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

            errors.push(format!(
                "{location}: {module} must not depend on {target}. \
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

fn check_cycles<'a>(
    graph: &'a Graph,
    module: &'a str,
    path: &mut Vec<&'a str>,
    finished: &mut BTreeSet<&'a str>,
    errors: &mut Vec<String>,
) {
    if finished.contains(module) {
        return;
    }
    let Some(dependencies) = graph.get(module) else {
        return;
    };

    path.push(module);
    for (target, location) in dependencies {
        if let Some(start) = path.iter().position(|&name| name == target) {
            let cycle = path[start..].join(" -> ");
            errors.push(format!(
                "{location}: dependency cycle: {cycle} -> {target}."
            ));
        } else {
            check_cycles(graph, target, path, finished, errors);
        }
    }
    path.pop();
    finished.insert(module);
}
