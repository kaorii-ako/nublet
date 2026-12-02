//! A window onto content laid out at its full size. The island morphs its width and height on
//! springs while its content keeps its final layout, centered and clipped, just as the Clutter
//! actor in the GNOME version clips its fixed-size children (`clip_to_allocation`).

use cosmic::iced::advanced::layout::{self, Layout};
use cosmic::iced::advanced::renderer::{self, Renderer as _};
use cosmic::iced::advanced::widget::{tree, Operation, Tree};
use cosmic::iced::advanced::{mouse, Clipboard, Shell, Widget};
use cosmic::iced::{Event, Length, Point, Rectangle, Size, Vector};
use cosmic::{Element, Renderer, Theme};

pub struct Reveal<'a, Message> {
    content: Element<'a, Message>,
    /// The window's size.
    size: Size,
    /// The content's size; it is centered horizontally and pinned to the top.
    inner: Size,
}

pub fn reveal<'a, Message>(content: impl Into<Element<'a, Message>>, size: Size, inner: Size) -> Reveal<'a, Message> {
    Reveal { content: content.into(), size, inner }
}

impl<Message> Reveal<'_, Message> {
    fn offset(&self) -> Vector {
        Vector::new(((self.size.width - self.inner.width) / 2.0).round(), 0.0)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Reveal<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size.width), Length::Fixed(self.size.height))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::stateless()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, _limits: &layout::Limits) -> layout::Node {
        let limits = layout::Limits::new(Size::ZERO, self.inner);
        let child = self.content.as_widget_mut().layout(&mut tree.children[0], renderer, &limits);
        let offset = self.offset();
        layout::Node::with_children(self.size, vec![child.move_to(Point::new(offset.x, offset.y))])
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else { return };
        let child = layout.children().next().unwrap();
        renderer.with_layer(clip, |renderer| {
            self.content.as_widget().draw(&tree.children[0], renderer, theme, style, child, cursor, &clip);
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        // Nothing outside the window is clickable.
        let cursor = if cursor.is_over(bounds) { cursor } else { mouse::Cursor::Unavailable };
        let clip = bounds.intersection(viewport).unwrap_or(bounds);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().unwrap(),
            cursor,
            renderer,
            clipboard,
            shell,
            &clip,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        self.content.as_widget().mouse_interaction(&tree.children[0], layout.children().next().unwrap(), cursor, viewport, renderer)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout.children().next().unwrap(), renderer, operation);
    }
}

impl<'a, Message: 'a> From<Reveal<'a, Message>> for Element<'a, Message> {
    fn from(reveal: Reveal<'a, Message>) -> Self {
        Element::new(reveal)
    }
}
