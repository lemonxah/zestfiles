use crate::app::message::Message;
use crate::ui::fresh::told;
use crate::ui::kit::{self, Element, nothing};
use crate::ui::preview::key;
use crate::ui::style::Style;
use crate::ui::tags::paint;
use iced::font;
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::{Span, Wrapping};
use iced::widget::{Column, Row, column, container, lazy, rich_text, scrollable, span};
use iced::{Alignment, Border, Color, Font, Length, Padding};
use zestfiles_core::preview::highlight::{Piece, Token};
use zestfiles_core::preview::markdown::{Block, Body, Document, Line, Look, Marker};
use zestfiles_core::tags::Colour;

const TAB: usize = 4;
const CONTRAST: f32 = 4.5;
const DEEPEST: usize = 8;
const WIDEST_CELL: usize = 48;
const LETTER: f32 = 0.6;

pub fn contrast(first: Color, second: Color) -> f32 {
    let (first, second) = (first.relative_luminance(), second.relative_luminance());
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

fn readable(style: Style, colour: Color) -> Color {
    let ground = kit::solid(style.background);
    (0..=10)
        .map(|step| kit::mix(colour, style.text, step as f32 / 10.0))
        .find(|colour| contrast(*colour, ground) >= CONTRAST)
        .unwrap_or(style.text)
}

pub fn token_colour(style: Style, token: Token) -> Color {
    let colour = match token {
        Token::Plain => return style.text,
        Token::Comment => style.muted,
        Token::Keyword => paint(style, Colour::Purple),
        Token::Text => paint(style, Colour::Green),
        Token::Constant => paint(style, Colour::Orange),
        Token::Name => paint(style, Colour::Blue),
        Token::Type => paint(style, Colour::Yellow),
        Token::Added => style.success,
        Token::Removed => style.danger,
    };
    readable(style, colour)
}

fn look_key(style: Style) -> u64 {
    let colours = [
        style.background,
        style.surface,
        style.text,
        style.muted,
        style.accent,
        style.border,
        style.success,
        style.warning,
        style.danger,
    ];
    let bits: Vec<u32> = colours
        .iter()
        .flat_map(|colour| [colour.r, colour.g, colour.b, colour.a])
        .chain([style.size, style.radius])
        .map(f32::to_bits)
        .collect();
    key((bits, style.font, style.strong))
}

fn untab(text: &str, column: &mut usize) -> String {
    let mut spaced = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '\t' => {
                let width = TAB - *column % TAB;
                spaced.extend(std::iter::repeat_n(' ', width));
                *column += width;
            }
            '\n' => {
                spaced.push(letter);
                *column = 0;
            }
            _ => {
                spaced.push(letter);
                *column += 1;
            }
        }
    }
    spaced
}

fn coloured(
    style: Style,
    text: &str,
    pieces: &[Piece],
    size: f32,
    wrapping: Wrapping,
) -> Element<'static> {
    let mut column = 0;
    let mut whole = String::with_capacity(text.len());
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(pieces.len());
    let mut rest = text;
    let all = [Piece {
        token: Token::Plain,
        length: text.len(),
    }];
    let pieces = if pieces.is_empty() { &all[..] } else { pieces };
    for piece in pieces {
        let Some((part, after)) = rest.split_at_checked(piece.length) else {
            break;
        };
        rest = after;
        let part = untab(part, &mut column);
        whole.push_str(&part);
        spans.push(span(part).color(token_colour(style, piece.token)));
    }
    told(
        whole,
        rich_text(spans)
            .on_link_click(|()| Message::Nothing)
            .size(size)
            .font(Font::MONOSPACE)
            .color(style.text)
            .wrapping(wrapping),
    )
}

pub fn code<'a>(style: Style, text: &'a str, pieces: &'a [Piece], size: f32) -> Element<'a> {
    lazy(
        (key((text, pieces)), look_key(style), size.to_bits()),
        move |_| coloured(style, text, pieces, size, Wrapping::None),
    )
    .into()
}

fn font(style: Style, look: Look, strong: bool) -> Font {
    let base = if look.code {
        Font::MONOSPACE
    } else if look.strong || strong {
        kit::strong(style)
    } else {
        style.font
    };
    Font {
        weight: if look.strong || strong {
            font::Weight::Bold
        } else {
            base.weight
        },
        style: if look.emphasis {
            font::Style::Italic
        } else {
            base.style
        },
        ..base
    }
}

fn line(style: Style, line: &Line, size: f32, strong: bool) -> Element<'static> {
    let whole = line.iter().map(|run| run.text.as_str()).collect();
    let spans: Vec<Span<'static>> = line
        .iter()
        .map(|run| {
            let colour = if run.look.link {
                readable(style, style.accent)
            } else if run.look.picture {
                style.muted
            } else {
                style.text
            };
            let span = span(run.text.clone())
                .font(font(style, run.look, strong))
                .color(colour)
                .strikethrough(run.look.struck);
            if run.look.code {
                span.background(kit::fade(style.text, 0.1))
                    .border(Border::default().rounded(style.radius.min(4.0)))
                    .padding([0, 2])
            } else {
                span
            }
        })
        .collect();
    told(
        whole,
        rich_text(spans)
            .on_link_click(|()| Message::Nothing)
            .size(size)
            .color(style.text)
            .wrapping(Wrapping::WordOrGlyph),
    )
}

fn marker(style: Style, marker: Marker, size: f32) -> Element<'static> {
    match marker {
        Marker::Bullet => kit::label(style, "•").size(size).into(),
        Marker::Number(number) => kit::label(style, format!("{number}.")).size(size).into(),
        Marker::Task(done) => {
            let side = size.round();
            let mark = container(if done {
                kit::symbol("check", side - 2.0, style.text)
            } else {
                nothing()
            })
            .width(side)
            .height(side)
            .style(move |_| container::Style {
                border: Border {
                    color: style.muted,
                    width: 1.0,
                    radius: style.radius.min(3.0).into(),
                },
                ..container::Style::default()
            });
            container(mark)
                .padding(Padding::ZERO.top((size * 0.15).round()))
                .into()
        }
    }
}

fn table(style: Style, rows: &[Vec<Line>], size: f32) -> Element<'static> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let letters = |line: &Line| -> usize {
        let text: String = line.iter().map(|run| run.text.as_str()).collect();
        text.lines()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<f32> = (0..columns)
        .map(|column| {
            let most = rows.iter().filter_map(|row| row.get(column)).map(letters);
            let most = most.max().unwrap_or(0).clamp(2, WIDEST_CELL);
            ((most as f32 + 1.0) * size * LETTER).ceil() + 16.0
        })
        .collect();
    let total: f32 = widths.iter().sum();
    let mut lines = Column::new().width(total);
    for (at, cells) in rows.iter().enumerate() {
        if at > 0 {
            lines = lines.push(kit::line(style));
        }
        lines = lines.push(Row::with_children(cells.iter().zip(&widths).map(
            |(cell, width)| {
                let content = if cell.is_empty() {
                    nothing()
                } else {
                    line(style, cell, size, false)
                };
                container(content).width(*width).padding([4, 8]).into()
            },
        )));
    }
    scrollable(container(lines).padding(Padding::ZERO.bottom(12)))
        .direction(Direction::Horizontal(
            Scrollbar::new().width(8).scroller_width(6).margin(2),
        ))
        .style(move |_, status| kit::scroll_style(style, status))
        .into()
}

fn block(style: Style, block: &Block, size: f32) -> Element<'static> {
    let step = (size * 1.7).round();
    let body = match &block.body {
        Body::Heading(level, text) => {
            let scale = match level {
                1 => 1.6,
                2 => 1.35,
                3 => 1.15,
                _ => 1.0,
            };
            line(style, text, (size * scale).round(), true)
        }
        Body::Paragraph(text) => line(style, text, size, false),
        Body::Code(text, pieces) => {
            let text = coloured(style, text, pieces, size, Wrapping::WordOrGlyph);
            container(text)
                .padding(8)
                .width(Length::Fill)
                .style(move |_| kit::rounded(kit::fade(style.text, 0.06), style.radius.min(6.0)))
                .into()
        }
        Body::Table(rows) => table(style, rows, size),
        Body::Rule => kit::line(style),
    };
    let mut row = Row::new();
    for _ in 0..block.quotes.min(DEEPEST) {
        row = row.push(container(kit::upright(style)).width(step * 0.7));
    }
    let depth = block.depth.min(DEEPEST);
    if depth > 0 {
        row = row
            .push(container(nothing()).width(step * (depth - 1) as f32))
            .push(
                container(
                    block
                        .marker
                        .map_or_else(nothing, |kind| marker(style, kind, size)),
                )
                .width(step)
                .align_x(Alignment::Start),
            );
    }
    row.push(container(body).width(Length::Fill)).into()
}

pub fn document<'a>(style: Style, document: &'a Document, size: f32, margin: f32) -> Element<'a> {
    let content = lazy(
        (key(document), look_key(style), size.to_bits()),
        move |_| -> Element<'static> {
            let blocks = document.blocks.iter().enumerate().map(|(at, item)| {
                let gap = match (&item.body, at) {
                    (_, 0) => 0.0,
                    (Body::Heading(..), _) => size,
                    _ if item.depth > 0 && item.marker.is_some() => size * 0.35,
                    _ => size * 0.7,
                };
                column![
                    container(nothing()).height(gap.round()),
                    block(style, item, size)
                ]
                .into()
            });
            Column::with_children(blocks)
                .padding([8.0, margin])
                .width(Length::Fill)
                .into()
        },
    );
    container(content).width(Length::Fill).into()
}
