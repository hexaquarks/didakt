use super::{MAX_SOURCE, RenderError, render};
use unicode_width::UnicodeWidthStr;

fn check_diagram(source: &str, expected: &[&str]) {
    let diagram = render(source, 240).unwrap();
    for text in expected {
        assert!(diagram.contains(text), "missing {text:?} in\n{diagram}");
    }

    let width = diagram.lines().map(UnicodeWidthStr::width).max().unwrap();
    assert_eq!(render(source, width).unwrap(), diagram);
    assert_eq!(render(source, width - 1), Err(RenderError::TooWide));
}

#[test]
fn sequence_preserves_nested_branches_notes_and_message_order() {
    let source = "sequenceDiagram
        actor R as Reader
        participant A
        participant B as 図書館
        R->>B: Open
        loop Retry
        B->>B: Lookup
        alt Found
        Note over R,B: Available
        B-->>R: Paper
        else Missing
        Note over A: Offline
        A-xB: Cancel
        end
        end";

    check_diagram(
        source,
        &["Reader", "図書館", "Available", "Offline", "◀", "▶", "┄"],
    );
    let diagram = render(source, 240).unwrap();
    let mut rest = diagram.as_str();
    for message in [
        "Open", "Retry", "Lookup", "Found", "Paper", "Missing", "Cancel",
    ] {
        rest = rest.split_once(message).unwrap().1;
    }
}

#[test]
fn state_transitions_keep_titles_descriptions_and_endpoints() {
    let source = r#"stateDiagram-v2
        direction LR
        state "In review" as Review
        Review: Awaiting feedback
        Draft: New
        Draft
        [*] --> Draft
        Draft --> Review: submit
        Review --> [*]"#;
    check_diagram(
        source,
        &[
            "● initial",
            "New",
            "submit",
            "In review",
            "Awaiting feedback",
            "◎ final",
        ],
    );
}

#[test]
fn class_members_and_relationships_survive_layout() {
    let source = r#"classDiagram
        direction BT
        class Paper {
            +String title
            +open()
        }
        class Book
        Book : +int pages
        Paper <|-- Book
        Book "1" *-- "many" Page : contains
        Page ..> owner
        Book "1" --owner"#;
    check_diagram(
        source,
        &[
            "title",
            "open()",
            "pages",
            "owner",
            "(1) contains",
            "(many)",
            "◆",
            "┄",
        ],
    );
}

#[test]
fn entity_keys_and_cardinalities_are_visible_at_both_ends() {
    let source = r#"erDiagram
        Author {
            int id PK "identifier"
            string name
        }
        Paper
        Author ||--o{ Paper : writes
        Paper }o..o| Book : cites
        Book |o--|{ Page : has
        Page }|--|| Book : in"#;
    check_diagram(
        source,
        &[
            "identifier",
            "PK",
            "name",
            "writes",
            "(0..many)",
            "(0..1)",
            "(1..many)",
            "(1)",
        ],
    );
}

#[test]
fn grouped_flows_preserve_quoted_labels_and_shared_targets() {
    for direction in ["TB", "BT", "LR", "RL"] {
        let source = format!(
            r#"flowchart {direction}
            %% A semicolon in a quoted label belongs to the node.
            subgraph inputs[Sources]
            A(["Read; check"]) & B[Scan] -- next --> C{{Ready?}}
            end
            subgraph "Next steps"
            D --> E
            end
            C -. retry .-> A
            C -->|"accepted"| D"#
        );
        check_diagram(
            &source,
            &[
                "Read; check",
                "Sources",
                "Next steps",
                "◇",
                "retry",
                "accepted",
                "next",
            ],
        );
    }
}

#[test]
fn unsupported_syntax_never_returns_a_partial_diagram() {
    for source in [
        "%%{init: {}}%%\ngraph TD; A",
        "pie; A",
        "graph XX; A",
        "graph; A --> style",
        "graph; A --> 1",
        "graph; A[bad|label]",
        "graph; A[bad\"]",
        // The Arabic ligature occupies fewer cells than its two letters.
        "graph; A[لا]",
        "graph; A[&amp;]",
        "graph; A[<br>]",
        "graph; A[\u{1b}red]",
        "graph; A[one]; A[two]",
        "graph; A[[nested]]",
        "graph; A---oB",
        "graph; A ==> B",
        "graph; A --bad--> B",
        "graph; A[\"`markup`\"]",
        "graph; subgraph A; subgraph B",
        "graph; subgraph A; end",
        "graph; subgraph A; B; end; subgraph A",
        "graph; subgraph A --> B",
        "graph; subgraph A[B] extra",
        "graph; subgraph bad id[Label]",
        "graph; subgraph Group; A",
        "stateDiagram",
        "stateDiagram\nstate",
        "stateDiagram\ndirection LR\ndirection RL",
        "stateDiagram\nstate \"Name\" as A extra",
        "stateDiagram\naccTitle: Title",
        "stateDiagram\n[*]: Start",
        "stateDiagram\nA --> B extra",
        "classDiagram\nclass A extra",
        "classDiagram\nclass A {\n nested {",
        "classDiagram\nclass A {",
        "classDiagram\ndirection TD\ndirection LR",
        "classDiagram\naccDescr: text",
        "classDiagram\nA ???-- B",
        "classDiagram\nA ?-- B",
        "erDiagram\nA {\n int!id\n}",
        "erDiagram\nA {\n int id \"bad\"text\"\n}",
        "erDiagram\nA --|| B : owns",
        "erDiagram\nA ||--?? B : owns",
        "erDiagram\nA ||--|| B",
        "erDiagram\nA ||--|| B : \"quoted\"",
        "erDiagram\nA {\n int id BAD\n}",
        "sequenceDiagram\nparticipant A twice",
        "sequenceDiagram\nactor A\nparticipant A",
        "sequenceDiagram\nelse missing",
        "sequenceDiagram\nalt a\nelse b\nelse c\nend",
        "sequenceDiagram\nloop Wait\nA->B: x",
    ] {
        assert_eq!(
            render(source, 240),
            Err(RenderError::Unsupported),
            "{source}"
        );
    }
}

#[test]
fn excessive_input_is_rejected_before_display() {
    let nodes = (0..17).map(|i| format!("N{i};")).collect::<String>();
    let actors = (0..9).map(|i| format!("actor P{i};")).collect::<String>();

    for source in [
        format!("graph; {nodes}"),
        format!("sequenceDiagram; {actors}"),
        "x".repeat(MAX_SOURCE + 1),
        format!("graph; A[{}]", "界".repeat(21)),
        format!("graph; {}", "A --> B;".repeat(25)),
        format!("graph; {}B", "A & ".repeat(25)),
        format!("stateDiagram\n{}", "A --> B\n".repeat(25)),
        format!("stateDiagram\n{}", "A: line\n".repeat(18)),
        format!("classDiagram\n{}", "A -- B\n".repeat(25)),
        format!("classDiagram\n{}", "A: field\n".repeat(17)),
        format!("classDiagram\nclass A {{\n{}}}", "field\n".repeat(17)),
        format!("sequenceDiagram\n{}", "loop Retry\n".repeat(5)),
        format!("sequenceDiagram\n{}", "A->B: hello\n".repeat(65)),
    ] {
        assert_eq!(
            render(&source, usize::MAX),
            Err(RenderError::Limit),
            "{source}"
        );
    }
}

#[test]
fn wide_fanout_and_long_timelines_respect_the_canvas_budget() {
    let label = "x".repeat(40);
    let edges = format!("A-->|{label}|B;").repeat(24);
    let messages = format!("P0->>P7: {label};").repeat(64);
    let participants = (0..8)
        .map(|i| format!("participant P{i};"))
        .collect::<String>();

    for source in [
        format!("graph LR; {edges}"),
        format!("sequenceDiagram; {participants} {messages}"),
    ] {
        assert_eq!(render(&source, usize::MAX), Err(RenderError::Limit));
    }
}
