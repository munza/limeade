use gpui_kit::{
    AppContext, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, accesskit::Role, assets,
    base::TestSupportExt, component::IconName, div, prelude::FluentBuilder, px,
};

use super::{
    Shell,
    resources::{section_icon, section_name},
    sidebar::move_window,
};
use crate::{
    actions::{GoBack, GoForward, ToggleSidebar, labelled},
    layout,
    layout::sized,
    nav::{Place, Tab},
    theme::Tokens,
    widgets::{Control, icon, icon_button, status_mark},
};

/// A tab on its way to another place in the bar.
#[derive(Clone)]
struct DraggedTab(Tab);

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let tokens = Tokens::of(cx);
        div()
            .px(px(11.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(tokens.raise)
            .text_color(tokens.ink)
            .text_size(tokens.ui_size)
            .child(self.0.name.clone())
    }
}

impl Shell {
    pub(super) fn close_colima(&mut self, cx: &mut Context<'_, Self>) {
        let filter = self.nav.open().filter.clone();
        self.go(self.list_place(filter), cx);
    }

    pub(super) fn render_tabs(&self, cx: &mut Context<'_, Self>) -> impl IntoElement + use<> {
        let hidden = self.saved.sidebar_hidden;
        let can_back = self.nav.can_go_back(self.exists());
        let can_forward = self.nav.can_go_forward(self.exists());
        let open = self.nav.open();
        let colima_on = self.nav.is_at_colima();
        let section = self.section();
        let list_on = open.active.is_none() || section.is_some();
        let name = section_name(section);
        let current = self
            .nav
            .active_tab()
            .and_then(|tab| self.container(&tab.id))
            .cloned();

        let mut tabs = Vec::new();
        // The page about Colima is not a place among the tabs, so it has the bar for itself.
        if !colima_on {
            tabs.push(
                Self::render_tab(0, name, list_on, cx)
                    .child(section_icon(section))
                    .child(name)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let filter = this.nav.open().filter.clone();
                        this.go(this.list_place(filter), cx);
                    }))
                    .into_any_element(),
            );
        }
        // Each section has a bar of its own, and only containers open in tabs.
        let shown = open.tabs.iter().filter(|_| section.is_none() && !colima_on);
        for (index, tab) in shown.enumerate() {
            tabs.push(self.render_container_tab(index, tab, cx).into_any_element());
        }
        if colima_on {
            let name = format!("Colima {}", self.nav.profile());
            let close = icon_button("close-colima", IconName::Close, "Close tab", true, cx)
                .size(px(18.))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_colima(cx);
                }));
            tabs.push(
                Self::render_tab(open.tabs.len() + 1, &name, true, cx)
                    .child(icon(assets::IconName::Mountain))
                    .child(name)
                    .child(close)
                    .into_any_element(),
            );
        }

        div()
            .id("bar")
            .h(px(layout::BAR))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(if hidden { layout::TRAFFIC_LIGHTS } else { 8. }))
            .pr(px(10.))
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                move_window(event, window)
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(hidden, |buttons| {
                        buttons.child(
                            icon_button(
                                "show-sidebar",
                                IconName::PanelLeft,
                                labelled("Show sidebar", &ToggleSidebar),
                                true,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                        )
                    })
                    .child(
                        icon_button(
                            "back",
                            IconName::ArrowLeft,
                            labelled("Back", &GoBack),
                            can_back,
                            cx,
                        )
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(GoBack), cx)),
                    )
                    .child(
                        icon_button(
                            "forward",
                            IconName::ArrowRight,
                            labelled("Forward", &GoForward),
                            can_forward,
                            cx,
                        )
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(GoForward), cx)),
                    ),
            )
            .child(
                div()
                    .id("tabs")
                    .role(Role::TabList)
                    .flex()
                    .gap(px(3.))
                    .min_w_0()
                    .overflow_x_scroll()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(tabs),
            )
            .child(
                div()
                    .ml_auto()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(current.map(|container| self.row_tools(&container, cx)))
                    .when(!colima_on && self.is_readable(), |tools| {
                        tools.child(
                            icon_button(
                                "clean-up",
                                assets::IconName::BrushCleaning,
                                self.cleanup_name(),
                                self.is_connected(),
                                cx,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.ask_cleanup(window, cx);
                                },
                            )),
                        )
                    }),
            )
    }

    fn render_tab(index: usize, name: &str, on: bool, cx: &mut Context<'_, Self>) -> Control {
        let tokens = Tokens::of(cx);
        div()
            .id(("tab", index))
            .test_support()
            .role(Role::Tab)
            .aria_label(SharedString::from(name.to_owned()))
            .aria_selected(on)
            .group("tab")
            .relative()
            .flex_none()
            .max_w(px(240.))
            .h(sized(30.))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(11.))
            .rounded(px(8.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .text_color(tokens.ink2)
            .map(|tab| {
                if on {
                    tab.bg(tokens.raise)
                        .border_color(tokens.line)
                        .text_color(tokens.ink)
                } else {
                    tab.hover(move |style| style.bg(tokens.hover))
                }
            })
    }

    fn render_container_tab(
        &self,
        index: usize,
        tab: &Tab,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement + use<> {
        let tokens = Tokens::of(cx);
        let on = self.nav.open().active.as_ref() == Some(&tab.id);
        let mark = self
            .container(&tab.id)
            .map(|found| status_mark(found.status(), &tokens));
        // Short of space, the project's name is cut and the container's is not.
        let (project, own) = match tab.name.split_once(" / ") {
            Some((project, own)) => (Some(project.to_owned()), own.to_owned()),
            None => (None, tab.name.clone()),
        };
        let close = {
            let id = tab.id.clone();
            icon_button(
                ("close-tab", index),
                IconName::Close,
                "Close tab (⌘W)",
                true,
                cx,
            )
            .size(px(18.))
            .absolute()
            .left(px(6.))
            .bg(tokens.raise)
            .invisible()
            .group_hover("tab", |style| style.visible())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.nav.close(&id);
                this.moved(cx);
            }))
        };
        let place = Place::Container(tab.clone());
        Self::render_tab(index + 1, &tab.name, on, cx)
            .children(mark)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .children(project.map(|project| {
                        div().flex().min_w_0().text_color(tokens.ink3).children([
                            div().min_w_0().truncate().child(project),
                            div().flex_none().child("\u{a0}/\u{a0}"),
                        ])
                    }))
                    .child(div().flex_none().child(own)),
            )
            .child(close)
            .on_click(cx.listener(move |this, _, _, cx| this.go(place.clone(), cx)))
            .on_drag(DraggedTab(tab.clone()), |dragged, _, _, cx| {
                let dragged = dragged.clone();
                cx.new(|_| dragged)
            })
            .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(tokens.line))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                this.nav.move_tab(&dragged.0.id, index);
                this.moved(cx);
            }))
    }
}
