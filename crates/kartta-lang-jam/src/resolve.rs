use kartta_lang::{Extraction, RawExtraction, Repository, Resolver};

pub(crate) struct Includes;

impl Resolver for Includes {
    fn resolve(&self, raw: RawExtraction, path: &str, _repository: &dyn Repository) -> Extraction {
        raw.into_extraction(path).0
    }
}
