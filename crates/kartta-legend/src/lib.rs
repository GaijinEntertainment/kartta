//! A map's legend explains its symbols, and this crate is the legend of kartta's code graph: it holds the description
//! of each symbol, and finds by it the code that already serves a need.
//!
//! The author of a new function knows what it has to do, and not the name an existing one goes by. [`find_existing`]
//! takes the need in a few phrasings and answers the definitions other code can use, grouped by package or file. It
//! reads the names, signatures, paths and uses that [`kartta`]'s graph holds, and the text that documents a definition,
//! a file or a directory, which a [`Documentation`] records while the engine reads the tree. No model and no network
//! take part.
//!
//! # Examples
//!
//! ```
//! use std::sync::Arc;
//!
//! use kartta::{BuildOptions, Engine, EngineOptions};
//! use kartta_legend::{Documentation, find_existing};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let tree = tempfile::tempdir()?;
//! std::fs::write(
//!     tree.path().join("names.py"),
//!     "def slugify(title):\n    \"\"\"Turns a title into the last part of a URL.\"\"\"\n",
//! )?;
//!
//! let documentation = Arc::new(Documentation::new(&std::env::temp_dir())?);
//! let index = BuildOptions::default();
//! let mut options = EngineOptions::from(&index);
//! options.reader = Some(documentation.clone());
//! let engine = Engine::build(tree.path(), options, kartta_languages::all(), None)?.engine;
//!
//! let phrasings = ["URL part from a title", "make a slug", "readable link of a page"];
//! let existing = find_existing(&engine, &documentation, &phrasings, 5)?;
//! let found = &existing.places[0].definitions[0];
//! assert_eq!(found.definition.name, "slugify");
//! assert_eq!(found.summary.as_deref(), Some("Turns a title into the last part of a URL."));
//! # Ok(())
//! # }
//! ```

mod documentation;
mod place;
mod record;
mod score;
mod scratch;
mod search;
mod source;
mod terms;
mod usable;

pub use crate::documentation::Documentation;
pub use crate::place::{Documented, Existing, Place};
pub use crate::search::find_existing;
