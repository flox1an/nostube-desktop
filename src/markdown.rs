//! Markdown as a flat list of blocks, ready to be drawn one below the other.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Text of strangers: what is longer than this is cut off.
const MAX_INPUT_BYTES: usize = 16 * 1024;
const MAX_BLOCKS: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

/// A run of text with one style. Without a link it may still contain bare URLs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Segment {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Paragraph,
    Heading(u8),
    /// The bullet or number is empty for further paragraphs of the same entry.
    Item {
        depth: u8,
        marker: String,
    },
    Quote,
    Code,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    Text { kind: Kind, segments: Vec<Segment> },
    Image { url: String, link: Option<String> },
    Rule,
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    segments: Vec<Segment>,
    bold: u8,
    italic: u8,
    strike: u8,
    quote: u8,
    heading: Option<u8>,
    code_block: bool,
    links: Vec<String>,
    /// Inside a picture the text is its description, which is not shown.
    image: u8,
    /// One entry per open list: the next number, or None for bullets.
    lists: Vec<Option<u64>>,
    marker: Option<String>,
}

impl Builder {
    fn text(&mut self, text: &str, code: bool) {
        if self.image > 0 {
            return;
        }
        let style = Style {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code,
        };
        let link = self.links.last().cloned();
        // The parser splits text at characters like `_`. Joined again, a bare URL stays whole.
        match self.segments.last_mut() {
            Some(last) if last.style == style && last.link == link => last.text.push_str(text),
            _ => self.segments.push(Segment {
                text: text.to_owned(),
                style,
                link,
            }),
        }
    }

    fn finish_block(&mut self) {
        let mut segments = std::mem::take(&mut self.segments);
        if let Some(last) = segments.last_mut() {
            last.text.truncate(last.text.trim_end().len());
        }
        segments.retain(|segment| !segment.text.is_empty());
        if segments.is_empty() {
            return;
        }
        let kind = if let Some(level) = self.heading {
            Kind::Heading(level)
        } else if self.code_block {
            Kind::Code
        } else if !self.lists.is_empty() {
            Kind::Item {
                depth: (self.lists.len() - 1).min(4) as u8,
                marker: self.marker.take().unwrap_or_default(),
            }
        } else if self.quote > 0 {
            Kind::Quote
        } else {
            Kind::Paragraph
        };
        self.blocks.push(Block::Text { kind, segments });
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.links.push(dest_url.to_string()),
            Tag::Image { dest_url, .. } => {
                self.finish_block();
                self.image += 1;
                self.blocks.push(Block::Image {
                    url: dest_url.to_string(),
                    link: self.links.last().cloned(),
                });
            }
            Tag::Heading { level, .. } => {
                self.finish_block();
                self.heading = Some(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    _ => 3,
                });
            }
            Tag::BlockQuote(_) => {
                self.finish_block();
                self.quote += 1;
            }
            Tag::CodeBlock(CodeBlockKind::Fenced(_) | CodeBlockKind::Indented) => {
                self.finish_block();
                self.code_block = true;
            }
            Tag::List(first) => {
                self.finish_block();
                self.lists.push(first);
            }
            Tag::Item => {
                self.finish_block();
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(number)) => {
                        let marker = format!("{number}.");
                        *number = number.saturating_add(1);
                        marker
                    }
                    _ => "•".to_owned(),
                });
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link => {
                self.links.pop();
            }
            TagEnd::Image => self.image = self.image.saturating_sub(1),
            TagEnd::Paragraph | TagEnd::Item | TagEnd::TableRow | TagEnd::TableHead => {
                self.finish_block()
            }
            TagEnd::TableCell => self.text("  ", false),
            TagEnd::Heading(_) => {
                self.finish_block();
                self.heading = None;
            }
            TagEnd::BlockQuote(_) => {
                self.finish_block();
                self.quote = self.quote.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                self.finish_block();
                self.code_block = false;
            }
            TagEnd::List(_) => {
                self.finish_block();
                self.lists.pop();
            }
            _ => {}
        }
    }
}

/// HTML is left out, except for line breaks.
pub(crate) fn parse(input: &str) -> Vec<Block> {
    let mut end = input.len().min(MAX_INPUT_BYTES);
    while !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut builder = Builder::default();
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES;
    for event in Parser::new_ext(&input[..end], options) {
        if builder.blocks.len() >= MAX_BLOCKS {
            break;
        }
        match event {
            Event::Start(tag) => builder.start(tag),
            Event::End(tag) => builder.end(tag),
            Event::Text(text) => builder.text(&text, builder.code_block),
            Event::Code(text) => builder.text(&text, true),
            // Streamers write one line per link and expect to see it that way.
            Event::SoftBreak | Event::HardBreak => builder.text("\n", false),
            Event::InlineHtml(html) if html.to_ascii_lowercase().starts_with("<br") => {
                builder.text("\n", false)
            }
            Event::Rule => {
                builder.finish_block();
                builder.blocks.push(Block::Rule);
            }
            _ => {}
        }
    }
    builder.finish_block();
    builder.blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(block: &Block) -> String {
        match block {
            Block::Text { segments, .. } => segments.iter().map(|s| s.text.as_str()).collect(),
            _ => String::new(),
        }
    }

    #[test]
    fn styles_links_and_bare_urls() {
        let blocks = parse("**Hi** _you_, [shop](https://a.example) https://b.example/x_y_z");
        let [Block::Text { kind, segments }] = blocks.as_slice() else {
            panic!("{blocks:?}");
        };
        assert_eq!(*kind, Kind::Paragraph);
        assert!(segments[0].style.bold && segments[0].text == "Hi");
        assert!(segments[2].style.italic && segments[2].text == "you");
        let link = segments.iter().find(|s| s.link.is_some()).unwrap();
        assert_eq!(link.text, "shop");
        assert_eq!(link.link.as_deref(), Some("https://a.example"));
        assert_eq!(segments.last().unwrap().text, " https://b.example/x_y_z");
    }

    #[test]
    fn lists_keep_numbers_and_depth() {
        let blocks = parse("1. one\n2. two\n   - deep\n\ntext");
        let kinds: Vec<_> = blocks
            .iter()
            .map(|block| match block {
                Block::Text { kind, .. } => kind.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        let item = |depth, marker: &str| Kind::Item {
            depth,
            marker: marker.into(),
        };
        assert_eq!(
            kinds,
            [item(0, "1."), item(0, "2."), item(1, "•"), Kind::Paragraph]
        );
        assert_eq!(plain(&blocks[2]), "deep");
    }

    #[test]
    fn pictures_stand_alone_and_keep_their_link() {
        let blocks = parse("before [![alt](https://a.example/p.png)](https://shop.example) after");
        assert_eq!(plain(&blocks[0]), "before");
        assert_eq!(
            blocks[1],
            Block::Image {
                url: "https://a.example/p.png".into(),
                link: Some("https://shop.example".into()),
            }
        );
        assert_eq!(plain(&blocks[2]).trim(), "after");
    }

    #[test]
    fn headings_breaks_code_and_html() {
        let blocks = parse("# Title\na\nb<br>c <script>x</script>\n\n---\n\n```\nlet x;\n```");
        assert!(matches!(
            &blocks[0],
            Block::Text {
                kind: Kind::Heading(1),
                ..
            }
        ));
        assert_eq!(plain(&blocks[1]), "a\nb\nc x");
        assert_eq!(blocks[2], Block::Rule);
        assert!(matches!(
            &blocks[3],
            Block::Text {
                kind: Kind::Code,
                ..
            }
        ));
        assert_eq!(plain(&blocks[3]), "let x;");
    }

    #[test]
    fn long_text_is_cut_at_a_character() {
        let blocks = parse(&"ü".repeat(MAX_INPUT_BYTES));
        assert_eq!(plain(&blocks[0]).len(), MAX_INPUT_BYTES);
        assert_eq!(parse(&"---\n\n".repeat(2 * MAX_BLOCKS)).len(), MAX_BLOCKS);
        assert!(parse("").is_empty());
    }
}
