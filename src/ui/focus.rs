use crate::app::ids;
use iced::Rectangle;
use iced::advanced::widget::operation::focusable::{Count, Focusable, count};
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, Scrollable};
use iced::advanced::widget::operation::{Outcome, scope, then};
use iced::advanced::widget::{Id, Operation};
use iced::widget::selector::Candidate;
use iced::{Vector, widget};

const MARGIN: f32 = 8.0;

pub fn typing(candidate: Candidate<'_>) -> Option<()> {
    match candidate {
        Candidate::Focusable { state, .. } if state.is_focused() => Some(()),
        _ => None,
    }
}

struct Step {
    target: usize,
    current: usize,
    found: Option<Rectangle>,
}

impl Step {
    fn new(count: Count, forward: bool) -> Self {
        let last = count.total.saturating_sub(1);
        Self {
            target: match (count.focused, forward) {
                (None, true) => 0,
                (None, false) | (Some(0), false) => last,
                (Some(focused), true) if focused >= last => 0,
                (Some(focused), true) => focused + 1,
                (Some(focused), false) => focused - 1,
            },
            current: 0,
            found: None,
        }
    }
}

impl<T: Send + 'static> Operation<T> for Step {
    fn focusable(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if self.current == self.target {
            state.focus();
            self.found = Some(bounds);
        } else {
            state.unfocus();
        }
        self.current += 1;
    }

    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn finish(&self) -> Outcome<T> {
        match self.found {
            Some(bounds) => Outcome::Chain(Box::new(Reveal(bounds))),
            None => Outcome::None,
        }
    }
}

struct Reveal(Rectangle);

impl<T> Operation<T> for Reveal {
    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        let wanted = self.0;
        if !wanted.is_within(&content_bounds) {
            return;
        }
        let top = wanted.y - MARGIN - translation.y - bounds.y;
        let bottom = wanted.y + wanted.height + MARGIN - translation.y - bounds.y - bounds.height;
        let y = if top < 0.0 {
            top
        } else if bottom > 0.0 {
            bottom.min(top)
        } else {
            return;
        };
        state.scroll_by(AbsoluteOffset { x: 0.0, y }, bounds, content_bounds);
    }

    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }
}

pub fn step<T: Send + 'static>(forward: bool) -> Box<dyn Operation<T>> {
    let layer: widget::Id = ids::dialog_layer();
    if forward {
        Box::new(scope(layer, then(count(), |count| Step::new(count, true))))
    } else {
        Box::new(scope(layer, then(count(), |count| Step::new(count, false))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::{column, container, text_input};
    use iced::{Font, Pixels, Size};
    use iced_test::core::renderer::Headless;
    use iced_test::runtime::user_interface::{Cache, UserInterface};

    struct Seen(Vec<bool>);

    impl Operation for Seen {
        fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
            self.0.push(state.is_focused());
        }

        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
    }

    #[test]
    fn the_focus_stays_in_the_dialog_and_wraps() {
        let mut renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            Font::DEFAULT,
            Pixels(14.0),
            Some("tiny-skia"),
        ))
        .unwrap();
        let field = || text_input("", "");
        let view: iced::Element<'_, ()> = column![
            field(),
            container(column![field(), field(), field()]).id(ids::dialog_layer()),
            field(),
        ]
        .into();
        let mut interface = UserInterface::<(), iced::Theme, _>::build(
            view,
            Size::new(300.0, 300.0),
            Cache::new(),
            &mut renderer,
        );
        for (forward, wanted) in [
            (true, 1),
            (true, 2),
            (true, 3),
            (true, 1),
            (false, 3),
            (false, 2),
        ] {
            let mut operation = step::<()>(forward);
            interface.operate(&renderer, operation.as_mut());
            let mut outcome = operation.finish();
            while let Outcome::Chain(mut next) = outcome {
                interface.operate(&renderer, next.as_mut());
                outcome = next.finish();
            }
            let mut seen = Seen(Vec::new());
            interface.operate(&renderer, &mut seen);
            let focused: Vec<usize> = (0..seen.0.len()).filter(|index| seen.0[*index]).collect();
            assert_eq!(focused, [wanted]);
        }
    }
}
