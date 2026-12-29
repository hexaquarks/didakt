use std::{fs, os::unix::fs::PermissionsExt, process::Command};

use super::*;

// Keep PATH, tmux state and terminal replies private to this one test process.
// The script reports a synthetic viewer even when the host has no tmux server.
pub(crate) fn with_viewer(run: impl FnOnce(&std::path::Path)) {
    const ROOT: &str = "DIDAKT_TEST_TMUX_VIEWER";
    if let Some(root) = env::var_os(ROOT) {
        run(std::path::Path::new(&root));
        return;
    }

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let tmux = root.join("tmux");
    fs::write(
        &tmux,
        r#"#!/bin/sh
case "$3 $4" in
    "show-options -Apv") echo all ;;
    "show-options -sv") echo 1048576 ;;
    "display-message -p") cat "$DIDAKT_TEST_TMUX_VIEWER/viewer" ;;
    *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&tmux, fs::Permissions::from_mode(0o700)).unwrap();
    report_viewer(root, 1, 0);

    let replies = root.join("replies");
    fs::write(
        &replies,
        b"\x1b_Gi=31;OK\x1b\\\x1b_Gi=32;OK\x1b\\\x1b[6;24;14t\x1b[0n",
    )
    .unwrap();
    let test = thread::current();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", test.name().unwrap()])
        .env(ROOT, root)
        .env(
            "PATH",
            format!("{}:{}", root.display(), env::var("PATH").unwrap()),
        )
        .env("TMUX", format!("{}/socket,123,0", root.display()))
        .env("TMUX_PANE", "%0")
        .env_remove("WEZTERM_EXECUTABLE")
        .env_remove("KONSOLE_VERSION")
        .stdin(fs::File::open(replies).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stdout.windows(8).any(|s| s == b"1 passed"),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

pub(crate) fn report_viewer(root: &std::path::Path, panes: u32, discarded: u64) {
    fs::write(
        root.join("viewer"),
        format!("@1 {panes}\n@1 xterm-ghostty 42 {discarded}\n"),
    )
    .unwrap();
}

pub(crate) fn thumbnail_renderer() -> crate::page_graphics::ThumbnailRenderer {
    let pane = TmuxPane::current().unwrap();
    let backend = GraphicsBackend::Kitty(KittyTerminal {
        cell: DEFAULT_CELL_SIZE,
        tmux: true,
        compress: true,
        recovery_client: Some(pane.graphics_client(true).unwrap()),
    });
    crate::page_graphics::ThumbnailRenderer::new(&backend)
}

#[test]
fn tmux_replays_only_after_discards_stop_and_releases_the_frame() {
    with_viewer(|root| {
        let (backend, guard) = detect_multiplexer(true, QueryStdioOptions::default()).unwrap();
        assert!(guard.is_none());
        let GraphicsBackend::Kitty(terminal) = backend else {
            panic!("expected Kitty graphics");
        };
        assert!(terminal.compress);
        assert!(!terminal.supports_local_files());
        let client = terminal.recovery_client.as_ref().unwrap();
        assert_eq!(client.input_limit, 1048576);
        let mut page = terminal
            .prepare_staged_page(DynamicImage::new_rgb8(60, 80), Size::new(6, 4))
            .unwrap();
        let mut bytes = Vec::new();
        let now = Instant::now();
        assert_eq!(
            page.advance_staged_upload(&mut bytes, now, true).unwrap(),
            UploadCheck::Waiting
        );
        let deadline = now + Duration::from_secs(5);
        while page.uploaded_id().is_none() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
            assert_eq!(
                page.advance_staged_upload(&mut bytes, Instant::now(), true)
                    .unwrap(),
                UploadCheck::Waiting
            );
        }
        let original = std::mem::take(&mut bytes);
        assert!(!original.is_empty());

        report_viewer(root, 1, 80);
        let check = Instant::now() + TMUX_UPLOAD_CHECK_INTERVAL;
        assert_eq!(
            page.advance_staged_upload(&mut bytes, check, false)
                .unwrap(),
            UploadCheck::Waiting
        );
        assert!(bytes.is_empty());
        let quiet = check + TMUX_UPLOAD_CHECK_INTERVAL;
        assert_eq!(
            page.advance_staged_upload(&mut bytes, quiet, false)
                .unwrap(),
            UploadCheck::Replayed
        );
        assert!(bytes.starts_with(&original));
        assert!(bytes.ends_with(b"\x1b[?2026l\x1b\\"));

        let verified = Instant::now() + TMUX_UPLOAD_CHECK_INTERVAL;
        assert_eq!(
            page.advance_staged_upload(&mut bytes, verified, false)
                .unwrap(),
            UploadCheck::Settled
        );
    });
}

#[test]
fn split_viewer_requires_file_support_and_rejects_a_replacement_client() {
    with_viewer(|root| {
        report_viewer(root, 2, 0);
        let pane = TmuxPane::current().unwrap();
        assert!(pane.graphics_client(false).is_none());
        let client = pane.graphics_client(true).unwrap();
        let mut watch = UploadRecovery::new(client);
        assert!(watch.client.viewer().unwrap().split);
        watch.watch_upload("inline", &OnceCell::new());
        assert!(watch.pending.is_none());

        report_viewer(root, 1, 8);
        watch.watch_upload("inline", &OnceCell::new());
        assert_eq!(watch.pending.as_ref().unwrap().discarded, 8);
        fs::write(root.join("viewer"), "@1 1\n@1 xterm-ghostty 43 8\n").unwrap();
        let mut bytes = Vec::new();
        let check = Instant::now() + TMUX_UPLOAD_CHECK_INTERVAL;
        assert_eq!(
            watch
                .check_upload(&mut bytes, check, false, &OnceCell::new())
                .unwrap(),
            UploadCheck::Failed
        );
        assert!(bytes.is_empty());
    });
}
