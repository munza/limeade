//! The details of a volume, an image or a network, at the right of its list.

use engine::{Container, Owner, Resource, ResourceKind};
use gpui_kit::{
    AnyElement, Context, Div, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use super::{
    Shell,
    details::{field, value},
    keyboard::Spot,
    resources::{section_icon, status_word},
};
use crate::{
    nav::{Filter, Place},
    theme::Tokens,
    when,
    widgets::{badge, link, tight_ring},
};

impl Shell {
    /// The one whose details are open.
    pub(super) fn detailed_resource(&self) -> Option<&Resource> {
        let kind = self.section().filter(|_| self.shows_list())?;
        self.resource(kind, self.resources.detailed()?)
    }

    /// Where the keys stop in its details.
    pub(super) fn resource_spots(resource: &Resource) -> Vec<Spot> {
        let project = matches!(resource.owner, Owner::Project(_));
        let users = resource.used_by.iter();
        let users = users.map(|user| Spot::User(user.id.clone()));
        project
            .then_some(Spot::ToProject)
            .into_iter()
            .chain(users)
            .collect()
    }

    /// To its containers, or to what else it left behind.
    pub(super) fn go_to_owner(&mut self, resource: &Resource, cx: &mut Context<'_, Self>) {
        let filter = Filter::of(&resource.owner);
        let containers = self
            .projects
            .iter()
            .any(|one| one.total > 0 && filter.shows(one.name.as_deref()));
        self.go(
            if containers {
                Place::List(filter)
            } else {
                Place::Resources(resource.kind, filter)
            },
            cx,
        );
    }

    pub(super) fn render_resource_details(
        &self,
        resource: &Resource,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let kind = resource.kind;
        let mono = |text: String| {
            div()
                .font_family(tokens.mono_font.clone())
                .text_size(tokens.mono_size)
                .child(text)
        };
        let status = badge(status_word(resource.status), &tokens)
            .when(resource.status.may_hold_data(), |badge| {
                badge.bg(tokens.warn_bg).text_color(tokens.warn)
            });
        let mut fields = vec![field("Status", &tokens).child(value().flex().child(status))];
        let size = self.size_text(resource);
        if !size.is_empty() {
            fields.push(field("Size", &tokens).child(value().child(size)));
        }
        let of = resource.clone();
        let owner = match &resource.owner {
            Owner::Project(name) => tight_ring(
                link("project", name.clone(), cx),
                self.cursor.is_at(&Spot::ToProject),
                &tokens,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.go_to_owner(&of, cx)))
            .into_any_element(),
            other => div().child(self.owner_label(other)).into_any_element(),
        };
        fields.push(field("Project", &tokens).child(value().flex().child(owner)));
        if let Some(at) = resource.created_at {
            let ago = format!("{} ago", when::since(at));
            fields.push(field("Created", &tokens).child(value().child(ago)));
        }
        let users: Vec<Div> = resource
            .used_by
            .iter()
            .enumerate()
            .map(|(index, user)| {
                let container = self.container(&user.id);
                let name = container.map_or_else(|| user.name.clone(), |one| self.title(one));
                let id = user.id.clone();
                let to = tight_ring(
                    link(("user", index), name, cx),
                    self.cursor.is_at(&Spot::User(user.id.clone())),
                    &tokens,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.show_container(&id, cx)));
                let paths = container.map(|one| mounted_at(one, resource));
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(8.))
                    .children(container.map(|one| self.mark(one, &tokens)))
                    .child(to)
                    .children(
                        paths
                            .into_iter()
                            .flatten()
                            .map(|path| mono(format!("→ {path}")).text_color(tokens.ink3)),
                    )
            })
            .collect();
        let users = if users.is_empty() {
            value().text_color(tokens.ink3).child("Nothing")
        } else {
            value().flex().flex_col().gap(px(4.)).children(users)
        };
        fields.push(field("Used by", &tokens).child(users));
        if !resource.tags.is_empty() {
            let names = resource.tags.iter().cloned().map(mono);
            let names = value().flex().flex_col().gap(px(4.)).children(names);
            fields.push(field("Names", &tokens).child(names));
        }
        if !resource.subnets.is_empty() {
            let subnets = value().children(resource.subnets.iter().cloned().map(mono));
            fields.push(field("Subnet", &tokens).child(subnets));
        }
        if let Some(driver) = resource.driver.as_ref().filter(|driver| !driver.is_empty()) {
            fields.push(field("Driver", &tokens).child(value().child(driver.clone())));
        }
        if let Some(folder) = resource.folder.as_ref().filter(|folder| !folder.is_empty()) {
            fields.push(field("Folder", &tokens).child(value().child(mono(folder.clone()))));
        }
        if resource.id != resource.name {
            fields.push(field("ID", &tokens).child(value().child(mono(resource.id.clone()))));
        }
        let more = match kind {
            ResourceKind::Volume if resource.status.may_hold_data() => {
                Some("It may hold data, which cannot be brought back.")
            }
            _ => None,
        };
        fields.extend(more.map(|more| div().text_color(tokens.ink3).child(more)));
        let tools = div().flex_none().child(self.render_remove(resource, cx));
        self.side(
            (resource.name.clone(), resource.name.clone()),
            section_icon(Some(kind))
                .text_color(tokens.ink3)
                .into_any_element(),
            Some(tools.into_any_element()),
            window,
            cx,
        )
        .child(
            div()
                .id("fields")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(12.))
                .pb(px(12.))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(7.))
                .children(fields),
        )
        .into_any_element()
    }
}

/// Where a container sees this volume.
fn mounted_at(container: &Container, resource: &Resource) -> Vec<String> {
    let mounts = container.mounts.iter();
    let own = mounts.filter(|mount| {
        resource.kind == ResourceKind::Volume && mount.name.as_ref() == Some(&resource.id)
    });
    own.map(|mount| mount.destination.clone()).collect()
}
