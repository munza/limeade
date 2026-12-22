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
    use engine::{ContainerState, Snapshot};
    use gpui_kit::{
        AnyWindowHandle, App, AppContext, Entity, TestAppContext, Window, point, px, size,
        test::{TestQueryExt, TestWindowExt},
    };
    use tokio::sync::watch;

    use crate::common::{container, containers, open, snapshot};

    struct Opened<'a> {
        window: AnyWindowHandle,
        shell: Entity<Shell>,
        send: watch::Sender<Snapshot>,
        cx: &'a mut TestAppContext,
    }

    impl<'a> Opened<'a> {
        fn new(saved: Saved, path: Option<PathBuf>, cx: &'a mut TestAppContext) -> Self {
            let (send, receive) = watch::channel(snapshot(containers()));
            let opening = cx.update(|cx| open(size(px(1000.), px(700.)), saved, path, receive, cx));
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
}
