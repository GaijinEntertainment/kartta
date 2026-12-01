use kartta_lang::{Language, RawExtraction, Symbol, SymbolId, SymbolKind};
use kartta_lang_cpp::Cpp;

use crate::copy::{self, Copy};
use crate::resolve::HLSL_INCLUDE;

/// The symbols and the includes of the HLSL text of `source`, as the C++ extraction reads its copy.
pub(crate) fn extract(source: &[u8]) -> RawExtraction {
    let Copy { text, buffers } = copy::copy(source);
    let mut raw = Cpp::new().extract(&text);
    drop(text);
    for directive in &mut raw.directives {
        directive.form = HLSL_INCLUDE;
    }
    raw.calls.clear();
    raw.local_calls.clear();
    raw.uses.clear();

    let mut local = vec![false; raw.symbols.len()];
    for &SymbolId(id) in &raw.local_symbols {
        if let Some(flag) = local.get_mut(id as usize) {
            *flag = true;
        }
    }
    // constraint: an include pastes its file's text into the includer (DXC `Lex/PPDirectives.cpp:1837`), so every
    // declaration outside a body, a `static` one included, is seen by each file that includes its file
    for (symbol, local) in raw.symbols.iter_mut().zip(local) {
        symbol.exported |= !local;
    }

    for buffer in buffers {
        let name = String::from_utf8_lossy(&source[buffer.name]).into_owned();
        let mut symbol = Symbol::new(
            name,
            SymbolKind::Namespace,
            line_of(source, buffer.head.start),
            line_of(source, buffer.end.saturating_sub(1)),
        );
        symbol.exported = true;
        symbol.signature =
            Some(String::from_utf8_lossy(source[buffer.head].trim_ascii()).into_owned());
        raw.push_symbol(symbol);
    }
    raw
}

fn line_of(source: &[u8], at: usize) -> u32 {
    let lines = source[..at.min(source.len())]
        .split(|&byte| byte == b'\n')
        .count();
    u32::try_from(lines).unwrap_or(u32::MAX)
}
