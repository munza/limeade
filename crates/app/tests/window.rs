//! Uses the window as a person would: clicks, drags and keys.

#[cfg(test)]
mod common;

#[cfg(test)]
mod window {
    use std::path::PathBuf;

    use colima_gui::{
        nav::{Filter, Place},
        saved::Saved,
        shell::Shell,
    };
    use engine::{Container, ContainerState, EngineError, Outcome, Snapshot};
    use gpui_kit::{
        AnyWindowHandle, App, AppContext, Entity, TestAppContext, Window, point, px, size,
        test::{TestQueryExt, TestWindowExt},
    };
    use tokio::sync::watch;

    use crate::common::{Fake, container, containers, open, snapshot};

    struct Opened<'a> {
        window: AnyWindowHandle,
        shell: Entity<Shell>,
        send: watch::Sender<Snapshot>,
        fake: Fake,
        cx: &'a mut TestAppContext,
    }

    impl<'a> Opened<'a> {
        fn new(saved: Saved, path: Option<PathBuf>, cx: &'a mut TestAppContext) -> Self {
            let (send, receive) = watch::channel(snapshot(containers()));
            let fake = Fake::default();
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
                let center = window.find_by_label(label).bounds().center();
                window.drag(center, center, cx);
            });
        }

        /// Opens a container's tab.
        fn open(&mut self, label: &str) {
            self.click(label);
            self.click("Open in a tab");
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

    #[gpui_kit::test]
    fn a_double_click_opens_the_tab(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        let id = gpui_kit::ElementId::Name("row-id-shop-db-1".into());
        app.act(|window, cx| window.double_click(id, cx));
        assert!(matches!(app.here(), Place::Container(tab) if tab.name == "shop / db"));
    }

    #[gpui_kit::test]
    fn one_environment_value_shows_at_a_time(cx: &mut TestAppContext) {
        let mut app = Opened::new(Saved::default(), None, cx);
        app.click("shop-server-1");
        app.click("Show PASSWORD");
        assert!(app.shows("Hide PASSWORD") && app.shows("Show PORT"));
        app.click("Show PORT");
        assert!(app.shows("Show PASSWORD") && app.shows("Hide PORT"));
        app.click("shop-db-1");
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
        // Open in a tab, the port, the project and then the variables.
        for key in ["down", "down", "down", "enter"] {
            app.press(key);
        }
        assert!(app.shows("Hide PASSWORD"));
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
}
