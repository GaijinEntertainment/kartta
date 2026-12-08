package wire

// MergeCacheParams are the params of the merge_cache method.
type MergeCacheParams struct {
	// ContentCache is the directory to merge, as BuildOptions.ContentCache names it. One that does not exist is created,
	// and its merge counts nothing.
	ContentCache string `json:"content_cache"`
	// ContentCacheTTLSecs is the seconds after the build that computed it began that a cache entry expires; 0 is a week,
	// as for a build.
	ContentCacheTTLSecs uint64 `json:"content_cache_ttl_secs,omitempty"`
}

// MergeCacheAnswer is the answer of the merge_cache method: what one merge did, each count as ContentCacheStats counts
// a build's merges.
type MergeCacheAnswer struct {
	// Merged counts the packs merged: 0 while the directory holds eight or fewer and none holds enough expired entries
	// to rewrite.
	Merged uint64 `json:"merged"`
	// Expired counts the entries past their time to live the merge removed.
	Expired uint64 `json:"expired"`
	// Orphans counts the temporary files the merge removed, left by writers that never published.
	Orphans uint64 `json:"orphans"`
	// Unreadable counts the files with the pack extension the cache could not read, of another format or damaged, that
	// the merge removed.
	Unreadable uint64 `json:"unreadable"`
	// Unremoved counts the files the merge meant to remove and could not, which stay in the directory.
	Unremoved uint64 `json:"unremoved"`
}
