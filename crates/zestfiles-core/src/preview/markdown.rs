use super::highlight::{Highlighter, Piece};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

pub(super) const MOST_BLOCKS: usize = 600;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Look {
    pub strong: bool,
    pub emphasis: bool,
    pub struck: bool,
    pub code: bool,
    pub link: bool,
    pub picture: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Run {
    pub text: String,
    pub look: Look,
}

pub type Line = Vec<Run>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Marker {
    Bullet,
    Number(u64),
    Task(bool),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Body {
    Heading(u8, Line),
    Paragraph(Line),
    Code(String, Vec<Piece>),
    Table(Vec<Vec<Line>>),
    Rule,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Block {
    pub depth: usize,
    pub quotes: usize,
    pub marker: Option<Marker>,
    pub body: Body,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Document {
    pub blocks: Vec<Block>,
    pub cut: bool,
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    line: Line,
    strong: usize,
    emphasis: usize,
    struck: usize,
    links: usize,
    pictures: Vec<(String, usize)>,
    lists: Vec<Option<u64>>,
    quotes: usize,
    marker: Option<Marker>,
    code: Option<(String, String)>,
    html: Option<String>,
    rows: Vec<Vec<Line>>,
}

fn without_tags(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some((before, after)) = rest.split_once('<') {
        text.push_str(before);
        let end = if after.starts_with("!--") { "-->" } else { ">" };
        rest = after.split_once(end).map_or("", |(_, rest)| rest);
    }
    text.push_str(rest);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_break(html: &str) -> bool {
    html.strip_prefix('<')
        .map(|rest| rest.trim_end_matches(['>', '/', ' ']))
        .is_some_and(|name| name.eq_ignore_ascii_case("br"))
}

impl Builder {
    fn text(&mut self, text: &str, code: bool) {
        if text.is_empty() {
            return;
        }
        let look = Look {
            strong: self.strong > 0,
            emphasis: self.emphasis > 0,
            struck: self.struck > 0,
            link: self.links > 0,
            picture: !self.pictures.is_empty(),
            code,
        };
        match self.line.last_mut() {
            Some(last) if last.look == look => last.text.push_str(text),
            _ => self.line.push(Run {
                text: text.to_string(),
                look,
            }),
        }
    }

    fn push(&mut self, body: Body) {
        self.blocks.push(Block {
            depth: self.lists.len(),
            quotes: self.quotes,
            marker: self.marker.take(),
            body,
        });
    }

    fn finish_line(&mut self) {
        let line = std::mem::take(&mut self.line);
        if line.iter().any(|run| !run.text.trim().is_empty()) {
            self.push(Body::Paragraph(line));
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Emphasis => self.emphasis += 1,
            Tag::Strong => self.strong += 1,
            Tag::Strikethrough => self.struck += 1,
            Tag::Link { .. } => self.links += 1,
            Tag::Image { dest_url, .. } => {
                let written = self.line.iter().map(|run| run.text.len()).sum();
                self.pictures.push((dest_url.into_string(), written));
            }
            Tag::Paragraph
            | Tag::TableCell
            | Tag::Superscript
            | Tag::Subscript
            | Tag::DefinitionListDefinition => {}
            Tag::TableHead | Tag::TableRow => self.rows.push(Vec::new()),
            block => {
                self.finish_line();
                self.start_block(block);
            }
        }
    }

    fn start_block(&mut self, tag: Tag) {
        match tag {
            Tag::BlockQuote(_) => self.quotes += 1,
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    CodeBlockKind::Fenced(language) => language.into_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((language, String::new()));
            }
            Tag::MetadataBlock(_) => self.code = Some(("yaml".into(), String::new())),
            Tag::HtmlBlock => self.html = Some(String::new()),
            Tag::List(first) => self.lists.push(first),
            Tag::Item => {
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(number)) => {
                        let marker = Marker::Number(*number);
                        *number = number.saturating_add(1);
                        marker
                    }
                    _ => Marker::Bullet,
                });
            }
            Tag::FootnoteDefinition(label) => self.text(&format!("[{label}] "), false),
            Tag::Table(_) => self.rows.clear(),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd, highlighter: &Highlighter) {
        match tag {
            TagEnd::Emphasis => self.emphasis = self.emphasis.saturating_sub(1),
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Strikethrough => self.struck = self.struck.saturating_sub(1),
            TagEnd::Link => self.links = self.links.saturating_sub(1),
            TagEnd::Image => self.end_picture(),
            TagEnd::Heading(level) => {
                let line = std::mem::take(&mut self.line);
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.push(Body::Heading(level, line));
            }
            TagEnd::BlockQuote(_) => {
                self.finish_line();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => {
                if let Some((language, code)) = self.code.take() {
                    let code = code.trim_end_matches('\n').to_string();
                    let pieces = highlighter.code(&language, &code);
                    self.push(Body::Code(code, pieces));
                }
            }
            TagEnd::HtmlBlock => {
                let text = without_tags(&self.html.take().unwrap_or_default());
                self.text(&text, false);
                self.finish_line();
            }
            TagEnd::List(_) => {
                self.finish_line();
                self.lists.pop();
            }
            TagEnd::Item => {
                self.finish_line();
                if self.marker.is_some() {
                    self.push(Body::Paragraph(Vec::new()));
                }
            }
            TagEnd::TableCell => {
                let line = std::mem::take(&mut self.line);
                if let Some(row) = self.rows.last_mut() {
                    row.push(line);
                }
            }
            TagEnd::Table => {
                let rows = std::mem::take(&mut self.rows);
                self.push(Body::Table(rows));
            }
            TagEnd::TableHead | TagEnd::TableRow | TagEnd::Superscript | TagEnd::Subscript => {}
            _ => self.finish_line(),
        }
    }

    fn end_picture(&mut self) {
        let Some((address, before)) = self.pictures.last().cloned() else {
            return;
        };
        let written: usize = self.line.iter().map(|run| run.text.len()).sum();
        if written == before {
            let name = address.rsplit('/').find(|part| !part.is_empty());
            self.text(name.unwrap_or(&address), false);
        }
        self.pictures.pop();
    }

    fn take(&mut self, event: Event, highlighter: &Highlighter) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag, highlighter),
            Event::Text(text) => match &mut self.code {
                Some((_, code)) => code.push_str(&text),
                None => self.text(&text, false),
            },
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.text(&text, true);
            }
            Event::Html(html) => {
                if let Some(text) = &mut self.html {
                    text.push_str(&html);
                }
            }
            Event::InlineHtml(html) if is_break(&html) => self.text("\n", false),
            Event::InlineHtml(_) => {}
            Event::FootnoteReference(label) => self.text(&format!("[{label}]"), false),
            Event::SoftBreak => self.text(" ", false),
            Event::HardBreak => self.text("\n", false),
            Event::Rule => {
                self.finish_line();
                self.push(Body::Rule);
            }
            Event::TaskListMarker(done) => self.marker = Some(Marker::Task(done)),
        }
    }
}

pub(super) fn read(text: &str, highlighter: &Highlighter) -> Document {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut builder = Builder::default();
    for event in Parser::new_ext(text, options) {
        if builder.blocks.len() >= MOST_BLOCKS {
            return Document {
                blocks: builder.blocks,
                cut: true,
            };
        }
        builder.take(event, highlighter);
    }
    builder.finish_line();
    Document {
        blocks: builder.blocks,
        cut: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Control;
    use crate::preview::highlight::Token;

    fn document(text: &str) -> Document {
        read(text, &Highlighter::new(&Control::new()))
    }

    fn plain(line: &Line) -> String {
        line.iter().map(|run| run.text.as_str()).collect()
    }

    fn shown(text: &str) -> Vec<(usize, Option<Marker>, String)> {
        document(text)
            .blocks
            .iter()
            .map(|block| {
                let text = match &block.body {
                    Body::Heading(level, line) => format!("{level} {}", plain(line)),
                    Body::Paragraph(line) => plain(line),
                    Body::Code(code, _) => format!("`{code}`"),
                    Body::Table(rows) => rows
                        .iter()
                        .map(|row| row.iter().map(plain).collect::<Vec<_>>().join("|"))
                        .collect::<Vec<_>>()
                        .join("/"),
                    Body::Rule => "---".into(),
                };
                (block.depth, block.marker, text)
            })
            .collect()
    }

    fn at(depth: usize, marker: Option<Marker>, text: &str) -> (usize, Option<Marker>, String) {
        (depth, marker, text.into())
    }

    #[test]
    fn blocks_are_read_in_order() {
        assert_eq!(
            shown(
                "# Title\n\none\ntwo  \nthree\n\n---\n\n```rust\nlet a;\n```\n\n|a|b|\n|-|-|\n|c|`d`|\n"
            ),
            [
                at(0, None, "1 Title"),
                at(0, None, "one two\nthree"),
                at(0, None, "---"),
                at(0, None, "`let a;`"),
                at(0, None, "a|b/c|d"),
            ]
        );
        assert!(shown("").is_empty());
    }

    #[test]
    fn lists_keep_their_depth_and_numbers() {
        assert_eq!(
            shown("3. a\n4. b\n   - c\n\n     d\n   -\n- [x] e\n- [ ] f\n"),
            [
                at(1, Some(Marker::Number(3)), "a"),
                at(1, Some(Marker::Number(4)), "b"),
                at(2, Some(Marker::Bullet), "c"),
                at(2, None, "d"),
                at(2, Some(Marker::Bullet), ""),
                at(1, Some(Marker::Task(true)), "e"),
                at(1, Some(Marker::Task(false)), "f"),
            ]
        );
    }

    #[test]
    fn looks_are_kept_for_each_part() {
        let read = document("a **b *c*** ~~d~~ [e](f) `g`\n\n> h\n");
        let Body::Paragraph(line) = &read.blocks[0].body else {
            panic!("{read:?}");
        };
        let look = |text: &str| line.iter().find(|run| run.text == text).unwrap().look;
        assert_eq!(look("a "), Look::default());
        assert!(look("b ").strong && !look("b ").emphasis);
        assert!(look("c").strong && look("c").emphasis);
        assert!(look("d").struck && look("e").link && look("g").code);
        assert_eq!((read.blocks[0].quotes, read.blocks[1].quotes), (0, 1));
    }

    #[test]
    fn pictures_and_html_are_shown_as_text() {
        assert_eq!(
            shown("![](https://x/pic.png) ![alt](y)\n\na<br/>b <b>c</b>\n"),
            [at(0, None, "pic.png alt"), at(0, None, "a\nb c")]
        );
        assert_eq!(
            shown(
                "<p align=\"x\">\n  <img src=\"y\">\n</p>\n\n<!-- a > b -->\n\n<div>\nhi\n</div>\n"
            ),
            [at(0, None, "hi")]
        );
        assert_eq!(
            shown("---\ntitle: a\n---\n\nb[^1]\n\n[^1]: note\n"),
            [
                at(0, None, "`title: a`"),
                at(0, None, "b[1]"),
                at(0, None, "[1] note"),
            ]
        );
    }

    #[test]
    fn code_is_highlighted_by_its_language() {
        for language in ["rust", "rust,ignore", "rs"] {
            let read = document(&format!("```{language}\nlet a;\n```\n"));
            let Body::Code(_, pieces) = &read.blocks[0].body else {
                panic!("{read:?}");
            };
            assert_eq!(pieces[0].token, Token::Keyword);
        }
        let read = document("```\nlet a;\n```\n");
        assert!(matches!(&read.blocks[0].body, Body::Code(_, pieces) if pieces.is_empty()));
    }

    #[test]
    fn long_documents_are_cut() {
        let read = document(&"- a\n".repeat(MOST_BLOCKS + 50));
        assert_eq!(read.blocks.len(), MOST_BLOCKS);
        assert!(read.cut);
        assert!(!document("a").cut);
        let deep = document(&"> ".repeat(20_000));
        assert!(deep.blocks.is_empty());
    }
}
