use std::collections::HashSet;

use kartta_lang::{
    Banner, CallRef, FILE_SCOPE, RawDirective, RawExtraction, Receiver, Symbol, SymbolFlags,
    SymbolId, SymbolKind, UseRef,
};

use crate::lex::{Lexer, Mode, Word};

const BANNER: Banner = Banner::new().with_lines(&["#"]);

const INCLUDE_FORM: u32 = 0;
pub(crate) const SOURCE_FORM: u32 = 1;
pub(crate) const LOCATION_FORM: u32 = 2;

// constraint: the public Dagor Engine's build rules include a jamfile for each word of these lists, which a target's
// jamfile assigns: a path as written for `Dependencies`, `$(Root)/prog/<word>/jamfile` for `UseProgLibs` and
// `ImportProgLibs`, `$(Root)/<word>/jamfile` for `UseRootLibs` (`prog/_jBuild/jBuild.jam:583-600` at 9639942d
// gathers them, `:1742-1757` includes each)
const DEPENDENCY_LISTS: [(&str, &str, &str); 4] = [
    ("Dependencies", "", ""),
    ("UseProgLibs", "$(Root)/prog/", "/jamfile"),
    ("ImportProgLibs", "$(Root)/prog/", "/jamfile"),
    ("UseRootLibs", "$(Root)/", "/jamfile"),
];

// constraint: the modifiers `jam_src/jamgram.yy:283-297` lets an `actions` statement carry before its name
const ACTION_FLAGS: [&[u8]; 6] = [
    b"updated",
    b"together",
    b"ignore",
    b"quietly",
    b"piecemeal",
    b"existing",
];

pub(crate) fn raw_walk(source: &[u8]) -> RawExtraction {
    let mut reader = Reader {
        source,
        lexer: Lexer::new(source),
        frames: Vec::new(),
        locals: Vec::new(),
        assigned: HashSet::new(),
        flags: SymbolFlags::empty().with_generated(BANNER.opens(source)),
        raw: RawExtraction::default(),
    };
    while let Some(word) = reader.lexer.next() {
        reader.statement(word);
    }
    let last = reader.lexer.line();
    for frame in reader.frames.drain(..) {
        if let Frame::Rule { id, .. } = frame {
            close_symbol(&mut reader.raw, id, last);
        }
    }
    reader.raw
}

/// A block the reader is inside of, a rule's body or any other `{ ... }`, with the count of the names declared local
/// before it: a `local` holds to the end of its block (jam_src/jamgram.yy:105-108).
enum Frame {
    Block { locals: usize },
    Rule { id: SymbolId, locals: usize },
}

/// What the words of an assigned list name besides the globals they read.
#[derive(Clone, Copy)]
enum Naming {
    Nothing,
    /// A jamfile to include, its path the word between the prefix and the suffix.
    Dependency(&'static str, &'static str),
    /// A file the target builds, below the directory `Location` names.
    Source,
    /// The directory the sources after it lie in, which an assignment of no word or of a word with an expansion leaves
    /// to none the extraction can spell.
    Location,
}

/// What a bracketed call `[ ... ]` expects next (`jam_src/jamgram.yy:255-270`).
#[derive(Clone, Copy)]
enum Head {
    Name,
    OnTarget,
    NameOrReturn,
    Arguments,
}

impl Head {
    const fn past_argument(self) -> Self {
        match self {
            Self::OnTarget => Self::NameOrReturn,
            Self::Name | Self::NameOrReturn | Self::Arguments => Self::Arguments,
        }
    }
}

struct Reader<'s> {
    source: &'s [u8],
    lexer: Lexer<'s>,
    frames: Vec<Frame>,
    locals: Vec<String>,
    assigned: HashSet<String>,
    flags: SymbolFlags,
    raw: RawExtraction,
}

impl Reader<'_> {
    fn statement(&mut self, word: Word) {
        match word.keyword(self.source, Mode::Normal) {
            Some(b"{") => self.frames.push(Frame::Block {
                locals: self.locals.len(),
            }),
            Some(b"}") => self.close(word),
            Some(b"rule") => self.rule(word),
            Some(b"actions") => self.actions(word),
            Some(b"local") => self.local(),
            Some(b"for") => self.for_loop(),
            Some(b"if" | b"while") => self.condition(),
            Some(b"include") => self.include(word),
            Some(b"switch" | b"return" | b"break" | b"continue") => self.list(),
            Some(b"case") => self.case(),
            Some(b"on") => self.argument(),
            Some(b"[") => {
                self.bracket();
                self.after_head(None);
            }
            Some(_) => {}
            None => self.after_head(Some(word)),
        }
    }

    fn site(&self) -> SymbolId {
        let rule = |frame: &Frame| {
            if let Frame::Rule { id, .. } = frame {
                Some(*id)
            } else {
                None
            }
        };
        self.frames
            .iter()
            .rev()
            .find_map(rule)
            .unwrap_or(FILE_SCOPE)
    }

    // constraint: a word invokes the rule it spells, and one whose spelling holds an expansion invokes the rules the
    // expansion names, which the extraction cannot spell (jam_src/Jam.html:370-374)
    fn call(&mut self, word: Word) {
        let callee = word.text(self.source);
        if callee.contains("$(") {
            let site = self.site();
            self.expansions(callee.as_bytes(), word.line, site);
            return;
        }
        let call = CallRef::new(self.site(), callee.into_owned(), None, word.line);
        self.raw.calls.push(call);
    }

    fn reads(&mut self, word: Word) {
        let text = word.text(self.source);
        let site = self.site();
        self.expansions(text.as_bytes(), word.line, site);
    }

    // constraint: `$(name)` reads the variable `name` up to a modifier or a subscript, and an expansion inside a
    // name's spelling, `$(x$(y))`, reads only `y` (jam_src/expand.c:91-157); a rule's argument, `$(1)` to `$(9)`,
    // `$(<)` and `$(>)`, and a name the scope declared local read no global
    fn expansions(&mut self, text: &[u8], mut line: u32, site: SymbolId) {
        let mut rest = text;
        while let Some(at) = rest.iter().position(|&byte| byte == b'$' || byte == b'\n') {
            let after = rest.get(at..).unwrap_or_default();
            rest = after.get(1..).unwrap_or_default();
            if after.first() == Some(&b'\n') {
                line += 1;
                continue;
            }
            let Some(spelled) = rest.strip_prefix(b"(") else {
                continue;
            };
            let end = (spelled.iter())
                .position(|byte| matches!(byte, b':' | b'[' | b')' | b'$' | b'\n'))
                .unwrap_or(spelled.len());
            let (name, past) = spelled.split_at(end);
            if name.is_empty() || past.first() == Some(&b'$') || is_argument(name) {
                continue;
            }
            let name = String::from_utf8_lossy(name);
            if !self.locals.iter().any(|local| *local == name) {
                let read = UseRef::new(site, name.into_owned(), Receiver::Bare, line);
                self.raw.uses.push(read);
            }
        }
    }

    fn in_rule(&self) -> bool {
        self.frames
            .iter()
            .any(|frame| matches!(frame, Frame::Rule { .. }))
    }

    fn close(&mut self, word: Word) {
        match self.frames.pop() {
            Some(Frame::Rule { id, locals }) => {
                close_symbol(&mut self.raw, id, word.line);
                self.locals.truncate(locals);
            }
            Some(Frame::Block { locals }) => self.locals.truncate(locals),
            None => {}
        }
    }

    // constraint: `rule NAME params { block }` (jam_src/jamgram.yy:137); a rule invoked as a statement or in brackets
    // runs the procedure the last `rule` of its name saved (jam_src/compile.c:736-742)
    fn rule(&mut self, keyword: Word) {
        let Some(name) = self.lexer.next() else {
            return;
        };
        let locals = self.locals.len();
        while let Some(word) = self.lexer.peek() {
            match word.keyword(self.source, Mode::Normal) {
                Some(b":") => {}
                Some(_) => break,
                None => self.locals.push(word.text(self.source).into_owned()),
            }
            self.lexer.next();
        }
        let Some(open) = self
            .lexer
            .peek()
            .filter(|word| word.is(self.source, Mode::Normal, b"{"))
        else {
            self.locals.truncate(locals);
            return;
        };
        self.lexer.next();
        let symbol = self.symbol(name, SymbolKind::Function, (keyword, open));
        let id = self.raw.push_symbol(symbol);
        self.frames.push(Frame::Rule { id, locals });
    }

    // constraint: `actions eflags NAME bindlist { STRING }` (jam_src/jamgram.yy:141); the body is shell text, which the
    // reader skips
    fn actions(&mut self, keyword: Word) {
        let name = loop {
            let word = self.lexer.next();
            match word.and_then(|word| word.keyword(self.source, Mode::Normal)) {
                Some(flag) if ACTION_FLAGS.contains(&flag) => {}
                Some(b"maxline") => {
                    self.lexer.next();
                }
                _ => break word,
            }
        };
        let Some(name) = name else {
            return;
        };
        if self
            .lexer
            .peek()
            .is_some_and(|word| word.is(self.source, Mode::Normal, b"bind"))
        {
            self.lexer.next();
            self.list();
        }
        let Some(open) = self
            .lexer
            .peek()
            .filter(|word| word.is(self.source, Mode::Normal, b"{"))
        else {
            return;
        };
        self.lexer.next();
        let symbol = self.symbol(name, SymbolKind::Function, (keyword, open));
        let id = self.raw.push_symbol(symbol);
        let (body, line) = self.lexer.action_body();
        self.expansions(body, line, id);
        let close = self
            .lexer
            .next()
            .map_or_else(|| self.lexer.line(), |word| word.line);
        close_symbol(&mut self.raw, id, close);
    }

    fn symbol(&self, name: Word, kind: SymbolKind, (head, open): (Word, Word)) -> Symbol {
        let mut symbol = Symbol::new(name.text(self.source), kind, head.line, open.line);
        symbol.exported = true;
        symbol.flags = self.flags;
        symbol.signature = self.source.get(head.start..open.start).map(|written| {
            String::from_utf8_lossy(written)
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        });
        symbol
    }

    // constraint: `include` reads the first file its list names and no other (jam_src/compile.c:320-342)
    fn include(&mut self, keyword: Word) {
        if let Some(first) = self
            .lexer
            .peek()
            .filter(|word| word.keyword(self.source, Mode::List).is_none())
        {
            let spec = first.text(self.source).into_owned();
            (self.raw.directives).push(RawDirective::new(INCLUDE_FORM, spec, keyword.line));
        }
        self.list();
    }

    // constraint: `local list ;` and `local list = list ;` (jam_src/jamgram.yy:105-108) set no global, and neither
    // does a `for` loop's variable, which the loop resets for each value (jam_src/compile.c:271)
    fn local(&mut self) {
        while let Some(word) = self.lexer.peek() {
            match word.keyword(self.source, Mode::List) {
                Some(b"[") => {
                    self.lexer.next();
                    self.bracket();
                }
                Some(_) => break,
                None => {
                    self.lexer.next();
                    self.locals.push(word.text(self.source).into_owned());
                }
            }
        }
        if self
            .lexer
            .peek()
            .is_some_and(|word| word.is(self.source, Mode::Normal, b"="))
        {
            self.lexer.next();
            self.list();
        }
    }

    fn for_loop(&mut self) {
        let locals = self.locals.len();
        if let Some(variable) = self.lexer.next() {
            self.locals.push(variable.text(self.source).into_owned());
        }
        if (self.lexer.peek()).is_some_and(|word| word.is(self.source, Mode::Normal, b"in")) {
            self.lexer.next();
        }
        self.list();
        if (self.lexer.peek()).is_some_and(|word| word.is(self.source, Mode::Normal, b"{")) {
            self.lexer.next();
            self.frames.push(Frame::Block { locals });
        } else {
            self.locals.truncate(locals);
        }
    }

    fn case(&mut self) {
        self.lexer.next();
        if self
            .lexer
            .peek()
            .is_some_and(|word| word.is(self.source, Mode::Normal, b":"))
        {
            self.lexer.next();
        }
    }

    fn condition(&mut self) {
        let mut depth = 0_usize;
        while let Some(word) = self.lexer.peek() {
            match word.keyword(self.source, Mode::Normal) {
                Some(b"{" | b";" | b"}") if depth == 0 => return,
                Some(b"(") => depth += 1,
                Some(b")") => depth = depth.saturating_sub(1),
                Some(b"[") => {
                    self.lexer.next();
                    self.bracket();
                    continue;
                }
                Some(_) => {}
                None => self.reads(word),
            }
            self.lexer.next();
        }
    }

    // constraint: after a statement's first argument, `=`, `+=`, `?=` or `default =` assign the variable it names,
    // `on` a variable on targets, and anything else invokes the rule it names (jam_src/jamgram.yy:115-120)
    fn after_head(&mut self, head: Option<Word>) {
        let Some(next) = self.lexer.peek() else {
            return;
        };
        match next.keyword(self.source, Mode::Normal) {
            Some(b"=" | b"+=" | b"?=") => {
                self.lexer.next();
                self.assignment(head);
            }
            Some(b"default") => {
                self.lexer.next();
                if self
                    .lexer
                    .peek()
                    .is_some_and(|word| word.is(self.source, Mode::Normal, b"="))
                {
                    self.lexer.next();
                }
                self.assignment(head);
            }
            Some(b"on") => {
                if let Some(head) = head {
                    self.reads(head);
                }
                self.lexer.next();
                self.list();
                self.lexer.next();
                self.list();
            }
            _ => {
                if let Some(head) = head {
                    self.call(head);
                }
                self.lists();
            }
        }
    }

    // constraint: an assignment outside every rule's body sets a global, which the file's first such assignment of a
    // name defines; one in a body runs only with the rule, and a name the file declared `local` stays local
    fn assignment(&mut self, head: Option<Word>) {
        if let Some(head) = head {
            self.reads(head);
        }
        let naming = head.map_or(Naming::Nothing, |head| self.naming(&head));
        if let (Naming::Location, Some(head)) = (naming, head) {
            (self.raw.directives).push(RawDirective::new(LOCATION_FORM, String::new(), head.line));
        }
        self.list_naming(naming);
        let Some(name) = head.filter(|_| !self.in_rule()) else {
            return;
        };
        let text = name.text(self.source);
        let local = self.locals.iter().any(|local| *local == text);
        if local || text.contains("$(") || self.assigned.contains(text.as_ref()) {
            return;
        }
        let end = self
            .lexer
            .peek()
            .filter(|word| word.is(self.source, Mode::Normal, b";"))
            .map_or(name.line, |word| word.line);
        let mut symbol = Symbol::new(text.as_ref(), SymbolKind::Variable, name.line, end);
        symbol.exported = true;
        symbol.flags = self.flags;
        self.assigned.insert(text.into_owned());
        self.raw.push_symbol(symbol);
    }

    // constraint: the public Dagor Engine's build rules compile each word of a target's `Sources`, or of
    // `Sources(<target>)` for one of several targets, as `$(Location)/<word>` below `$(Root)`, `Location` being
    // the directory the jamfile assigns (`prog/_jBuild/jBuild.jam:412`, `:555`, `:2280-2281`, `:2357` and `:940` at
    // 9639942d)
    fn naming(&self, head: &Word) -> Naming {
        let name = head.text(self.source);
        if name == "Sources"
            || name
                .strip_prefix("Sources(")
                .is_some_and(|rest| rest.ends_with(')'))
        {
            return Naming::Source;
        }
        if name == "Location"
            && !self.in_rule()
            && !self.locals.iter().any(|local| local == "Location")
        {
            return Naming::Location;
        }
        DEPENDENCY_LISTS
            .iter()
            .find(|(list, ..)| *list == name)
            .map_or(Naming::Nothing, |&(_, prefix, suffix)| {
                Naming::Dependency(prefix, suffix)
            })
    }

    fn lists(&mut self) {
        loop {
            self.list();
            if !self
                .lexer
                .peek()
                .is_some_and(|word| word.is(self.source, Mode::List, b":"))
            {
                return;
            }
            self.lexer.next();
        }
    }

    fn list(&mut self) {
        self.list_naming(Naming::Nothing);
    }

    fn list_naming(&mut self, naming: Naming) {
        while let Some(word) = self.lexer.peek() {
            match word.keyword(self.source, Mode::List) {
                Some(b"[") => {
                    self.lexer.next();
                    self.bracket();
                }
                Some(_) => return,
                None => {
                    self.lexer.next();
                    self.reads(word);
                    self.named(word, naming);
                }
            }
        }
    }

    fn named(&mut self, word: Word, naming: Naming) {
        if matches!(naming, Naming::Nothing) {
            return;
        }
        let text = word.text(self.source);
        let (form, spec) = match naming {
            Naming::Nothing => return,
            Naming::Dependency(prefix, suffix) => (INCLUDE_FORM, format!("{prefix}{text}{suffix}")),
            Naming::Source | Naming::Location if text.contains("$(") => return,
            Naming::Source => (SOURCE_FORM, text.into_owned()),
            Naming::Location => (LOCATION_FORM, text.into_owned()),
        };
        (self.raw.directives).push(RawDirective::new(form, spec, word.line));
    }

    fn argument(&mut self) {
        match self.lexer.next() {
            Some(word) if word.is(self.source, Mode::Normal, b"[") => self.bracket(),
            Some(word) => self.reads(word),
            None => {}
        }
    }

    fn bracket_word(&mut self, head: Head, word: Word) {
        match head {
            Head::Name | Head::NameOrReturn => self.call(word),
            Head::OnTarget | Head::Arguments => self.reads(word),
        }
    }

    // constraint: brackets nest without bound, so their heads sit on the heap rather than on the call stack
    fn bracket(&mut self) {
        let mut heads = vec![Head::Name];
        while let Some(word) = self.lexer.peek() {
            let Some(&head) = heads.last() else {
                return;
            };
            let mode = match head {
                Head::Arguments => Mode::List,
                Head::Name | Head::OnTarget | Head::NameOrReturn => Mode::Normal,
            };
            match word.keyword(self.source, mode) {
                Some(b"[") => heads.push(Head::Name),
                Some(b"]") => {
                    heads.pop();
                    let past = heads.last().map(|outer| outer.past_argument());
                    replace_last(&mut heads, past);
                }
                Some(b"on") if matches!(head, Head::Name) => {
                    replace_last(&mut heads, Some(Head::OnTarget));
                }
                Some(b"return") if matches!(head, Head::NameOrReturn) => {
                    replace_last(&mut heads, Some(Head::Arguments));
                }
                Some(b":") if matches!(head, Head::Arguments) => {}
                Some(_) => return,
                None => {
                    self.bracket_word(head, word);
                    replace_last(&mut heads, Some(head.past_argument()));
                }
            }
            self.lexer.next();
            if heads.is_empty() {
                return;
            }
        }
    }
}

const fn is_argument(name: &[u8]) -> bool {
    matches!(name, [b'1'..=b'9' | b'<' | b'>'])
}

const fn replace_last(heads: &mut [Head], head: Option<Head>) {
    if let (Some(last), Some(head)) = (heads.last_mut(), head) {
        *last = head;
    }
}

fn close_symbol(raw: &mut RawExtraction, id: SymbolId, line: u32) {
    if let Some(symbol) = usize::try_from(id.0)
        .ok()
        .and_then(|at| raw.symbols.get_mut(at))
    {
        symbol.end_line = line;
    }
}
