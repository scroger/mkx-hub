//! Worker-local cache. Reuse an immutable history across filters and keep
//! only one aggregate page. A different library revision always reloads.
use super::{Breakdown, Date, Drill, Filter, History, Match, Record, SteamId, TimeZone, index};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug)]
pub struct Overview {
    history: Arc<History>,
    pub revision: u64,
    pub filter: Filter,
    pub results: Record,
    pub set_results: Record,
    pub current: usize,
    pub best: usize,
    pub frames: u64,
    pub missing_time: usize,
    pub recent: Vec<Match>,
    pub by_day: BTreeMap<Date, Record>,
    pub by_mode: BTreeMap<Option<String>, Record>,
    pub breakdown: Breakdown,
}

impl Overview {
    pub fn history(&self) -> &History {
        &self.history
    }
    /// Recompute only on drill-down, using exactly the original snapshot.
    pub fn ids(&self, which: Drill) -> Vec<i64> {
        self.history.summary(self.filter).ids(which)
    }
}

/// A worker owns one cache for a single local time zone. Drop it on a zone
/// change and advance the revision on archive updates, including corrections.
pub struct Cache {
    zone: TimeZone,
    home: PathBuf,
    page: Option<Arc<Overview>>,
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cache")
            .field("loaded", &self.page.is_some())
            .finish_non_exhaustive()
    }
}

impl Cache {
    pub fn system() -> Self {
        Self::new(TimeZone::system())
    }
    pub fn new(zone: TimeZone) -> Self {
        Self {
            zone,
            home: PathBuf::new(),
            page: None,
        }
    }
    pub fn query(
        &mut self,
        home: &Path,
        owner: SteamId,
        revision: u64,
        filter: Filter,
        active: impl Fn() -> bool,
    ) -> index::Result<Option<Arc<Overview>>> {
        if !active() {
            return Ok(None);
        }
        let matches = self
            .page
            .as_ref()
            .filter(|p| self.home == home && p.history.owner == owner && p.revision == revision);
        let history = if let Some(page) = matches {
            if page.filter == filter {
                return Ok(active().then(|| page.clone()));
            }
            page.history.clone()
        } else {
            let Some(snapshot) = History::load_if(home, owner, &self.zone, &active)? else {
                return Ok(None);
            };
            Arc::new(snapshot)
        };
        if !active() {
            return Ok(None);
        }
        let summary = history.summary(filter);
        if !active() {
            return Ok(None);
        }
        let breakdown = summary.breakdown();
        if !active() {
            return Ok(None);
        }
        let page = Arc::new(Overview {
            history: history.clone(),
            revision,
            filter,
            results: summary.results,
            set_results: history.sets(filter).0,
            current: summary.current.len(),
            best: summary.best.len(),
            frames: summary.frames,
            missing_time: summary.missing_time,
            recent: summary.recent.into_iter().cloned().collect(),
            by_day: summary.by_day,
            by_mode: summary
                .by_mode
                .into_iter()
                .map(|(key, value)| (key.map(str::to_owned), value))
                .collect(),
            breakdown,
        });
        if !active() {
            return Ok(None);
        }
        self.home = home.to_owned();
        self.page = Some(page.clone());
        Ok(Some(page))
    }
}
