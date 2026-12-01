use std::ops::Range;
use std::sync::OnceLock;

use kartta_lang::RawExtraction;
use kartta_lang::path::base;
use tree_sitter::{Parser, Point};

use crate::flavor::Flavor;
use crate::generated::is_generated_source;
use crate::walk;

/// The script of a Vue single-file component: its `<script>` and `<script setup>` blocks, found as `@vue/compiler-sfc`
/// finds them, parsed as one program in the grammar their `lang` names, at their places in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sfc;

#[expect(
    clippy::unused_self,
    reason = "the language macro calls a flavor's methods on its value, and this flavor holds no state"
)]
impl Sfc {
    pub(crate) const fn name(self) -> &'static str {
        "vue"
    }

    pub(crate) fn claims(self, path: &str) -> bool {
        base(path)
            .rsplit_once('.')
            .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("vue"))
    }

    pub(crate) fn extract(self, source: &[u8]) -> RawExtraction {
        let Some((flavor, blocks)) = scripts(source) else {
            return RawExtraction::default();
        };
        let mut points = Points {
            at: 0,
            point: Point { row: 0, column: 0 },
        };
        let ranges: Vec<tree_sitter::Range> = (blocks.iter())
            .map(|block| tree_sitter::Range {
                start_byte: block.start,
                end_byte: block.end,
                start_point: points.advance(source, block.start),
                end_point: points.advance(source, block.end),
            })
            .collect();

        let mut parser = Parser::new();
        let tree = (parser.set_language(&flavor.grammar()).ok())
            .and_then(|()| parser.set_included_ranges(&ranges).ok())
            .and_then(|()| parser.parse(source, None));
        let generated = blocks
            .first()
            .is_some_and(|first| is_generated_source(&source[first.clone()]));
        tree.map_or_else(RawExtraction::default, |tree| {
            walk::walk(&tree, source, generated)
        })
    }

    pub(crate) fn fingerprint(self) -> &'static [u8] {
        static FINGERPRINT: OnceLock<Vec<u8>> = OnceLock::new();

        FINGERPRINT.get_or_init(|| {
            [Flavor::TypeScript, Flavor::Tsx, Flavor::JavaScript]
                .iter()
                .flat_map(|flavor| flavor.fingerprint())
                .copied()
                .collect()
        })
    }
}

struct OpenTag<'s> {
    end: usize,
    self_closing: bool,
    lang: Option<&'s [u8]>,
    setup: bool,
    src: bool,
}

struct Block<'s> {
    content: Range<usize>,
    lang: Option<&'s [u8]>,
    src: bool,
}

// constraint: `@vue/compiler-sfc` v3.5.46 takes the first `<script>` and the first `<script setup>` among the root
// elements that hold code or name a `src` (`parse.ts:152-208`), and compiles only a `lang` of `js`, `jsx`, `ts` or
// `tsx`, the same in both blocks (`compileScript.ts:183-213`, `script/utils.ts:141-144`)
fn scripts(source: &[u8]) -> Option<(Flavor, Vec<Range<usize>>)> {
    let mut script: Option<Block<'_>> = None;
    let mut setup: Option<Block<'_>> = None;
    let mut at = 0;
    while let Some(open) = find(source, at, b"<") {
        let rest = &source[open + 1..];
        if rest.starts_with(b"!--") {
            at = find(source, open + 4, b"-->").map_or(source.len(), |end| end + 3);
            continue;
        }
        if !rest.first().is_some_and(u8::is_ascii_alphabetic) {
            at = open + 1;
            continue;
        }
        let name_end = open
            + 1
            + rest
                .iter()
                .position(|&byte| ends_tag_name(byte))
                .unwrap_or(rest.len());
        let tag = &source[open + 1..name_end];
        let open_tag = open_tag(source, name_end);
        let (content_end, next) = if open_tag.self_closing {
            (open_tag.end, open_tag.end)
        } else if tag == b"template" && open_tag.lang.is_none_or(|lang| lang == b"html") {
            template_end(source, open_tag.end)
        } else {
            raw_text_end(source, open_tag.end, tag)
        };
        at = next;

        let content = open_tag.end..content_end;
        let empty = source[content.clone()].iter().all(u8::is_ascii_whitespace);
        if tag != b"script" || (empty && !open_tag.src) {
            continue;
        }
        let slot = if open_tag.setup {
            &mut setup
        } else {
            &mut script
        };
        if slot.is_none() {
            *slot = Some(Block {
                content,
                lang: open_tag.lang,
                src: open_tag.src,
            });
        }
    }
    let mut blocks: Vec<Block<'_>> = script
        .into_iter()
        .chain(setup)
        .filter(|block| !block.src)
        .collect();
    blocks.sort_unstable_by_key(|block| block.content.start);
    let flavor = blocks.iter().find_map(|block| flavor_of(block.lang))?;
    let ranges: Vec<Range<usize>> = (blocks.into_iter())
        .filter(|block| flavor_of(block.lang) == Some(flavor))
        .map(|block| block.content)
        .collect();
    Some((flavor, ranges))
}

const fn flavor_of(lang: Option<&[u8]>) -> Option<Flavor> {
    match lang {
        None | Some(b"js" | b"jsx") => Some(Flavor::JavaScript),
        Some(b"ts") => Some(Flavor::TypeScript),
        Some(b"tsx") => Some(Flavor::Tsx),
        Some(_) => None,
    }
}

// constraint: the tokenizer ends a tag's name at whitespace, `/` or `>` (`isEndOfTagSection`, `tokenizer.ts:161`)
const fn ends_tag_name(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == b'/' || byte == b'>'
}

/// The open tag whose name ends at `from`: where its `>` ends it, whether a `/` closes it, and the attributes a script
/// block reads.
fn open_tag(source: &[u8], from: usize) -> OpenTag<'_> {
    let mut tag = OpenTag {
        end: source.len(),
        self_closing: false,
        lang: None,
        setup: false,
        src: false,
    };
    let mut at = from;
    let mut slash = false;
    while let Some(&byte) = source.get(at) {
        if byte == b'>' {
            tag.end = at + 1;
            tag.self_closing = slash;
            break;
        }
        slash = byte == b'/';
        if byte.is_ascii_whitespace() || slash {
            at += 1;
            continue;
        }

        let name_start = at;
        while source
            .get(at)
            .is_some_and(|&byte| !ends_tag_name(byte) && byte != b'=')
        {
            at += 1;
        }
        let name = &source[name_start..at];
        let mut value = None;
        let mut after = at;
        while source.get(after).is_some_and(u8::is_ascii_whitespace) {
            after += 1;
        }
        if source.get(after) == Some(&b'=') {
            after += 1;
            while source.get(after).is_some_and(u8::is_ascii_whitespace) {
                after += 1;
            }
            let (range, end) = attribute_value(source, after);
            value = Some(&source[range]);
            at = end;
        }

        match name {
            b"lang" => tag.lang = value,
            b"setup" => tag.setup = true,
            b"src" => tag.src = true,
            _ => {}
        }
    }
    tag
}

/// The value of an attribute that starts at `from`, quoted or not, and where the attribute ends.
fn attribute_value(source: &[u8], from: usize) -> (Range<usize>, usize) {
    if let Some(&quote @ (b'"' | b'\'')) = source.get(from) {
        let end = find(source, from + 1, &[quote]).unwrap_or(source.len());
        return (from + 1..end, (end + 1).min(source.len()));
    }
    let end = (source[from..].iter())
        .position(|&byte| byte.is_ascii_whitespace() || byte == b'>')
        .map_or(source.len(), |length| from + length);
    (from..end, end)
}

// constraint: inside a root `<template>` the parser nests elements, and a `</template>` closes the innermost open one
// of the name, whatever its case (`onclosetag`, `parser.ts:157-178`)
/// Where the content of a root `<template>` whose open tag ends at `from` ends, and where its close tag ends.
fn template_end(source: &[u8], from: usize) -> (usize, usize) {
    let mut depth = 1_usize;
    let mut at = from;
    while let Some(open) = find(source, at, b"<") {
        let rest = &source[open + 1..];
        if rest.starts_with(b"!--") {
            at = find(source, open + 4, b"-->").map_or(source.len(), |end| end + 3);
        } else if rest
            .strip_prefix(b"/")
            .is_some_and(|close| names(close, b"template"))
        {
            let end = find(source, open, b">").map_or(source.len(), |close| close + 1);
            depth -= 1;
            if depth == 0 {
                return (open, end);
            }
            at = end;
        } else if names(rest, b"template") {
            let tag = open_tag(source, open + 1 + b"template".len());
            depth += usize::from(!tag.self_closing);
            at = tag.end;
        } else {
            at = open + 1;
        }
    }
    (source.len(), source.len())
}

// constraint: a root element other than an HTML `<template>` is raw text up to the first `</` and its name, in any
// case, that `>` or whitespace follows (`tokenizer.ts:425-441`, `tokenizer.ts:598-606`, `parser.ts:345-355`)
/// Where the content of a root element named `tag`, read as raw text from `from`, ends, and where its close tag ends.
fn raw_text_end(source: &[u8], from: usize, tag: &[u8]) -> (usize, usize) {
    let mut at = from;
    while let Some(open) = find(source, at, b"</") {
        let name = &source[open + 2..];
        if name.len() > tag.len()
            && name[..tag.len()].eq_ignore_ascii_case(tag)
            && (name[tag.len()] == b'>' || name[tag.len()].is_ascii_whitespace())
        {
            return (
                open,
                find(source, open, b">").map_or(source.len(), |close| close + 1),
            );
        }
        at = open + 2;
    }
    (source.len(), source.len())
}

/// Whether `text` opens with the tag name `tag`, in any case, and a byte that ends a name follows it.
fn names(text: &[u8], tag: &[u8]) -> bool {
    text.len() > tag.len()
        && text[..tag.len()].eq_ignore_ascii_case(tag)
        && ends_tag_name(text[tag.len()])
}

fn find(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    (haystack.get(from..)?.windows(needle.len()))
        .position(|window| window == needle)
        .map(|at| from + at)
}

/// The row and the byte column of an offset, as tree-sitter counts them, counted on from the last offset asked: the
/// blocks come in source order.
struct Points {
    at: usize,
    point: Point,
}

impl Points {
    fn advance(&mut self, source: &[u8], offset: usize) -> Point {
        for &byte in &source[self.at..offset] {
            if byte == b'\n' {
                self.point.row += 1;
                self.point.column = 0;
            } else {
                self.point.column += 1;
            }
        }
        self.at = offset;
        self.point
    }
}
