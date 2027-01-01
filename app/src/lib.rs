mod action_picker;
pub mod arxiv;
pub mod assistant;
pub mod catalog;
pub mod citation;
mod citation_index;
pub mod conversation_storage;
pub mod discovery;
pub mod library;
mod loading;
mod markdown;
mod math;
mod mermaid;
mod openalex;
mod page_graphics;
pub mod paper;
mod paper_files;
pub mod paper_notes;
pub mod paper_source;
pub mod pdf;
pub mod projects;
mod provider;
mod provider_access;
mod scrollbar;
mod search;
pub mod taxonomy;
pub mod terminal_input;
pub mod theme;

#[cfg_attr(
    didakt_architecture,
    expect(clippy::disallowed_types, reason = "Workspace owns the UI")
)]
pub mod workspace;

#[cfg(didakt_architecture)]
#[path = "../../tools/architecture/probes.rs"]
mod architecture_probes;
