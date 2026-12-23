//! Draws the window offscreen into `target/pictures`, to look at. It fails only if drawing does.

#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "a test program: a panic is its report, and nextest reads its output"
)]

mod common;
mod demo;

use std::{path::Path, sync::Arc, time::Duration};

use engine::{
    ComposeEnd, ComposeProgress, Ended, ErrorCode, LogUpdate, ProfileState, Progress, Step, Tool,
};
use gpui_kit::{
    HeadlessAppContext, WindowAppearance, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use limeade_app::{saved::Saved, settings::Settings, theme::Tokens};
use tokio::sync::watch;

use common::Fake;

const DEMO_LOGS: &[&str] = &["bookshop-api-1", "Open logs"];
const DEMO_CLEAN: &[&str] = &["Volumes", "Clean up volumes", "Select all volumes"];

fn main() {
    // `cargo nextest` first asks which tests there are.
    if std::env::args().any(|argument| argument == "--list") {
        if !std::env::args().any(|argument| argument == "--ignored") {
            println!("pictures: test");
        }
        return;
    }
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).with_file_name("pictures");
    std::fs::create_dir_all(&folder).expect("the target folder can be written");
    let clicks: [(&str, WindowAppearance, f32, bool, &[&str]); 54] = [
        ("list-dark", WindowAppearance::Dark, 1200., false, &[]),
        ("list-light", WindowAppearance::Light, 1200., false, &[]),
        (
            "list-narrow",
            WindowAppearance::Dark,
            900.,
            false,
            &["shop-server-1"],
        ),
        ("list-hidden", WindowAppearance::Light, 900., true, &[]),
        (
            "project",
            WindowAppearance::Dark,
            1200.,
            false,
            &["fix_102"],
        ),
        (
            "details",
            WindowAppearance::Dark,
            1200.,
            false,
            &["shop", "shop-server-1", "Show all values"],
        ),
        (
            "tab",
            WindowAppearance::Light,
            1200.,
            false,
            &["shop-server-1", "Open logs"],
        ),
        (
            "logs",
            WindowAppearance::Dark,
            1200.,
            false,
            &["shop-server-1", "Open logs"],
        ),
        (
            "filter",
            WindowAppearance::Light,
            1200.,
            false,
            &["shop-server-1", "Open logs", "key:cmd-f", "type:get"],
        ),
        (
            "panes-narrow",
            WindowAppearance::Dark,
            900.,
            false,
            &["shop-server-1", "Open logs"],
        ),
        (
            "remove",
            WindowAppearance::Dark,
            1200.,
            false,
            &["Remove shop-admin-1"],
        ),
        (
            "busy",
            WindowAppearance::Light,
            1200.,
            false,
            &["shop", "Stop shop-db-1"],
        ),
        (
            "keys",
            WindowAppearance::Light,
            1200.,
            false,
            &["key:down", "key:down", "key:down", "key:down"],
        ),
        (
            "search",
            WindowAppearance::Dark,
            1200.,
            false,
            &["key:cmd-p"],
        ),
        (
            "actions",
            WindowAppearance::Light,
            1200.,
            false,
            &["shop-server-1", "key:cmd-k"],
        ),
        (
            "shortcuts",
            WindowAppearance::Dark,
            1200.,
            false,
            &["key:cmd-/"],
        ),
        (
            "profiles",
            WindowAppearance::Dark,
            1200.,
            false,
            &["Colima default, Running"],
        ),
        (
            "colima",
            WindowAppearance::Light,
            1200.,
            false,
            &[
                "Colima default, Running",
                "Settings for default",
                "More memory",
            ],
        ),
        (
            "delete-profile",
            WindowAppearance::Dark,
            1200.,
            false,
            &[
                "Colima default, Running",
                "Settings for default",
                "down:",
                "Delete default",
                "Delete data too",
            ],
        ),
        (
            "new-profile",
            WindowAppearance::Light,
            1200.,
            false,
            &["Colima default, Running", "New profile", "type:Work"],
        ),
        (
            "starting",
            WindowAppearance::Dark,
            1200.,
            false,
            &[
                "Colima default, Running",
                "New profile",
                "type:work",
                "Create and start",
                "work:",
            ],
        ),
        (
            "not-started",
            WindowAppearance::Light,
            1200.,
            false,
            &[
                "Colima default, Running",
                "New profile",
                "type:work",
                "Create and start",
                "work:",
                "fail:",
            ],
        ),
        (
            "compose-up",
            WindowAppearance::Dark,
            1200.,
            false,
            &["shop", "Compose up", "output:"],
        ),
        (
            "compose-failed",
            WindowAppearance::Light,
            1200.,
            false,
            &["shop", "Compose up", "output:", "output-fail:"],
        ),
        (
            "compose-narrow",
            WindowAppearance::Dark,
            900.,
            false,
            &["shop", "Compose up", "output:", "output-end:"],
        ),
        (
            "compose-down",
            WindowAppearance::Light,
            1200.,
            false,
            &["shop", "Compose down"],
        ),
        (
            "project-down",
            WindowAppearance::Dark,
            1200.,
            false,
            &["old-shop"],
        ),
        (
            "volumes",
            WindowAppearance::Dark,
            1200.,
            false,
            &["Volumes", "Select shop-venv", "Select fix_101-venv"],
        ),
        (
            "volumes-project",
            WindowAppearance::Light,
            1200.,
            false,
            &["Volumes", "shop", "shop_pgdata", "Select shop-venv"],
        ),
        (
            "images-narrow",
            WindowAppearance::Light,
            700.,
            false,
            &["Images"],
        ),
        (
            "remove-volume",
            WindowAppearance::Dark,
            1200.,
            false,
            &["Volumes", "Remove old_postgres"],
        ),
        (
            "users",
            WindowAppearance::Light,
            1200.,
            false,
            &["Volumes", "packages is used by 2 containers"],
        ),
        (
            "disk",
            WindowAppearance::Dark,
            1200.,
            false,
            &["key:cmd-k", "type:Disk use", "key:enter"],
        ),
        (
            "disk-narrow",
            WindowAppearance::Light,
            700.,
            false,
            &["key:cmd-k", "type:Disk use", "key:enter"],
        ),
        (
            "review",
            WindowAppearance::Light,
            1200.,
            false,
            &["key:cmd-k", "type:Disk use", "key:enter", "Review volumes"],
        ),
        ("setup", WindowAppearance::Dark, 1200., false, &[]),
        (
            "setup-no-homebrew",
            WindowAppearance::Light,
            1200.,
            false,
            &[],
        ),
        (
            "tools",
            WindowAppearance::Light,
            1200.,
            false,
            &["key:cmd-k", "type:Tools", "key:enter"],
        ),
        (
            "settings",
            WindowAppearance::Dark,
            1200.,
            false,
            &["key:cmd-,"],
        ),
        (
            "fonts",
            WindowAppearance::Light,
            1200.,
            false,
            &["key:cmd-,", "Terminal font, System"],
        ),
        (
            "volume-details",
            WindowAppearance::Dark,
            1500.,
            false,
            &["Volumes", "packages"],
        ),
        (
            "image-details",
            WindowAppearance::Light,
            1200.,
            false,
            &["Images", "server:dev"],
        ),
        (
            "details-wide",
            WindowAppearance::Dark,
            1500.,
            false,
            &["shop-server-1"],
        ),
        (
            "clean-up",
            WindowAppearance::Dark,
            1200.,
            false,
            &["Volumes", "Clean up volumes", "Select all volumes"],
        ),
        (
            "clean-up-confirm",
            WindowAppearance::Light,
            1200.,
            false,
            &["Volumes", "Clean up volumes", "Select all", "Remove 4…"],
        ),
        (
            "terminals",
            WindowAppearance::Dark,
            1200.,
            false,
            &["shop-server-1", "Open shell in…"],
        ),
        (
            "large",
            WindowAppearance::Light,
            1200.,
            false,
            &["shop", "shop-server-1"],
        ),
        (
            "large-settings",
            WindowAppearance::Dark,
            1200.,
            false,
            &["key:cmd-,"],
        ),
        // For the website.
        ("demo-list-dark", WindowAppearance::Dark, 1200., false, &[]),
        (
            "demo-list-light",
            WindowAppearance::Light,
            1200.,
            false,
            &[],
        ),
        (
            "demo-logs-dark",
            WindowAppearance::Dark,
            1200.,
            false,
            DEMO_LOGS,
        ),
        (
            "demo-logs-light",
            WindowAppearance::Light,
            1200.,
            false,
            DEMO_LOGS,
        ),
        (
            "demo-clean-dark",
            WindowAppearance::Dark,
            1200.,
            false,
            DEMO_CLEAN,
        ),
        (
            "demo-clean-light",
            WindowAppearance::Light,
            1200.,
            false,
            DEMO_CLEAN,
        ),
    ];
    for (name, appearance, width, hidden, clicks) in clicks {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(limeade_app::assets::AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        let is_demo = name.starts_with("demo-");
        let mut snapshot = common::snapshot(if is_demo {
            demo::containers()
        } else {
            common::containers()
        });
        let missing: &[Tool] = match name {
            "setup" => &Tool::ALL,
            "setup-no-homebrew" => &[Tool::Colima, Tool::Docker],
            "tools" => &[Tool::Compose],
            _ => &[],
        };
        if name.starts_with("setup") {
            snapshot.state = ProfileState::ToolMissing;
            snapshot.containers = Arc::from([]);
        }
        let (_sender, snapshots) = watch::channel(snapshot);
        let saved = Saved {
            sidebar_hidden: hidden,
            ..Saved::default()
        };
        let fake = Fake::default();
        if is_demo {
            fake.known.replace(demo::known());
            fake.resources.replace(demo::resources());
        }
        let mut known = common::known_project("old-shop");
        known.missing.clone_from(&known.compose.config_files);
        if name == "project-down" {
            fake.known.borrow_mut().push(known);
        }
        *fake.tools.borrow_mut() = common::tools(missing, name != "setup-no-homebrew");
        let opening = cx.update(|cx| {
            if name.starts_with("large") {
                cx.set_global(Settings {
                    ui_size: 16,
                    mono_size: 18,
                    ..Settings::default()
                });
            }
            common::open(
                size(px(width), px(if width < 1000. { 600. } else { 700. })),
                saved,
                None,
                snapshots,
                fake.clone(),
                cx,
            )
        });
        cx.run_until_parked();
        let (window, _) = opening.now_or_never_ready();
        cx.update(|cx| {
            Tokens::follow(appearance, cx);
        });
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.render_frame(cx);
        })
        .expect("the window is open");
        for label in clicks {
            let composing = fake.composing.borrow().last().cloned();
            if let Some((send, _)) = composing {
                for progress in compose(label) {
                    send.try_send(progress).expect("the window listens");
                }
            }
            let working = fake.working.borrow().last().cloned();
            if let Some(send) = working {
                for progress in progress(label) {
                    send.try_send(progress).expect("the window listens");
                }
                cx.run_until_parked();
                continue;
            }
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                if label.starts_with("output") {
                    // Sent above.
                } else if let Some(key) = label.strip_prefix("key:") {
                    window.press(key, cx);
                } else if let Some(text) = label.strip_prefix("type:") {
                    window.input(text, cx);
                } else if *label == "down:" {
                    common::scroll_down(window, cx);
                } else {
                    let center = window.find_by_label(label).bounds().center();
                    window.drag(center, center, cx);
                }
            })
            .expect("the window is open");
            cx.run_until_parked();
        }
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .expect("the window is open");
        // The numbers of a minute, for all that are read.
        for second in 0..40_u32 {
            cx.advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            for (ids, send) in fake.stats.borrow().iter() {
                for id in ids {
                    let cpu = 12. + f64::from(second * 7 % 11);
                    drop(send.try_send(if is_demo {
                        demo::reading(id, second)
                    } else {
                        common::reading(id, cpu, 210 + u64::from(second))
                    }));
                }
            }
        }
        for (_, send) in fake.logs.borrow().iter() {
            for update in if is_demo { demo::log() } else { log() } {
                send.try_send(Ok(update)).expect("the log is open");
            }
        }
        cx.advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let picture = cx
            .capture_screenshot(window)
            .expect("offscreen drawing works");
        picture
            .save(folder.join(format!("{name}.png")))
            .expect("the picture can be written");
    }
}

fn compose(label: &str) -> Vec<ComposeProgress> {
    let end = |result| {
        let warning = "The \"API_KEY\" variable is not set. Defaulting to a blank string.";
        ComposeProgress::Ended(ComposeEnd {
            result,
            warnings: vec![warning.into()],
        })
    };
    match label {
        "output:" => ["server", "db", "admin"]
            .into_iter()
            .flat_map(|name| ["Creating", "Created", "Starting"].map(|word| (name, word)))
            .map(|(name, word)| ComposeProgress::Line(format!(" Container shop-{name}-1 {word}")))
            .collect(),
        "output-fail:" => vec![end(Err(common::error(
            ErrorCode::StartFailed,
            "shop-admin-1 did not start",
            "Port 3000 is already in use",
        )))],
        "output-end:" => vec![end(Ok(()))],
        _ => vec![],
    }
}

fn progress(label: &str) -> Vec<Progress> {
    if label == "fail:" {
        let message = "The disk of the virtual machine is locked";
        let cause = "An earlier run did not shut down cleanly.";
        let error = common::error(ErrorCode::DiskLocked, message, cause);
        return vec![Progress::Ended(Err(error))];
    }
    vec![
        Progress::Step(Step::Settings),
        Progress::Line("level=info msg=\"starting colima [profile=work]\"".into()),
        Progress::Step(Step::Machine),
        Progress::Line("level=info msg=\"creating and starting ...\" context=vm".into()),
    ]
}

fn log() -> [LogUpdate; 3] {
    let long = "a long line that wraps ".repeat(9);
    let ended = Ended {
        exit_code: Some(1),
        ran_for: Some(Duration::from_secs(2)),
        at: None,
        restarting: true,
    };
    [
        common::lines(&[
            "\u{1b}[32mINFO\u{1b}[0m  starting on port 5000",
            "\u{1b}[33mWARN\u{1b}[0m  \u{1b}[2mcache\u{1b}[0m is cold",
            "\u{1b}[1;31mERROR\u{1b}[0m could not reach the database",
        ]),
        LogUpdate::Ended(ended),
        common::lines(&[
            "\u{1b}[32mINFO\u{1b}[0m  starting on port 5000",
            "\u{1b}[36mGET\u{1b}[0m /books 200 12 ms",
            "\u{1b}[35mPOST\u{1b}[0m /basket 201 48 ms",
            &long,
            "\u{1b}[36mGET\u{1b}[0m /health 200 1 ms",
        ]),
    ]
}

trait Ready<T> {
    fn now_or_never_ready(self) -> T;
}

impl<T: 'static> Ready<T> for gpui_kit::Task<gpui_kit::Result<T>> {
    fn now_or_never_ready(self) -> T {
        let mut task = std::pin::pin!(self);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match std::future::Future::poll(task.as_mut(), &mut context) {
            std::task::Poll::Ready(output) => output.expect("the window opens"),
            std::task::Poll::Pending => panic!("the window is not open yet"),
        }
    }
}
