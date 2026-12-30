use std::ops::Range;

/// A copy of `source` whose zsh expansions the Bash grammar reads, every other byte and every position the source's;
/// `None` where it holds none.
pub(crate) fn readable_expansions(source: &[u8]) -> Option<Vec<u8>> {
    let mut copy = None;
    let mut read = 0;
    while let Some(found) = source[read..].windows(2).position(|pair| pair == b"${") {
        let open = read + found;
        read = open + 2;
        if is_escaped(source, open) || !is_zsh_alone(&source[read..]) {
            continue;
        }
        match Expansion::ending(source, read) {
            Ok(expansion) => {
                expansion.fill(copy.get_or_insert_with(|| source.to_vec()), open);
                read = expansion.close + 1;
            }
            Err(stopped) => read = stopped,
        }
    }
    copy
}

// constraint: zsh takes flags in parentheses, an operator such as `+` or `=`, an omitted name or a nested expansion
// where Bash takes the name (zsh 9f2a94f1, `Doc/Zsh/expn.yo`, "Parameter Expansion")
const fn is_zsh_alone(parameter: &[u8]) -> bool {
    matches!(
        parameter,
        [b'(' | b'+' | b'=' | b'~' | b'^' | b':' | b'"', ..] | [b'$', b'{' | b'(', ..]
    )
}

fn is_escaped(source: &[u8], at: usize) -> bool {
    let backslashes = source[..at]
        .iter()
        .rev()
        .take_while(|byte| **byte == b'\\')
        .count();
    backslashes % 2 == 1
}

struct Expansion {
    close: usize,
    substitutions: Vec<Range<usize>>,
}

impl Expansion {
    /// The expansion whose text starts at `start`, or the byte that stops the reading before its brace closes: the end
    /// of its line or a `'`, which can end a string that holds `${` as text. Neither stops it inside a command
    /// substitution.
    fn ending(source: &[u8], start: usize) -> Result<Self, usize> {
        let mut substitutions = Vec::new();
        let mut depth = 0_usize;
        let mut at = start;
        loop {
            match &source[at..] {
                [] | [b'\n' | b'\'', ..] => return Err(at),
                [b'\\', quoted, ..] if *quoted != b'\n' => at += 1,
                [b'$', b'(', ..] => {
                    let end = parenthesis_end(source, at + 1);
                    substitutions.push(at..end);
                    at = end;
                    continue;
                }
                [b'$', b'{', ..] => {
                    depth += 1;
                    at += 1;
                }
                [b'}', ..] if depth > 0 => depth -= 1,
                [b'}', ..] => {
                    return Ok(Self {
                        close: at,
                        substitutions,
                    });
                }
                _ => {}
            }
            at += 1;
        }
    }

    /// Writes the expansion that opens at `open` as one of a variable, or, where it holds command substitutions, as
    /// those alone in a word.
    fn fill(&self, copy: &mut [u8], open: usize) {
        if self.substitutions.is_empty() {
            copy[open + 2..self.close].fill(b'_');
            return;
        }
        let mut from = open;
        for substitution in &self.substitutions {
            copy[from..substitution.start].fill(b'_');
            from = substitution.end;
        }
        copy[from..=self.close].fill(b'_');
    }
}

/// The byte past the parenthesis that closes the one at `open`, or the end of the source. A quoted or escaped one
/// closes nothing.
fn parenthesis_end(source: &[u8], open: usize) -> usize {
    let mut awaited = vec![b')'];
    let mut at = open + 1;
    while let Some(&awaits) = awaited.last() {
        match &source[at..] {
            [] => return at,
            [byte, ..] if *byte == awaits => {
                awaited.pop();
            }
            [b'\\', _, ..] if awaits != b'\'' => at += 1,
            [b'$', b'(', ..] if awaits == b'"' => {
                awaited.push(b')');
                at += 1;
            }
            [b'(', ..] if awaits == b')' => awaited.push(b')'),
            [quote @ (b'\'' | b'"'), ..] if awaits == b')' => awaited.push(*quote),
            _ => {}
        }
        at += 1;
    }
    at
}
