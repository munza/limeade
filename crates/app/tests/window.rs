//! Uses the window as a person would: clicks, drags and keys.

#[cfg(test)]
mod common;

#[cfg(test)]
mod window {
    use std::path::PathBuf;

    use engine::{
        ComposeEnd, ComposeProgress, Container, ContainerState, Ended, EngineError, ErrorCode,
        InstallProgress, InstallStep, LogUpdate, Outcome, ProfileState, Progress, ResourceKind,
        ResourceStatus, Sizes, Snapshot, Step, Tool,
    };
    use gpui_kit::{
        AnyWindowHandle, App, AppContext, Entity, TestAppContext, Window, point, px, size,
        test::{TestQueryExt, TestWindowExt},
    };
    use limeade_app::{
        nav::{Filter, Place},
        saved::Saved,
        shell::Shell,
        theme::Tokens,
    };
    use tokio::sync::watch;

    use crate::common::{
        Fake, UNNAMED, container, containers, error, known_project, lines, open, reading, resource,
        scroll_down, snapshot, tools,
    };

    struct Opened<'a> {
        window: AnyWindowHandle,
        shell: Entity<Shell>,
        send: watch::Sender<Snapshot>,
        fake: Fake,
        cx: &'a mut TestAppContext,
    }

    impl<'a> Opened<'a> {
        fn new(saved: Saved, path: Option<PathBuf>, cx: &'a mut TestAppContext) -> Self {
            Self::with(Fake::default(), saved, path, cx)
        }

        fn with(
            fake: Fake,
            saved: Saved,
            path: Option<PathBuf>,
            cx: &'a mut TestAppContext,
        ) -> Self {
            let (send, receive) = watch::channel(snapshot(containers()));
            let engine = fake.clone();
            let opening =
                cx.update(|cx| open(size(px(1000.), px(700.)), saved, path, receive, engine, cx));
            cx.run_until_parked();
            let opened = std::rc::Rc::new(std::cell::RefCell::new(None));
            let result = opened.clone();
            cx.spawn(async move |_| *result.borrow_mut() = Some(opening.await.unwrap()))
                .detach();
            cx.run_until_parked();
            let (window, shell) = opened.borrow_mut().take().unwrap();
            Self {
                window,
                shell,
                send,
                fake,
                cx,
            }
        }

        fn act<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
            let result = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    window.render_frame(cx);
                    act(window, cx)
                })
                .unwrap();
            self.cx.run_until_parked();
            result
        }

        fn click(&mut self, label: &str) {
            self.act(|window, cx| {
                let bounds = window.find_by_label(label).bounds();
                // On a row's name. Its center can be a link.
                let mut at = bounds.center();
                at.x = at.x.min(bounds.left() + px(100.));
                window.drag(at, at, cx);
            });
        }

        /// Opens a container's tab.
        fn open(&mut self, label: &str) {
            self.click(label);
            self.click("Open logs");
        }

        fn press(&mut self, key: &str) {
            self.act(|window, cx| window.press(key, cx));
        }

        fn here(&mut self) -> Place {
            self.shell
                .read_with(self.cx, |shell, _| shell.nav().here().place)
        }

        fn shows(&mut self, label: &str) -> bool {
            self.act(|window, _| !window.find_all_by_label(label).is_empty())
        }
    }

    fn project(name: &str) -> Place {
        Place::List(Filter::Project(name.into()))
    }

    /// Steps of a start, stop or delete that goes on.
    fn step(app: &mut Opened<'_>, progress: Vec<Progress>) {
        let send = app.fake.working.borrow().last().cloned().unwrap();
        for one in progress {
            send.try_send(one).unwrap();
        }
        app.cx.run_until_parked();
    }

    fn state(app: &mut Opened<'_>, profile: &str, state: ProfileState) {
        let containers = if state == ProfileState::Connected {
            containers()
        } else {
            vec![]
        };
        let new = Snapshot {
            profile: profile.into(),
            state,
            ..snapshot(containers)
        };
        let switched = app.fake.switched.borrow();
        match switched.last() {
            Some((_, send)) => drop(send.send_replace(new)),
            None => drop(app.send.send_replace(new)),
        }
        drop(switched);
        app.cx.run_until_parked();
    }

    fn asked(app: &Opened<'_>) -> Vec<String> {
        std::mem::take(&mut app.fake.asked.borrow_mut())
    }

    fn failed(message: &str, code: ErrorCode) -> Vec<Progress> {
        vec![Progress::Ended(Err(error(code, message, "the last line")))]
    }

    #[gpui_kit::test]
    fn each_profile_keeps_its_own_place(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        app.click("Colima default, Running");
        assert!(app.shows("default, 5 running, 8 GB"));
        app.click("sandbox, Stopped");
        assert_eq!(app.fake.switched.borrow()[0].0, "sandbox");
        assert_eq!(app.here(), Place::List(Filter::All));
        assert!(!app.shows("shop-server-1"));
        state(&mut app, "sandbox", ProfileState::Stopped);
        assert!(app.shows("sandbox is stopped"));

        app.press("cmd-[");
        assert_eq!(app.fake.switched.borrow()[1].0, "default");
        state(&mut app, "default", ProfileState::Connected);
        assert!(matches!(app.here(), Place::Container(_)));
        // The keys work in the menu too, and Esc closes it.
        app.click("Colima default, Running");
        app.press("escape");
        assert!(!app.shows("Colima profiles"));
        app.click("Colima default, Running");
        app.press("down");
        app.press("enter");
        assert_eq!(app.fake.switched.borrow()[2].0, "sandbox");
        assert!(asked(&app).is_empty(), "going there changes nothing");
    }

    #[gpui_kit::test]
    fn a_start_shows_its_steps(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        state(&mut app, "default", ProfileState::Stopped);
        app.click("Start default");
        assert_eq!(asked(&app), ["start default -/-/- false"]);
        assert!(app.shows("Starting default"));
        assert!(!app.shows("Start default"), "one at a time");
        // Without a known text, the log is all there is.
        step(&mut app, vec![Progress::Line("something new".into())]);
        assert!(app.shows("Log"));
        step(&mut app, vec![Progress::Step(Step::Settings)]);
        assert!(!app.shows("Log"));
        step(&mut app, vec![Progress::Step(Step::Docker)]);
        assert!(app.shows("Start the virtual machine, done"));
        assert!(app.shows("Start Docker, now"));
        assert!(app.shows("Connect, waiting"));
        app.click("Show log");
        assert!(app.shows("Log"));
        // Colima is done, and the window waits for its own connection.
        step(&mut app, vec![Progress::Ended(Ok(()))]);
        assert_eq!(asked(&app), ["retry"]);
        assert!(app.shows("Starting default"));
        state(&mut app, "default", ProfileState::Connected);
        assert!(app.shows("shop-server-1"));
    }

    #[gpui_kit::test]
    fn does_not_wait_forever_for_a_connection(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        state(&mut app, "default", ProfileState::Stopped);
        app.click("Start default");
        step(&mut app, vec![Progress::Ended(Ok(()))]);
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(11));
        app.cx.run_until_parked();
        assert!(app.shows("default is stopped"));
    }

    #[gpui_kit::test]
    fn a_failed_start_says_why_and_what_to_do(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        state(&mut app, "default", ProfileState::Stopped);
        app.click("Start default");
        step(
            &mut app,
            vec![
                Progress::Step(Step::Machine),
                Progress::Line("fatal".into()),
            ],
        );
        step(&mut app, failed("It broke", ErrorCode::ColimaFailed));
        assert!(app.shows("default did not start"));
        assert!(app.shows("Start the virtual machine, failed"));
        assert!(app.shows("It broke"));
        assert!(app.shows("Log"), "it opens on its own");
        assert!(!app.shows("Force stop and try again"));
        app.click("Copy log");
        let copied = app.cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("fatal"));

        app.click("Try again");
        step(
            &mut app,
            failed("The disk is locked", ErrorCode::DiskLocked),
        );
        app.click("Force stop and try again");
        step(&mut app, failed("Another runtime", ErrorCode::WrongRuntime));
        assert!(!app.shows("Try again"));
        assert_eq!(
            asked(&app),
            [
                "start default -/-/- false",
                "start default -/-/- false",
                "start default -/-/- true",
            ],
        );
        // The settings may be the way out, and the failure stays until it is over.
        app.click("Settings");
        assert!(app.shows("default is stopped"));
        app.press("cmd-w");
        assert!(app.shows("default did not start"));
        state(&mut app, "default", ProfileState::Connected);
        assert!(app.shows("shop-server-1"), "someone else started it");
    }

    #[gpui_kit::test]
    fn stopping_asks_first_and_shows_a_changed_plan(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Colima default, Running");
        app.click("Settings for default");
        assert_eq!(app.here(), Place::Colima);
        app.click("Stop");
        assert!(app.shows("Stop default?"));
        // Cancel has the focus.
        app.press("enter");
        assert!(!app.shows("Stop default?"));
        app.click("Stop");
        *app.fake.token.borrow_mut() = "new".into();
        app.click("Stop default");
        assert!(app.shows("Stop default?"), "it asks again");
        app.click("Stop default");
        assert_eq!(asked(&app), ["default stop", "default stop"]);
        assert!(app.shows("Stopping default"));
        step(
            &mut app,
            vec![Progress::Step(Step::Stop), Progress::Ended(Ok(()))],
        );
        state(&mut app, "default", ProfileState::Stopped);
        assert!(app.shows("Start default"));
    }

    #[gpui_kit::test]
    fn sizes_wait_for_a_restart_or_a_start(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.shell.update(app.cx, |_, cx| cx.notify());
        app.click("Colima default, Running");
        app.click("Settings for default");
        assert!(!app.shows("Restart to apply"));
        app.click("Less disk");
        assert!(!app.shows("Restart to apply"), "a disk only grows");
        app.click("More memory");
        app.click("Restart to apply");
        app.click("Restart default");
        assert_eq!(asked(&app), ["default restart -/9/-"]);
        step(&mut app, vec![Progress::Ended(Ok(()))]);
        assert!(!app.shows("Restart to apply"));

        state(&mut app, "default", ProfileState::Stopped);
        app.click("More disk");
        app.click("Save");
        assert_eq!(asked(&app), ["save default -/-/110"]);
        assert!(!app.shows("Save"));
        app.click("Discard");
        assert_eq!(asked(&app), ["save default -/-/-"]);
        assert!(!app.shows("Discard"));
    }

    #[gpui_kit::test]
    fn a_size_that_was_put_back_is_passed_on(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.fake.waiting.set(Sizes {
            cpus: Some(3),
            memory: Some(9),
            disk: None,
        });
        app.click("Colima default, Running");
        app.click("Settings for default");
        app.click("Less memory");
        app.click("Restart to apply");
        app.click("Restart default");
        assert_eq!(asked(&app), ["default restart 3/8/-"]);
    }

    #[gpui_kit::test]
    fn creates_a_profile_and_goes_to_it(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Colima default, Running");
        app.click("New profile");
        app.press("enter");
        for wrong in ["sandbox", "Work", "a b"] {
            app.write(wrong);
            app.click("Create and start");
            assert!(asked(&app).is_empty(), "{wrong}");
            app.click("Name");
            app.press("cmd-a");
        }
        app.write("work");
        app.click("More CPUs");
        app.click("Intel");
        app.click("Create and start");
        assert_eq!(asked(&app), ["create work 3/4/60 Intel"]);
        assert_eq!(app.fake.switched.borrow()[0].0, "work");
        assert!(app.shows("Creating work"));

        // The first start fails after Colima made it, so it is started from now on.
        app.fake.profiles.borrow_mut().push(("work".into(), false));
        step(&mut app, failed("No network", ErrorCode::NoNetwork));
        app.click("Colima work, Did not start");
        assert!(app.shows("work, Did not start"));
        app.press("escape");
        app.click("Try again");
        assert_eq!(asked(&app), ["start work 3/4/60 false"]);
    }

    fn deletes(app: &mut Opened<'_>) {
        app.click("Colima default, Running");
        app.click("Settings for default");
        app.act(scroll_down);
        app.click("Delete default");
        assert!(app.shows("Delete default?"));
    }

    #[gpui_kit::test]
    fn deleting_keeps_the_data_and_goes_elsewhere(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        deletes(&mut app);
        app.act(|window, cx| {
            // The button of the dialog, over the one of the page.
            let at = window.find("confirm").bounds().center();
            window.drag(at, at, cx);
        });
        assert_eq!(asked(&app), ["default delete Keep"]);
        app.fake.profiles.borrow_mut().remove(0);
        step(&mut app, vec![Progress::Ended(Ok(()))]);
        assert_eq!(app.fake.switched.borrow()[0].0, "sandbox");
        assert!(app.shows("default was deleted"));
        // There is no way back to what is gone.
        app.press("cmd-[");
        assert_eq!(app.fake.switched.borrow().len(), 1);
        app.click("Colima sandbox, Connecting");
        app.click("Settings for sandbox");
        app.click("Delete sandbox");
        assert!(!app.shows("Delete sandbox?"), "the last one stays");
    }

    #[gpui_kit::test]
    fn deleting_data_needs_the_name(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        // Its data cannot outlive it, so there is no choice.
        app.fake.loses_data.set(true);
        deletes(&mut app);
        assert!(!app.shows("Keep data"));
        let confirm = |app: &mut Opened<'_>| {
            app.act(|window, cx| {
                let at = window.find("confirm").bounds().center();
                window.drag(at, at, cx);
            });
        };
        confirm(&mut app);
        assert!(asked(&app).is_empty());
        app.click("Type default to confirm");
        app.write("defaul");
        confirm(&mut app);
        assert!(asked(&app).is_empty());
        app.click("Type default to confirm");
        app.press("end");
        app.write("t");
        confirm(&mut app);
        assert_eq!(
            asked(&app),
            ["default delete Delete { typed_name: \"default\" }"]
        );
    }

    #[gpui_kit::test]
    fn a_page_keeps_the_keys_from_the_list(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-server-1");
        app.click("Colima default, Running");
        app.click("Settings for default");
        for key in ["cmd-.", "cmd-r", "cmd-backspace", "down", "enter"] {
            app.press(key);
        }
        assert!(asked(&app).is_empty());
        assert!(!app.shows("Remove shop-server-1?"));
    }

    #[gpui_kit::test]
    fn a_lost_profile_can_be_restarted(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        let since = time::OffsetDateTime::now_utc();
        app.send
            .send_modify(|snapshot| snapshot.state = ProfileState::Lost { since });
        app.cx.run_until_parked();
        app.click("Restart default");
        assert!(app.shows("Restart default?"));
        app.press("tab");
        app.press("enter");
        assert_eq!(asked(&app), ["default restart -/-/-"]);
        assert!(app.shows("Restarting default"));
    }

    fn without(missing: &[Tool], has_homebrew: bool) -> Fake {
        let fake = Fake::default();
        *fake.tools.borrow_mut() = tools(missing, has_homebrew);
        fake
    }

    fn install(app: &mut Opened<'_>, progress: InstallProgress) {
        let send = app.fake.installing.borrow().last().cloned().unwrap();
        send.try_send(progress).unwrap();
        app.cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn sets_up_a_mac_without_the_tools(cx: &mut TestAppContext) {
        let mut app = Opened::with(without(&Tool::ALL, true), Saved::default(), None, cx);
        state(&mut app, "default", ProfileState::ToolMissing);
        assert!(app.shows("Set up this Mac"));
        assert!(app.shows("Docker Compose, Not installed"));
        // What is under it cannot be reached.
        app.press("cmd-k");
        assert!(!app.shows("All actions"));
        app.click("Copy the command");
        assert_eq!(
            app.copied().as_deref(),
            Some("brew install colima docker docker-compose docker-buildx"),
        );
        app.click("Install all 4 with Homebrew");
        assert!(app.shows("Install Colima, now"));
        let step = |tool| InstallProgress::Step(InstallStep::Tool(tool));
        install(&mut app, step(Tool::Docker));
        install(
            &mut app,
            InstallProgress::Line("==> Fetching docker".into()),
        );
        assert!(app.shows("Install Colima, done"));
        assert!(app.shows("Install Docker command line, now"));
        let broke = error(ErrorCode::InstallFailed, "Docker was not installed", "no");
        install(&mut app, InstallProgress::Ended(Err(broke)));
        assert!(app.shows("Install Docker command line, failed"));
        assert!(app.shows("Log"));

        app.click("Try again");
        assert_eq!(asked(&app), ["install", "install"]);
        install(&mut app, InstallProgress::Step(InstallStep::TellDocker));
        assert!(app.shows("Tell Docker where its plugins are, now"));
        *app.fake.tools.borrow_mut() = tools(&[], true);
        install(&mut app, InstallProgress::Ended(Ok(())));
        // It looks for Colima where it is now.
        assert_eq!(app.fake.switched.borrow()[0].0, "default");
        state(&mut app, "default", ProfileState::NoProfile);
        assert!(!app.shows("Set up this Mac"));
        app.click("Start default");
        assert_eq!(asked(&app), ["start default -/-/- false"]);
    }

    #[gpui_kit::test]
    fn without_homebrew_it_only_explains(cx: &mut TestAppContext) {
        let fake = without(&[Tool::Colima], false);
        let mut app = Opened::with(fake, Saved::default(), None, cx);
        state(&mut app, "default", ProfileState::ToolMissing);
        assert!(app.shows("Open brew.sh"));
        assert!(!app.shows("Install Colima with Homebrew"));
        app.click("Choose the folder it is in");
        app.cx
            .simulate_path_prompt_response(|_| Some(vec!["/nix/bin".into()]));
        app.cx.run_until_parked();
        assert_eq!(asked(&app), ["folder /nix/bin"]);
        *app.fake.tools.borrow_mut() = tools(&[], false);
        app.click("Check again");
        assert_eq!(app.fake.switched.borrow().len(), 1);
    }

    #[gpui_kit::test]
    fn a_running_profile_needs_no_docker_command(cx: &mut TestAppContext) {
        let fake = without(&[Tool::Docker, Tool::Compose, Tool::Buildx], true);
        let mut app = Opened::with(fake, Saved::default(), None, cx);
        assert!(app.shows("shop-server-1"));
        state(&mut app, "default", ProfileState::Stopped);
        assert!(app.shows("Set up this Mac"));
    }

    #[gpui_kit::test]
    fn a_missing_plugin_only_shows_when_asked(cx: &mut TestAppContext) {
        let fake = without(&[Tool::Compose], true);
        let mut app = Opened::with(fake, Saved::default(), None, cx);
        assert!(app.shows("shop-server-1"));
        app.press("cmd-k");
        app.write("Tools");
        app.press("enter");
        assert!(app.shows("Docker Compose is not installed"));
        assert!(!app.shows("Choose the folder it is in"));
        // Close has the focus, and Tab goes on to the first button that is there.
        app.press("tab");
        app.press("enter");
        assert_eq!(asked(&app), ["install"]);
        app.press("escape");
        assert!(app.shows("shop-server-1"));
        app.press("cmd-k");
        app.write("Tools");
        app.press("enter");
        assert!(app.shows("Installing"), "it goes on");
    }

    fn after(app: &mut Opened<'_>, seconds: u64) {
        let time = std::time::Duration::from_secs(seconds);
        app.cx.executor().advance_clock(time);
        app.cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn settings_apply_at_once_and_are_saved(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.toml");
        std::fs::write(&config, "# mine\ntheme = \"dark\" # at night\nx = 1\n").unwrap();
        let read = || std::fs::read_to_string(&config).unwrap();
        let path = folder.path().join("state.toml");
        let mut app = Opened::new(Saved::default(), Some(path), cx);
        let dark = app.cx.update(|cx| Tokens::of(cx).chrome);
        app.click("Settings (⌘,)");
        app.click("Light");
        assert_ne!(app.cx.update(|cx| Tokens::of(cx).chrome), dark);
        for _ in 0..5 {
            // The last two do nothing: 16 is the most.
            app.click("Larger interface size");
        }
        app.click("Smaller terminal size");
        app.click("Open shell in, System");
        assert!(app.shows("Open shell in"));
        app.write("ghost");
        app.press("enter");
        assert!(app.shows("Open shell in, Ghostty"));
        after(&mut app, 1);
        assert_eq!(
            read(),
            "# mine\ntheme = \"light\" # at night\nx = 1\nui_size = 16\nmono_size = 11\n\
             terminal = \"Ghostty\"\n"
        );

        app.click("Restore defaults");
        assert!(app.shows("Open shell in, System"));
        after(&mut app, 1);
        assert_eq!(
            read(),
            "# mine\ntheme = \"system\" # at night\nx = 1\nui_size = 13\nmono_size = 12\n\
             terminal = \"system\"\n"
        );
        app.press("escape");
        assert!(!app.shows("Restore defaults"));
        // The keys are back in the window, and open it again.
        app.press("cmd-,");
        assert!(app.shows("Restore defaults"));
    }

    #[gpui_kit::test]
    fn follows_the_config_file(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.toml");
        std::fs::write(&config, "ui_size = 40\nmono_size = 14\n").unwrap();
        let path = folder.path().join("state.toml");
        let mut app = Opened::new(Saved::default(), Some(path), cx);
        let sizes = |app: &mut Opened<'_>| {
            let tokens = app.cx.update(|cx| Tokens::of(cx));
            (f32::from(tokens.ui_size), f32::from(tokens.mono_size))
        };
        assert_eq!(sizes(&mut app), (13., 14.));
        let wrong = "In config.toml, `ui_size` has to be a whole number from 12 to 16. The default is used.";
        assert!(app.shows(wrong));

        std::fs::write(&config, "ui_size = 15\n").unwrap();
        after(&mut app, 3);
        assert_eq!(sizes(&mut app), (15., 12.));
        // A broken file changes nothing, and is not overwritten.
        std::fs::write(&config, "ui_size = ").unwrap();
        after(&mut app, 3);
        assert_eq!(sizes(&mut app), (15., 12.));
        app.press("cmd-,");
        app.click("Dark");
        after(&mut app, 1);
        assert!(app.shows("The config file could not be changed"));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "ui_size = ");
    }

    #[gpui_kit::test]
    fn a_terminal_that_is_gone_is_named(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("config.toml"), "terminal = \"Gone\"").unwrap();
        let path = folder.path().join("state.toml");
        let mut app = Opened::new(Saved::default(), Some(path), cx);
        assert!(app.shows("Gone is not on this Mac any more. The system's own is used."));
        app.press("cmd-,");
        assert!(app.shows("Open shell in, System"));
        app.click("All installed");
        assert!(app.shows("All tools are installed"));
    }

    #[gpui_kit::test]
    fn picks_projects_and_goes_back(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        assert!(app.shows("blog-web-1"));
        app.click("shop");
        assert_eq!(app.here(), project("shop"));
        assert!(!app.shows("blog-web-1"));
        assert!(
            !app.shows("shop-wt-fix_101_0123abcd-server-1"),
            "never those nested in it"
        );
        app.click("fix_101");
        assert!(app.shows("shop-wt-fix_101_0123abcd-server-1"));
        app.press("cmd-[");
        assert_eq!(app.here(), project("shop"));
        app.click("Forward (⌘])");
        assert_eq!(app.here(), project("shop-wt-fix_101_0123abcd"));
    }

    #[gpui_kit::test]
    fn opens_closes_and_reopens_tabs(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        app.press("ctrl-1");
        app.open("shop-db-1");
        assert!(app.shows("shop / server") && app.shows("shop / db"));
        app.press("cmd-shift-[");
        assert!(matches!(app.here(), Place::Container(tab) if tab.name == "shop / server"));
        app.press("cmd-w");
        assert!(!app.shows("shop / server"));
        app.press("cmd-[");
        assert!(app.shows("shop / server"), "Back reopens a closed tab");
    }

    #[gpui_kit::test]
    fn folds_worktrees(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Hide nested projects");
        assert!(!app.shows("fix_101"));
        assert_eq!(app.here(), Place::List(Filter::All), "folding goes nowhere");
        app.click("Show nested projects");
        assert!(app.shows("fix_101"));
    }

    #[gpui_kit::test]
    fn a_removed_container_closes_its_tab_and_says_so(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-db-1");
        let left = containers()
            .into_iter()
            .filter(|c| c.name != "shop-db-1")
            .collect();
        app.send.send(snapshot(left)).unwrap();
        app.cx.run_until_parked();
        assert_eq!(app.here(), Place::List(Filter::All));
        assert!(app.shows("shop / db was removed"));
    }

    #[gpui_kit::test]
    fn a_new_container_appears_without_moving_the_others(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        let place = |app: &mut Opened<'_>, label: &str| {
            app.act(|window, _| window.find_by_label(label).bounds().origin.y)
        };
        let before = place(&mut app, "blog");
        let mut more = containers();
        more.push(container(Some("aaa"), "web", ContainerState::Running));
        app.send.send(snapshot(more)).unwrap();
        app.cx.run_until_parked();
        assert_eq!(place(&mut app, "blog"), before);
        assert!(place(&mut app, "aaa") > place(&mut app, "archive"));
    }

    #[gpui_kit::test]
    fn the_sidebar_resizes_within_limits_and_hides(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        let width = |app: &mut Opened<'_>| {
            app.act(|window, _| f32::from(window.find("sidebar").bounds().size.width))
        };
        let drag = |app: &mut Opened<'_>, to: f32| {
            app.act(|window, cx| {
                let from = window.find("sidebar-edge").bounds().center();
                window.drag(from, point(px(to), from.y), cx);
            });
        };
        assert!((width(&mut app) - 236.).abs() < 1.);
        drag(&mut app, 300.);
        assert!((width(&mut app) - 300.).abs() < 1.);
        drag(&mut app, 900.);
        assert!((width(&mut app) - 400.).abs() < 1.);
        app.act(|window, cx| window.double_click("sidebar-edge", cx));
        assert!((width(&mut app) - 236.).abs() < 1.);
        app.press("cmd-b");
        assert!(app.act(|window, _| window.try_find("sidebar").is_none()));
        app.click("Show sidebar (⌘B)");
        assert!(app.act(|window, _| window.try_find("sidebar").is_some()));
    }

    #[gpui_kit::test]
    fn the_layout_is_saved_and_restored(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.toml");
        let mut app = Opened::new(Saved::default(), Some(path.clone()), cx);
        app.click("shop");
        app.open("shop-db-1");
        app.click("Hide nested projects");
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        app.cx.run_until_parked();
        let saved = Saved::load(&path);
        let profile = &saved.profiles["default"];
        assert_eq!(profile.tabs[0].name, "shop / db");
        assert_eq!(profile.filter, Filter::Project("shop".into()));
        assert!(profile.folded.contains("shop"));

        let mut again = Opened::new(saved, None, app.cx);
        assert!(matches!(again.here(), Place::Container(tab) if tab.name == "shop / db"));
        assert!(!again.shows("fix_101"));
    }

    #[gpui_kit::test]
    fn closing_the_window_saves_at_once(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.toml");
        let mut app = Opened::new(Saved::default(), Some(path.clone()), cx);
        app.press("cmd-b");
        assert!(!path.exists());
        app.act(|window, _| window.remove_window());
        let Opened { shell, cx, .. } = app;
        drop(shell);
        // The app lets go of dropped views on its next turn.
        cx.update(|_| {});
        cx.run_until_parked();
        assert!(Saved::load(&path).sidebar_hidden);
    }

    #[gpui_kit::test]
    fn details_open_beside_the_list_and_close(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-server-1");
        assert!(app.shows("Details of shop-server-1"));
        assert_eq!(
            app.here(),
            Place::List(Filter::All),
            "details are not a step"
        );
        app.click("shop-db-1");
        assert!(app.shows("Details of shop-db-1"));
        app.press("escape");
        assert!(!app.shows("Details of shop-db-1"));
        app.click("shop-db-1");
        app.click("blog");
        assert!(!app.shows("Details of shop-db-1"), "it is not in this list");
    }

    /// Drags what has this ID by so much, and says how wide `of` is after that.
    fn drag(app: &mut Opened<'_>, id: &str, by: f32) {
        let id = gpui_kit::ElementId::Name(id.to_owned().into());
        app.act(|window, cx| {
            let from = window.find(id).bounds().center();
            window.drag(from, point(from.x + px(by), from.y), cx);
        });
    }

    fn left(app: &mut Opened<'_>, id: &str) -> f32 {
        let id = gpui_kit::ElementId::Name(id.to_owned().into());
        app.act(|window, _| f32::from(window.find(id).bounds().origin.x))
    }

    #[gpui_kit::test]
    fn the_details_resize_and_keep_their_width(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.toml");
        let mut app = Opened::new(Saved::default(), Some(path.clone()), cx);
        app.click("shop-server-1");
        let first = left(&mut app, "details");
        drag(&mut app, "details-edge", 20.);
        assert!((left(&mut app, "details") - first - 20.).abs() < 6.);
        drag(&mut app, "details-edge", -900.);
        let widest = left(&mut app, "details");
        assert!(widest > 236. + 400., "the list keeps its room: {widest}");
        app.press("cmd-2");
        app.click("shop_pgdata");
        assert!((left(&mut app, "details") - widest).abs() < 1.);
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        app.cx.run_until_parked();
        assert!(Saved::load(&path).details_width.is_some());
        app.act(|window, cx| window.double_click("details-edge", cx));
        assert!((left(&mut app, "details") - first).abs() < 1.);
    }

    #[gpui_kit::test]
    fn columns_resize_in_both_lists(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        let index = 0;
        let port = format!("edge-{index}-port");
        let first = left(&mut app, &port);
        drag(&mut app, &port, -30.);
        assert!((left(&mut app, &port) - first + 30.).abs() < 6.);
        let id = gpui_kit::ElementId::Name(port.clone().into());
        app.act(|window, cx| window.double_click(id, cx));
        assert!((left(&mut app, &port) - first).abs() < 1.);
        app.click("Volumes");
        let used = format!("edge-{index}-used_by");
        let first = left(&mut app, &used);
        drag(&mut app, &used, -25.);
        assert!((left(&mut app, &used) - first + 25.).abs() < 6.);
    }

    #[gpui_kit::test]
    fn the_colima_page_has_the_tab_bar_for_itself(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        assert!(app.shows("Close tab (⌘W)"));
        app.press("cmd-k");
        app.write("Settings for default");
        app.press("enter");
        assert_eq!(app.here(), Place::Colima);
        let tabs = app.act(|window, _| window.find_all_by_label("shop / server").len());
        assert_eq!(tabs, 0);
        app.press("cmd-w");
        assert_eq!(app.here(), Place::List(Filter::All));
        assert!(app.shows("shop / server"), "its tab is back");
    }

    #[gpui_kit::test]
    fn a_shell_opens_in_the_terminal_that_was_picked(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-server-1");
        app.click("Open shell in…");
        app.write("Ghostty");
        app.press("enter");
        assert_eq!(
            asked(&app),
            ["shell default shop-server-1 Some(\"Ghostty\")"]
        );
        app.press("cmd-k");
        app.write("Open shell in Terminal");
        app.press("enter");
        assert_eq!(
            asked(&app).last().map(String::as_str),
            Some("shell default shop-server-1 Some(\"Terminal\")")
        );
    }

    #[gpui_kit::test]
    fn a_double_click_opens_the_tab(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        let id = gpui_kit::ElementId::Name("row-id-shop-db-1".into());
        app.act(|window, cx| window.double_click(id, cx));
        assert!(matches!(app.here(), Place::Container(tab) if tab.name == "shop / db"));
    }

    #[gpui_kit::test]
    fn environment_values_show_one_by_one_or_all(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-server-1");
        app.click("Show PASSWORD");
        assert!(app.shows("Hide PASSWORD") && app.shows("Show PORT"));
        app.click("Show PORT");
        assert!(app.shows("Hide PASSWORD") && app.shows("Hide PORT"));
        app.click("Hide all values");
        assert!(app.shows("Show PASSWORD") && app.shows("Show PORT"));
        app.click("Show PORT");
        app.click("Show all values");
        assert!(app.shows("Hide PASSWORD") && app.shows("Hide PORT"));
        app.click("Hide PORT");
        assert!(app.shows("Hide PASSWORD") && app.shows("Show PORT"));
        app.click("Show all values");
        app.click("shop-db-1");
        assert!(app.shows("Show all values"));
        assert!(app.shows("Show PORT"), "another container starts hidden");
    }

    #[gpui_kit::test]
    fn stopped_projects_start_folded_and_stay_as_they_are(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        assert!(!app.shows("archive-web-1"));
        app.click("archive containers");
        assert!(app.shows("archive-web-1"));
        app.click("blog containers");
        assert!(!app.shows("blog-web-1"));
        app.send.send(snapshot(containers())).unwrap();
        app.cx.run_until_parked();
        assert!(app.shows("archive-web-1") && !app.shows("blog-web-1"));
    }

    #[gpui_kit::test]
    fn a_removed_container_closes_its_details(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-db-1");
        let left = containers()
            .into_iter()
            .filter(|c| c.name != "shop-db-1")
            .collect();
        app.send.send(snapshot(left)).unwrap();
        app.cx.run_until_parked();
        assert!(!app.shows("Details of shop-db-1"));
        assert!(app.shows("shop / db was removed"));
    }

    #[gpui_kit::test]
    fn only_the_lines_in_view_are_drawn(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        let many = (0..500)
            .map(|n| container(Some("big"), &format!("s{n:03}"), ContainerState::Running))
            .collect();
        app.send.send(snapshot(many)).unwrap();
        app.cx.run_until_parked();
        assert!(app.shows("big-s000-1"));
        assert!(!app.shows("big-s400-1"));
    }

    #[gpui_kit::test]
    fn no_containers_shows_the_command(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.send.send(snapshot(vec![])).unwrap();
        app.cx.run_until_parked();
        app.click("Copy command");
        let copied = app.cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(
            copied.as_deref(),
            Some("docker --context colima compose up -d")
        );
    }

    impl Opened<'_> {
        fn asked(&self) -> Vec<String> {
            self.fake.asked.borrow().clone()
        }

        /// Ends the oldest action, with these containers failing.
        fn finish(&mut self, fail: &[&str]) {
            let (targets, send) = self.fake.acting.borrow_mut().remove(0);
            for target in targets {
                let failed = fail.contains(&target.name.as_str());
                let result = if failed {
                    Err(EngineError::stopped())
                } else {
                    Ok(())
                };
                send.try_send(Outcome { target, result }).unwrap();
            }
            drop(send);
            self.cx.run_until_parked();
        }

        fn show(&mut self, containers: Vec<Container>) {
            self.send.send(snapshot(containers)).unwrap();
            self.cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn pressing_twice_sends_one_command(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Stop shop-db-1");
        app.click("Stop shop-db-1");
        assert_eq!(app.asked(), ["Stop shop-db-1"]);
        assert!(
            !app.shows("Details of shop-db-1"),
            "the button is not the row"
        );
        app.finish(&[]);
        app.click("Stop shop-db-1");
        assert_eq!(app.asked().len(), 1, "until the next list");
        app.show(containers());
        app.click("Stop shop-db-1");
        assert_eq!(app.asked().len(), 2);
    }

    #[gpui_kit::test]
    fn a_projects_buttons_leave_the_nested_ones_alone(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Start 1 stopped in shop");
        assert_eq!(app.asked(), ["Start shop-admin-1"]);
        assert!(app.shows("shop is busy"));
        app.finish(&[]);
        app.show(containers());
        app.click("Stop 3 running in shop");
        let asked = "Stop shop-server-1 shop-db-1 shop-mailer-1";
        assert_eq!(app.asked()[1], asked, "the looping one too");
        app.finish(&["shop-db-1"]);
        assert!(app.shows("2 stopped, shop / db did not"));
        assert!(app.shows("Nothing is stopped in blog"));
    }

    #[gpui_kit::test]
    fn a_failed_start_says_why_until_the_next_one(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Start shop-admin-1");
        app.finish(&["shop-admin-1"]);
        assert!(app.shows("The request was stopped. Try again"));
        app.show(containers());
        let failed = |app: &mut Opened<'_>| {
            app.shell
                .read_with(app.cx, |shell, _| shell.has_failed("id-shop-admin-1"))
        };
        assert!(failed(&mut app), "a new list alone does not clear it");
        app.click("Start shop-admin-1");
        assert!(!failed(&mut app));
    }

    #[gpui_kit::test]
    fn removing_asks_first(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Remove shop-admin-1");
        assert!(app.shows("Remove shop / admin?"));
        app.press("escape");
        assert!(!app.shows("Remove shop / admin?") && app.asked().is_empty());

        app.click("Remove shop-admin-1");
        *app.fake.token.borrow_mut() = "new".into();
        app.click("Remove");
        assert_eq!(app.asked(), ["remove id-shop-admin-1 "]);
        assert!(
            app.shows("Remove shop / admin?"),
            "the plan changed, so it asks again"
        );
        app.click("Remove");
        assert_eq!(app.asked()[1], "remove id-shop-admin-1 new");
        assert!(!app.shows("Remove shop / admin?"));
    }

    #[gpui_kit::test]
    fn an_old_action_does_not_free_a_newer_one(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Stop shop-db-1");
        app.finish(&[]);
        app.show(containers());
        app.click("Stop shop-db-1");
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(3));
        app.cx.run_until_parked();
        app.click("Stop shop-db-1");
        assert_eq!(app.asked().len(), 2, "the second is still running");
    }

    impl Opened<'_> {
        fn write(&mut self, text: &str) {
            self.act(|window, cx| window.input(text, cx));
        }

        fn copied(&mut self) -> Option<String> {
            self.cx.read_from_clipboard().and_then(|item| item.text())
        }
    }

    #[gpui_kit::test]
    fn the_list_works_with_keys_alone(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        for key in ["down", "down", "enter"] {
            app.press(key);
        }
        assert!(app.shows("Details of blog-web-1"));
        app.press("down");
        app.press("down");
        assert!(app.shows("Details of shop-server-1"), "open details follow");
        app.press("cmd-shift-c");
        assert_eq!(app.copied().as_deref(), Some("id-shop-server-1"));
        app.press("cmd-r");
        app.press("cmd-r");
        assert_eq!(app.asked(), ["Restart shop-server-1"]);
        app.press("cmd-backspace");
        assert!(!app.shows("Remove shop / server?"), "it still runs");
        app.press("escape");
        assert!(!app.shows("Details of shop-server-1"));
        app.press("enter");
        app.press("enter");
        assert!(matches!(app.here(), Place::Container(tab) if tab.name == "shop / server"));
    }

    #[gpui_kit::test]
    fn folds_and_changes_areas_with_keys(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.press("down");
        app.press("left");
        assert!(!app.shows("blog-web-1"), "folded");
        app.press("right");
        assert!(app.shows("blog-web-1"));
        // Down to the container, and left to the sidebar.
        for key in ["down", "left", "down", "down", "enter"] {
            app.press(key);
        }
        assert_eq!(app.here(), project("shop"));
        app.press("left");
        assert!(!app.shows("fix_101"), "folded in the sidebar");
        for key in ["right", "right", "enter", "right"] {
            app.press(key);
        }
        assert!(app.shows("Details of shop-server-1"));
        // Open logs, the shell, the image, the port, the project, the volume, the network, then the variables.
        for _ in 0..7 {
            app.press("down");
        }
        app.press("enter");
        assert!(app.shows("Hide PASSWORD"));
    }

    fn output(app: &mut Opened<'_>, progress: Vec<ComposeProgress>) {
        let (send, _) = app.fake.composing.borrow().last().cloned().unwrap();
        for one in progress {
            send.try_send(one).unwrap();
        }
        app.cx.run_until_parked();
    }

    fn ended(result: Result<(), EngineError>) -> ComposeProgress {
        ComposeProgress::Ended(ComposeEnd {
            result,
            warnings: vec![],
        })
    }

    #[gpui_kit::test]
    fn a_project_comes_up_with_its_output(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("archive");
        app.click("Compose up");
        app.click("Compose up");
        assert_eq!(app.asked(), ["up archive"], "once");
        assert!(app.shows("Bringing archive up"));
        assert!(!app.shows("Close output"), "it goes on");
        output(
            &mut app,
            vec![ComposeProgress::Line(" Container a Started".into())],
        );
        assert!(app.shows("Log"));
        app.click("Copy output");
        assert_eq!(app.copied().as_deref(), Some(" Container a Started"));

        // It stays, also after going elsewhere.
        app.click("blog");
        assert!(!app.shows("Bringing archive up"));
        app.click("archive");
        output(&mut app, vec![ended(Ok(()))]);
        assert!(app.shows("archive is up"));
        assert!(!app.shows("Log"), "nothing in it matters any more");
        app.click("Show output");
        assert!(app.shows("Log"));
        app.click("Close output");
        assert!(!app.shows("archive is up"));

        app.click("Compose up");
        app.click("blog");
        let port = error(
            ErrorCode::StartFailed,
            "archive-web-1 did not start",
            "Port 80",
        );
        output(&mut app, vec![ended(Err(port))]);
        assert!(app.shows("archive: Compose up did not work. Open the project to see why"));
        app.click("archive");
        assert!(app.shows("archive-web-1 did not start"));
    }

    #[gpui_kit::test]
    fn an_up_can_be_cancelled(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("archive");
        app.click("Compose up");
        let (_, cancel) = app.fake.composing.borrow()[0].clone();
        assert!(!cancel.is_asked());
        app.click("Cancel");
        assert!(cancel.is_asked() && app.shows("Stopping…"));
        let stopped = error(ErrorCode::Cancelled, "archive up was cancelled", "");
        output(&mut app, vec![ended(Err(stopped))]);
        assert!(app.shows("archive up was cancelled"));
    }

    #[gpui_kit::test]
    fn a_project_that_is_down_stays_until_it_is_forgotten(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("blog-web-1");
        app.click("All projects");
        app.press("escape");
        app.click("blog");
        app.click("Compose down");
        assert!(app.shows("Take blog down?"));
        app.press("escape");
        assert!(!app.shows("Take blog down?") && app.asked().is_empty());

        app.click("Compose down");
        "new".clone_into(&mut app.fake.token.borrow_mut());
        app.click("Take blog down");
        assert!(app.shows("Take blog down?"), "it changed, so it asks again");
        app.click("Take blog down");
        assert_eq!(app.asked(), ["down blog", "down blog"]);
        assert!(app.shows("Taking blog down") && !app.shows("Take blog down?"));

        let mut left = containers();
        left.retain(|one| one.project.as_deref() != Some("blog"));
        app.show(left);
        output(&mut app, vec![ended(Ok(()))]);
        assert!(app.shows("blog is down"));
        assert!(!app.shows("blog / web was removed"), "that was asked for");
        assert_eq!(app.here(), project("blog"));
        assert!(!app.shows("Compose down") && app.shows("Compose up"));
        app.click("Forget project");
        assert_eq!(app.here(), Place::List(Filter::All));
        assert!(!app.shows("blog"));
        assert_eq!(app.asked().last().unwrap(), "forget blog");
    }

    #[gpui_kit::test]
    fn without_its_file_a_project_can_only_go_down(cx: &mut TestAppContext) {
        let fake = Fake::default();
        for known in fake.known.borrow_mut().iter_mut() {
            known.missing.clone_from(&known.compose.config_files);
        }
        let mut app = Opened::with(fake, Saved::default(), None, cx);
        app.click("blog");
        app.click("Compose up");
        assert!(app.asked().is_empty());
        app.click("Compose down");
        assert!(app.shows("Take blog down?"));
        app.press("escape");
        app.click("No project");
        assert!(!app.shows("Compose up") && !app.shows("Compose down"));
    }

    #[gpui_kit::test]
    fn a_shell_opens_only_in_what_runs(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-server-1");
        app.click("Open shell");
        app.press("cmd-t");
        let expected = "shell default shop-server-1 None";
        assert_eq!(app.asked(), [expected, expected]);
        app.press("escape");
        app.click("Start shop-admin-1");
        app.finish(&[]);
        app.click("shop-admin-1");
        assert!(!app.shows("Open shell"));
        app.press("cmd-t");
        assert_eq!(app.asked().len(), 3, "one start and two shells");
    }

    #[gpui_kit::test]
    fn without_compose_it_leads_to_the_tools(cx: &mut TestAppContext) {
        let fake = Fake::default();
        let missing = error(ErrorCode::ToolMissing, "Docker Compose was not found", "");
        *fake.no_compose.borrow_mut() = Some(missing);
        *fake.tools.borrow_mut() = tools(&[Tool::Compose], true);
        let mut app = Opened::with(fake, Saved::default(), None, cx);
        app.click("blog");
        app.click("Compose up");
        assert!(app.shows("Docker Compose was not found"));
        app.click("Open tools");
        assert!(app.shows("Docker Compose, Not installed"));
    }

    #[gpui_kit::test]
    fn the_place_survives_a_new_list(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        for key in ["down", "down", "down", "down", "down"] {
            app.press(key);
        }
        app.show(containers());
        app.press("cmd-shift-c");
        assert_eq!(app.copied().as_deref(), Some("id-shop-db-1"));
        let mut left = containers();
        left.retain(|container| container.name != "shop-db-1");
        app.show(left);
        app.press("cmd-shift-c");
        assert_eq!(
            app.copied().as_deref(),
            Some("id-shop-admin-1"),
            "the next one"
        );
    }

    #[gpui_kit::test]
    fn finds_a_container_by_name(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.press("cmd-p");
        app.write("admin");
        assert!(app.shows("Search"));
        app.press("cmd-r");
        app.press("enter");
        assert!(!app.shows("Search") && app.shows("Details of shop-admin-1"));
        assert_eq!(app.here(), project("shop"));
        assert!(app.asked().is_empty(), "nothing behind the search reacts");
    }

    #[gpui_kit::test]
    fn runs_an_action_from_the_list_of_all(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-admin-1");
        app.press("cmd-k");
        app.write("start");
        app.press("enter");
        assert_eq!(app.asked(), ["Start shop-admin-1"]);
        app.press("cmd-k");
        app.write("hide side");
        app.press("enter");
        assert!(!app.shows("Sidebar"));
        app.press("cmd-/");
        assert!(app.shows("Shortcuts"));
        app.press("escape");
        assert!(!app.shows("Shortcuts") && app.shows("Details of shop-admin-1"));
    }

    #[gpui_kit::test]
    fn removes_with_keys_alone(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-admin-1");
        app.press("cmd-backspace");
        app.press("enter");
        assert!(app.asked().is_empty(), "Cancel comes first");
        app.press("cmd-backspace");
        app.press("tab");
        app.press("enter");
        assert_eq!(app.asked(), ["remove id-shop-admin-1 "]);
    }

    impl Opened<'_> {
        /// Open log streams, by container.
        fn logs(&self) -> Vec<String> {
            let logs = self.fake.logs.borrow();
            let open = logs.iter().filter(|(_, send)| !send.is_closed());
            open.map(|(id, _)| id.clone()).collect()
        }

        fn write_log(&mut self, update: LogUpdate) {
            let send = self.fake.logs.borrow().last().unwrap().1.clone();
            send.try_send(Ok(update)).unwrap();
            self.cx.run_until_parked();
        }

        fn wait(&mut self, seconds: u64) {
            let time = std::time::Duration::from_secs(seconds);
            self.cx.executor().advance_clock(time);
            self.cx.run_until_parked();
        }

        /// The containers whose CPU is read now.
        fn read(&self) -> Vec<String> {
            let stats = self.fake.stats.borrow();
            let open = stats.iter().filter(|(_, send)| !send.is_closed());
            open.flat_map(|(ids, _)| ids.clone()).collect()
        }
    }

    #[gpui_kit::test]
    fn a_tab_follows_its_log_until_it_closes(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-server-1");
        app.press("cmd-l");
        app.shows("Logs");
        assert_eq!(app.logs(), ["id-shop-server-1"]);
        assert!(app.shows("Logs") && app.shows("Stats") && app.shows("Details"));
        app.write_log(lines(&["GET /", "\u{1b}[31mbroken\u{1b}[0m"]));
        assert!(app.shows("broken"));
        app.write_log(LogUpdate::Ended(Ended {
            exit_code: Some(1),
            ran_for: Some(std::time::Duration::from_secs(2)),
            at: None,
            restarting: true,
        }));
        assert!(app.shows("Exited 1 after 2 s, restarted"));
        app.press("ctrl-1");
        app.shows("Containers");
        assert_eq!(app.logs().len(), 1, "it goes on behind another tab");
        app.press("ctrl-2");
        app.press("cmd-w");
        app.shows("Containers");
        app.cx.run_until_parked();
        assert_eq!(app.logs().len(), 0);
    }

    #[gpui_kit::test]
    fn filters_and_copies_lines(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        app.shows("Logs");
        app.write_log(lines(&["GET /a", "POST /b", "get /c", "done"]));
        app.press("cmd-f");
        app.write("GET");
        assert!(app.shows("2 of 4") && app.shows("get /c") && !app.shows("done"));
        app.press("cmd-r");
        assert_eq!(
            app.asked(),
            ["Restart shop-server-1"],
            "shortcuts work while typing"
        );
        app.press("escape");
        assert!(app.shows("done"), "the filter is gone");
        app.act(|window, cx| {
            let from = window.find_by_label("GET /a").bounds().center();
            let to = window.find_by_label("POST /b").bounds().center();
            window.drag(from, to, cx);
        });
        app.press("cmd-c");
        assert_eq!(app.copied().as_deref(), Some("GET /a\nPOST /b\n"));
        app.click("POST /b");
        app.act(|window, cx| {
            let shift = gpui_kit::Modifiers::shift();
            window
                .within("Logs")
                .click_with_modifiers(3_usize, shift, cx);
        });
        app.press("cmd-c");
        assert_eq!(app.copied().as_deref(), Some("POST /b\nget /c\ndone\n"));
    }

    #[gpui_kit::test]
    fn panes_close_and_come_back(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        app.click("Fill the tab with Logs");
        assert!(app.shows("Logs") && !app.shows("Stats") && !app.shows("Details"));
        app.press("cmd-0");
        app.click("Close Logs");
        assert!(!app.shows("Logs") && app.shows("Stats"));
        app.press("ctrl-1");
        app.press("ctrl-2");
        assert!(!app.shows("Logs"), "a tab remembers its panes");
        app.press("cmd-l");
        assert!(app.shows("Logs"));
    }

    #[gpui_kit::test]
    fn a_lost_connection_opens_the_log_again(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        app.shows("Logs");
        app.write_log(lines(&["before"]));
        let connected = snapshot(containers());
        let since = time::OffsetDateTime::now_utc();
        let state = ProfileState::Lost { since };
        app.send
            .send(Snapshot {
                state,
                ..connected.clone()
            })
            .unwrap();
        app.cx.run_until_parked();
        assert!(app.shows("before"));
        app.send.send(connected).unwrap();
        app.cx.run_until_parked();
        app.shows("Logs");
        assert_eq!((app.fake.logs.borrow().len(), app.logs().len()), (2, 1));
        app.write_log(lines(&["before", "after"]));
        assert!(app.shows("after"));
        app.wait(1);
        assert_eq!(app.read(), ["id-shop-server-1"]);
        let streams = app.fake.stats.borrow().len();
        let connected = app.send.borrow().clone();
        let state = ProfileState::Lost { since };
        app.send
            .send(Snapshot {
                state,
                ..connected.clone()
            })
            .unwrap();
        app.cx.run_until_parked();
        app.send.send(connected).unwrap();
        app.wait(1);
        assert_eq!(
            app.fake.stats.borrow().len(),
            streams + 1,
            "even when it was short"
        );
    }

    #[gpui_kit::test]
    fn reads_only_what_is_in_view(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.wait(1);
        assert_eq!(app.read().len(), 5, "all that run: {:?}", app.read());
        app.click("shop");
        app.wait(1);
        assert_eq!(app.read(), ["id-shop-db-1", "id-shop-server-1"]);
        app.click("shop-server-1");
        let send = app.fake.stats.borrow().last().unwrap().1.clone();
        send.try_send(reading("id-shop-server-1", 12.34, 210))
            .unwrap();
        app.wait(1);
        app.click("Open logs");
        app.wait(1);
        assert_eq!(app.read(), ["id-shop-server-1"]);
        let see = |app: &mut Opened<'_>, visibility| {
            app.cx
                .simulate_window_visibility_change(app.window, visibility);
            app.wait(1);
            app.read().len()
        };
        assert_eq!(see(&mut app, gpui_kit::WindowVisibility::Hidden), 0);
        assert_eq!(see(&mut app, gpui_kit::WindowVisibility::Visible), 1);
        app.click("Close Stats");
        app.wait(1);
        assert!(app.read().is_empty());
    }

    fn volumes(filter: Filter) -> Place {
        Place::Resources(ResourceKind::Volume, filter)
    }

    #[gpui_kit::test]
    fn each_section_groups_by_project(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        app.press("cmd-2");
        assert_eq!(app.here(), volumes(Filter::All));
        for group in [
            "shop volumes",
            "fix_101 volumes",
            "Shared volumes",
            "No project volumes",
        ] {
            assert!(app.shows(group), "{group}");
        }
        assert!(
            !app.shows("blog volumes") && !app.shows("blog"),
            "it has none"
        );
        app.click("shop volumes");
        assert!(!app.shows("shop_pgdata"), "folded");
        app.click("shop");
        assert_eq!(app.here(), volumes(Filter::Project("shop".into())));
        assert!(app.shows("shop_pgdata") && !app.shows("fix_101-venv"));
        // The other sections keep the project, and the containers their tab.
        app.click("1 network");
        let networks = |project: &str| {
            Place::Resources(ResourceKind::Network, Filter::Project(project.into()))
        };
        assert_eq!(app.here(), networks("shop"));
        // Its containers are gone, and its network is not.
        app.click("left");
        assert_eq!(app.here(), networks("left"));
        app.press("cmd-1");
        assert!(matches!(app.here(), Place::Container(_)));
        app.press("cmd-[");
        app.press("cmd-[");
        assert_eq!(app.here(), networks("shop"));
        app.press("cmd-2");
        app.press("cmd-2");
        assert_eq!(app.here(), volumes(Filter::All), "a second time shows all");
    }

    #[gpui_kit::test]
    fn all_that_is_unused_can_be_ticked(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Volumes");
        for name in ["shop_pgdata", "packages"] {
            assert!(!app.shows(&format!("Select {name}")), "{name}");
        }
        for name in ["old_postgres", &UNNAMED[..12]] {
            assert!(app.shows(&format!("Select {name}")), "{name}");
        }
        assert!(!app.shows("Remove shop_pgdata"), "in use");
        for name in ["shop-venv", "shop_node_modules", "fix_101-venv"] {
            app.click(&format!("Select {name}"));
        }
        app.click("Select shop_node_modules");
        app.click("Select shop_node_modules");
        assert!(app.shows("Remove 1 in fix_101"));
        app.click("Remove 2 in shop");
        app.press("enter");
        assert!(asked(&app).is_empty(), "Cancel has the focus");
        app.click("Remove 2 in shop");
        app.click("Remove");
        assert_eq!(asked(&app), ["discard shop-venv shop_node_modules"]);
        assert!(!app.shows("shop-venv") && !app.shows("Remove 2 in shop"));
        assert!(app.shows("Remove 1 in fix_101"), "only that project's");
        app.click("Clear the selection in fix_101");
        assert!(!app.shows("Remove 1 in fix_101"));
        app.click("Select old_postgres");
        app.click("Clear the selection in shop");
        assert!(!app.shows("Remove 1 in shop"));
    }

    #[gpui_kit::test]
    fn a_row_shows_its_details_in_every_section(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Volumes");
        app.click("shop_pgdata");
        assert!(app.shows("Details of shop_pgdata"));
        assert_eq!(app.here(), volumes(Filter::All), "details are not a step");
        // They follow the keys, and close.
        app.press("up");
        assert!(!app.shows("Details of shop_pgdata"));
        app.press("down");
        assert!(app.shows("Details of shop_pgdata"));
        app.press("escape");
        assert!(!app.shows("Details of shop_pgdata"));
        app.press("enter");
        assert!(app.shows("Details of shop_pgdata"));
        app.click("Images");
        assert!(!app.shows("Details of shop_pgdata"));
        app.click("server:dev");
        app.click("fix_101 / server");
        assert!(app.shows("Details of shop-wt-fix_101_0123abcd-server-1"));
        // It keeps the project, and a second time shows all.
        app.press("cmd-4");
        app.press("cmd-4");
        app.click("left_default");
        assert!(app.shows("Details of left_default"));
    }

    #[gpui_kit::test]
    fn cleanup_is_about_the_open_section(cx: &mut TestAppContext) {
        let fake = Fake::default();
        // Only a stopped container uses it, and that needs it to start again.
        let mut all = fake.resources.borrow().clone();
        let networks = all.get_mut(&ResourceKind::Network).unwrap();
        networks[1].status = engine::ResourceStatus::Unused;
        fake.resources.replace(all);
        let mut app = Opened::with(fake, Saved::default(), None, cx);
        for (key, section, safe, never) in [
            (
                "cmd-1",
                "containers",
                "container shop / admin",
                "container shop / db",
            ),
            ("cmd-2", "volumes", "volume shop-venv", "volume shop_pgdata"),
            ("cmd-3", "images", "image tools:1", "image server:dev"),
            (
                "cmd-4",
                "networks",
                "network left_default",
                "network shop_default",
            ),
        ] {
            app.press(key);
            app.click(&format!("Clean up {}", section));
            assert!(app.shows(&format!("Clean up {safe}")), "{safe}");
            assert!(!app.shows(&format!("Clean up {never}")), "{never}");
            for other in [
                "container shop / admin",
                "volume shop-venv",
                "image tools:1",
            ] {
                let shown = app.shows(&format!("Clean up {other}"));
                assert_eq!(shown, other == safe, "{other} in {section}");
            }
            app.press("enter");
            assert!(!app.shows("Select all"), "Cancel has the focus");
        }
        assert!(asked(&app).is_empty());
    }

    #[gpui_kit::test]
    fn cleanup_removes_only_what_was_ticked(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Volumes");
        app.click("Clean up volumes");
        app.click("Remove…");
        assert!(app.shows("Remove…"), "nothing is ticked");
        app.click("Select all");
        assert!(app.shows("Remove 4…"), "not what looks like a database");
        app.click("Clear all");
        app.click("Select all volumes");
        app.click("Clean up volume shop-venv");
        app.click("Clean up volume old_postgres");
        app.click("Remove 4…");
        assert!(app.shows("Remove 4"));
        app.press("enter");
        assert!(!app.shows("Remove 4"), "the focus was on Cancel");
        assert!(asked(&app).is_empty());
        app.click("Clean up volumes");
        app.click("Select all");
        app.click("Clean up volume shop-venv");
        app.click("Clean up volume old_postgres");
        app.click("Remove 4…");
        app.click("Remove 4");
        let expected =
            format!("discard {UNNAMED} fix_101-venv old_postgres shop_node_modules with data");
        assert_eq!(asked(&app), [expected]);
        assert!(!app.shows("Remove 4") && !app.shows("Select all"));
        assert!(app.shows("shop-venv"));
    }

    #[gpui_kit::test]
    fn a_cleaned_up_project_leaves_the_list(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("archive");
        app.click("Clean up containers");
        app.click("Clean up container archive / web");
        app.click("Clean up container shop / admin");
        app.click("Remove 2…");
        app.click("Remove 2");
        // Docker did not tell yet, and forgetting it now would not last.
        assert!(!asked(&app).contains(&"forget archive".to_owned()));
        let mut left = containers();
        left.retain(|one| one.name != "archive-web-1");
        app.show(left.clone());
        assert!(asked(&app).contains(&"forget archive".to_owned()));
        assert!(!app.shows("archive"));
        assert_eq!(app.here(), Place::List(Filter::All));
        left.retain(|one| one.name != "shop-admin-1");
        app.show(left);
        assert!(app.shows("shop"), "it has more containers");
        assert!(!asked(&app).contains(&"forget shop".to_owned()));
    }

    #[gpui_kit::test]
    fn cleanup_clears_projects_that_are_empty(cx: &mut TestAppContext) {
        let fake = Fake::default();
        for name in ["old-shop", "older-shop"] {
            fake.known.borrow_mut().push(known_project(name));
        }
        let mut app = Opened::with(fake, Saved::default(), None, cx);
        assert!(app.shows("old-shop") && app.shows("older-shop"));
        app.click("Clean up containers");
        assert!(!app.shows("Clean up project shop"), "it has containers");
        app.click("Clean up project old-shop");
        app.click("Remove 1…");
        app.click("Remove 1");
        assert_eq!(asked(&app), ["forget old-shop"]);
        assert!(!app.shows("old-shop") && app.shows("older-shop"));
    }

    #[gpui_kit::test]
    fn cleanup_asks_again_when_something_changed(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Images");
        app.click("Clean up images");
        app.click("Clean up image tools:1");
        app.click("Remove 1…");
        app.fake.token.replace("new".into());
        app.click("Remove 1");
        assert!(app.shows("Remove 1"), "it asks again");
        app.press("enter");
        assert!(!app.shows("Remove 1"), "the focus was on Cancel");
        assert_eq!(asked(&app).len(), 1);
        assert_eq!(app.fake.resources.borrow()[&ResourceKind::Image].len(), 2);
    }

    #[gpui_kit::test]
    fn a_volume_with_data_asks_once(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Volumes");
        app.click("Remove old_postgres");
        app.press("enter");
        assert!(asked(&app).is_empty(), "Cancel has the focus");
        app.click("Remove old_postgres");
        app.click("Remove");
        assert_eq!(asked(&app), ["discard old_postgres with data"]);
        assert!(!app.shows("old_postgres"));
    }

    #[gpui_kit::test]
    fn a_changed_plan_is_shown_again(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Images");
        app.click("Remove tools:1");
        app.fake.token.replace("new".into());
        app.click("Remove");
        assert!(app.shows("Remove tools:1?"), "it asks again");
        app.press("enter");
        assert!(!app.shows("Remove tools:1?"));
        assert_eq!(asked(&app).len(), 1, "the focus was on Cancel");
        assert!(app.shows("tools:1"));
    }

    #[gpui_kit::test]
    fn links_lead_from_containers_and_back(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-server-1");
        app.click("server:dev");
        let images = Place::Resources(ResourceKind::Image, Filter::Shared);
        assert_eq!(app.here(), images);
        // Its details have links to them too.
        assert!(app.shows("Details of server:dev"));
        app.press("escape");
        app.click("server:dev is used by 2 containers");
        assert!(app.shows("Used by 2 containers"));
        app.click("fix_101 / server");
        assert_eq!(app.here(), project("shop-wt-fix_101_0123abcd"));
        assert!(app.shows("Details of shop-wt-fix_101_0123abcd-server-1"));

        app.press("cmd-1");
        app.click("shop-server-1");
        app.click("shop_default");
        app.click("shop_default is used by shop / server");
        assert_eq!(app.here(), project("shop"));
        assert!(app.shows("Details of shop-server-1"));
        // Search finds them too.
        app.press("cmd-p");
        app.write("tools:latest");
        app.press("enter");
        let images = Place::Resources(ResourceKind::Image, Filter::NoProject);
        assert_eq!(app.here(), images);
        assert!(asked(&app).is_empty());
    }

    #[gpui_kit::test]
    fn the_keys_select_and_remove(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.press("cmd-2");
        // The header of shop, and its first volume.
        app.press("down");
        app.press("down");
        app.press("space");
        assert!(app.shows("Remove 1 in shop"), "one with data, by hand");
        app.press("space");
        assert!(!app.shows("Remove 1 in shop"));
        app.press("down");
        app.press("space");
        assert!(app.shows("Remove 1 in shop"));
        app.press("cmd-backspace");
        assert!(app.shows("Remove shop-venv?"));
        app.press("escape");
        app.press("space");
        assert!(!app.shows("Remove 1 in shop"));
        app.press("cmd-k");
        app.write("Select all 2");
        app.press("enter");
        assert!(app.shows("Remove 2 in shop"), "without the database");
        assert!(asked(&app).is_empty());
    }

    #[gpui_kit::test]
    fn a_change_in_docker_is_read(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("Volumes");
        app.click("Select shop-venv");
        let listed = app.fake.listed.get();
        // The same again is no reason to read.
        app.send.send(snapshot(containers())).unwrap();
        app.cx.run_until_parked();
        assert_eq!(app.fake.listed.get(), listed);

        let used = resource(
            ResourceKind::Volume,
            "shop-venv",
            "shop",
            ResourceStatus::InUse,
            &["shop-db-1"],
        );
        app.fake
            .resources
            .borrow_mut()
            .insert(ResourceKind::Volume, vec![used]);
        let new = Snapshot {
            resource_changes: 1,
            ..snapshot(containers())
        };
        app.send.send(new).unwrap();
        app.cx.run_until_parked();
        assert_eq!(app.fake.listed.get(), listed + 1);
        assert!(!app.shows("Remove 1 in shop"), "it is in use now");
        assert!(!app.shows("old_postgres"));

        // Of another profile nothing is known yet.
        app.fake.resources.borrow_mut().clear();
        app.click("Colima default, Running");
        app.click("sandbox, Stopped");
        assert!(!app.shows("shop-venv"));
    }

    #[gpui_kit::test]
    fn disk_use_leads_to_what_can_go(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.press("cmd-k");
        app.write("Disk use");
        app.press("enter");
        assert_eq!(app.here(), Place::Colima);
        assert_eq!(app.fake.counted.get(), 1);
        assert!(app.shows("Disk, 57.4 GB of 100 GB"));
        assert!(app.shows("Containers, 4.8 GB, 9 containers, 4 stopped"));
        app.click("Copy the command that clears the build cache");
        let copied = app.copied();
        assert_eq!(
            copied.as_deref(),
            Some("docker --context colima builder prune")
        );
        app.click("Refresh");
        assert_eq!(app.fake.counted.get(), 2);

        app.click("Review volumes");
        assert_eq!(app.here(), volumes(Filter::Removable));
        for name in ["shop-venv", "shop_node_modules", "fix_101-venv"] {
            assert!(app.shows(name), "{name}");
        }
        for name in ["old_postgres", "shop_pgdata", "packages", &UNNAMED[..12]] {
            assert!(!app.shows(name), "{name}");
        }
        assert!(!app.shows("No project volumes"), "nothing there can go");
        app.press("cmd-3");
        let images = Place::Resources(ResourceKind::Image, Filter::All);
        assert_eq!(app.here(), images, "only for volumes");
        app.press("cmd-[");
        assert_eq!(app.here(), volumes(Filter::Removable));
        app.click("Show all");
        assert_eq!(app.here(), volumes(Filter::All));
        assert!(app.shows("old_postgres"));
        assert!(asked(&app).is_empty());
    }

    #[gpui_kit::test]
    fn a_stopped_profile_shows_only_the_size_of_its_disk(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        state(&mut app, "default", ProfileState::Stopped);
        app.click("Settings");
        assert!(app.shows("Disk, 100 GB"));
        assert!(!app.shows("Refresh"));
        assert_eq!(app.fake.counted.get(), 0);
        state(&mut app, "default", ProfileState::Connected);
        assert!(app.shows("Disk, 57.4 GB of 100 GB"), "read once it runs");
    }

    #[gpui_kit::test]
    fn space_is_a_letter_in_a_text_field(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        app.shows("Logs");
        app.write_log(lines(&["one two", "onetwo", "three"]));
        app.press("cmd-f");
        app.write("one");
        app.press("space");
        app.write("two");
        assert!(app.shows("1 of 3"));
    }

    /// 10,000 lines a second for a minute, as batches of 50 ms.
    #[gpui_kit::test]
    fn a_busy_log_stays_small_and_quick(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.open("shop-server-1");
        app.shows("Logs");
        let texts: Vec<String> = (0..500)
            .map(|n| {
                format!(
                    "\u{1b}[32mINFO\u{1b}[0m request {n} took {} ms, status 200",
                    n * 7 % 90
                )
            })
            .collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let mut times: Vec<std::time::Duration> = Vec::new();
        for _ in 0..1200 {
            let start = std::time::Instant::now();
            app.write_log(lines(&texts));
            app.act(|_, _| ());
            times.push(start.elapsed());
        }
        times.sort();
        println!("median {:?}, slowest {:?}", times[600], times[1199]);
        app.press("cmd-f");
        app.write("request 499 ");
        assert!(app.shows("100 of 50000"));
        assert!(
            times[600] < std::time::Duration::from_millis(100),
            "{:?}",
            times[600]
        );
    }
}
