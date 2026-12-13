use kartta_lang::SymbolKind;

use crate::graph::{Definition, Graph};
use crate::stored::SymbolAt;

/// The innermost definition holding each line of one file, asked a line at a time; [`Graph::enclosing`] makes one.
///
/// A definition holds every line it spans, but for the line it starts on in two cases. A variable, a constant, a field
/// or an enum variant does not hold it: that line declares it inside the definition around it, as a local's line runs
/// in its function. Nor does a definition of any other kind where two or more of those other kinds start on the line,
/// as on a line of minified code: the line alone cannot tell which of them holds a place on it. Of the definitions
/// holding a line, the innermost is the one that starts last, and of those starting on one line, the one that ends
/// first. Lines asked in rising order take one pass over the file's definitions, and each line also checks the
/// definitions that held the line asked before it, as deep as they nest; a line before the one asked last starts the
/// pass over.
#[derive(Debug, Clone)]
pub struct Enclosing<'g> {
    graph: &'g Graph,
    by_start: Vec<SymbolAt>,
    started: usize,
    open: Vec<SymbolAt>,
    asked: u32,
}

impl Graph {
    /// The innermost definition holding each line of the file at `path`, as [`Enclosing`] answers it, or `None` when
    /// the graph does not hold the file.
    #[must_use]
    pub fn enclosing(&self, path: &str) -> Option<Enclosing<'_>> {
        let slot = self.slot_of(self.strings.get(path)?)?;
        Some(Enclosing {
            graph: self,
            by_start: self.overlapping(slot, &(0..=u32::MAX)),
            started: 0,
            open: Vec::new(),
            asked: 0,
        })
    }
}

impl<'g> Enclosing<'g> {
    /// The innermost definition holding the one-based `line`, or `None` where none does that the graph can name: the
    /// line is at file scope, in code that records none, as an anonymous function there, or on a line several
    /// definitions start on.
    pub fn at(&mut self, line: u32) -> Option<Definition<'g>> {
        if line < self.asked {
            self.started = 0;
            self.open.clear();
        }
        self.asked = line;
        let graph = self.graph;
        while let Some(&at) = self.by_start.get(self.started)
            && graph.sym(at).line <= line
        {
            self.open.push(at);
            self.started += 1;
        }
        self.open.retain(|&at| {
            let symbol = graph.sym(at);
            symbol.end_line.max(symbol.line) >= line
        });
        let starting = (self.open.iter())
            .map(|&at| graph.sym(at))
            .filter(|symbol| symbol.line == line && !is_data(symbol.kind))
            .count();
        (self.open.iter().rev())
            .find(|&&at| {
                let symbol = graph.sym(at);
                symbol.line < line || (starting == 1 && !is_data(symbol.kind))
            })
            .map(|&at| graph.definition_at(at))
    }
}

/// Whether a definition of `kind` holds data, which the line it starts on declares.
const fn is_data(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Variable | SymbolKind::Constant | SymbolKind::Field | SymbolKind::EnumVariant
    )
}
