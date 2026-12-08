use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorCode};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MergeCacheParams {
    content_cache: PathBuf,
    #[serde(default)]
    content_cache_ttl_secs: u64,
}

/// What a merge of a content cache directory did, as `kartta::merge_content_cache` counts it.
#[derive(Debug, Serialize)]
pub(crate) struct MergeCacheAnswer {
    merged: u64,
    expired: u64,
    orphans: u64,
    unreadable: u64,
    unremoved: u64,
}

impl MergeCacheParams {
    pub(crate) fn merge(&self) -> Result<MergeCacheAnswer, Error> {
        let ttl = Duration::from_secs(self.content_cache_ttl_secs);
        let counts = kartta::merge_content_cache(&self.content_cache, ttl).map_err(|error| {
            Error::new(
                ErrorCode::CacheFailed,
                format!("{}: {error}", self.content_cache.display()),
            )
        })?;

        Ok(MergeCacheAnswer {
            merged: counts.merged,
            expired: counts.expired,
            orphans: counts.orphans,
            unreadable: counts.unreadable,
            unremoved: counts.unremoved,
        })
    }
}
