use kartta_lang::{Extraction, RawExtraction, Repository, Resolver};

pub(crate) struct Imports;

impl Resolver for Imports {
    fn resolve(&self, raw: RawExtraction, path: &str, _repository: &dyn Repository) -> Extraction {
        raw.into_extraction(path).0
    }
}
