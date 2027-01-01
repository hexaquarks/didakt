mod policy;
mod scan;

use std::fs;
use std::path::Path;

use policy::{DEPENDENCIES, violations};
use scan::{Graph, scan};

#[test]
fn production_dependencies() {
    let graph = scan(Path::new("app/src/lib.rs"));
    let errors = violations(&graph, DEPENDENCIES);
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

fn fixture(files: &[(&str, &str)]) -> Graph {
    let directory = tempfile::tempdir().unwrap();
    for (name, source) in files {
        let path = directory.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    scan(&directory.path().join("lib.rs"))
}

#[test]
fn follows_module_paths_and_imports_across_platforms() {
    let graph = fixture(&[
        (
            "lib.rs",
            "mod data; mod ui {} mod network {} mod disk {} mod cache {}",
        ),
        (
            "data/mod.rs",
            r#"
            #[cfg(target_os = "windows")]
            #[path = "windows.rs"]
            mod platform;
            mod inner {
                pub use super::super::{ui::{Button as Control, View}, network::*};
                fn load() { log!("{}", crate::cache::lookup()); }
            }
        "#,
        ),
        (
            "data/windows.rs",
            "type Record = Option<crate::disk::Entry>;",
        ),
    ]);

    let names: Vec<_> = graph["data"].keys().map(String::as_str).collect();
    assert_eq!(names, ["cache", "disk", "network", "ui"]);
    assert!(graph["data"]["disk"].ends_with("windows.rs:1"));
}

#[test]
fn ignores_test_helpers_strings_and_local_paths() {
    let graph = fixture(&[(
        "lib.rs",
        r#"
        mod data {
            #[cfg(all(unix, test))]
            mod fixture;
            #[test]
            fn renders() { crate::ui::draw(); }
            // use crate::ui;
            const EXAMPLE: &str = "crate::ui::draw()";
            mod local {
                use super::*;
                pub(crate) fn draw() { log!("crate::ui"); }
            }
            #[cfg(not(test))]
            use crate::data::local;
            impl Model {
                #[cfg(test)]
                fn preview() { crate::ui::draw(); }
            }
        }
    "#,
    )]);
    assert!(violations(&graph, &[("data", &[])]).is_empty());
}

#[test]
fn reports_indirect_cycles_and_obsolete_permissions() {
    let graph = fixture(&[(
        "lib.rs",
        r#"mod data { use crate::ui as view; }
        mod ui { use crate::service; }
        mod service { use crate::data; }
    "#,
    )]);
    let errors = violations(
        &graph,
        &[
            ("data", &["disk"]),
            ("ui", &["service"]),
            ("service", &["data"]),
        ],
    );
    assert_eq!(errors.len(), 3);
    assert!(errors[0].contains("data -> ui -> service -> data"));
    assert!(errors[1].contains("lib.rs:1"));
    assert!(errors[1].contains("data must not depend on ui"));
    assert!(errors[2].contains("data -> disk"));
}

#[test]
fn permissions_cannot_authorize_direct_or_indirect_cycles() {
    let graph = fixture(&[(
        "lib.rs",
        r#"mod app { use crate::data; }
        mod data { use crate::index; }
        mod index { use crate::{data, search}; }
        mod search { use crate::data; }"#,
    )]);
    let policy: &[(&str, &[&str])] = &[
        ("app", &["data"]),
        ("data", &["index"]),
        ("index", &["data", "search"]),
        ("search", &["data"]),
    ];

    let errors = violations(&graph, policy);
    assert_eq!(errors.len(), 2);
    assert!(errors[0].ends_with("lib.rs:3: dependency cycle: data -> index -> data."));
    assert!(errors[1].ends_with("lib.rs:4: dependency cycle: data -> index -> search -> data."));
}

#[test]
fn catches_new_modules_and_noncyclic_dependencies() {
    let graph = fixture(&[("lib.rs", "mod data { use crate::ui::*; } mod ui {}")]);
    let errors = violations(&graph, &[("data", &[]), ("removed", &[])]);
    assert_eq!(errors.len(), 3);
    assert!(errors[0].contains("data must not depend on ui"));
    assert!(errors[1].contains("new module 'ui'"));
    assert!(errors[2].contains("missing module 'removed'"));
}

#[test]
#[should_panic(expected = "glob-importing the crate root")]
fn rejects_root_globs_that_hide_dependencies() {
    fixture(&[("lib.rs", "mod data { use super::*; }")]);
}

#[test]
#[should_panic(expected = "broken.rs:1")]
fn reports_unparseable_platform_sources() {
    fixture(&[
        ("lib.rs", "#[cfg(windows)] mod broken;"),
        ("broken.rs", "fn broken("),
    ]);
}

#[test]
#[should_panic(expected = "use separate #[cfg] module declarations")]
fn rejects_conditional_paths_that_would_skip_a_platform() {
    fixture(&[
        (
            "lib.rs",
            r#"#[cfg_attr(windows, path = "win.rs")] mod data;"#,
        ),
        ("data.rs", ""),
        ("win.rs", "use crate::ui;"),
    ]);
}

#[test]
fn root_reexports_do_not_create_a_module() {
    let graph = fixture(&[(
        "lib.rs",
        r#"
        mod paper {}
        pub use crate::paper::Paper;
        pub use paper::PaperId;
    "#,
    )]);
    assert!(violations(&graph, &[("paper", &[])]).is_empty());
}

#[test]
fn root_aliases_cannot_be_approved_as_modules() {
    let graph = fixture(&[(
        "lib.rs",
        "mod paper {} pub use paper::PaperId; mod data { use crate::PaperId; }",
    )]);
    let errors = violations(&graph, &[("paper", &[]), ("data", &["PaperId"])]);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("import from the defining module"));
}

#[test]
fn nested_test_attributes_only_exclude_the_guarded_code() {
    for member in [
        "struct A { #[cfg(test)] id: crate::paper::PaperId }",
        "impl A { #[cfg(test)] const ID: Option<crate::paper::PaperId> = None; }",
        "trait A { #[cfg(test)] type Id: crate::paper::Key; }",
        "fn f() { #[cfg(test)] { crate::paper::load(); } }",
        "fn f() { #[cfg(test)] let id = crate::paper::load(); }",
        "fn f() { #[cfg(test)] crate::paper::load(); }",
    ] {
        let source =
            format!("mod data {{ {member} use crate::disk; }} mod disk {{}} mod paper {{}}");
        let graph = fixture(&[("lib.rs", &source)]);
        assert!(!graph["data"].contains_key("paper"), "{member}");
        assert!(graph["data"].contains_key("disk"), "{member}");

        let production = source.replace("#[cfg(test)]", "");
        let graph = fixture(&[("lib.rs", &production)]);
        assert!(graph["data"].contains_key("paper"), "{member}");
    }
}

#[test]
fn checks_grouped_imports_in_macro_bodies() {
    let graph = fixture(&[(
        "lib.rs",
        r#"
        mod data {
            macro_rules! import {
                () => { use crate::{paper::PaperId, ui::View as Screen}; }
            }
            import!();
        }
    "#,
    )]);
    assert!(graph["data"].contains_key("paper"));
    assert!(graph["data"].contains_key("ui"));
}

#[test]
fn follows_self_qualified_parent_paths() {
    let graph = fixture(&[(
        "lib.rs",
        r#"
        mod data {
            type Key = self::super::paper::Key;
            mod nested {
                use self::super::super::{ui::View, disk::File};
                use self::super::local;
            }
        }
    "#,
    )]);
    let names: Vec<_> = graph["data"].keys().map(String::as_str).collect();
    assert_eq!(names, ["disk", "paper", "ui"]);
}

#[test]
#[should_panic(expected = "use a declared module")]
fn rejects_qualified_source_inclusion() {
    fixture(&[("lib.rs", r#"mod data { std::include!("extra.rs"); }"#)]);
}

#[test]
fn skips_stringified_paths_and_test_items_inside_macros() {
    let graph = fixture(&[(
        "lib.rs",
        r#"
        mod data {
            const NAME: &str = stringify!(crate::ui::View);
            const OTHER: &str = concat!("name ", stringify!(crate::ui::View));
            macro_rules! items {
                () => {
                    #[cfg(test)] type TestView = crate::ui::View;
                    #[cfg(unix)] type File = crate::disk::File;
                    type Key = crate::paper::Key;
                }
            }
            items!();
        }
    "#,
    )]);
    let names: Vec<_> = graph["data"].keys().map(String::as_str).collect();
    assert_eq!(names, ["disk", "paper"]);
}
