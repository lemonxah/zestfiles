use crate::app::ids;
use iced::Rectangle;
use iced::Vector;
use iced::advanced::widget::operation::focusable::Focusable;
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, Scrollable};
use iced::advanced::widget::operation::text_input::TextInput;
use iced::advanced::widget::operation::{Outcome, scope};
use iced::advanced::widget::{Id, Operation};
use iced::widget::selector::Candidate;

const MARGIN: f32 = 8.0;

pub fn typing() -> impl FnMut(Candidate<'_>) -> Option<()> {
    let mut field = false;
    move |candidate| {
        let typing = match &candidate {
            Candidate::Focusable { state, .. } => field && state.is_focused(),
            _ => false,
        };
        field = matches!(candidate, Candidate::TextInput { .. });
        typing.then_some(())
    }
}

pub fn risky() -> Id {
    Id::new("risky")
}

pub fn here() -> Id {
    Id::new("here")
}

pub fn group() -> Id {
    Id::new("group")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Up,
    Down,
    Left,
    Right,
    First,
    Last,
}

#[derive(Clone, Copy)]
struct Stop {
    bounds: Rectangle,
    focused: bool,
    field: bool,
    risky: bool,
    here: bool,
    group: Option<usize>,
}

#[derive(Default)]
pub struct Survey {
    stops: Vec<Stop>,
    groups: usize,
    group: Option<usize>,
    entering: bool,
    field: bool,
    choose: Option<fn(&Survey) -> Option<usize>>,
}

impl Survey {
    pub fn then(choose: fn(&Survey) -> Option<usize>) -> Self {
        Self {
            choose: Some(choose),
            ..Self::default()
        }
    }

    fn focused(&self) -> Option<usize> {
        self.stops.iter().position(|stop| stop.focused)
    }

    pub fn has_focus(&self) -> bool {
        self.focused().is_some()
    }

    pub fn is_typing(&self) -> bool {
        self.focused().is_some_and(|index| self.stops[index].field)
    }

    fn entrance(&self, index: usize) -> bool {
        let stop = &self.stops[index];
        let Some(group) = stop.group else {
            return true;
        };
        let mut members = (0..self.stops.len()).filter(|at| self.stops[*at].group == Some(group));
        let chosen = members
            .clone()
            .find(|at| self.stops[*at].focused)
            .or_else(|| members.clone().find(|at| self.stops[*at].here))
            .or_else(|| members.next());
        chosen == Some(index)
    }

    fn next(&self, forward: bool) -> Option<usize> {
        let stops: Vec<usize> = (0..self.stops.len())
            .filter(|index| self.entrance(*index))
            .collect();
        let safe = |index: &usize| !self.stops[*index].risky;
        let last = stops.len().checked_sub(1)?;
        let Some(at) = stops.iter().position(|index| self.stops[*index].focused) else {
            return if forward {
                stops.iter().copied().find(safe)
            } else {
                stops.iter().copied().rfind(safe)
            }
            .or_else(|| stops.first().copied());
        };
        Some(
            stops[match forward {
                true if at == last => 0,
                true => at + 1,
                false if at == 0 => last,
                false => at - 1,
            }],
        )
    }

    pub fn towards(&self, arrow: Arrow) -> Option<usize> {
        let from = self.focused()?;
        let stop = &self.stops[from];
        let area = stop.bounds;
        let beside = |other: &Rectangle| {
            other.y < area.y + area.height - 1.0 && area.y < other.y + other.height - 1.0
        };
        let near = |other: &Rectangle| (other.center_x() - area.center_x()).abs();
        let others = || {
            self.stops
                .iter()
                .enumerate()
                .filter(move |(index, other)| *index != from && other.group == stop.group)
        };
        let nearest = |distance: &dyn Fn(&Rectangle) -> Option<(f32, f32)>| {
            others()
                .filter_map(|(index, other)| Some((index, distance(&other.bounds)?)))
                .min_by(|(_, one), (_, two)| one.0.total_cmp(&two.0).then(one.1.total_cmp(&two.1)))
                .map(|(index, _)| index)
        };
        match arrow {
            Arrow::First => others()
                .map(|(index, _)| index)
                .next()
                .filter(|index| *index < from),
            Arrow::Last => others()
                .map(|(index, _)| index)
                .next_back()
                .filter(|index| *index > from),
            Arrow::Down => nearest(&|other| {
                (!beside(other) && other.y > area.y).then(|| (other.y, near(other)))
            }),
            Arrow::Up => nearest(&|other| {
                (!beside(other) && other.y < area.y).then(|| (-other.y, near(other)))
            }),
            Arrow::Right => nearest(&|other| {
                (beside(other) && other.x > area.x).then(|| (other.x, near(other)))
            }),
            Arrow::Left => nearest(&|other| {
                (beside(other) && other.x < area.x).then(|| (-other.x, near(other)))
            }),
        }
    }
}

impl<T: Send + 'static> Operation<T> for Survey {
    fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
        self.entering = id == Some(&group());
    }

    fn text_input(&mut self, _id: Option<&Id>, _bounds: Rectangle, _state: &mut dyn TextInput) {
        self.field = true;
    }

    fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        self.stops.push(Stop {
            bounds,
            focused: state.is_focused(),
            field: std::mem::take(&mut self.field),
            risky: id == Some(&risky()),
            here: id == Some(&here()),
            group: self.group,
        });
    }

    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        let around = self.group;
        if std::mem::take(&mut self.entering) {
            self.groups += 1;
            self.group = Some(self.groups);
        }
        operate(self);
        self.group = around;
    }

    fn finish(&self) -> Outcome<T> {
        match self.choose {
            Some(choose) => Outcome::Chain(Box::new(Pick::new(choose(self)))),
            None => Outcome::None,
        }
    }
}

pub struct Pick {
    target: Option<usize>,
    current: usize,
    pub found: Option<Rectangle>,
}

impl Pick {
    pub fn new(target: Option<usize>) -> Self {
        Self {
            target,
            current: 0,
            found: None,
        }
    }
}

impl<T: Send + 'static> Operation<T> for Pick {
    fn focusable(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if Some(self.current) == self.target {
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

pub struct Reveal(pub Rectangle);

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
    let choose: fn(&Survey) -> Option<usize> = if forward {
        |survey| survey.next(true)
    } else {
        |survey| survey.next(false)
    };
    Box::new(scope(ids::dialog_layer(), Survey::then(choose)))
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
