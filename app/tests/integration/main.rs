// Share one test executable to avoid linking and launching each small suite separately.
mod arxiv;
mod conversation_storage;
mod inbox;
mod library_storage;
mod notebook_flow;
mod paper;
mod paper_assistant;
mod paper_source;
mod pdf_cache;
mod pdf_screen;
mod project_storage;
mod project_workspace;
mod projects;
mod queue_actions;
mod queue_workspace;
mod reading_queue;
mod saved_paper_chat;
mod saved_reader;
mod taxonomy;
mod theme;
mod workspace;

#[test]
fn version_runs_without_a_terminal() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_didakt"))
        .arg("--version")
        .output()
        .unwrap();

    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        concat!("didakt ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
}
