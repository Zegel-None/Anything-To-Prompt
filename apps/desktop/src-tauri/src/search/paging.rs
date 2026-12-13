//! One active query. Seal ranked batches so later results never reorder a displayed page.
use super::*;

const BATCH: usize = 64;

pub(super) struct DispatchState {
    latest: AtomicU64,
    slot: Arc<tokio::sync::Semaphore>,
    local_first: Mutex<Option<(String, Option<SearchEntryKind>)>>,
}

impl Default for DispatchState {
    fn default() -> Self {
        Self {
            latest: AtomicU64::new(0),
            slot: Arc::new(tokio::sync::Semaphore::new(1)),
            local_first: Mutex::new(None),
        }
    }
}

impl DispatchState {
    fn pin_local(&self, query: &str, kind: Option<SearchEntryKind>) {
        *self.local_first.lock().unwrap_or_else(|e| e.into_inner()) = Some((query.trim().into(), kind));
    }
    fn local_only(&self, query: &str, kind: Option<SearchEntryKind>, offset: usize) -> bool {
        let mut pinned = self.local_first.lock().unwrap_or_else(|e| e.into_inner());
        if offset == 0 {
            *pinned = None;
        }
        pinned
            .as_ref()
            .is_some_and(|(q, k)| q == query.trim() && *k == kind)
    }
}

#[derive(Default)]
struct Cursor {
    consumed: usize,
    total: Option<usize>,
}

impl Cursor {
    fn pending(&self) -> bool {
        self.total.is_none_or(|n| self.consumed < n)
    }
    fn advance(&mut self, count: usize, total: usize) {
        self.consumed += count;
        self.total = Some(if count == 0 { self.consumed } else { total });
    }
}

pub(super) struct Snapshot {
    query: String,
    kind: Option<SearchEntryKind>,
    revision: u64,
    source: String,
    mode: String,
    indexing: bool,
    failed: bool,
    updated: Instant,
    local: Cursor,
    disk: Cursor,
    ranked: Vec<SearchHit>,
    seen: HashSet<String>,
}

impl Snapshot {
    pub(super) fn new(
        q: &str,
        kind: Option<SearchEntryKind>,
        revision: u64,
        source: &str,
        indexing: bool,
    ) -> Self {
        Self {
            query: q.into(),
            kind,
            revision,
            source: source.into(),
            mode: source.into(),
            indexing,
            failed: false,
            updated: Instant::now(),
            local: Cursor::default(),
            disk: Cursor::default(),
            ranked: Vec::new(),
            seen: HashSet::new(),
        }
    }

    pub(super) fn matches(
        &self,
        q: &str,
        kind: Option<SearchEntryKind>,
        revision: u64,
        source: &str,
        indexing: bool,
        offset: usize,
    ) -> bool {
        self.query == q
            && self.kind == kind
            && self.revision == revision
            && self.source == source
            && (offset > 0
                || (!self.failed
                    && !indexing
                    && !self.indexing
                    && self.updated.elapsed() < Duration::from_secs(2)))
    }

    pub(super) fn expired(&self) -> bool {
        self.updated.elapsed() >= Duration::from_secs(60)
    }

    fn append(&mut self, mut candidates: Vec<SearchHit>) {
        candidates.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.name.len().cmp(&b.name.len()))
                .then_with(|| a.path.cmp(&b.path))
        });
        self.ranked.extend(
            candidates
                .into_iter()
                .filter(|h| self.seen.insert(h.path.to_ascii_lowercase())),
        );
    }

    fn disk_batch(&mut self, enabled: bool) -> Vec<goz_ipc::GozHit> {
        let q = &self.query;
        if !enabled || self.kind == Some(SearchEntryKind::App) || q.len() < 2 {
            self.disk.advance(0, 0);
            return vec![];
        }
        let prefix = match self.kind {
            Some(SearchEntryKind::Dir) => Some("folder:"),
            Some(SearchEntryKind::File) => Some("file:"),
            _ => None,
        };
        let started = Instant::now();
        let offset = self.disk.consumed as u32;
        let request = goz_ipc::sanitize_goz_query(q, prefix);
        if self.mode != "everything_hybrid" {
            if let Some(mut page) = goz_ipc::query_goz_ipc_paged(&request, offset, BATCH as u32) {
                self.mode = "goz_hybrid".into();
                self.indexing |= page.indexing;
                self.disk
                    .advance(page.hits.len(), page.total_items as usize);
                // Folder boost is a second view of the same index, never advance the main cursor.
                if offset == 0
                    && prefix.is_none()
                    && !page.hits.is_empty()
                    && started.elapsed() < Duration::from_millis(150)
                {
                    let folders = goz_ipc::sanitize_goz_query(q, Some("folder:"));
                    if let Some(extra) = goz_ipc::query_goz_ipc_paged(&folders, 0, 32) {
                        self.indexing |= extra.indexing;
                        page.hits.extend(extra.hits);
                    }
                }
                return page.hits;
            }
        }
        // Never reuse a goz offset against an unrelated provider.
        if self.mode != "goz_hybrid" {
            let query = prefix.map_or_else(|| q.clone(), |p| format!("{p} {q}"));
            if let Some(page) =
                everything_ipc::query_everything_ipc_paged(&query, offset, BATCH as u32)
            {
                self.mode = "everything_hybrid".into();
                self.disk.advance(page.hits.len(), page.total_items);
                return page
                    .hits
                    .into_iter()
                    .map(|h| goz_ipc::GozHit {
                        is_dir: h.is_dir,
                        name: h.name,
                        path: h.path,
                        modified_secs: 0,
                    })
                    .collect();
            }
        }
        self.failed = true;
        self.disk.advance(0, 0);
        vec![]
    }

    fn extend(&mut self, engine: &SearchEngine) {
        // No index or frequency guard may span a blocking external call.
        let hits = if self.disk.pending() {
            self.disk_batch(engine.use_external_ipc && engine.is_started())
        } else {
            vec![]
        };
        let frec = engine.frecency.read().unwrap_or_else(|e| e.into_inner());
        let mut candidates = if self.local.pending() {
            let entries = engine.entries.read().unwrap_or_else(|e| e.into_inner());
            let (items, total) = score_entries_against_query_paged(
                &entries,
                &frec,
                &self.query,
                self.local.consumed,
                BATCH,
                self.kind,
            );
            self.local.advance(items.len(), total);
            items
        } else {
            vec![]
        };
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let q = self.query.to_lowercase();
        for h in hits {
            let kind = if h.is_dir {
                SearchEntryKind::Dir
            } else {
                SearchEntryKind::File
            };
            if self.kind.is_some_and(|k| k != kind) {
                continue;
            }
            let path = h.path.to_string_lossy().into_owned();
            let score = score_external_hit(
                &h.name,
                &path.to_ascii_lowercase(),
                h.is_dir,
                h.modified_secs,
                now,
                &q,
                &frec,
            );
            candidates.push(SearchHit {
                kind,
                name: h.name,
                path,
                score,
                parent_display: compact_parent_display(&h.path),
                ext: if h.is_dir {
                    String::new()
                } else {
                    h.path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                },
            });
        }
        drop(frec);
        self.append(candidates);
    }

    fn slice(&self, offset: usize, limit: usize) -> QuickSearchPage {
        let items = self
            .ranked
            .get(offset..)
            .unwrap_or_default()
            .iter()
            .take(limit)
            .cloned()
            .collect::<Vec<_>>();
        // While sources overlap, their maximum is a lower bound. Exact after exhaustion.
        let mut total = self.ranked.len();
        if self.local.pending() || self.disk.pending() {
            total = total
                .max(self.local.total.unwrap_or(0))
                .max(self.disk.total.unwrap_or(0))
                .max(self.ranked.len() + 1);
        }
        QuickSearchPage {
            has_more: !items.is_empty() && offset + items.len() < total,
            items,
            offset,
            limit,
            total,
            engine_mode: self.mode.clone(),
            indexing: self.indexing,
        }
    }

    pub(super) fn page(
        &mut self,
        engine: &SearchEngine,
        offset: usize,
        limit: usize,
    ) -> QuickSearchPage {
        // Bound work for arbitrary IPC offsets. Normal navigation consumes eight hits at a time.
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(320) {
            if self.ranked.len() >= offset.saturating_add(limit)
                || !(self.local.pending() || self.disk.pending())
            {
                break;
            }
            self.extend(engine);
        }
        self.updated = Instant::now();
        self.slice(offset, limit)
    }
}

impl SearchEngine {
    pub async fn dispatch(
        self: Arc<Self>,
        query: String,
        page_offset: usize,
        page_limit: usize,
        kind: Option<SearchEntryKind>,
    ) -> QuickSearchPage {
        let engine = self;
        // The single composer owns one outstanding query. Skip superseded waiters before IPC.
        let state = &engine.dispatch_state;
        let ticket = state.latest.fetch_add(1, Ordering::AcqRel) + 1;
        let status = engine.status();
        let fallback = || QuickSearchPage {
            items: vec![],
            total: 0,
            offset: page_offset,
            limit: page_limit,
            has_more: false,
            engine_mode: status.engine_mode.clone(),
            indexing: status.indexing,
        };
        let local = |retry: bool| {
            let engine = Arc::clone(&engine);
            let term = query.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let mut page = engine.local_page(&term, page_offset, page_limit, kind);
                page.indexing |= retry;
                page
            })
        };
        if state.local_only(&query, kind, page_offset) {
            return local(false).await.unwrap_or_else(|_| fallback());
        }
        let worker = Arc::clone(&engine);
        let term = query.clone();
        let slot = Arc::clone(&state.slot);
        let permit = if page_offset > 0 {
            slot.acquire_owned().await.ok()
        } else {
            // Do not spend the new query's entire IPC budget behind a slow predecessor.
            tokio::time::timeout(Duration::from_millis(45), slot.acquire_owned())
                .await
                .ok()
                .and_then(Result::ok)
        };
        let Some(permit) = permit else {
            if ticket != state.latest.load(Ordering::Acquire) {
                return fallback();
            }
            state.pin_local(&query, kind);
            return local(true).await.unwrap_or_else(|_| fallback());
        };
        let work = async {
            if ticket != state.latest.load(Ordering::Acquire) {
                return None;
            }
            tauri::async_runtime::spawn_blocking(move || {
                let _permit = permit;
                worker.query_paged(&term, page_offset, page_limit, kind)
            })
            .await
            .ok()
        };
        // Only the first page may choose the source. Never splice a local page into a hybrid list.
        if page_offset > 0 {
            return work.await.unwrap_or_else(fallback);
        }
        match tokio::time::timeout(std::time::Duration::from_millis(350), work).await {
            Ok(Some(page)) => page,
            Err(_) if ticket == state.latest.load(Ordering::Acquire) => {
                state.pin_local(&query, kind);
                // The composer retries once while the user stays on the first page.
                local(true).await.unwrap_or_else(|_| fallback())
            }
            _ => fallback(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(i: i64, source: &str) -> SearchHit {
        SearchHit {
            kind: SearchEntryKind::File,
            name: format!("{i}"),
            path: format!("D:/{source}/{i}"),
            score: i,
            ext: String::new(),
            parent_display: String::new(),
        }
    }

    #[test]
    fn mixed_pages_keep_displaced_hits_and_ignore_repeated_folders() {
        let mut s = Snapshot::new("test", None, 1, "goz_ipc", false);
        s.local.advance(8, 8);
        s.disk.advance(8, 16);
        s.append(
            (0..8)
                .flat_map(|i| [hit(i, "local"), hit(i, "disk")])
                .collect(),
        );
        let first = s.slice(0, 8);
        assert_eq!(
            first
                .items
                .iter()
                .filter(|h| h.path.contains("disk"))
                .count(),
            4
        );
        s.append(vec![hit(1, "DISK"), hit(100, "disk")]);
        s.disk.advance(8, 16);
        let paths = (0..3)
            .flat_map(|p| s.slice(p * 8, 8).items)
            .map(|h| h.path.to_lowercase())
            .collect::<HashSet<_>>();
        assert_eq!(paths.len(), 17);
        assert_eq!(s.slice(16, 8).total, 17);
        assert_eq!(s.slice(0, 8).items[0].path, first.items[0].path);
        assert!(!s.matches("test", None, 2, "goz_ipc", false, 8));
        assert!(!s.matches("test", Some(SearchEntryKind::Dir), 1, "goz_ipc", false, 0));
    }

    fn fixtures(count: usize) -> SearchEngine {
        SearchEngine::from_entries_for_test(
            (0..count)
                .map(|i| {
                    let name = format!("fixture_{i:05}.txt");
                    make_search_entry(
                        SearchEntryKind::File,
                        name.clone(),
                        Path::new(&name),
                        0,
                        100,
                    )
                })
                .collect(),
        )
    }

    #[test]
    fn a_busy_provider_does_not_splice_late_results_into_local_pages() {
        let engine = Arc::new(fixtures(80));
        let slot = Arc::clone(&engine.dispatch_state.slot)
            .try_acquire_owned()
            .unwrap();
        let first =
            tauri::async_runtime::block_on(engine.clone().dispatch("fixture".into(), 0, 8, None));
        assert!(first.indexing);
        drop(slot);
        let second =
            tauri::async_runtime::block_on(engine.clone().dispatch("fixture".into(), 8, 8, None));
        assert_eq!(second.items[0].name, "fixture_00008.txt");
        assert!(engine.snapshot.lock().unwrap().is_none());
        let retry =
            tauri::async_runtime::block_on(engine.clone().dispatch("fixture".into(), 0, 8, None));
        assert!(!retry.indexing);
        assert!(engine.snapshot.lock().unwrap().is_some());
    }

    #[test]
    fn late_hybrid_completion_cannot_replace_local_first_page() {
        let engine = fixtures(80);
        engine.dispatch_state.pin_local("fixture", None);
        engine.query_paged("fixture", 0, 8, None);
        assert!(engine.dispatch_state.local_only("fixture", None, 8));
        assert!(!engine
            .dispatch_state
            .local_only("fixture", Some(SearchEntryKind::Dir), 8));
        assert!(!engine.dispatch_state.local_only("fixture", None, 0));
        assert!(!engine.dispatch_state.local_only("fixture", None, 8));
        assert_eq!(engine.local_page(" fixture ", 0, 0, None).items.len(), 1);
    }

    #[test]
    fn local_fallback_does_not_require_the_busy_provider_lock() {
        let engine = fixtures(80);
        let _busy = engine.snapshot.lock().unwrap();
        let page = engine.local_page("fixture", 8, 8, None);
        assert_eq!(page.items.len(), 8);
        assert_eq!(page.items[0].name, "fixture_00008.txt");
        assert_eq!(page.total, 80);
        assert!(engine.local_page("a\nb", 0, 8, None).items.is_empty());
    }

    #[test]
    fn page_crosses_sealed_batch_boundary() {
        let engine = fixtures(145);
        let names = (0..15)
            .flat_map(|p| engine.query_paged("fixture", p * 10, 10, None).items)
            .map(|h| h.name)
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            (0..145)
                .map(|i| format!("fixture_{i:05}.txt"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    #[ignore = "offline latency distribution; run explicitly in release mode"]
    fn offline_search_latency() {
        let engine = fixtures(20_000);
        let mut samples = [Vec::new(), Vec::new()];
        for _ in 0..100 {
            *engine.snapshot.lock().unwrap() = None;
            for (i, sample) in samples.iter_mut().enumerate() {
                let start = Instant::now();
                let page = engine.query_paged("fixture", 8 * i, 8, None);
                sample.push(start.elapsed().as_micros());
                assert_eq!(page.items.len(), 8);
            }
        }
        for (label, mut sample) in ["first", "cached"].into_iter().zip(samples) {
            sample.sort_unstable();
            println!(
                "{label} 20k n=100 p50={}us p95={}us",
                sample[49], sample[94]
            );
        }
    }
}
