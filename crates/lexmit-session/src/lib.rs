//! App-owned, in-memory translation state for one checkout and locale.
//!
//! A session holds Lexmit's lists for one language: missing entries to translate, accepted
//! translations whose English changed (Review) and, from Lexmit 0.4.0, accepted translations
//! whose English is unchanged. A row index addresses the combined order Review, Missing,
//! Accepted. The default All view shows every key in key order; To do shows the work, Review
//! first, since there are usually few of them and each one blocks a finished language.

mod diff;

pub use diff::{Change, word_diff};

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use lexmit_protocol::{
    AcceptedEntry, AcceptedList, Draft, Entry, Pair, PlanResult, ReviewAction, ReviewEntry,
    ReviewList, SaveResult, TranslateList,
};

/// Count keys, since two entries can include the same key. Every Missing count in the app
/// uses this unit, so a pair counts as two, as it does in Lexmit's own reports.
pub fn missing_count(list: &TranslateList) -> usize {
    key_count(&list.entries)
}

fn key_count(entries: &[Entry]) -> usize {
    entries
        .iter()
        .flat_map(|entry| &entry.keys)
        .collect::<BTreeSet<_>>()
        .len()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    /// Every key the engine lists, Accepted included, in key order.
    #[default]
    All,
    /// Missing and Review: the work left in a language, Review first.
    ToDo,
    Missing,
    Review,
    /// Finished translations, for corrections. Lexmit 0.4.0 and later.
    Accepted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item<'a> {
    Missing(&'a Entry),
    Review(&'a ReviewEntry),
    Accepted(&'a AcceptedEntry),
}

impl<'a> Item<'a> {
    pub fn keys(self) -> Vec<&'a str> {
        match self {
            Self::Missing(entry) => entry.keys.iter().map(String::as_str).collect(),
            Self::Review(entry) => vec![entry.key.as_str()],
            Self::Accepted(entry) => vec![entry.key.as_str()],
        }
    }

    pub fn source(self, key: &str) -> Option<&'a str> {
        match self {
            Self::Missing(entry) => entry.source.get(key).map(String::as_str),
            Self::Review(entry) => (entry.key == key).then_some(entry.source.as_str()),
            Self::Accepted(entry) => (entry.key == key).then_some(entry.source.as_str()),
        }
    }

    /// The stored translation of a Review or Accepted row.
    pub fn target(self) -> Option<&'a str> {
        match self {
            Self::Missing(_) => None,
            Self::Review(entry) => Some(&entry.target),
            Self::Accepted(entry) => Some(&entry.target),
        }
    }

    /// The English singular and plural pairs of a Review or Accepted row. A missing pair is
    /// one row with both keys, so it has none here.
    pub fn pairs(self) -> &'a [Pair] {
        match self {
            Self::Missing(_) => &[],
            Self::Review(entry) => &entry.pairs,
            Self::Accepted(entry) => &entry.pairs,
        }
    }

    /// The other form of each pair this row belongs to.
    pub fn partners(self) -> Vec<&'a str> {
        let keys = self.keys();
        self.pairs()
            .iter()
            .filter_map(|pair| {
                if keys.contains(&pair.single.as_str()) {
                    Some(pair.plural.as_str())
                } else if keys.contains(&pair.plural.as_str()) {
                    Some(pair.single.as_str())
                } else {
                    None
                }
            })
            .collect()
    }
}

/// Matching rows per kind. Missing counts keys, like [`missing_count`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryCounts {
    /// Distinct keys across every list.
    pub all: usize,
    pub missing: usize,
    pub review: usize,
    pub accepted: usize,
}

/// What Lexmit is asked to check or write for the selected row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    Translate(Vec<Draft>),
    Review {
        key: String,
        action: ReviewAction,
        text: Option<String>,
    },
    /// The text shown for an accepted translation. Lexmit answers Skip while it is unchanged.
    Accepted {
        key: String,
        text: String,
    },
}

#[derive(Clone, Debug)]
pub struct ValidationRequest {
    pub locale: String,
    pub check: Check,
    revision: Arc<()>,
}

impl ValidationRequest {
    /// The drafts of a translation check. Review and Accepted checks have none.
    pub fn drafts(&self) -> &[Draft] {
        match &self.check {
            Check::Translate(drafts) => drafts,
            Check::Review { .. } | Check::Accepted { .. } => &[],
        }
    }
}

#[derive(Clone, Debug)]
pub struct SaveRequest {
    pub locale: String,
    pub snapshot: String,
    pub check: Check,
    revision: Arc<()>,
    ticket: Arc<()>,
}

/// The state of the Review or Accepted list, each with its own snapshot.
#[derive(Debug, Default, PartialEq, Eq)]
enum Listing {
    /// Sessions that only ever list missing entries never wait for the others.
    #[default]
    Unrequested,
    Stale,
    Loaded(String),
    /// Review needs complete history. A shallow clone can still translate.
    Failed(String),
}

impl Listing {
    fn snapshot(&self) -> Option<&String> {
        match self {
            Self::Loaded(snapshot) => Some(snapshot),
            _ => None,
        }
    }

    fn error(&self) -> Option<&str> {
        match self {
            Self::Failed(message) => Some(message),
            _ => None,
        }
    }

    fn mark_stale(&mut self) {
        if *self != Self::Unrequested {
            *self = Self::Stale;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Review,
    Missing,
    Accepted,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Identity {
    kind: Kind,
    keys: Vec<String>,
}

#[derive(Debug)]
pub struct Session {
    locale: String,
    snapshot: Option<String>,
    // Set when Lexmit could not list this locale, as opposed to a refresh still on its way.
    list_failed: bool,
    reviews_state: Listing,
    accepted_state: Listing,
    entries: Vec<Entry>,
    reviews: Vec<ReviewEntry>,
    accepted: Vec<AcceptedEntry>,
    selected: Option<usize>,
    query: String,
    filter: Filter,
    visible: Vec<usize>,
    /// Row of each visible index, since All is not in index order.
    rows: HashMap<usize, usize>,
    /// Matches per kind for the current query, kept with the visible rows.
    counts: QueryCounts,
    /// Set by a save, so the next refresh moves on from the saved row even when it stays
    /// listed, such as an Accepted edit or a Missing row that becomes Accepted.
    advance: bool,
    /// A save closed the row. Later refreshes of the same save, which can briefly empty
    /// the view, must not reopen one.
    closed: bool,
    rows_revision: u64,
    available_keys: HashSet<String>,
    drafts: BTreeMap<String, String>,
    // Each edit, navigation, or refresh creates a distinct revision. Replies
    // from a previous session also carry a different allocation.
    revision: Arc<()>,
    validation: Option<PlanResult>,
    pending_save: Option<Arc<()>>,
}

impl Session {
    pub fn new(locale: impl Into<String>) -> Self {
        Self {
            locale: locale.into(),
            snapshot: None,
            list_failed: false,
            reviews_state: Listing::Unrequested,
            accepted_state: Listing::Unrequested,
            entries: Vec::new(),
            reviews: Vec::new(),
            accepted: Vec::new(),
            selected: None,
            query: String::new(),
            filter: Filter::All,
            visible: Vec::new(),
            rows: HashMap::new(),
            counts: QueryCounts::default(),
            advance: false,
            closed: false,
            rows_revision: 0,
            available_keys: HashSet::new(),
            drafts: BTreeMap::new(),
            revision: Arc::new(()),
            validation: None,
            pending_save: None,
        }
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// Missing entries in Lexmit's queue order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Missing keys, counted like [`missing_count`].
    pub fn missing_keys(&self) -> usize {
        key_count(&self.entries)
    }

    /// Accepted translations whose English changed, in English key order.
    pub fn reviews(&self) -> &[ReviewEntry] {
        &self.reviews
    }

    pub fn review_error(&self) -> Option<&str> {
        self.reviews_state.error()
    }

    /// Lexmit listed Review with a current snapshot, whatever happened to Missing.
    pub fn reviews_listed(&self) -> bool {
        self.reviews_state.snapshot().is_some()
    }

    /// Accepted translations whose English is unchanged, in English key order.
    pub fn accepted(&self) -> &[AcceptedEntry] {
        &self.accepted
    }

    pub fn accepted_error(&self) -> Option<&str> {
        self.accepted_state.error()
    }

    pub fn item(&self, index: usize) -> Option<Item<'_>> {
        let missing_start = self.reviews.len();
        let accepted_start = missing_start + self.entries.len();
        if index < missing_start {
            self.reviews.get(index).map(Item::Review)
        } else if index < accepted_start {
            self.entries.get(index - missing_start).map(Item::Missing)
        } else {
            self.accepted
                .get(index - accepted_start)
                .map(Item::Accepted)
        }
    }

    /// The row that holds `key`, whichever list it is in. A key can sit in two lists while
    /// one of them is kept from before a failed refresh, so a row whose list is current wins.
    pub fn row_of(&self, key: &str) -> Option<usize> {
        let missing_start = self.reviews.len();
        let accepted_start = missing_start + self.entries.len();
        let review = self.reviews.iter().position(|entry| entry.key == key);
        let missing = self
            .entries
            .iter()
            .position(|entry| entry.keys.iter().any(|k| k == key))
            .map(|i| missing_start + i);
        let accepted = self
            .accepted
            .iter()
            .position(|entry| entry.key == key)
            .map(|i| accepted_start + i);
        let rows = [review, missing, accepted].into_iter().flatten();
        rows.clone()
            .find(|&index| {
                self.item(index)
                    .is_some_and(|item| self.snapshot_for(item).is_some())
            })
            .or_else(|| rows.into_iter().next())
    }

    /// Whether `key` has a row whose list Lexmit listed with a current snapshot. A row kept
    /// from before a failed refresh cannot be opened.
    pub fn can_reveal(&self, key: &str) -> bool {
        self.row_of(key)
            .and_then(|index| self.item(index))
            .is_some_and(|item| self.snapshot_for(item).is_some())
    }

    /// Select the row that holds `key`, such as the other form of a pair. When the filter or
    /// search hides it, show its list and clear the search first.
    pub fn reveal(&mut self, key: &str) -> bool {
        let Some(index) = self.row_of(key).filter(|_| self.can_reveal(key)) else {
            return false;
        };
        if !self.rows.contains_key(&index) {
            // All shows every list, so the other form is always there without a search.
            self.query.clear();
            self.filter = Filter::All;
            self.refilter();
        }
        self.select(index)
    }

    pub fn current_index(&self) -> Option<usize> {
        self.selected
    }

    pub fn current_item(&self) -> Option<Item<'_>> {
        self.item(self.selected?)
    }

    /// The selected missing entry, if the selection is one.
    pub fn current(&self) -> Option<&Entry> {
        match self.current_item()? {
            Item::Missing(entry) => Some(entry),
            _ => None,
        }
    }

    pub fn current_review(&self) -> Option<&ReviewEntry> {
        match self.current_item()? {
            Item::Review(entry) => Some(entry),
            _ => None,
        }
    }

    pub fn current_accepted(&self) -> Option<&AcceptedEntry> {
        match self.current_item()? {
            Item::Accepted(entry) => Some(entry),
            _ => None,
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn filter(&self) -> Filter {
        self.filter
    }

    /// Rows that match the filter and query, as indices into the combined order.
    pub fn visible_indices(&self) -> &[usize] {
        &self.visible
    }

    /// Changes whenever the visible rows change, so a view can drop cached row layout.
    pub fn rows_revision(&self) -> u64 {
        self.rows_revision
    }

    pub fn current_visible_index(&self) -> Option<usize> {
        self.rows.get(&self.selected?).copied()
    }

    /// Whether the selected row's list has a current snapshot, so it can be edited.
    pub fn current_listed(&self) -> bool {
        self.current_item()
            .is_some_and(|item| self.snapshot_for(item).is_some())
    }

    /// Lexmit listed Accepted with a current snapshot.
    pub fn accepted_listed(&self) -> bool {
        self.accepted_state.snapshot().is_some()
    }

    fn set_visible(&mut self, visible: Vec<usize>) {
        self.rows = visible
            .iter()
            .enumerate()
            .map(|(row, &i)| (i, row))
            .collect();
        self.visible = visible;
        self.rows_revision += 1;
        self.counts = self.count_matches();
    }

    pub fn set_query(&mut self, query: String) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        self.refilter();
        true
    }

    pub fn set_filter(&mut self, filter: Filter) -> bool {
        if self.filter == filter {
            return false;
        }
        self.filter = filter;
        self.refilter();
        true
    }

    fn refilter(&mut self) {
        self.closed = false;
        let visible = self.matching();
        self.set_visible(visible);
        if self.current_visible_index().is_none() {
            self.selected = self.visible.first().copied();
            self.invalidate_validation();
        }
    }

    /// Match by the entire entry's key sequence across refreshes, including both forms
    /// of a pair. After a save, prefer the next surviving match in the previous queue.
    pub fn replace_list(&mut self, list: TranslateList) -> bool {
        if list.locale != self.locale {
            return false;
        }
        self.rebuild(|s| {
            s.entries = list.entries;
            s.snapshot = Some(list.snapshot);
            s.list_failed = false;
        });
        true
    }

    pub fn replace_reviews(&mut self, list: ReviewList) -> bool {
        if list.locale != self.locale {
            return false;
        }
        self.rebuild(|s| {
            s.reviews = list.entries;
            s.reviews_state = Listing::Loaded(list.snapshot);
        });
        true
    }

    /// Missing entries stay usable when Lexmit cannot prepare review.
    pub fn fail_reviews(&mut self, message: String) {
        self.rebuild(|s| {
            s.reviews.clear();
            s.reviews_state = Listing::Failed(message);
        });
    }

    pub fn replace_accepted(&mut self, list: AcceptedList) -> bool {
        if list.locale != self.locale {
            return false;
        }
        self.rebuild(|s| {
            s.accepted = list.entries;
            s.accepted_state = Listing::Loaded(list.snapshot);
        });
        true
    }

    /// The engine does not list accepted translations, or this refresh did not ask for them.
    pub fn clear_accepted(&mut self) {
        if self.accepted_state == Listing::Unrequested && self.accepted.is_empty() {
            return;
        }
        self.rebuild(|s| {
            s.accepted.clear();
            s.accepted_state = Listing::Unrequested;
            if s.filter == Filter::Accepted {
                s.filter = Filter::All;
            }
        });
    }

    /// The other lists stay usable when Lexmit cannot list accepted translations.
    pub fn fail_accepted(&mut self, message: String) {
        self.rebuild(|s| {
            s.accepted.clear();
            s.accepted_state = Listing::Failed(message);
        });
    }

    fn rebuild(&mut self, apply: impl FnOnce(&mut Self)) {
        let current = self.current_visible_index();
        // After a save, the saved row itself is not where the translator goes next.
        let advance = std::mem::take(&mut self.advance);
        let skip = usize::from(advance);
        let following: Vec<Identity> = current
            .map(|row| {
                self.visible[(row + skip).min(self.visible.len())..]
                    .iter()
                    .map(|&i| self.identity(i))
                    .collect()
            })
            .unwrap_or_default();
        let was_empty = self.visible.is_empty();
        apply(self);
        let visible = self.matching();
        self.selected = if current.is_some() {
            let new_positions: HashMap<_, _> =
                visible.iter().map(|&i| (self.identity(i), i)).collect();
            following
                .iter()
                .find_map(|id| new_positions.get(id).copied())
                // A save with nothing after it closes the row, as a skip does.
                .or_else(|| (!advance).then(|| visible.first().copied()).flatten())
        } else if was_empty && !self.closed {
            visible.first().copied()
        } else {
            // The user skipped or saved the final row, and can choose another row explicitly.
            None
        };
        self.closed = self.selected.is_none() && (self.closed || current.is_some() && advance);
        self.set_visible(visible);
        self.available_keys.clear();
        let missing = self.entries.iter().flat_map(|entry| entry.keys.iter());
        let review = self.reviews.iter().map(|entry| &entry.key);
        let accepted = self.accepted.iter().map(|entry| &entry.key);
        self.available_keys
            .extend(missing.chain(review).chain(accepted).cloned());
        self.invalidate_validation();
    }

    fn identity(&self, index: usize) -> Identity {
        let item = self.item(index).expect("visible rows exist");
        Identity {
            kind: match item {
                Item::Review(_) => Kind::Review,
                Item::Missing(_) => Kind::Missing,
                Item::Accepted(_) => Kind::Accepted,
            },
            keys: item.keys().into_iter().map(str::to_owned).collect(),
        }
    }

    pub fn select(&mut self, index: usize) -> bool {
        if !self.rows.contains_key(&index) {
            return false;
        }
        self.closed = false;
        if self.selected != Some(index) {
            self.selected = Some(index);
            self.invalidate_validation();
        }
        true
    }

    /// A skip past the final matching entry leaves the queue available for selection.
    pub fn skip(&mut self) -> bool {
        let Some(index) = self.current_visible_index() else {
            return false;
        };
        self.selected = self.visible.get(index + 1).copied();
        self.invalidate_validation();
        true
    }

    /// Unsaved text for a key, or an empty string.
    pub fn draft_text(&self, key: &str) -> &str {
        self.drafts.get(key).map(String::as_str).unwrap_or("")
    }

    /// The text an editor field shows: the draft, or the stored translation of a Review or
    /// Accepted row.
    pub fn field_text(&self, key: &str) -> &str {
        if let Some(draft) = self.drafts.get(key) {
            return draft;
        }
        match self.current_item() {
            Some(item) if item.keys() == [key] => item.target().unwrap_or(""),
            _ => "",
        }
    }

    pub fn is_edited(&self, key: &str) -> bool {
        self.drafts.contains_key(key)
    }

    pub fn set_text(&mut self, key: &str, text: String) -> bool {
        let Some(item) = self.current_item() else {
            return false;
        };
        if !item.keys().contains(&key) || self.field_text(key) == text {
            return false;
        }
        // A stored translation's draft is its difference from the stored text. Clearing it
        // is still an edit, which Lexmit treats as Skip.
        let unchanged = match item.target() {
            Some(target) => target == text,
            None => text.is_empty(),
        };
        if unchanged {
            self.drafts.remove(key);
        } else {
            self.drafts.insert(key.to_owned(), text);
        }
        self.invalidate_validation();
        true
    }

    /// Restore the stored text of the selected Review or Accepted row.
    pub fn revert(&mut self) -> bool {
        let Some(key) = self
            .current_item()
            .filter(|item| item.target().is_some())
            .and_then(|item| item.keys().first().map(|key| (*key).to_owned()))
        else {
            return false;
        };
        if self.drafts.remove(&key).is_none() {
            return false;
        }
        self.invalidate_validation();
        true
    }

    pub fn has_drafts(&self) -> bool {
        !self.drafts.is_empty()
    }

    /// Drafts whose keys disappeared after an external change, or whose locale Lexmit could
    /// not list, remain available to copy. A refresh that is only pending hides nothing.
    pub fn unavailable_drafts(&self) -> Vec<Draft> {
        self.drafts
            .iter()
            .filter(|(key, _)| {
                // Review and Accepted rows have their own lists, so a Missing failure leaves
                // them editable.
                let review =
                    self.reviews_listed() && self.reviews.iter().any(|entry| entry.key == **key);
                let accepted = self.accepted_state.snapshot().is_some()
                    && self.accepted.iter().any(|entry| entry.key == **key);
                !review
                    && !accepted
                    && (self.list_failed || !self.available_keys.contains(key.as_str()))
            })
            .map(|(key, text)| Draft {
                key: key.clone(),
                text: text.clone(),
            })
            .collect()
    }

    pub fn validation(&self) -> Option<&PlanResult> {
        self.validation.as_ref()
    }

    fn snapshot_for(&self, item: Item<'_>) -> Option<&String> {
        match item {
            Item::Missing(_) => self.snapshot.as_ref(),
            Item::Review(_) => self.reviews_state.snapshot(),
            Item::Accepted(_) => self.accepted_state.snapshot(),
        }
    }

    pub fn validation_request(&self) -> Option<ValidationRequest> {
        let item = self.current_item()?;
        self.snapshot_for(item)?;
        let check = match item {
            Item::Missing(entry) => Check::Translate(
                entry
                    .keys
                    .iter()
                    .map(|key| Draft {
                        key: key.clone(),
                        text: self.draft_text(key).to_owned(),
                    })
                    .collect(),
            ),
            Item::Review(entry) => {
                let text = self.drafts.get(&entry.key).cloned();
                Check::Review {
                    key: entry.key.clone(),
                    action: if text.is_some() {
                        ReviewAction::Edit
                    } else {
                        ReviewAction::Keep
                    },
                    text,
                }
            }
            Item::Accepted(entry) => Check::Accepted {
                key: entry.key.clone(),
                text: self.field_text(&entry.key).to_owned(),
            },
        };
        Some(ValidationRequest {
            locale: self.locale.clone(),
            check,
            revision: self.revision.clone(),
        })
    }

    pub fn apply_validation(&mut self, request: &ValidationRequest, result: PlanResult) -> bool {
        if !Arc::ptr_eq(&request.revision, &self.revision) {
            return false;
        }
        self.validation = Some(result);
        true
    }

    /// Reserve the only save in flight before handing the request to the sidecar.
    pub fn save_request(&mut self) -> Option<SaveRequest> {
        if self.pending_save.is_some() || self.validation != Some(PlanResult::Write) {
            return None;
        }
        let request = self.validation_request()?;
        let snapshot = self.snapshot_for(self.current_item()?)?.clone();
        let ticket = Arc::new(());
        self.pending_save = Some(ticket.clone());
        Some(SaveRequest {
            locale: request.locale,
            snapshot,
            check: request.check,
            revision: request.revision,
            ticket,
        })
    }

    /// A confirmed save removes only text that matches what was sent. Edits
    /// made while waiting for the sidecar remain in the session.
    pub fn finish_save(&mut self, request: &SaveRequest, result: &SaveResult) -> bool {
        if !self.take_pending(request) {
            return false;
        }
        let validation = match result {
            SaveResult::Saved { keys, .. } => {
                let sent: Vec<(&str, &str)> = match &request.check {
                    Check::Translate(drafts) => drafts
                        .iter()
                        .map(|d| (d.key.as_str(), d.text.as_str()))
                        .collect(),
                    Check::Review {
                        key,
                        text: Some(text),
                        ..
                    } => vec![(key.as_str(), text.as_str())],
                    Check::Review { text: None, .. } => vec![],
                    Check::Accepted { key, text } => vec![(key.as_str(), text.as_str())],
                };
                for (key, text) in sent {
                    if keys.iter().any(|k| k == key) && self.draft_text(key) == text {
                        self.drafts.remove(key);
                    }
                }
                self.advance = true;
                self.invalidate_list();
                return true;
            }
            SaveResult::Skip { .. } => PlanResult::Skip,
            SaveResult::Invalid { problems, .. } => PlanResult::Invalid {
                problems: problems.clone(),
            },
            SaveResult::PairIncomplete { missing, .. } => PlanResult::PairIncomplete {
                missing: missing.clone(),
            },
            SaveResult::Rejected { errors, .. } => PlanResult::Rejected {
                errors: errors.clone(),
            },
        };
        if Arc::ptr_eq(&request.revision, &self.revision) {
            self.validation = Some(validation);
        }
        true
    }

    /// A failed RPC can mean the sidecar saved and then died. Require a new
    /// list and validation before the user can retry.
    pub fn fail_save(&mut self, request: &SaveRequest) -> bool {
        if !self.take_pending(request) {
            return false;
        }
        self.invalidate_list();
        true
    }

    pub fn needs_refresh(&self) -> bool {
        self.snapshot.is_none()
            || self.reviews_state == Listing::Stale
            || self.accepted_state == Listing::Stale
    }

    /// Whether the next refresh should also ask Lexmit for review entries.
    pub fn wants_reviews(&self) -> bool {
        self.reviews_state != Listing::Unrequested
    }

    /// Whether the next refresh should also ask Lexmit for accepted translations.
    pub fn wants_accepted(&self) -> bool {
        self.accepted_state != Listing::Unrequested
    }

    /// Lexmit could not list this locale. Its drafts stay, but cannot be edited or saved.
    pub fn fail_list(&mut self) {
        self.list_failed = true;
        self.invalidate_list();
    }

    pub fn invalidate_list(&mut self) {
        self.snapshot = None;
        self.reviews_state.mark_stale();
        self.accepted_state.mark_stale();
        self.invalidate_validation();
    }

    fn invalidate_validation(&mut self) {
        self.revision = Arc::new(());
        self.validation = None;
    }

    fn take_pending(&mut self, request: &SaveRequest) -> bool {
        if self
            .pending_save
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, &request.ticket))
        {
            self.pending_save = None;
            return true;
        }
        false
    }

    fn matching(&self) -> Vec<usize> {
        self.matches(self.filter)
    }

    /// Rows of each kind that match the query, whichever filter is active. Without a query,
    /// the totals.
    pub fn query_counts(&self) -> QueryCounts {
        self.counts
    }

    fn count_matches(&self) -> QueryCounts {
        let keys_of = |filter| -> BTreeSet<&str> {
            self.matches(filter)
                .into_iter()
                .filter_map(|i| self.item(i))
                .flat_map(Item::keys)
                .collect()
        };
        QueryCounts {
            all: keys_of(Filter::All).len(),
            missing: keys_of(Filter::Missing).len(),
            review: self.matches(Filter::Review).len(),
            accepted: self.matches(Filter::Accepted).len(),
        }
    }

    fn matches(&self, filter: Filter) -> Vec<usize> {
        let needle = self.query.trim().to_lowercase();
        let found = |value: &str| needle.is_empty() || value.to_lowercase().contains(&needle);
        let reviews = self
            .reviews
            .iter()
            .enumerate()
            .filter(|_| matches!(filter, Filter::All | Filter::ToDo | Filter::Review))
            .filter(|(_, entry)| {
                [&entry.key, &entry.source, &entry.target]
                    .into_iter()
                    .any(|value| found(value))
            })
            .map(|(index, _)| index);
        let offset = self.reviews.len();
        let missing = self
            .entries
            .iter()
            .enumerate()
            .filter(|_| match filter {
                // All shows only what Lexmit listed. A failed Missing list keeps its old rows
                // for the copy strip, not as rows that could repeat a key now Accepted.
                Filter::All => !self.list_failed,
                Filter::ToDo | Filter::Missing => true,
                Filter::Review | Filter::Accepted => false,
            })
            .filter(|(_, entry)| {
                entry
                    .keys
                    .iter()
                    .chain(entry.source.values())
                    .any(|value| found(value))
            })
            .map(|(index, _)| offset + index);
        let accepted_start = offset + self.entries.len();
        let accepted = self
            .accepted
            .iter()
            .enumerate()
            .filter(|_| matches!(filter, Filter::All | Filter::Accepted))
            .filter(|(_, entry)| {
                [&entry.key, &entry.source, &entry.target]
                    .into_iter()
                    .any(|value| found(value))
            })
            .map(|(index, _)| accepted_start + index);
        let mut rows: Vec<usize> = reviews.chain(missing).chain(accepted).collect();
        if filter == Filter::All {
            // Lexmit numbers each list on its own, so there is no shared file order. Key
            // order keeps a key in place when its state changes; a pair sits at its first key.
            rows.sort_by_cached_key(|&i| {
                let item = self.item(i).expect("listed row");
                let key = item.keys().into_iter().min().unwrap_or_default().to_owned();
                let kind = match item {
                    Item::Review(_) => 0,
                    Item::Missing(_) => 1,
                    Item::Accepted(_) => 2,
                };
                (key, kind)
            });
        }
        rows
    }
}

#[cfg(test)]
mod tests;
