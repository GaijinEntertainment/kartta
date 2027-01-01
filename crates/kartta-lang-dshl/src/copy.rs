//! A copy of HLSL text that the C++ grammar reads: what HLSL writes and C++ does not is blanked, and every byte keeps
//! its offset, so a name, a line and a signature of the copy are those of the file.

use std::ops::Range;

use kartta_lang::SymbolKind;

/// A declaration that the C++ extraction makes no symbol of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Declaration {
    /// A namespace for a constant buffer, which the copy takes out of its text: its members stay, as the globals HLSL
    /// makes of them. A macro for a `#define` with a parameter list.
    pub(crate) kind: SymbolKind,
    /// The span of its name in the file.
    pub(crate) name: Range<usize>,
    /// The span of its head, from its keyword up to a buffer's opening brace, or from the `#` past a macro's
    /// parameters.
    pub(crate) head: Range<usize>,
    /// Where it ends, past a buffer's closing brace or a macro's last line.
    pub(crate) end: usize,
}

/// A directive that decides which definitions of a macro are in force past it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Directive {
    /// An `#undef`, with the span of the name in the file.
    Undefines(Range<usize>),
    /// A `#define` without arguments whose text is one name, with the span of its own name and that of the text.
    Renames(Range<usize>, Range<usize>),
    /// An `#if`, an `#ifdef` or an `#ifndef`, DSHL's `##if` among them.
    Opens,
    /// An `#elif` or an `#else`.
    Branches,
    /// An `#endif`.
    Closes,
}

/// The C++ copy of HLSL text, and the declarations the C++ extraction makes no symbol of, in the order of their heads.
#[derive(Debug)]
pub(crate) struct Copy {
    pub(crate) text: Vec<u8>,
    pub(crate) declarations: Vec<Declaration>,
    /// Each directive at the offset of its `#`, in the order of the text.
    pub(crate) directives: Vec<(usize, Directive)>,
    /// The span of each name that the text of a `#define` calls, in the order of the text, with the place in
    /// `declarations` of the macro whose text it is, or with none where the `#define` takes no arguments.
    pub(crate) calls: Vec<(Option<usize>, Range<usize>)>,
}

// constraint: each word is an HLSL keyword (DXC `TokenKinds.def:484-518`) that qualifies the declaration after it, and
// C++ reads none of them, so the copy blanks one only where a name follows it, as `out float3 n` writes: a field or a
// variable of the name, `float sample = 0;`, stays as written
const MODIFIERS: [&[u8]; 29] = [
    b"in",
    b"out",
    b"inout",
    b"uniform",
    b"precise",
    b"shared",
    b"groupshared",
    b"linear",
    b"centroid",
    b"nointerpolation",
    b"noperspective",
    b"sample",
    b"center",
    b"column_major",
    b"row_major",
    b"snorm",
    b"unorm",
    b"globallycoherent",
    b"reordercoherent",
    b"point",
    b"line",
    b"lineadj",
    b"triangle",
    b"triangleadj",
    b"indices",
    b"vertices",
    b"primitives",
    b"payload",
    b"export",
];

// constraint: each word is an HLSL keyword that a parenthesis can follow (DXC `TokenKinds.def:251-282`, `:486`), so
// it calls nothing
const KEYWORDS: [&[u8]; 9] = [
    b"case",
    b"for",
    b"if",
    b"packoffset",
    b"register",
    b"return",
    b"sizeof",
    b"switch",
    b"while",
];

/// The copy of `source`, of the spans `blocks` names alone where it names any, every other byte but a newline blanked.
pub(crate) fn copy(source: &[u8], blocks: Option<&[Range<usize>]>) -> Copy {
    let text = blocks.map_or_else(
        || source.to_vec(),
        |blocks| {
            let mut text: Vec<u8> = source
                .iter()
                .map(|&byte| if byte == b'\n' { b'\n' } else { b' ' })
                .collect();
            for block in blocks {
                text[block.clone()].copy_from_slice(&source[block.clone()]);
            }
            text
        },
    );
    let mut rewriter = Rewriter {
        text,
        at: 0,
        line_start: true,
        prev: Prev::Start,
        parens: 0,
        ternaries: Vec::new(),
        struct_head: false,
        case_label: false,
        braces: Vec::new(),
        declarations: Vec::new(),
        directives: Vec::new(),
        calls: Vec::new(),
    };
    rewriter.run();
    Copy {
        text: rewriter.text,
        declarations: rewriter.declarations,
        directives: rewriter.directives,
        calls: rewriter.calls,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prev {
    Start,
    Word,
    Literal,
    Punct(u8),
    Attribute,
}

struct Rewriter {
    text: Vec<u8>,
    at: usize,
    line_start: bool,
    prev: Prev,
    parens: usize,
    ternaries: Vec<usize>,
    struct_head: bool,
    case_label: bool,
    braces: Vec<Option<usize>>,
    declarations: Vec<Declaration>,
    directives: Vec<(usize, Directive)>,
    calls: Vec<(Option<usize>, Range<usize>)>,
}

const fn is_word_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

const fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

impl Rewriter {
    fn byte(&self, at: usize) -> u8 {
        self.text.get(at).copied().unwrap_or(0)
    }

    fn blank(&mut self, span: Range<usize>) {
        for byte in &mut self.text[span] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }

    fn run(&mut self) {
        while self.at < self.text.len() {
            let byte = self.text[self.at];
            match byte {
                b'\n' => {
                    self.line_start = true;
                    self.at += 1;
                }
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => self.at += 1,
                b'#' if self.line_start => self.directive(),
                b'/' if matches!(self.byte(self.at + 1), b'/' | b'*') => {
                    self.at = self.past_comment(self.at);
                }
                b'"' | b'\'' => {
                    self.at = self.past_literal(self.at);
                    self.token(Prev::Literal);
                }
                _ if is_word_start(byte) => self.word(),
                _ if byte.is_ascii_digit() => {
                    self.at = self.past_number(self.at);
                    self.token(Prev::Literal);
                }
                _ => self.punct(byte),
            }
        }
    }

    const fn token(&mut self, prev: Prev) {
        self.prev = prev;
        self.line_start = false;
    }

    // constraint: DSHL writes its own directives into an hlsl block, `##if shader == x`, which the C++ grammar refuses;
    // a conditional is copied as `#if 1` so that its branches stay apart, and DSHL's walk reads its condition, and
    // any other DSHL directive is blanked; a C directive is left as written, a `#define` body included
    fn directive(&mut self) {
        let start = self.at;
        let name = self.past_spaces(start + 2);
        let dshl = self.byte(start + 1) == b'#' && is_word_start(self.byte(name));
        self.skip_directive();
        let keyword = if dshl {
            name
        } else {
            self.past_spaces(start + 1)
        };
        let keyword = keyword..self.past_word(keyword);
        let conditional = match &self.text[keyword.clone()] {
            b"if" | b"ifdef" | b"ifndef" => Some(Directive::Opens),
            b"elif" | b"else" => Some(Directive::Branches),
            b"endif" => Some(Directive::Closes),
            _ => None,
        };
        (self.directives).extend(conditional.map(|directive| (start, directive)));
        if dshl {
            self.dshl_directive(start..self.at, keyword);
        } else {
            self.define(start..self.at, keyword);
        }
    }

    // constraint: a parenthesis right after the name of a `#define` opens its parameter list, and one after a blank
    // opens the text of a macro with no parameter list (DXC `Lex/PPDirectives.cpp:2123-2130`)
    fn define(&mut self, line: Range<usize>, keyword: Range<usize>) {
        let name = self.past_spaces(keyword.end);
        let name_end = self.past_word(name);
        if &self.text[keyword.clone()] == b"undef" {
            (self.directives).push((line.start, Directive::Undefines(name..name_end)));
        }
        if &self.text[keyword] != b"define" || name == name_end {
            return;
        }
        let parameters_end = self.past_parens(name_end);
        let declaration = parameters_end.map(|parameters_end| {
            self.declarations.push(Declaration {
                kind: SymbolKind::Macro,
                name: name..name_end,
                head: line.start..parameters_end,
                end: line.end,
            });
            self.declarations.len() - 1
        });
        let text = self.skip_blank(name_end);
        let text_end = self.past_word(text);
        let is_one_name = is_word_start(self.byte(text)) && self.skip_blank(text_end) >= line.end;
        if text < line.end && is_one_name {
            let renames = Directive::Renames(name..name_end, text..text_end);
            self.directives.push((line.start, renames));
        }
        let parameters = name_end..parameters_end.unwrap_or(name_end);
        self.text_calls(declaration, parameters, line.end);
    }

    /// Records each name that the text of a `#define`, from its `parameters` to `end`, calls itself: no parameter, no
    /// name that `##` builds and no member.
    fn text_calls(&mut self, declaration: Option<usize>, parameters: Range<usize>, end: usize) {
        let mut at = self.skip_blank(parameters.end);
        let mut before = 0;
        while at < end {
            let name = at..self.past_name(at);
            at = match self.text[at] {
                b'"' | b'\'' => self.past_literal(at),
                _ => name.end.max(at + 1),
            };
            let open = self.skip_blank(name.end);
            if !name.is_empty()
                && open < end
                && self.byte(open) == b'('
                && !matches!(before, b'.' | b'#')
                && !self.names_a_parameter(&parameters, &name)
                && !KEYWORDS.contains(&&self.text[name.clone()])
            {
                self.calls.push((declaration, name));
            }
            before = self.byte(at - 1);
            at = self.skip_blank(at);
        }
    }

    fn names_a_parameter(&self, parameters: &Range<usize>, name: &Range<usize>) -> bool {
        self.text[parameters.clone()]
            .split(|&byte| !is_word(byte))
            .any(|parameter| *parameter == self.text[name.clone()])
    }

    fn dshl_directive(&mut self, line: Range<usize>, keyword: Range<usize>) {
        match &self.text[keyword.clone()] {
            b"if" | b"elif" => {
                self.blank(keyword.end..line.end);
                self.text[line.start] = b' ';
                if keyword.end + 1 < line.end {
                    self.text[keyword.end + 1] = b'1';
                }
            }
            b"else" | b"endif" => self.text[line.start] = b' ',
            _ => self.blank(line),
        }
    }

    fn past_spaces(&self, mut at: usize) -> usize {
        while matches!(self.byte(at), b' ' | b'\t') {
            at += 1;
        }
        at
    }

    fn skip_directive(&mut self) {
        while self.at < self.text.len() {
            match self.text[self.at] {
                b'\\' if self.byte(self.at + 1) == b'\n' => self.at += 2,
                b'\\' if self.byte(self.at + 1) == b'\r' && self.byte(self.at + 2) == b'\n' => {
                    self.at += 3;
                }
                b'\n' => return,
                b'/' if self.byte(self.at + 1) == b'*' => self.at = self.past_comment(self.at),
                _ => self.at += 1,
            }
        }
    }

    fn past_comment(&self, at: usize) -> usize {
        if self.byte(at + 1) == b'/' {
            return self.text[at..]
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(self.text.len(), |end| at + end);
        }
        self.text[at + 2..]
            .windows(2)
            .position(|pair| pair == b"*/")
            .map_or(self.text.len(), |end| at + 2 + end + 2)
    }

    fn past_literal(&self, at: usize) -> usize {
        let quote = self.text[at];
        let mut end = at + 1;
        while end < self.text.len() {
            match self.text[end] {
                b'\\' => end += 2,
                b'\n' => return end,
                byte if byte == quote => return end + 1,
                _ => end += 1,
            }
        }
        self.text.len()
    }

    fn past_number(&self, at: usize) -> usize {
        let mut end = at;
        while end < self.text.len() {
            let byte = self.text[end];
            let sign = matches!(byte, b'+' | b'-') && matches!(self.text[end - 1], b'e' | b'E');
            if !(is_word(byte) || byte == b'.' || sign) {
                break;
            }
            end += 1;
        }
        end
    }

    fn past_word(&self, at: usize) -> usize {
        self.text[at..]
            .iter()
            .position(|&byte| !is_word(byte))
            .map_or(self.text.len(), |end| at + end)
    }

    /// The first byte past a name and the scopes it is written in, `ns::f` or `::f`, or `at` where none stands there.
    fn past_name(&self, at: usize) -> usize {
        let mut end = self.past_word(at);
        while self.text[end..].starts_with(b"::") {
            end = self.past_word(end + 2);
        }
        end
    }

    /// The first byte past blanks and comments from `at`.
    fn skip_blank(&self, mut at: usize) -> usize {
        while at < self.text.len() {
            match self.text[at] {
                b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c => at += 1,
                b'/' if matches!(self.byte(at + 1), b'/' | b'*') => at = self.past_comment(at),
                _ => return at,
            }
        }
        at
    }

    /// The first byte past a parenthesized list at `at`, if one opens there and closes.
    fn past_parens(&self, at: usize) -> Option<usize> {
        let mut depth = 0_usize;
        let mut end = at;
        while end < self.text.len() {
            match self.text[end] {
                b'(' => depth += 1,
                b')' if depth == 1 => return Some(end + 1),
                b')' => depth -= 1,
                b'"' | b'\'' => {
                    end = self.past_literal(end);
                    continue;
                }
                b';' | b'{' | b'}' => return None,
                _ => {}
            }
            if depth == 0 {
                return None;
            }
            end += 1;
        }
        None
    }

    /// The first byte past a name and the parenthesized list after it, `register(t0)` or `TEXCOORD0`.
    fn past_annotation(&self, at: usize) -> Option<usize> {
        let at = self.skip_blank(at);
        if !is_word_start(self.byte(at)) {
            return None;
        }
        let end = self.past_word(at);
        let next = self.skip_blank(end);
        if self.byte(next) == b'(' {
            self.past_parens(next)
        } else {
            Some(end)
        }
    }

    const fn opens_a_statement(&self) -> bool {
        matches!(
            self.prev,
            Prev::Start | Prev::Attribute | Prev::Punct(b';' | b'{' | b'}')
        )
    }

    fn word(&mut self) {
        let start = self.at;
        let end = self.past_word(start);
        self.at = end;
        let word = &self.text[start..end];
        let next = self.skip_blank(end);
        if MODIFIERS.contains(&word) && is_word_start(self.byte(next)) {
            self.blank(start..end);
            return;
        }
        if matches!(word, b"cbuffer" | b"tbuffer")
            && matches!(self.prev, Prev::Start | Prev::Punct(b';' | b'{' | b'}'))
            && is_word_start(self.byte(next))
        {
            self.buffer(start, next);
            return;
        }
        if self.opens_a_statement()
            && word.len() > 1
            && word
                .iter()
                .all(|&byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
            && (matches!(
                &self.text[next..self.past_word(next)],
                b"for" | b"while" | b"do" | b"if" | b"switch"
            ) || (self.byte(next) == b'{' && !self.braces.is_empty()))
        {
            self.blank(start..end);
            self.token(Prev::Attribute);
            return;
        }
        match word {
            b"struct" | b"class" => self.struct_head = true,
            b"case" | b"default" => self.case_label = true,
            _ => {}
        }
        self.token(Prev::Word);
    }

    // constraint: a cbuffer's members are globals, read by their names alone, since its scope is transparent (DXC
    // `Parse/ParseHLSL.cpp:29`, `AST/DeclBase.cpp:913`), so the copy blanks its head and its braces and keeps its
    // members at file scope; the buffer comes back as a symbol
    fn buffer(&mut self, start: usize, name: usize) {
        let name_end = self.past_word(name);
        let Some(open) = self.text[name_end..]
            .iter()
            .position(|&byte| matches!(byte, b'{' | b';'))
            .map(|offset| name_end + offset)
            .filter(|&open| self.text[open] == b'{')
        else {
            self.token(Prev::Word);
            return;
        };
        self.blank(start..open + 1);
        self.declarations.push(Declaration {
            kind: SymbolKind::Namespace,
            name: name..name_end,
            head: start..open,
            end: open + 1,
        });
        self.braces.push(Some(self.declarations.len() - 1));
        self.at = open + 1;
        self.token(Prev::Punct(b'{'));
    }

    fn close_buffer(&mut self, buffer: usize, brace: usize) {
        let next = self.skip_blank(brace + 1);
        let end = if self.byte(next) == b';' {
            next + 1
        } else {
            brace + 1
        };
        self.blank(brace..end);
        self.at = end;
        self.declarations[buffer].end = end;
    }

    fn punct(&mut self, byte: u8) {
        let at = self.at;
        self.at += 1;
        match byte {
            b'{' => {
                self.braces.push(None);
                self.struct_head = false;
                self.ternaries.clear();
            }
            b'}' => {
                self.ternaries.clear();
                if let Some(Some(buffer)) = self.braces.pop() {
                    self.close_buffer(buffer, at);
                }
            }
            b';' => {
                self.struct_head = false;
                self.case_label = false;
                self.ternaries.clear();
            }
            b'(' => self.parens += 1,
            b')' => {
                self.parens = self.parens.saturating_sub(1);
                let parens = self.parens;
                self.ternaries.retain(|&depth| depth <= parens);
            }
            b'?' => self.ternaries.push(self.parens),
            b':' if self.byte(self.at) == b':' => self.at += 1,
            b':' => {
                if self.ternaries.last() == Some(&self.parens) {
                    self.ternaries.pop();
                } else if self.case_label {
                    self.case_label = false;
                } else if !self.struct_head
                    && matches!(self.prev, Prev::Word | Prev::Punct(b')' | b']'))
                {
                    self.semantics(at);
                }
            }
            // constraint: DSHL names a resource's register slot after its name in an hlsl block, `buf@uav`
            // (`prog/tools/ShaderCompiler2/changelog.md:71`), and `@` is no C++ token
            b'@' if self.prev == Prev::Word && is_word_start(self.byte(self.at)) => {
                let end = self.past_word(self.at);
                self.blank(at..end);
                self.at = end;
                return;
            }
            b'[' if self.opens_a_statement() && self.byte(self.at) != b'[' => {
                if let Some(end) = self
                    .past_annotation(self.at)
                    .map(|end| self.skip_blank(end))
                    .filter(|&end| self.byte(end) == b']')
                {
                    self.blank(at..end + 1);
                    self.at = end + 1;
                    self.token(Prev::Attribute);
                    return;
                }
            }
            _ => {}
        }
        self.token(Prev::Punct(byte));
    }

    // constraint: a semantic, a `register` or a `packoffset` after a declarator, a parameter or a function's head is
    // HLSL's `: name` (DXC `Parse/ParseDecl.cpp:344`, `MaybeParseHLSLAttributes`), which C++ reads as a bit-field at
    // best; a width is a number, and a ternary's `:` closes a `?`
    fn semantics(&mut self, colon: usize) {
        let mut end = colon + 1;
        loop {
            let Some(past) = self.past_annotation(end) else {
                return;
            };
            let next = self.skip_blank(past);
            match self.byte(next) {
                b':' if self.byte(next + 1) != b':' => end = next + 1,
                b',' | b')' | b';' | b'{' | b'=' => {
                    self.blank(colon..past);
                    self.at = past;
                    return;
                }
                _ => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copied(source: &str) -> String {
        let copy = copy(source.as_bytes(), None);
        assert_eq!(copy.text.len(), source.len(), "the copy keeps every offset");
        String::from_utf8(copy.text).unwrap()
    }

    #[test]
    fn a_semantic_a_register_and_a_qualifier_are_blanked_where_hlsl_writes_them() {
        assert_eq!(
            copied(
                "float4 main(in float4 pos : SV_Position, out float d : SV_Depth) : SV_Target {}\n"
            ),
            "float4 main(   float4 pos              ,     float d           )             {}\n"
        );
        assert_eq!(
            copied(
                "Texture2D<float4> tex : register(t0, space1);\nstruct V { float4 p : POSITION; };\n"
            ),
            "Texture2D<float4> tex                       ;\nstruct V { float4 p           ; };\n"
        );
    }

    #[test]
    fn a_ternary_a_bit_field_a_case_label_and_a_base_list_keep_their_colons() {
        let source = concat!(
            "struct B : A { uint bits : 3; };\n",
            "int f(int c) { switch (c) { case K: return c ? one : two; } }\n",
        );

        assert_eq!(copied(source), source);
    }

    #[test]
    fn a_qualifier_word_stays_where_it_names_a_value() {
        let source = "float sample = 1;\nfloat line = sample * point;\n";

        assert_eq!(copied(source), source);
    }

    #[test]
    fn an_attribute_and_a_macro_in_its_place_are_blanked_but_an_index_stays() {
        assert_eq!(
            copied(
                "[numthreads(8, 8, 1)]\nvoid main() { [unroll] for (;;) {} UNROLL for (;;) { a[i] = b[j]; } }\n"
            ),
            "                     \nvoid main() {          for (;;) {}        for (;;) { a[i] = b[j]; } }\n"
        );
        assert_eq!(
            copied("void f() { IF_BACK_FACE { x = 1; } }\n"),
            "void f() {              { x = 1; } }\n"
        );
    }

    #[test]
    fn a_constant_buffer_keeps_its_members_as_globals_and_is_recorded() {
        let source = "cbuffer Frame : register(b0)\n{\n  float4 tint;\n};\nfloat4 after;\n";
        let copy = copy(source.as_bytes(), None);

        assert_eq!(
            String::from_utf8(copy.text).unwrap(),
            "                            \n \n  float4 tint;\n  \nfloat4 after;\n"
        );
        assert_eq!(
            copy.declarations,
            [Declaration {
                kind: SymbolKind::Namespace,
                name: 8..13,
                head: 0..29,
                end: 48,
            }]
        );
    }

    #[test]
    fn a_block_keeps_its_own_text_and_dshl_s_directives_read_as_c_conditionals() {
        let source = concat!(
            "shader s {\n  hlsl {\n##if x == y\n  float a@f1;\n##elif z\n  float b;\n",
            "##else\n##assert(1)\n##endif\n  }\n}\n",
        );
        let start = source.find("hlsl {").unwrap() + 6;
        let end = source.rfind("  }").unwrap();
        let block = start..end;
        let copy = copy(source.as_bytes(), Some(std::slice::from_ref(&block)));

        assert_eq!(
            String::from_utf8(copy.text).unwrap(),
            concat!(
                "          \n        \n #if 1     \n  float a   ;\n #elif 1\n  float b;\n",
                " #else\n           \n #endif\n   \n \n",
            )
        );
    }

    #[test]
    fn comments_literals_and_a_define_body_are_left_as_written() {
        let source =
            "// out float a : X;\n#define LOOP [loop] for\nstring s = \"out float\"; /* [x] */\n";

        assert_eq!(copied(source), source);
    }
}
