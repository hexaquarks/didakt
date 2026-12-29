use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io,
    path::Path,
    sync::mpsc,
    thread::{self, JoinHandle},
};

use time::{Duration, OffsetDateTime, UtcOffset};
use uuid::Uuid;

use crate::{
    arxiv::{CoverageCompletion, CoverageRequest, CoverageResult},
    discovery::{
        ArrivalBatch, ArrivalCompletion, DiscoveryError, OpenAlexQuota, Provider, Repository,
        Sources,
    },
    pdf::PdfCache,
    taxonomy::{subscription_label, subscription_route},
    workspace::discovery::favorites::Membership,
};

use super::{
    EventId, Follow, InboxState, RefreshStatus,
    arrivals::{Check, Checks, PENDING_CHECKS},
    store::InboxStore,
    view::{BROWSE_CURRENT, InboxView, Status},
};

const STALE_AFTER: Duration = Duration::minutes(15);

#[derive(Default)]
pub(in crate::workspace) struct Inbox {
    badge: super::badge::Badge,
    pub state: InboxState,
    pub view: InboxView,
    pub(super) arrivals: Checks,
    pub(in crate::workspace) quota: Option<OpenAlexQuota>,
    worker: Option<Worker>,
    // Retry can deliver the first saved state after the initial read failed.
    awaiting_initial_state: bool,
    filtered_before_load: bool,
    explicit_provider: bool,
    // Keep the saved subset intact when its sources are temporarily hidden.
    selected_subjects: Option<BTreeSet<String>>,
    acknowledge_after_load: Option<Visit>,
    // The storage worker replies in submission order.
    refresh_pending: VecDeque<Refresh>,
    imported: BTreeSet<String>,
    // Last queued or completed activity for each subject in the current batch.
    batch: BTreeMap<String, OffsetDateTime>,
    outgoing: VecDeque<CoverageRequest>,
    canceled: VecDeque<CoverageRequest>,
    running: BTreeMap<String, CoverageRequest>,
    problems: BTreeMap<String, RefreshStatus>,
    write_failures: BTreeMap<String, String>,
    storage_error: Option<String>,
    retriable_edits: VecDeque<Edit>,
}

fn visible_subjects(
    selection: Option<&BTreeSet<String>>,
    sources: Sources,
    explicit_provider: bool,
) -> Option<BTreeSet<String>> {
    let selection = selection?;
    let visible: BTreeSet<_> = selection
        .iter()
        .filter(|key| sources.tracks(key))
        .cloned()
        .collect();

    // A local provider filter intersects the subject filter. Only automatic mode
    // follows Settings by showing all remaining subjects when a subset is paused.
    if !explicit_provider && visible.is_empty() && !selection.is_empty() {
        return None;
    }

    Some(visible)
}

#[derive(PartialEq)]
enum Refresh {
    Automatic,
    Saved {
        sources: Sources,
        explicit_provider: bool,
    },
    All(Sources),
    Selected(BTreeMap<String, Option<Uuid>>),
}

impl Refresh {
    fn manual(
        keys: Option<&BTreeSet<String>>,
        sources: Sources,
        follows: &BTreeMap<String, Follow>,
    ) -> Self {
        let Some(keys) = keys else {
            return Self::All(sources);
        };

        // A newly selected star may not have a stored follow until the worker replies.
        let subjects = keys
            .iter()
            .filter(|key| sources.tracks(key))
            .cloned()
            .map(|key| {
                let id = follows.get(&key).map(|follow| follow.id);
                (key, id)
            });

        Self::Selected(subjects.collect())
    }

    fn includes(&self, subject: &str, follow: &Follow) -> bool {
        match self {
            Self::Automatic => true,
            Self::All(sources) => sources.tracks(subject),
            Self::Saved { .. } => false,
            Self::Selected(subjects) => subjects
                .get(subject)
                .is_some_and(|id| id.is_none_or(|id| id == follow.id)),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Visit {
    sources: Sources,
    include_without_pdf: bool,
}

#[derive(Clone)]
enum Edit {
    Follow(String),
    Toggle(EventId),
    Remember(String),
    Filter(Option<BTreeSet<String>>),
    AcknowledgeArrivals(OffsetDateTime, Visit),
}

enum Work {
    Load,
    Refresh {
        at: OffsetDateTime,
    },
    Edit(Edit),
    Arrivals(
        Check,
        Box<Result<ArrivalBatch, RefreshStatus>>,
        OffsetDateTime,
    ),
    Apply(CoverageCompletion, OffsetDateTime),
}

enum Reply {
    Loaded(io::Result<InboxState>),
    Refreshed {
        at: OffsetDateTime,
        data: io::Result<(InboxState, BTreeSet<String>)>,
    },
    Edited {
        edit: Edit,
        data: io::Result<(InboxState, ())>,
    },
    Progress {
        check: Check,
        data: io::Result<(InboxState, RefreshStatus)>,
    },
    Arrivals(io::Result<(InboxState, RefreshStatus)>),
    Applied {
        request: CoverageRequest,
        data: io::Result<(InboxState, RefreshStatus)>,
    },
}

impl Follow {
    pub(super) fn covers_day(&self, day: time::Date, include_without_pdf: bool) -> bool {
        self.include_without_pdf == include_without_pdf
            && self.checkpoint.is_some_and(|at| at.date() == day)
    }

    // Untouched follows go first, then failed attempts, then successful checks.
    fn check_order(&self) -> (bool, Option<OffsetDateTime>) {
        let successful = self.checkpoint.is_some() && self.failed_at.is_none();
        (successful, self.failed_at.or(self.checkpoint))
    }

    fn needs_check(&self, at: OffsetDateTime, include_without_pdf: bool) -> bool {
        let latest = self.checkpoint.max(self.failed_at);
        latest.is_none_or(|last| last.date() != at.date() || at - last >= STALE_AFTER)
            || self.include_without_pdf != include_without_pdf && self.failed_at.is_none()
    }
}

impl Inbox {
    pub fn with_profile(library: &Path, cache: PdfCache) -> io::Result<Self> {
        let mut inbox = Self::default();
        let worker = Worker::start(InboxStore::new(library), cache)?;
        worker.submit(Work::Load)?;

        inbox.worker = Some(worker);
        inbox.awaiting_initial_state = true;
        Ok(inbox)
    }

    pub fn refresh(&mut self, force: bool) {
        if self.worker.is_none() {
            return;
        }

        let scope = if force {
            self.manual_refresh()
        } else {
            Refresh::Automatic
        };

        if self.refresh_pending.contains(&scope) {
            return;
        }

        if force {
            for edit in std::mem::take(&mut self.retriable_edits) {
                self.submit_edit(edit);
            }
        }

        let at = OffsetDateTime::now_utc();
        if self.submit(Work::Refresh { at }) {
            self.refresh_pending.push_back(scope);
        }
    }

    // A later Settings change must not expand a manual request while storage is busy.
    fn manual_refresh(&self) -> Refresh {
        if self.awaiting_initial_state && !self.filtered_before_load {
            return Refresh::Saved {
                sources: self.state.sources,
                explicit_provider: self.explicit_provider,
            };
        }

        Refresh::manual(
            self.view.subjects.as_ref(),
            self.state.sources,
            &self.state.follows,
        )
    }

    pub fn following_changed(&mut self, subject: String) {
        self.submit_edit(Edit::Follow(subject));
    }

    pub fn toggle_read(&mut self, id: EventId) {
        self.submit_edit(Edit::Toggle(id));
    }

    pub fn acknowledge_visible_arrivals(&mut self) {
        let visit = Visit {
            sources: self.state.sources,
            include_without_pdf: self.state.include_without_pdf,
        };
        if self.awaiting_initial_state {
            self.acknowledge_after_load = Some(visit);
            return;
        }

        // Capture the displayed snapshot before a queued refresh can replace it.
        if let Some(through) = self.state.latest_unseen_arrival() {
            self.submit_edit(Edit::AcknowledgeArrivals(through, visit));
        }
    }

    pub(super) fn apply_filter(&mut self, subjects: Option<BTreeSet<String>>) {
        // During startup the view can still show All while a saved subset loads.
        if !self.awaiting_initial_state && self.selected_subjects == subjects {
            return;
        }

        self.filtered_before_load = self.awaiting_initial_state;
        self.retriable_edits
            .retain(|edit| !matches!(edit, Edit::Filter(_)));
        self.selected_subjects.clone_from(&subjects);
        self.view.filter_subjects(subjects.clone(), &self.state);
        self.submit_edit(Edit::Filter(subjects));
    }

    fn submit_edit(&mut self, edit: Edit) {
        if !self.submit(Work::Edit(edit.clone())) {
            self.remember_edit(edit);
        }
    }

    fn submit(&mut self, work: Work) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };

        if let Err(error) = worker.submit(work) {
            self.storage_error = Some(error.to_string());
            return false;
        }

        true
    }

    pub fn take_request(&mut self) -> Option<CoverageRequest> {
        self.outgoing.pop_front()
    }

    pub fn take_cancellation(&mut self) -> Option<CoverageRequest> {
        self.canceled.pop_front()
    }

    pub fn finish(&mut self, completion: CoverageCompletion) -> bool {
        if !self.is_running(&completion.request) {
            return false;
        }

        if matches!(
            completion.result,
            CoverageResult::Progress(_)
                | CoverageResult::Complete(_)
                | CoverageResult::WithHistory { .. }
                | CoverageResult::Announcements(_)
        ) {
            let request = completion.request.clone();
            let observed_at = OffsetDateTime::now_utc();

            if !self.submit(Work::Apply(completion, observed_at)) {
                self.fail_write(
                    &request,
                    "Inbox worker stopped before saving coverage".into(),
                );
            }
        } else {
            let CoverageCompletion { request, result } = completion;
            match result {
                CoverageResult::Limited { reason } => {
                    self.complete_request(&request, RefreshStatus::Limited(reason))
                }
                CoverageResult::Failed(reason) => {
                    self.complete_request(&request, RefreshStatus::Failed(reason))
                }
                CoverageResult::Offline(reason) => {
                    self.complete_request(&request, RefreshStatus::Offline(reason))
                }
                CoverageResult::Progress(_)
                | CoverageResult::Complete(_)
                | CoverageResult::WithHistory { .. }
                | CoverageResult::Announcements(_) => {
                    unreachable!("coverage with papers is persisted in the worker")
                }
            }
        }

        self.advance_badge();
        true
    }

    pub fn poll(&mut self) -> bool {
        let now = OffsetDateTime::now_utc();
        let mut changed = self.roll_day(now);
        while let Some(reply) = self
            .worker
            .as_ref()
            .and_then(|worker| worker.replies.try_recv().ok())
        {
            self.apply_reply(reply);
            changed = true;
        }

        let badge_changed = self.advance_badge();
        changed || badge_changed
    }

    pub(in crate::workspace) fn count(&self) -> super::badge::Count {
        self.badge.displayed
    }

    fn advance_badge(&mut self) -> bool {
        let loading = self.awaiting_initial_state && self.storage_error.is_none();
        let checking = loading || !self.refresh_pending.is_empty() || self.checking();
        self.badge.advance(checking, std::time::Instant::now())
    }

    fn roll_day(&mut self, now: OffsetDateTime) -> bool {
        if !self.view.roll_day(&self.state, now.date()) {
            return false;
        }

        if !self.awaiting_initial_state {
            // Drop yesterday's network work. Already submitted writes finish
            // before the worker reads the new day's snapshot.
            self.canceled
                .extend(std::mem::take(&mut self.running).into_values());
            self.outgoing.clear();
            self.arrivals.pending.clear();
            self.arrivals.cancel |= self.arrivals.active.take().is_some();
            self.arrivals.saving = None;
            self.view.checking.clear();
            self.view.deferred.clear();
            self.batch.clear();
            self.badge.observe(&self.state, now.date(), true);
            self.refresh(false);
        }
        true
    }

    fn apply_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Loaded(result) => match result {
                Ok(state) => self.start_with_state(state),
                Err(error) => self.report_storage(error),
            },
            Reply::Refreshed { at, data } => {
                let scope = self.refresh_pending.pop_front().expect("pending refresh");
                match data {
                    Ok((state, imported)) => {
                        // The worker reads the saved filter before any later picker edits.
                        let scope = if let Refresh::Saved {
                            sources,
                            explicit_provider,
                        } = scope
                        {
                            let subjects = visible_subjects(
                                state.subject_filter.as_ref(),
                                sources,
                                explicit_provider,
                            );
                            Refresh::manual(subjects.as_ref(), sources, &state.follows)
                        } else {
                            scope
                        };

                        self.replace_state(state);
                        self.imported.extend(imported);
                        let now = OffsetDateTime::now_utc();
                        if at.date() == now.date() {
                            self.queue_refresh(at, scope);
                        } else {
                            self.queue_refresh(now, Refresh::Automatic);
                        }
                    }
                    Err(error) => self.report_storage(error),
                }
            }
            Reply::Progress { check, data } => {
                self.apply_arrival_reply(check, data);
            }
            // A competing write may first become visible on our final save.
            // Reconcile stale jobs while their original requests are still tracked.
            Reply::Arrivals(Ok((state, RefreshStatus::Stale))) => {
                self.replace_state(state);
                self.arrivals.saving = None;
                self.arrivals.committing = false;
            }
            Reply::Arrivals(data) => {
                if let Some(check) = self.arrivals.saving.take() {
                    self.batch
                        .insert(check.subject.clone(), OffsetDateTime::now_utc());
                    self.apply_arrival_reply(check, data);
                } else if let Ok((state, _)) = data {
                    self.replace_state(state);
                }
                self.arrivals.committing = false;
            }
            Reply::Edited { edit, data } => self.finish_edit(edit, data),
            Reply::Applied { request, data } => match data {
                Ok((state, status)) => {
                    if !matches!(status, RefreshStatus::InProgress | RefreshStatus::Stale) {
                        self.complete_request(&request, status);
                    }
                    self.replace_state(state);
                }
                Err(error) => {
                    self.fail_write(&request, format!("Could not save coverage. {error}"));
                }
            },
        }

        // Any storage reply can supersede running checks, including a read
        // edit that picks up another workspace's newer checkpoints.
        self.fill_pending();
    }

    fn apply_arrival_reply(&mut self, check: Check, data: io::Result<(InboxState, RefreshStatus)>) {
        match data {
            Ok((mut state, status)) => {
                state.include_without_pdf = self.state.include_without_pdf;
                state.project(self.state.sources);
                if check.requested_more && status == RefreshStatus::Complete {
                    self.view.reveal_arrivals(&state, &self.state);
                }
                self.install_state(state);
                if status != RefreshStatus::Stale {
                    self.record_result(&check.subject, status);
                }
            }
            Err(error) => {
                self.write_failures.insert(check.subject, error.to_string());
            }
        }
    }

    fn start_with_state(&mut self, mut state: InboxState) {
        // The user may have left What's New and enabled another provider during startup.
        // Acknowledge only the visit's editions before restoring the current Settings view.
        if let Some(visited) = self.acknowledge_after_load.take() {
            state.include_without_pdf = visited.include_without_pdf;
            state.project(visited.sources);
            if let Some(through) = state.latest_unseen_arrival() {
                self.submit_edit(Edit::AcknowledgeArrivals(through, visited));
            }
        }

        self.replace_state(state);

        // Opening the feed during startup already requested a fresh snapshot.
        if !self.refresh_pending.is_empty() {
            return;
        }

        if !self.state.pending_import.is_empty() {
            self.refresh(false);
        } else if !self.state.follows.is_empty() {
            self.queue_refresh(OffsetDateTime::now_utc(), Refresh::Automatic);
        }
    }

    fn finish_edit(&mut self, edit: Edit, data: io::Result<(InboxState, ())>) {
        match data {
            Ok((mut state, ())) => {
                state.include_without_pdf = self.state.include_without_pdf;
                state.project(self.state.sources);
                self.retriable_edits
                    .retain(|failed| !failed.is_superseded_by(&edit));
                if matches!(edit, Edit::Toggle(_)) {
                    self.view.after_read(&state);
                }
                self.install_state(state);

                if let Edit::Follow(subject) = edit {
                    let now = OffsetDateTime::now_utc();
                    if let Some(check) = Check::new(&self.state, &subject, now, false) {
                        self.queue_arrival(check);
                    } else {
                        self.queue_subject(&subject, now);
                    }
                }
            }
            Err(error) => {
                self.remember_edit(edit);
                self.report_storage(error);
            }
        }
    }

    pub(in crate::workspace) fn filter_pdfs(&mut self, include_without_pdf: bool) {
        if !include_without_pdf && let Some(visit) = &mut self.acknowledge_after_load {
            visit.include_without_pdf = false;
        }
        self.state.include_without_pdf = include_without_pdf;
    }

    pub(in crate::workspace) fn filter_providers(&mut self, sources: Sources, choice: Sources) {
        self.explicit_provider = choice != Sources::ALL;
        self.set_sources(sources);
    }

    fn set_sources(&mut self, sources: Sources) {
        // Disabling a provider can narrow a pending visit. Only a new visit can expand it.
        if let Some(visit) = &mut self.acknowledge_after_load {
            visit.sources = visit.sources.intersect(sources);
            if visit.sources == Sources::UNAVAILABLE {
                self.acknowledge_after_load = None;
            }
        }

        let mut state = std::mem::take(&mut self.state);
        state.project(sources);
        self.view.provider_changed();
        self.reconcile(state, None);

        if !self.awaiting_initial_state && !self.state.follows.is_empty() {
            self.refresh(false);
        }
    }

    fn replace_state(&mut self, mut state: InboxState) {
        state.include_without_pdf = self.state.include_without_pdf;
        state.project(self.state.sources);
        self.install_state(state);
    }

    fn install_state(&mut self, state: InboxState) {
        let restore_filter = self.awaiting_initial_state && !self.filtered_before_load;
        self.awaiting_initial_state = false;

        if restore_filter {
            self.selected_subjects.clone_from(&state.subject_filter);
        }

        let previous = std::mem::take(&mut self.state.follows);
        self.reconcile(state, Some(previous));

        if restore_filter && let Some(picker) = &mut self.view.picker {
            picker.restore_subjects(self.view.subjects.as_ref());
        }

        if self.retriable_edits.is_empty() {
            self.storage_error = None;
        }
    }

    // Changing visibility preserves follow identities. Only storage replies can replace them.
    fn reconcile(&mut self, state: InboxState, previous: Option<BTreeMap<String, Follow>>) {
        // A replacement follow starts fresh even if it uses the same subject code.
        let same_follow = |subject: &str| {
            state.follows.get(subject).is_some_and(|current| {
                previous.as_ref().is_none_or(|old| {
                    old.get(subject)
                        .is_some_and(|follow| follow.id == current.id)
                })
            })
        };

        // A different workspace can advance the same follow with a narrower PDF filter.
        // Cancel obsolete requests, but keep their place in today's discovery queue.
        let now = OffsetDateTime::now_utc();
        let checkpoint_changed = |key: &str| {
            same_follow(key)
                && previous
                    .as_ref()
                    .is_some_and(|old| old[key].checkpoint != state.follows[key].checkpoint)
        };
        let covered =
            |key: &str| state.follows[key].covers_day(now.date(), state.include_without_pdf);
        let mut retry = Vec::new();
        self.running.retain(|_, request| {
            let current = state.is_current(request)
                && request.include_without_pdf == state.include_without_pdf;
            if !current {
                let key = request.subject();
                if checkpoint_changed(key) && !covered(key) {
                    retry.push(key.to_owned());
                }
                self.canceled.push_back(request.clone());
            }
            current
        });
        self.outgoing
            .retain(|request| self.running.contains_key(request.subject()));

        self.imported.retain(|subject| same_follow(subject));
        self.batch.retain(|subject, _| same_follow(subject));
        self.problems.retain(|subject, _| same_follow(subject));
        self.write_failures
            .retain(|subject, _| same_follow(subject));

        for (subject, follow) in &state.follows {
            if follow.failed_at.is_none()
                && previous
                    .as_ref()
                    .and_then(|old| old.get(subject))
                    .is_some_and(|old| old.failed_at.is_some())
            {
                self.problems.remove(subject);
            }
            if follow.failed_at.is_some() {
                self.problems
                    .entry(subject.clone())
                    .or_insert_with(|| RefreshStatus::Failed("Previous paper check failed".into()));
            }
        }

        // A star can be selected before its follow loads or finishes saving.
        // Only remove a choice when storage confirms a previously known follow is gone.
        if let (Some(previous), Some(keys)) = (&previous, &mut self.selected_subjects) {
            keys.retain(|key| {
                let known = previous.contains_key(key) || self.state.paused.contains_key(key);
                let retained = state.follows.contains_key(key) || state.paused.contains_key(key);
                !known || retained
            });
        }

        self.view.subjects = visible_subjects(
            self.selected_subjects.as_ref(),
            state.sources,
            self.explicit_provider,
        );

        self.view
            .deferred
            .retain(|key| same_follow(key) && !(checkpoint_changed(key) && covered(key)));
        for job in self.arrivals.running() {
            if checkpoint_changed(&job.subject) && !covered(&job.subject) {
                self.view.deferred.insert(job.subject.clone());
            }
        }
        self.arrivals.retain_current(&state);
        self.view.checking = self
            .arrivals
            .running()
            .map(|job| job.subject.clone())
            .collect();
        let changed_scope = previous.as_ref().is_none_or(|old| {
            old.len() != state.follows.len() || state.follows.keys().any(|key| !same_follow(key))
        });
        if !self.awaiting_initial_state {
            self.badge
                .observe(&state, OffsetDateTime::now_utc().date(), changed_scope);
        }

        self.state = state;
        for key in retry {
            self.queue_subject(&key, now);
        }
        self.view.update(&self.state);
    }

    fn queue_refresh(&mut self, at: OffsetDateTime, scope: Refresh) {
        let mut subjects: Vec<_> = self
            .state
            .follows
            .iter()
            .filter(|(subject, follow)| scope.includes(subject, follow))
            // A check can finish while the worker reloads settings for this refresh.
            .filter(|(subject, _)| self.batch.get(*subject).is_none_or(|last| *last < at))
            .filter(|(subject, follow)| {
                let retry_on_launch =
                    follow.failed_at.is_some() && !self.batch.contains_key(*subject);
                scope != Refresh::Automatic
                    || retry_on_launch
                    || follow.needs_check(at, self.state.include_without_pdf)
            })
            .map(|(subject, _)| subject.clone())
            .collect();

        // First checks should not wait behind stale subscriptions on the shared arXiv queue.
        if scope == Refresh::Automatic {
            subjects.sort_by_key(|subject| self.state.follows[subject].checkpoint.is_some());
        }

        let mut arrivals = Vec::new();
        for subject in subjects {
            if let Some(check) = Check::new(&self.state, &subject, at, false) {
                if !self.arrivals.running().any(|job| job.subject == subject) {
                    arrivals.push(check);
                }
            } else {
                self.queue_subject(&subject, at);
            }
        }

        // Prefer unattempted subjects, even if every request in the last visit failed.
        arrivals.sort_by_key(|check| self.state.follows[&check.subject].check_order());

        // An explicit selection can include subjects deferred by the automatic visit.
        // Keep unrelated paging actions available when returning to All subjects.
        let mut available = if let Refresh::Selected(selected) = &scope {
            self.view.deferred.retain(|key| !selected.contains_key(key));
            arrivals.len()
        } else {
            if let Refresh::All(sources) = scope {
                self.view.deferred.retain(|key| !sources.tracks(key));
            } else {
                self.view.deferred.clear();
            }
            PENDING_CHECKS.saturating_sub(self.arrivals.running().count())
        };

        for check in arrivals {
            if available > 0 && !self.view.quota_blocks(&check.subject) {
                self.queue_arrival(check);
                available -= 1;
            } else {
                self.view.deferred.insert(check.subject);
            }
        }
        self.view.update(&self.state);
    }

    fn fill_pending(&mut self) {
        let available = PENDING_CHECKS.saturating_sub(self.arrivals.running().count());
        if available == 0 || self.view.deferred.is_empty() {
            return;
        }

        let mut waiting: Vec<_> = self
            .view
            .deferred
            .iter()
            .filter(|key| !self.view.quota_blocks(key))
            .filter_map(|key| {
                let follow = self.state.follows.get(key)?;
                Some((follow.check_order(), key.clone()))
            })
            .collect();
        waiting.sort_unstable();

        let now = OffsetDateTime::now_utc();
        for (_, subject) in waiting.into_iter().take(available) {
            self.view.deferred.remove(&subject);
            if let Some(check) = Check::new(&self.state, &subject, now, false) {
                self.queue_arrival(check);
            }
        }
        self.view.update(&self.state);
    }

    fn queue_arrival(&mut self, check: Check) {
        if self.view.quota_blocks(&check.subject) {
            self.view.deferred.insert(check.subject);
            return;
        }

        if self
            .arrivals
            .running()
            .any(|job| job.subject == check.subject)
        {
            return;
        }

        if !self.checking() {
            self.batch.clear();
        }
        self.batch
            .insert(check.subject.clone(), OffsetDateTime::now_utc());
        self.view.checking.insert(check.subject.clone());
        self.arrivals.pending.push_back(check);
    }

    fn checking(&self) -> bool {
        !self.running.is_empty() || self.arrivals.running().next().is_some()
    }

    pub(super) fn load_more(&mut self, day: Option<time::Date>) {
        if self.arrivals.running().next().is_some() {
            return;
        }

        let target = self.view.fetch_target(&self.state, day);
        let Some((subject, date)) = target else {
            return;
        };

        let now = OffsetDateTime::now_utc();
        let check = if let Some(date) = date {
            Check::for_day(&self.state, &subject, now, date)
        } else {
            let more = !self.view.deferred.remove(&subject);
            Check::new(&self.state, &subject, now, more)
        };
        if let Some(mut check) = check {
            check.requested_more = true;
            self.queue_arrival(check);
            self.view.begin_fetch(&self.state, day);
        }
    }

    pub(super) fn finish_arrivals(&mut self, completion: ArrivalCompletion) -> bool {
        let partial = completion.result.as_ref().is_ok_and(|batch| batch.partial);
        let Some(check) = self.arrivals.finish(completion.generation, partial) else {
            return false;
        };

        let result = completion.result.map_err(|error| match error {
            DiscoveryError::Unavailable(reason) => RefreshStatus::Offline(reason),
            DiscoveryError::Failed(reason) => RefreshStatus::Failed(reason),
        });
        let work = Work::Arrivals(check.clone(), Box::new(result), OffsetDateTime::now_utc());
        if self.submit(work) && !partial {
            self.arrivals.saving = Some(check);
            self.arrivals.committing = true;
        }

        true
    }

    fn queue_subject(&mut self, subject: &str, at: OffsetDateTime) {
        if self.running.contains_key(subject) {
            return;
        }

        let Some(request) = self.state.refresh_request(subject, at) else {
            return;
        };

        if !self.checking() {
            self.batch.clear();
        }

        self.batch.insert(subject.to_owned(), at);
        self.running.insert(subject.to_owned(), request.clone());
        self.outgoing.push_back(request);
    }

    fn is_running(&self, request: &CoverageRequest) -> bool {
        self.running
            .get(request.subject())
            // The same follow may have restarted while the old response was in flight.
            .is_some_and(|active| active.check_id == request.check_id)
    }

    fn finish_request(&mut self, request: &CoverageRequest) -> bool {
        if !self.is_running(request) {
            return false;
        }

        self.running.remove(request.subject());
        self.batch
            .insert(request.subject().to_owned(), OffsetDateTime::now_utc());
        true
    }

    fn fail_write(&mut self, request: &CoverageRequest, reason: String) {
        if self.finish_request(request) {
            // A failed first-page save can leave more pages queued. Cancel
            // before Retry submits another check for the same checkpoint.
            self.canceled.push_back(request.clone());
            self.write_failures
                .insert(request.subject().to_owned(), reason);
        }
    }

    fn complete_request(&mut self, request: &CoverageRequest, status: RefreshStatus) {
        if !self.finish_request(request) {
            return;
        }

        self.record_result(request.subject(), status);
    }

    fn record_result(&mut self, subject: &str, status: RefreshStatus) {
        if !self.state.follows.contains_key(subject) {
            return;
        }

        match status {
            RefreshStatus::Complete | RefreshStatus::Stale => {
                self.problems.remove(subject);
                self.write_failures.remove(subject);
            }
            failure => {
                self.problems.insert(subject.to_owned(), failure);
            }
        }
    }

    fn remember_edit(&mut self, edit: Edit) {
        // A failed write can arrive after another selection was submitted.
        if let Edit::Filter(keys) = &edit
            && keys != &self.selected_subjects
        {
            return;
        }

        self.retriable_edits
            .retain(|failed| !failed.is_superseded_by(&edit));
        self.retriable_edits.push_back(edit);
    }

    fn report_storage(&mut self, error: io::Error) {
        self.storage_error = Some(format!("Inbox storage: {error}"));
    }

    pub(super) fn update_quota(&mut self, quota: OpenAlexQuota, mut paused: Sources) -> bool {
        let previous = self.quota.replace(quota);
        let changed = previous.is_none_or(|old| {
            old.remaining != quota.remaining
                || old.limit != quota.limit
                || old.estimated != quota.estimated
                || old.retry_in.map(retry_minutes) != quota.retry_in.map(retry_minutes)
        });

        if quota.retry_in.is_some() {
            paused = paused.including(Provider::OpenAlex);
        }
        let pause_changed = self.view.paused_sources != paused;
        self.view.paused_sources = paused;

        // A provider can pause after a mixed batch has been queued.
        let pending = self.arrivals.pending.len();
        if paused != Sources::UNAVAILABLE {
            self.arrivals.pending.retain(|check| {
                if !self.view.quota_blocks(&check.subject) {
                    return true;
                }

                self.view.checking.remove(&check.subject);
                self.batch.remove(&check.subject);
                if !check.continuation {
                    self.view.deferred.insert(check.subject.clone());
                }
                false
            });
        }

        if pause_changed || self.arrivals.pending.len() != pending {
            self.fill_pending();
            self.advance_badge();
            self.view.update(&self.state);
            return true;
        }
        changed
    }

    fn failure_labels(&self) -> BTreeMap<&str, String> {
        let mut labels = BTreeMap::new();
        let mut counts = BTreeMap::new();
        for subject in self.write_failures.keys().chain(self.problems.keys()) {
            if !self.view.matches_subject(subject) || labels.contains_key(subject.as_str()) {
                continue;
            }

            let label = subscription_label(subject);
            *counts.entry(label.clone()).or_insert(0) += 1;
            labels.insert(subject.as_str(), label);
        }

        // Put the provider first so compact views can distinguish consecutive details.
        for (subject, label) in &mut labels {
            if counts[label] == 1 {
                continue;
            }

            let Some(route) = subscription_route(subject) else {
                continue;
            };
            let provider = route.provider().name();
            *label = format!("{provider} / {label}");
        }
        labels
    }

    pub(in crate::workspace) fn has_no_follows(&self) -> bool {
        !self.awaiting_initial_state
            && self.refresh_pending.is_empty()
            && self.storage_error.is_none()
            && self.state.follows.is_empty()
            && self.state.paused.is_empty()
            && self.state.pending_import.is_empty()
    }

    pub fn status(&self) -> Status {
        if self.awaiting_initial_state && self.storage_error.is_none() {
            return Status {
                lines: vec!["Loading inbox…".into()],
                ..Status::default()
            };
        }

        let mut status = Vec::new();
        let mut errors = Vec::new();
        if let Some(error) = &self.storage_error {
            errors.push(error.clone());
        }

        let visible = |subject: &str| self.view.matches_subject(subject);
        let follows = self.state.follows.iter().filter(|(key, _)| visible(key));
        let running = self.running.keys().filter(|key| visible(key)).count()
            + self
                .arrivals
                .running()
                .filter(|job| visible(&job.subject))
                .count();
        let checking_subjects = running > 0;
        let checking = if checking_subjects {
            let total = self.batch.keys().filter(|key| visible(key)).count();
            let current = total.saturating_sub(running) + 1;
            let noun = if total == 1 { "subject" } else { "subjects" };
            Some(format!("Checking {current} of {total} {noun}"))
        } else if self.refresh_pending.iter().any(|scope| {
            follows
                .clone()
                .any(|(key, follow)| scope.includes(key, follow))
        }) {
            Some("Preparing check".into())
        } else {
            None
        };

        let pending = follows
            .clone()
            .any(|(_, follow)| follow.checkpoint.is_none());
        if pending {
            let message = if !checking_subjects {
                "Waiting for first check"
            } else {
                "First check pending"
            };
            status.push(message.into());
        }

        let mut limited = false;
        let mut offline = None;
        let labels = self.failure_labels();
        let mut problems: Vec<_> = self
            .write_failures
            .iter()
            .filter_map(|(subject, reason)| {
                let label = labels.get(subject.as_str())?;
                Some(format!("Check failed for {label}. {reason}"))
            })
            .collect();
        let mut failed = !problems.is_empty();
        for (subject, problem) in &self.problems {
            let Some(label) = labels.get(subject.as_str()) else {
                continue;
            };

            let (kind, reason) = match problem {
                RefreshStatus::Limited(reason) => {
                    limited = true;
                    ("Limited coverage", reason)
                }
                RefreshStatus::Failed(reason) => {
                    failed = true;
                    ("Check failed", reason)
                }
                RefreshStatus::Offline(reason) => {
                    offline.get_or_insert_with(|| {
                        if self.view.has_papers {
                            "Offline. Cached papers"
                        } else {
                            "Offline"
                        }
                    });
                    ("Offline", reason)
                }
                _ => unreachable!("only failures are kept as problems"),
            };
            problems.push(format!("{kind} for {label}. {reason}"));
        }

        let has_external = follows.clone().any(|(subject, _)| {
            crate::taxonomy::subscription_route(subject)
                .is_some_and(|route| route.provider().verifies_pdfs())
        });
        let has_openalex = follows.clone().any(|(subject, _)| {
            matches!(
                crate::taxonomy::subscription_route(subject),
                Some(crate::discovery::Route::OpenAlex(_))
            )
        });
        let mut quota_warnings = Vec::new();
        if has_openalex && let Some(quota) = self.quota {
            let estimate = if quota.estimated { "~" } else { "" };
            status.insert(
                0,
                format!(
                    "OpenAlex {estimate}{}/{} credits left",
                    quota.remaining, quota.limit
                ),
            );
            if let Some(wait) = quota.retry_in {
                quota_warnings.push(format!(
                    "OpenAlex limit. Retry in {} min",
                    retry_minutes(wait)
                ));
            }
        }

        for repo in Repository::ALL {
            let provider = Provider::Repository(repo);
            if self.view.paused_sources.allows(provider)
                && follows
                    .clone()
                    .any(|(key, _)| Sources::only(provider).tracks(key))
            {
                quota_warnings.push(format!("{} paused requests. Try again later.", repo.name()));
            }
        }

        if follows
            .clone()
            .any(|(subject, _)| self.imported.contains(subject))
        {
            status.push("Existing stars are tracked from this check".into());
        }

        let mut last_success = if let Some(last) = follows
            .clone()
            .filter_map(|(_, follow)| follow.checkpoint)
            .max()
        {
            if let Some(since) = follows
                .filter(|(_, follow)| follow.checkpoint.is_some())
                .map(|(_, follow)| follow.followed_at)
                .min()
            {
                status.push(format!(
                    "Following since {}. {BROWSE_CURRENT}",
                    date_and_minute(since)
                ));
            }
            let utc = last.to_offset(UtcOffset::UTC);
            let (hour, minute, _) = utc.time().as_hms();
            if utc.date() == OffsetDateTime::now_utc().date() {
                Some(format!("✓ Checked {hour:02}:{minute:02} UTC"))
            } else {
                Some(format!("✓ Checked {}", date_and_minute(last)))
            }
        } else {
            if self.state.follows.is_empty()
                && status.is_empty()
                && self.state.sources != Sources::UNAVAILABLE
            {
                if !self.state.paused.is_empty() {
                    status.push("No starred subjects for this provider".into());
                } else if !self.view.empty_unfiltered_feed() {
                    status.push("No starred subjects".into());
                }
            }
            None
        };

        if has_external && let Some(coverage) = self.view.coverage(&self.state) {
            last_success = Some(coverage.into());
        }
        let quota_paused = !quota_warnings.is_empty();
        if quota_paused {
            problems.splice(0..0, quota_warnings);
            limited = true;
        }

        // Only dispatched checks animate. Queued work and storage writes stay still.
        let active_window = self
            .arrivals
            .active
            .as_ref()
            .filter(|check| self.view.matches_subject(&check.subject))
            .map(|check| check.page);

        let retry = !errors.is_empty() || !problems.is_empty();
        let offer_browse = self.view.empty_unfiltered_feed()
            && self.has_no_follows()
            && self.state.sources != Sources::UNAVAILABLE
            && !retry
            && checking.is_none()
            && status.is_empty();

        Status {
            offer_browse,
            active_window,
            quota_paused,
            lines: status,
            errors,
            problems,
            failed,
            limited,
            offline,
            checking,
            checking_subjects,
            last_success,
            retry,
        }
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        // Queue one write on graceful exit, never one per scroll event.
        let Some(id) = self.view.selected() else {
            return;
        };
        if let Some(event) = self
            .state
            .event(id)
            .filter(|event| event.verified_external())
        {
            let key = event.paper.id.work_id();
            if self.state.selected_work.as_deref() != Some(key) {
                self.submit_edit(Edit::Remember(key.to_owned()));
            }
        }
    }
}

fn retry_minutes(wait: std::time::Duration) -> u64 {
    const SECONDS_PER_MINUTE: u64 = 60;
    wait.as_secs().div_ceil(SECONDS_PER_MINUTE).max(1)
}

fn date_and_minute(at: OffsetDateTime) -> String {
    let utc = at.to_offset(UtcOffset::UTC);
    let (hour, minute, _) = utc.time().as_hms();
    format!("{} {hour:02}:{minute:02} UTC", utc.date())
}

impl Edit {
    fn is_superseded_by(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Filter(_), Self::Filter(_)) => true,
            (Self::Follow(subject), Self::Follow(next)) => subject == next,
            (
                Self::AcknowledgeArrivals(through, visit),
                Self::AcknowledgeArrivals(next, updated),
            ) => visit == updated && through <= next,
            _ => false,
        }
    }
}

struct Worker {
    requests: Option<mpsc::Sender<Work>>,
    replies: mpsc::Receiver<Reply>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn start(store: InboxStore, cache: PdfCache) -> io::Result<Self> {
        let (requests, incoming) = mpsc::channel();
        let (outgoing, replies) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("paper-inbox".into())
            .spawn(move || {
                for work in incoming {
                    if outgoing.send(handle_work(&store, &cache, work)).is_err() {
                        return;
                    }
                }
            })?;

        Ok(Self {
            requests: Some(requests),
            replies,
            thread: Some(thread),
        })
    }

    fn submit(&self, work: Work) -> io::Result<()> {
        let sender = self
            .requests
            .as_ref()
            .expect("worker sender exists until drop");
        sender
            .send(work)
            .map_err(|_| io::Error::other("Inbox worker stopped"))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

fn handle_work(store: &InboxStore, cache: &PdfCache, work: Work) -> Reply {
    match work {
        Work::Load => Reply::Loaded(store.load_with_following(|state, membership| {
            sync_follows(state, membership, None);
        })),
        Work::Refresh { at } => {
            let data = store.update_with_following(|state, membership| {
                sync_follows(state, membership, Some(at))
            });
            Reply::Refreshed { at, data }
        }
        Work::Edit(edit) => {
            let data = store.update_with_following(|state, membership| {
                // A read or filter edit can race another workspace's unfollow.
                sync_follows(state, membership, None);
                match &edit {
                    Edit::Follow(_) => {}
                    Edit::AcknowledgeArrivals(through, visit) => {
                        if visit.include_without_pdf {
                            state.acknowledge_arrivals(*through, visit.sources);
                        } else {
                            state.acknowledge_readable(*through, visit.sources);
                        }
                    }
                    Edit::Filter(subjects) => state.subject_filter.clone_from(subjects),
                    Edit::Remember(key) => state.remember(key),
                    Edit::Toggle(id) => {
                        if let Some(event) = state.event(id) {
                            let read = !event.is_read();
                            state.set_read(id, read);
                        }
                    }
                }
            });
            Reply::Edited { edit, data }
        }
        Work::Arrivals(check, result, observed_at) => {
            let result = *result;
            let partial = result.as_ref().is_ok_and(|batch| batch.partial);
            let data = store.update_with_following(|state, membership| {
                sync_follows(state, membership, None);
                let mut cache_error = None;
                if check.current(state)
                    && let Ok(batch) = &result
                {
                    for paper in &batch.papers {
                        if let Err(error) = cache.keep_inbox_pdf(&paper.id) {
                            cache_error = Some(error);
                        }
                    }
                }

                let status = state.apply_arrivals(&check, result, observed_at);
                if let Some(error) = cache_error {
                    return RefreshStatus::Limited(format!("PDF cache unavailable. {error}"));
                }
                status
            });
            if partial {
                Reply::Progress { check, data }
            } else {
                Reply::Arrivals(data)
            }
        }
        Work::Apply(completion, observed_at) => {
            let request = completion.request.clone();
            let data = store.update_with_following(|state, membership| {
                sync_follows(state, membership, None);
                state.apply(completion, observed_at)
            });
            Reply::Applied { request, data }
        }
    }
}

fn sync_follows(
    state: &mut InboxState,
    membership: &Membership,
    track_legacy_at: Option<OffsetDateTime>,
) -> BTreeSet<String> {
    state
        .follows
        .retain(|subject, _| membership.contains_key(subject));
    if let Some(keys) = &mut state.subject_filter {
        keys.retain(|key| membership.contains_key(key));
    }

    state.pending_import.clear();
    let mut imported = BTreeSet::new();
    for (code, stamp) in membership {
        if let Some(stamp) = stamp {
            let stamp_changed = state
                .follows
                .get(code)
                .is_none_or(|follow| follow.id != stamp.id);
            if stamp_changed {
                state.follows.insert(
                    code.clone(),
                    Follow {
                        include_without_pdf: false,
                        id: stamp.id,
                        followed_at: stamp.at,
                        checkpoint: None,
                        history_checked: false,
                        cursor: None,
                        sample: None,
                        pending_unread: Default::default(),
                        failed_at: None,
                    },
                );
            }
        } else if !state.follows.contains_key(code) {
            if let Some(at) = track_legacy_at {
                state.follow(code, at);
                imported.insert(code.clone());
            } else {
                state.pending_import.insert(code.clone());
            }
        }
    }
    imported
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::inbox::picker::{Picker, Result};
    use crossterm::event::{Event, KeyCode};

    fn state_with_saved_subset() -> InboxState {
        let mut state = InboxState::default();
        state.follow("cs.AI", OffsetDateTime::now_utc());
        state.follow("hep-ex", OffsetDateTime::now_utc());
        state.subject_filter = Some(BTreeSet::from(["cs.AI".into()]));
        state
    }

    #[test]
    fn competing_checkpoints_refill_the_queue_and_ignore_the_canceled_reply() {
        let mut inbox = Inbox::default();
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        for key in ["field:11", "field:12", "field:13", "field:14"] {
            state.follow(key, now - Duration::DAY);
        }

        inbox.start_with_state(state);
        let old = inbox.arrivals.take(&inbox.state).unwrap();
        let saved = serde_json::to_vec(&inbox.state).unwrap();
        let mut other: InboxState = serde_json::from_slice(&saved).unwrap();
        for key in ["field:11", "field:12", "field:13"] {
            other.follows.get_mut(key).unwrap().checkpoint = Some(now);
        }

        inbox.apply_reply(Reply::Edited {
            edit: Edit::Filter(None),
            data: Ok((other, ())),
        });
        assert!(inbox.arrivals.cancel);
        assert!(inbox.view.deferred.is_empty());
        assert_eq!(inbox.arrivals.running().count(), 1);
        let next = inbox.arrivals.take(&inbox.state).unwrap();
        assert!(inbox.arrivals.finish(old.generation, false).is_none());
        assert_eq!(
            inbox
                .arrivals
                .finish(next.generation, false)
                .unwrap()
                .subject,
            "field:14"
        );
    }

    #[test]
    fn competing_checks_only_replace_work_for_the_same_day_and_pdf_filter() {
        let now = OffsetDateTime::now_utc();
        for (checkpoint, inclusive, covered) in [
            (now, false, false),
            (now - Duration::DAY, true, false),
            (now, true, true),
        ] {
            let mut state = InboxState::default();
            for key in ["cs.AI", "field:11", "field:12", "field:13", "field:14"] {
                state.follow(key, now - Duration::DAY);
            }

            let mut inbox = Inbox::default();
            inbox.filter_pdfs(true);
            inbox.start_with_state(state);
            let old = inbox.arrivals.take(&inbox.state).unwrap();
            assert!(inbox.view.deferred.contains("field:14"));

            let saved = serde_json::to_vec(&inbox.state).unwrap();
            let mut other: InboxState = serde_json::from_slice(&saved).unwrap();
            for key in ["cs.AI", "field:11", "field:14"] {
                let follow = other.follows.get_mut(key).unwrap();
                follow.checkpoint = Some(checkpoint);
                follow.include_without_pdf = inclusive;
            }

            inbox.apply_reply(Reply::Edited {
                edit: Edit::Filter(None),
                data: Ok((other, ())),
            });
            assert!(inbox.arrivals.finish(old.generation, false).is_none());
            assert_eq!(inbox.running.contains_key("cs.AI"), !covered);

            let mut subjects = Vec::new();
            while let Some(request) = inbox.arrivals.take(&inbox.state) {
                assert!(request.include_without_pdf);
                let job = inbox.arrivals.finish(request.generation, false).unwrap();
                subjects.push(job.subject);
                inbox.fill_pending();
            }
            subjects.sort();
            if covered {
                assert_eq!(subjects, ["field:12", "field:13"]);
            } else {
                assert_eq!(subjects, ["field:11", "field:12", "field:13", "field:14"]);
            }
        }
    }

    #[test]
    fn stale_final_saves_retry_only_missing_coverage_for_the_same_follow() {
        let now = OffsetDateTime::now_utc();
        for subject in ["cs.AI", "field:11"] {
            for change in ["different mode", "matching mode", "removed", "replaced"] {
                let mut state = InboxState::default();
                state.follow(subject, now - Duration::DAY);
                let mut inbox = Inbox::default();
                inbox.filter_pdfs(true);
                inbox.start_with_state(state);

                let saved = serde_json::to_vec(&inbox.state).unwrap();
                let mut other: InboxState = serde_json::from_slice(&saved).unwrap();
                if matches!(change, "removed" | "replaced") {
                    other.unfollow(subject);
                    if change == "replaced" {
                        other.follow(subject, now);
                    }
                } else {
                    let follow = other.follows.get_mut(subject).unwrap();
                    follow.checkpoint = Some(now);
                    follow.include_without_pdf = change == "matching mode";
                }

                let data = Ok((other, RefreshStatus::Stale));
                let retry = change == "different mode";
                if subject == "cs.AI" {
                    let request = inbox.take_request().unwrap();
                    inbox.apply_reply(Reply::Applied { request, data });
                    assert_eq!(inbox.take_request().is_some(), retry);
                    assert!(inbox.take_request().is_none());
                } else {
                    let request = inbox.arrivals.take(&inbox.state).unwrap();
                    inbox.arrivals.saving = inbox.arrivals.finish(request.generation, false);
                    inbox.arrivals.committing = true;
                    inbox.apply_reply(Reply::Arrivals(data));
                    assert!(!inbox.arrivals.committing);
                    assert!(inbox.arrivals.saving.is_none());
                    assert_eq!(inbox.arrivals.pending.len(), usize::from(retry));
                }
                assert!(inbox.view.deferred.is_empty());
            }
        }
    }

    #[test]
    fn midnight_expires_recent_coverage_and_cancels_yesterdays_replies() {
        use super::super::badge::Count;

        let today = OffsetDateTime::now_utc().date();
        let midnight = today.next_day().unwrap().midnight().assume_utc();
        let before = midnight - Duration::minutes(1);
        let mut state = InboxState::default();
        for subject in ["cs.AI", "field:17"] {
            state.follow(subject, before - Duration::DAY);
            state.follows.get_mut(subject).unwrap().checkpoint = Some(before);
        }

        let mut inbox = Inbox::default();
        inbox.replace_state(state);
        assert_eq!(inbox.count(), Count::Known(0));

        inbox.queue_refresh(before + Duration::SECOND, Refresh::All(Sources::ALL));
        let native = inbox.take_request().unwrap();
        let external = inbox.arrivals.take(&inbox.state).unwrap();

        assert!(inbox.roll_day(midnight));
        assert_eq!(inbox.count(), Count::Loading);
        assert!(inbox.arrivals.cancel);
        assert!(inbox.arrivals.finish(external.generation, false).is_none());
        assert!(!inbox.finish(CoverageCompletion {
            request: native,
            result: CoverageResult::Complete(Vec::new()),
        }));

        inbox.queue_refresh(midnight, Refresh::Automatic);
        assert_eq!(inbox.take_request().unwrap().through, midnight);
        let next = inbox.arrivals.take(&inbox.state).unwrap();
        assert_eq!(next.through, midnight.date());
        assert!(!inbox.roll_day(midnight));
    }

    #[test]
    fn delayed_visit_acknowledges_only_visible_metadata_arrivals() {
        let subject = "astro-ph.GA";
        let now = OffsetDateTime::now_utc();
        let mut state = InboxState::default();
        state.follow(subject, now - Duration::days(1));
        let request = state.refresh_request(subject, now).unwrap();

        let mut papers =
            crate::arxiv::parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
                .unwrap();
        let mut record = papers.remove(0);
        record.id = crate::paper::PaperId::ArxivRecord {
            submission: record.id.work_id().to_owned(),
            version: record.id.version().unwrap(),
        };
        record.pdf_url.clear();

        let completion = CoverageCompletion {
            request,
            result: CoverageResult::Complete(vec![record]),
        };
        state.apply(completion, now);
        let snapshot = serde_json::to_vec(&state).unwrap();

        for (at_visit, at_load) in [(true, true), (false, false), (false, true), (true, false)] {
            let mut inbox = Inbox::default();
            inbox.awaiting_initial_state = true;
            inbox.filter_pdfs(at_visit);
            inbox.acknowledge_visible_arrivals();
            inbox.filter_pdfs(at_load);
            inbox.start_with_state(serde_json::from_slice(&snapshot).unwrap());

            // Without a worker the edit is retained for retry.
            let acknowledged = inbox.retriable_edits.iter().any(
                |edit| matches!(edit, Edit::AcknowledgeArrivals(through, _) if *through == now),
            );
            assert_eq!(acknowledged, at_visit && at_load);
            assert_eq!(inbox.state.include_without_pdf, at_load);
        }
    }

    #[test]
    fn only_another_visit_can_expand_a_pending_badge_acknowledgment() {
        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        inbox.acknowledge_visible_arrivals();

        inbox.set_sources(Sources::ARXIV);
        inbox.set_sources(Sources::ARXIV);
        assert_eq!(
            inbox.acknowledge_after_load.map(|visit| visit.sources),
            Some(Sources::ARXIV)
        );

        inbox.set_sources(Sources::OPEN_ALEX);
        inbox.set_sources(Sources::ALL);
        assert_eq!(inbox.acknowledge_after_load, None);

        inbox.acknowledge_visible_arrivals();
        assert_eq!(
            inbox.acknowledge_after_load.map(|visit| visit.sources),
            Some(Sources::ALL)
        );
    }

    #[test]
    fn a_repository_pause_defers_only_its_own_subjects_before_or_after_queueing() {
        let now = OffsetDateTime::now_utc();
        let hal = "hal:machine-learning";
        let other = "osti:materials-science";
        let paused = Sources::only(Provider::Repository(Repository::Hal));
        for before in [true, false] {
            let mut inbox = Inbox::default();
            for subject in [hal, other, "field:17"] {
                inbox.state.follow(subject, now);
            }
            if before {
                inbox.update_quota(OpenAlexQuota::default(), paused);
            }

            inbox.queue_refresh(now, Refresh::Automatic);
            if !before {
                assert_eq!(inbox.arrivals.running().count(), 3);
                inbox.update_quota(OpenAlexQuota::default(), paused);
            }
            let queued: BTreeSet<_> = inbox
                .arrivals
                .running()
                .map(|check| check.subject.as_str())
                .collect();
            assert_eq!(queued, BTreeSet::from([other, "field:17"]));
            assert_eq!(inbox.view.deferred, BTreeSet::from([hal.into()]));
            assert!(
                inbox
                    .status()
                    .problems
                    .iter()
                    .any(|text| text.contains("HAL"))
            );

            let limited = OpenAlexQuota {
                retry_in: Some(std::time::Duration::from_secs(90)),
                ..OpenAlexQuota::default()
            };
            inbox.update_quota(limited, paused);
            assert_eq!(inbox.arrivals.running().count(), 1);
            assert_eq!(inbox.arrivals.running().next().unwrap().subject, other);

            inbox.update_quota(OpenAlexQuota::default(), Sources::UNAVAILABLE);
            inbox.queue_refresh(now, Refresh::All(Sources::ALL));
            assert_eq!(inbox.arrivals.running().count(), 3);
            assert!(inbox.view.deferred.is_empty());
        }
    }

    #[test]
    fn manual_subset_includes_deferred_subjects_and_keeps_other_paging_actions() {
        let mut inbox = Inbox::default();
        let now = OffsetDateTime::now_utc();
        for key in ["field:11", "field:12", "field:13", "field:14", "field:15"] {
            inbox.state.follow(key, now);
        }

        inbox.queue_refresh(now, Refresh::Automatic);
        assert_eq!(inbox.arrivals.running().count(), PENDING_CHECKS);
        assert_eq!(inbox.view.deferred.len(), 2);

        let selected = BTreeSet::from([
            "field:11".to_owned(),
            "field:12".to_owned(),
            "field:13".to_owned(),
            "field:14".to_owned(),
        ]);
        let scope = Refresh::manual(Some(&selected), inbox.state.sources, &inbox.state.follows);
        inbox.queue_refresh(OffsetDateTime::now_utc(), scope);

        let requests: Vec<_> = inbox.arrivals.running().map(|job| &job.subject).collect();
        assert_eq!(requests, selected.iter().collect::<Vec<_>>());
        assert_eq!(inbox.view.deferred, BTreeSet::from(["field:15".into()]));
    }

    #[test]
    fn import_details_only_appear_for_newly_tracked_subjects() {
        let mut inbox = Inbox::default();
        let mut state = state_with_saved_subset();
        state.unfollow("hep-ex");
        let membership = Membership::from([("cs.AI".into(), None), ("hep-ex".into(), None)]);
        let at = OffsetDateTime::now_utc();
        let newly_tracked = sync_follows(&mut state, &membership, Some(at));

        inbox.selected_subjects.clone_from(&state.subject_filter);
        inbox.refresh_pending.push_back(Refresh::Automatic);
        inbox.apply_reply(Reply::Refreshed {
            at,
            data: Ok((state, newly_tracked)),
        });

        let imported = "Existing stars are tracked from this check".to_owned();
        assert!(!inbox.status().lines.contains(&imported));

        inbox.apply_filter(None);
        assert!(inbox.status().lines.contains(&imported));

        inbox.set_sources(Sources::OPEN_ALEX);
        assert!(!inbox.status().lines.contains(&imported));
    }

    #[test]
    fn browse_invitation_requires_confirmed_empty_membership() {
        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        assert!(!inbox.status().offer_browse);

        inbox.apply_reply(Reply::Loaded(Err(io::Error::other("read failed"))));
        assert!(!inbox.status().offer_browse);

        inbox.refresh_pending.push_back(Refresh::Automatic);
        inbox.apply_reply(Reply::Refreshed {
            at: OffsetDateTime::now_utc(),
            data: Ok((InboxState::default(), BTreeSet::new())),
        });
        assert!(inbox.status().offer_browse);

        inbox.set_sources(Sources::UNAVAILABLE);
        assert!(!inbox.status().offer_browse);

        inbox.set_sources(Sources::OPEN_ALEX);
        inbox.replace_state(state_with_saved_subset());
        assert!(inbox.state.follows.is_empty());
        assert!(!inbox.status().offer_browse);
    }

    #[test]
    fn changing_providers_keeps_retry_visible_until_inbox_storage_recovers() {
        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        inbox.apply_reply(Reply::Loaded(Err(io::Error::other("read failed"))));
        assert!(!inbox.view.has_papers);
        assert!(inbox.status().retry);

        inbox.filter_providers(Sources::ARXIV, Sources::ARXIV);
        let status = inbox.status();
        assert!(status.retry);
        assert_eq!(status.errors, ["Inbox storage: read failed"]);

        let at = OffsetDateTime::now_utc();
        let mut state = state_with_saved_subset();
        for follow in state.follows.values_mut() {
            follow.checkpoint = Some(at);
        }

        let saved = state.subject_filter.clone();
        inbox.refresh_pending.push_back(inbox.manual_refresh());
        inbox.apply_reply(Reply::Refreshed {
            at: at + Duration::seconds(1),
            data: Ok((state, BTreeSet::new())),
        });

        assert!(!inbox.status().retry);
        assert_eq!(inbox.view.subjects, saved);
        assert_eq!(inbox.take_request().unwrap().subject, "cs.AI");
        assert!(inbox.take_request().is_none());
    }

    #[test]
    fn contextual_provider_never_widens_a_hidden_subject_selection() {
        let mut inbox = Inbox::default();
        let mut state = state_with_saved_subset();
        let saved = state.subject_filter.clone();
        let at = OffsetDateTime::now_utc();
        state.follow("field:17", at);

        inbox.awaiting_initial_state = true;
        inbox.filter_providers(Sources::OPEN_ALEX, Sources::OPEN_ALEX);
        let scope = inbox.manual_refresh();
        inbox.refresh_pending.push_back(scope);
        let snapshot = serde_json::to_vec(&state).unwrap();
        inbox.apply_reply(Reply::Loaded(
            Ok(serde_json::from_slice(&snapshot).unwrap()),
        ));
        assert_eq!(inbox.view.subjects, Some(BTreeSet::new()));

        inbox.apply_reply(Reply::Refreshed {
            at,
            data: Ok((state, BTreeSet::new())),
        });
        assert!(inbox.arrivals.running().next().is_none());

        inbox.filter_providers(Sources::ALL, Sources::ALL);
        assert_eq!(inbox.view.subjects, saved);
    }

    #[test]
    fn pausing_a_source_projects_and_restores_mixed_and_exclusive_filters() {
        for mixed in [true, false] {
            let mut inbox = Inbox::default();
            let mut state = state_with_saved_subset();
            state.follow("field:17", OffsetDateTime::now_utc());
            let mut selected = BTreeSet::from(["field:17".to_owned()]);
            if mixed {
                selected.insert("cs.AI".to_owned());
            }
            state.subject_filter = Some(selected.clone());
            inbox.awaiting_initial_state = true;
            inbox.start_with_state(state);

            inbox.set_sources(Sources::ARXIV);
            let expected = mixed.then(|| BTreeSet::from(["cs.AI".to_owned()]));
            assert_eq!(inbox.view.subjects, expected);

            inbox.set_sources(Sources::ALL);
            assert_eq!(inbox.view.subjects, Some(selected));
        }
    }

    #[test]
    fn manual_refresh_does_not_expand_to_a_reenabled_provider() {
        let at = OffsetDateTime::now_utc();
        let recent = at - Duration::seconds(1);
        let mut state = InboxState::default();
        for subject in ["cs.AI", "field:17"] {
            state.follow(subject, recent);
            state.follows.get_mut(subject).unwrap().checkpoint = Some(recent);
        }

        let snapshot = serde_json::to_vec(&state).unwrap();
        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        inbox.start_with_state(serde_json::from_slice(&snapshot).unwrap());
        inbox.set_sources(Sources::ARXIV);
        let scope = inbox.manual_refresh();
        inbox.refresh_pending.push_back(scope);

        // Re-enable OpenAlex while the worker is reading the subscriptions.
        inbox.set_sources(Sources::ALL);
        inbox.apply_reply(Reply::Refreshed {
            at,
            data: Ok((state, BTreeSet::new())),
        });

        assert_eq!(inbox.take_request().unwrap().subject, "cs.AI");
        assert!(inbox.arrivals.running().next().is_none());

        let next = inbox.manual_refresh();
        inbox.queue_refresh(at, next);
        assert_eq!(inbox.arrivals.running().next().unwrap().subject, "field:17");
    }

    fn refresh_with_saved_filter(
        sources: Sources,
        selection: BTreeSet<String>,
        before_load: bool,
    ) -> Vec<String> {
        let recent = OffsetDateTime::now_utc();
        let mut state = InboxState::default();

        for subject in ["cs.AI", "field:17"] {
            state.follow(subject, recent);
            state.follows.get_mut(subject).unwrap().checkpoint = Some(recent);
        }

        state.subject_filter = Some(selection);
        let snapshot = serde_json::to_vec(&state).unwrap();

        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        inbox.set_sources(sources);

        if before_load {
            let scope = inbox.manual_refresh();
            inbox.refresh_pending.push_back(scope);
        }

        let loaded = serde_json::from_slice(&snapshot).unwrap();
        inbox.apply_reply(Reply::Loaded(Ok(loaded)));

        if !before_load {
            let scope = inbox.manual_refresh();
            inbox.refresh_pending.push_back(scope);
        }

        inbox.apply_reply(Reply::Refreshed {
            at: recent + Duration::seconds(1),
            data: Ok((state, BTreeSet::new())),
        });

        let mut requests: Vec<_> = inbox.running.keys().cloned().collect();
        requests.extend(inbox.arrivals.running().map(|job| job.subject.clone()));
        requests
    }

    #[test]
    fn refresh_before_load_matches_the_visible_filter_when_a_saved_provider_is_disabled() {
        for (sources, enabled, hidden) in [
            (Sources::ARXIV, "cs.AI", "field:17"),
            (Sources::OPEN_ALEX, "field:17", "cs.AI"),
        ] {
            for before_load in [false, true] {
                let selected = BTreeSet::from([hidden.to_owned()]);
                let requests = refresh_with_saved_filter(sources, selected, before_load);
                assert_eq!(requests, [enabled]);

                let empty = refresh_with_saved_filter(sources, BTreeSet::new(), before_load);
                assert!(empty.is_empty());
            }
        }
    }

    #[test]
    fn refresh_before_load_limits_the_saved_selection_to_the_original_providers() {
        let mut state = state_with_saved_subset();
        let recent = OffsetDateTime::now_utc();
        state.follow("field:17", recent);
        state.subject_filter = Some(BTreeSet::from(["cs.AI".into(), "field:17".into()]));
        for follow in state.follows.values_mut() {
            follow.checkpoint = Some(recent);
        }

        let at = recent + Duration::seconds(1);
        let snapshot = serde_json::to_vec(&state).unwrap();
        let loaded = serde_json::from_slice(&snapshot).unwrap();

        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        inbox.set_sources(Sources::ARXIV);
        let scope = inbox.manual_refresh();
        inbox.refresh_pending.push_back(scope);

        inbox.set_sources(Sources::ALL);
        inbox.apply_reply(Reply::Loaded(Ok(loaded)));
        inbox.apply_reply(Reply::Refreshed {
            at,
            data: Ok((state, BTreeSet::new())),
        });

        assert_eq!(inbox.take_request().unwrap().subject, "cs.AI");
        assert!(inbox.take_request().is_none());
        assert!(inbox.arrivals.running().next().is_none());
    }

    #[test]
    fn disabling_a_selected_provider_while_refreshing_does_not_expand_the_request() {
        let mut inbox = Inbox::default();
        let mut state = state_with_saved_subset();
        let at = OffsetDateTime::now_utc();
        state.follow("field:17", at);
        let selection = state.subject_filter.clone();
        let scope = Refresh::manual(selection.as_ref(), state.sources, &state.follows);

        let snapshot = serde_json::to_vec(&state).unwrap();
        inbox.state = serde_json::from_slice(&snapshot).unwrap();
        inbox.selected_subjects = selection.clone();
        inbox.refresh_pending.push_back(scope);

        // The storage worker still has the unfiltered snapshot from before Apply.
        inbox.set_sources(Sources::OPEN_ALEX);
        inbox.apply_reply(Reply::Refreshed {
            at,
            data: Ok((state, BTreeSet::new())),
        });

        assert!(inbox.take_request().is_none());
        assert!(inbox.arrivals.running().next().is_none());
        assert!(inbox.view.subjects.is_none());

        inbox.set_sources(Sources::ALL);
        assert_eq!(inbox.view.subjects, selection);
    }

    #[test]
    fn a_reenabled_provider_waits_for_the_previous_commit_before_requesting_more() {
        let mut inbox = Inbox::default();
        let at = OffsetDateTime::now_utc();
        inbox.state.follow("field:17", at);
        let snapshot = serde_json::to_vec(&inbox.state).unwrap();

        // The storage worker has accepted the batch but has not replied yet.
        inbox.arrivals.saving = Check::new(&inbox.state, "field:17", at, false);
        assert!(inbox.arrivals.saving.is_some());
        inbox.arrivals.committing = true;
        inbox.set_sources(Sources::ARXIV);
        assert!(inbox.arrivals.saving.is_none());

        inbox.set_sources(Sources::ALL);
        inbox.queue_refresh(at, Refresh::Automatic);
        assert!(inbox.arrivals.take(&inbox.state).is_none());

        let saved = serde_json::from_slice(&snapshot).unwrap();
        inbox.apply_reply(Reply::Arrivals(Ok((saved, RefreshStatus::Complete))));
        let fresh = inbox.arrivals.take(&inbox.state).unwrap();
        assert_eq!(
            fresh.filter,
            crate::discovery::ArrivalFilter::OpenAlex(crate::discovery::OpenAlexFilter::Field(
                "17"
            ))
        );
    }

    #[test]
    fn changing_sources_before_load_preserves_an_explicit_subject_choice() {
        let mut state = state_with_saved_subset();
        let recent = OffsetDateTime::now_utc();
        for follow in state.follows.values_mut() {
            follow.checkpoint = Some(recent);
        }

        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        let chosen = Some(BTreeSet::from(["hep-ex".to_owned()]));
        inbox.apply_filter(chosen.clone());
        inbox.set_sources(Sources::OPEN_ALEX);
        assert_eq!(inbox.view.subjects, None);

        inbox.set_sources(Sources::ARXIV);
        assert_eq!(inbox.view.subjects, chosen);
        let manual = inbox.manual_refresh();

        let snapshot = serde_json::to_vec(&state).unwrap();
        inbox.apply_reply(Reply::Loaded(Ok(state)));
        let mut saved: InboxState = serde_json::from_slice(&snapshot).unwrap();
        saved.subject_filter.clone_from(&chosen);
        inbox.apply_reply(Reply::Edited {
            edit: Edit::Filter(chosen.clone()),
            data: Ok((saved, ())),
        });
        assert_eq!(inbox.view.subjects, chosen);

        inbox.queue_refresh(recent + Duration::seconds(1), manual);
        assert_eq!(inbox.take_request().unwrap().subject, "hep-ex");
        assert!(inbox.take_request().is_none());
    }

    #[test]
    fn explicitly_choosing_all_before_load_overrides_a_saved_subset() {
        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        let mut picker = Picker::subjects(vec!["cs.AI", "hep-ex"], None);

        picker.handle(Event::Key(KeyCode::Char(' ').into()));
        picker.handle(Event::Key(KeyCode::Char(' ').into()));
        let Result::Apply(subjects) = picker.handle(Event::Key(KeyCode::Enter.into())) else {
            panic!("Enter should apply All subjects");
        };
        inbox.apply_filter(subjects);

        let state = state_with_saved_subset();
        inbox.apply_reply(Reply::Loaded(Ok(state)));

        assert_eq!(inbox.view.subjects, None);
        assert!(matches!(
            inbox.retriable_edits.front(),
            Some(Edit::Filter(None))
        ));
    }

    #[test]
    fn closing_an_untouched_picker_before_load_preserves_a_saved_subset() {
        for key in [KeyCode::Enter, KeyCode::Esc] {
            let mut inbox = Inbox::default();
            inbox.awaiting_initial_state = true;
            let mut picker = Picker::subjects(vec!["cs.AI", "hep-ex"], None);
            assert!(matches!(
                picker.handle(Event::Key(key.into())),
                Result::Close
            ));

            let state = state_with_saved_subset();
            let saved = state.subject_filter.clone();
            inbox.apply_reply(Reply::Loaded(Ok(state)));

            assert_eq!(inbox.view.subjects, saved);
            assert!(inbox.retriable_edits.is_empty());
        }
    }

    #[test]
    fn all_notes_picker_does_not_replace_the_saved_inbox_filter_during_startup() {
        let mut workspace = crate::workspace::Workspace::default();
        workspace.inbox.awaiting_initial_state = true;
        let picker = Picker::subjects(vec!["cs.AI", "hep-ex"], None);
        workspace.all_notes.subject_picker = Some(Box::new(picker));

        let state = state_with_saved_subset();
        let saved = state.subject_filter.clone();
        workspace.inbox.apply_reply(Reply::Loaded(Ok(state)));

        for key in [KeyCode::End, KeyCode::Char(' '), KeyCode::Enter] {
            assert!(workspace.handle_inbox_overlay(Event::Key(key.into())));
        }

        assert!(workspace.all_notes.subject_picker.is_none());
        assert_eq!(workspace.inbox.view.subjects, saved);
        assert!(workspace.inbox.retriable_edits.is_empty());
    }

    #[test]
    fn opening_the_picker_during_startup_preserves_the_saved_selection() {
        let mut inbox = Inbox::default();
        inbox.awaiting_initial_state = true;
        inbox.view.picker = Some(Picker::subjects(vec!["cs.AI", "hep-ex"], None));

        let state = state_with_saved_subset();
        let saved = state.subject_filter.clone();
        inbox.apply_reply(Reply::Loaded(Ok(state)));

        let picker = inbox.view.picker.as_mut().unwrap();
        picker.handle(Event::Paste("hep-ex".into()));
        picker.handle(Event::Key(KeyCode::Char(' ').into()));
        let Result::Apply(selected) = picker.handle(Event::Key(KeyCode::Enter.into())) else {
            panic!("Enter should apply the edited selection");
        };
        assert_eq!(
            selected,
            Some(BTreeSet::from(["cs.AI".into(), "hep-ex".into()]))
        );

        assert_eq!(inbox.view.subjects, saved);
        assert!(inbox.retriable_edits.is_empty());
    }
}
