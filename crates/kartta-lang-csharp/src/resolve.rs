use kartta_lang::{Extraction, RawExtraction, Repository, Resolver};

pub(crate) struct Namespaces;

impl Resolver for Namespaces {
    fn resolve(&self, raw: RawExtraction, path: &str, _repository: &dyn Repository) -> Extraction {
        raw.into_extraction(path).0
    }
}
