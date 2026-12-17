//! Prints the raw extraction of each file named, as the language that claims the file extracts it, without a build.
//!
//! By default each file prints in the extraction's pretty `Debug` form: a snippet's symbols, calls, local calls and
//! uses. With `--rows`, each symbol, call, local call and use is one tab-separated row instead:
//!
//! file \t kind \t name \t receiver \t line \t site \t field=value...
//!
//! - kind: `symbol`, `call`, `local` (a call the language binds to a local symbol) or `use`.
//! - name: a symbol's qualified name, a call's callee as written, the called local's qualified name, a use's name.
//! - receiver: `-` where none is written, as for a bare call, a symbol and a local call; a call's `path:<type>`, with
//!   nothing after the colon where the language cannot name the type; a use's `own`, `qualifier:<qualifier>` or
//!   `path:<type>`.
//! - site: the qualified name of the symbol whose body holds the call or the use; `-` at file scope and for a symbol.
//! - field=value, one column each: every other field of the record as `Debug` writes its value, a symbol's `name` only
//!   where it differs from the qualified name, except a value of `false`, `None`, `""`, `[]` or a type's wrapper of
//!   `0`, as an empty set of flags, so a field a record gains shows with no edit here.
//!
//! A tab, a line break or a backslash in the file, the name, the receiver or the site is written `\t`, `\n`, `\r` or
//! `\\`; `Debug` escapes a field's value. A file no language claims has no row and a line on stderr.
//!
//! usage: extract [--rows] <file>...

use std::borrow::Cow;
use std::io::{self, BufWriter, Write};

use kartta_lang::{FILE_SCOPE, RawExtraction, Receiver, SymbolId};

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let rows = files.first().is_some_and(|first| first == "--rows");
    if rows {
        files.remove(0);
    }
    assert!(!files.is_empty(), "usage: extract [--rows] <file>...");
    let languages = kartta_languages::all();
    let mut out = BufWriter::new(io::stdout().lock());
    for file in &files {
        let Some(language) = languages.iter().find(|language| language.claims(file)) else {
            if rows {
                eprintln!("{file}: no language claims it");
            } else {
                writeln!(out, "{file}: no language claims it").expect("stdout");
            }
            continue;
        };
        let bytes = std::fs::read(file).unwrap_or_else(|error| panic!("{file}: {error}"));
        let raw = language.extract(&bytes);
        if rows {
            write_rows(&mut out, file, &raw).expect("stdout");
        } else {
            writeln!(out, "{file} ({}):\n{raw:#?}", language.name()).expect("stdout");
        }
    }
    out.flush().expect("stdout");
}

struct Row<'a> {
    file: &'a str,
    kind: &'a str,
    name: &'a str,
    receiver: Cow<'a, str>,
    line: u32,
    site: &'a str,
}

impl Row<'_> {
    /// Writes the row with each set field of the record's `Debug` text that no column of the row holds.
    fn write(&self, out: &mut impl Write, debug: &str, columns: &[&str]) -> io::Result<()> {
        write!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}",
            self.file,
            self.kind,
            cell(self.name),
            cell(&self.receiver),
            self.line,
            cell(self.site)
        )?;
        for field in fields(debug) {
            let Some((name, value)) = field.split_once(": ") else {
                continue;
            };
            if !columns.contains(&name) && !is_unset(value) {
                write!(out, "\t{name}={value}")?;
            }
        }
        writeln!(out)
    }
}

fn write_rows(out: &mut impl Write, file: &str, raw: &RawExtraction) -> io::Result<()> {
    let named = |id: SymbolId| raw.symbols[id.0 as usize].qualified_name.as_str();
    let site = |id: SymbolId| if id == FILE_SCOPE { "-" } else { named(id) };
    let escaped = cell(file);
    let file = escaped.as_ref();
    for symbol in &raw.symbols {
        let row = Row {
            file,
            kind: "symbol",
            name: &symbol.qualified_name,
            receiver: "-".into(),
            line: symbol.line,
            site: "-",
        };
        let columns: &[&str] = if symbol.name == symbol.qualified_name {
            &["name", "qualified_name", "line"]
        } else {
            &["qualified_name", "line"]
        };
        row.write(out, &format!("{symbol:?}"), columns)?;
    }
    for call in &raw.calls {
        let receiver = call
            .receiver
            .as_ref()
            .map_or("-".into(), |path| format!("path:{path}").into());
        let row = Row {
            file,
            kind: "call",
            name: &call.callee,
            receiver,
            line: call.line,
            site: site(call.site_of),
        };
        row.write(out, &format!("{call:?}"), &["site_of", "callee", "receiver", "line"])?;
    }
    for call in &raw.local_calls {
        let row = Row {
            file,
            kind: "local",
            name: named(call.local),
            receiver: "-".into(),
            line: call.line,
            site: site(call.site_of),
        };
        row.write(out, &format!("{call:?}"), &["site_of", "local", "line"])?;
    }
    for name_use in &raw.uses {
        let receiver = match &name_use.receiver {
            Receiver::Bare => "-".into(),
            Receiver::Own => "own".into(),
            Receiver::Qualifier(qualifier) => format!("qualifier:{qualifier}").into(),
            Receiver::Path(path) => format!("path:{path}").into(),
            other => format!("{other:?}").into(),
        };
        let row = Row {
            file,
            kind: "use",
            name: &name_use.name,
            receiver,
            line: name_use.line,
            site: site(name_use.site_of),
        };
        row.write(out, &format!("{name_use:?}"), &["site_of", "name", "receiver", "line"])?;
    }
    Ok(())
}

fn cell(text: &str) -> Cow<'_, str> {
    if !text.contains(['\t', '\n', '\r', '\\']) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.replace('\\', "\\\\")
            .replace('\t', "\\t")
            .replace('\n', "\\n")
            .replace('\r', "\\r"),
    )
}

/// Whether a field's `Debug` value is the one a record holds when the field says nothing of it.
fn is_unset(value: &str) -> bool {
    matches!(value, "false" | "None" | "\"\"" | "[]")
        || value
            .strip_suffix("(0)")
            .is_some_and(|wrapper| wrapper != "Some" && wrapper.chars().all(char::is_alphanumeric))
}

/// The `name: value` parts of a derived `Debug` struct text, split at the commas outside brackets and strings.
fn fields(debug: &str) -> Vec<&str> {
    let body = debug
        .split_once(" { ")
        .and_then(|(_, rest)| rest.strip_suffix(" }"))
        .unwrap_or("");
    let mut parts = Vec::new();
    let (mut depth, mut in_string, mut escaped, mut start) = (0usize, false, false, 0);
    for (at, byte) in body.bytes().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            _ if in_string => {}
            b'[' | b'{' | b'(' => depth += 1,
            b']' | b'}' | b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(body[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    if start < body.len() {
        parts.push(body[start..].trim());
    }
    parts
}
