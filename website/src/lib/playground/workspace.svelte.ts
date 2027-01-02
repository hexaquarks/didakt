import { initialHistory, activityEntry, seededNotes, cognition, memory, methods, savedIds } from './library';
import { dateAgo } from './samples';
import { createContext } from 'svelte';
import { includesSubject, providers, type Provider } from './catalog';
import type { Annotation, Ink } from './highlights';
import { answerFor, questions, type Answer } from './answers';
import {
    fromProvider,
    openingPaper,
    paperById,
    papers,
    type Destination,
    type Paper,
    type Subject
} from './papers';

export type Pane = 'tree' | 'main' | 'side';
export type Side = 'AI Chat' | 'Notes' | 'Citations';
export type Collection =
    | 'Saved papers'
    | 'Reading queue'
    | 'All notes'
    | 'Browse'
    | 'What’s new'
    | 'Project'
    | 'Notebook'
    | 'Manage projects'
    | 'Activity';
export type Dialog =
    | 'recent-papers'
    | 'open-papers'
    | 'actions'
    | 'projects'
    | 'about'
    | 'shortcuts'
    | 'reset'
    | 'paper'
    | 'remove'
    | 'settings'
    | 'providers'
    | 'cite'
    | 'project-actions'
    | 'rename-project'
    | 'archive-project'
    | 'remove-member'
    | 'project-name'
    | 'add-papers';

interface Exchange {
    question: string;
    answer?: Answer;
}

export type DrawerTab = 'Sections' | 'Annotations';

interface Reading {
    page: number;
    viewed: number[];
    zoom: number;
    offset: number;
    left: number;
    back: Destination[];
    forward: Destination[];
    sidebarVisible?: boolean;
    side?: Side;
    drawer?: DrawerTab;
    filter: string;
    folded: string[];
    annotations: Annotation[];
    note: string;
    draft: string;
    chat: Exchange[];
}

interface Project {
    name: string;
    archived?: boolean;
    expanded?: boolean;
    notebook?: string;
    ids: string[];
}

function firstRead(paper: Paper): Reading {
    const opening = paper.id === openingPaper.id;
    const resumed = Boolean(seededNotes[paper.id] && paper.id !== '0009345');
    const chat = opening
        ? questions(paper)
              .slice(0, 2)
              .map((answer) => ({
                  question: answer.question,
                  answer
              }))
        : [];

    return {
        page: opening ? 4 : resumed ? 2 : 1,
        viewed: opening ? [1, 2, 3, 4] : resumed ? [1, 2] : [],
        zoom: 1,
        offset: 0,
        left: 0,
        back: [],
        forward: [],
        filter: '',
        folded: [],
        annotations: [],
        note: opening
            ? 'Figure 1 (p. 4) — Compare the visible water level with the hidden connection in the U-tube.'
            : (seededNotes[paper.id] ?? ''),
        draft: '',
        chat
    };
}

export class Workspace {
    pane = $state<Pane>('main');
    defaultTab = $state<Side>();
    screen = $state<Collection | 'reader'>('reader');
    collection = $state<Collection>('Saved papers');
    collectionVisit = $state(0);
    treeHidden = $state(false);
    sidebarDefault = $state(true);
    thumbnails = $state(true);
    ink = $state<Ink>('Yellow');
    expanded = $state(false);
    prefix = $state(false);
    history = $state(initialHistory());
    noteEdited = $state<Record<string, number>>({});
    activityCursor = $state(0);
    dialog = $state<Dialog>();
    status = $state('');
    subject = $state<Subject>();
    browseProviders = $state<Provider[]>([...providers]);
    inboxProviders = $state<Provider[]>([...providers]);
    provider = $derived(this.collection === 'What’s new' ? this.inboxProviders : this.browseProviders);
    providerLabel = $derived.by(() => {
        if (this.provider.length === providers.length) {
            return 'All enabled';
        }
        return this.provider.length <= 2 ? this.provider.join(', ') : `${this.provider.length} providers`;
    });
    expandedSubjects = $state<string[]>([]);
    subjectCursor = $state('');
    subjectScroll = $state(0);
    subjectFilter = $state('');
    favoritesOnly = $state(false);
    publicationWindow = $state(0);
    readIds = $state<string[]>([]);
    unreadOnly = $state(false);
    feedSort = $state<'Newest' | 'Best match' | 'Most cited'>('Newest');
    sort = $state<'Original' | 'Title' | 'Author' | 'Newest'>('Original');
    search = $state('');
    recentSearches = $state<string[]>([]);
    titleDraft = $state<string>();
    chosenTab = $state<string>();
    invitationPaper = $derived.by(() => {
        const id = this.tabIds.length > 1 ? this.chosenTab : this.tabIds[0];
        if (id && this.tabIds.includes(id)) {
            return paperById(id);
        }
    });
    recentPapers = $derived.by(() => {
        const seen = new Set<string>();
        const ids: string[] = [];
        for (const event of this.history) {
            const id = event.paperId;
            if (!id || seen.has(id)) {
                continue;
            }
            if (event.action === 'Removed from saved papers') {
                seen.add(id);
            }
            if (event.action === 'Opened') {
                seen.add(id);
                ids.push(id);
            }
        }
        return ids.slice(0, 12);
    });
    activeId = $state(openingPaper.id);
    tabIds = $state(['0009345', '0006368', openingPaper.id]);
    selectedId = $state(openingPaper.id);
    saved = $state([...savedIds]);
    queue = $state(['0006368', '0009345']);
    lastOpened = $state([openingPaper.id]);
    finished = $state<string[]>([methods[0], methods[2]]);
    continuing = $derived(this.lastOpened.filter((id) => this.queue.includes(id)));
    upNext = $derived(this.queue.filter((id) => !this.lastOpened.includes(id)));
    undoQueue = $state<{ id: string; index: number }>();
    following = $state<Subject[]>(['bio.ASZ', 'psy.ECP']);
    projects = $state<Project[]>([
        {
            name: 'Corvid cognition',
            ids: [...cognition],
            notebook:
                '# Visible feedback\n\nCompare the water level in the clear tube with the hidden connection. Which changes can the bird see before its next choice?\n\n- Check the U-tube results on p. 5.\n- Compare the string-pulling task.'
        },
        {
            name: 'Memory & caching',
            ids: [...memory],
            notebook:
                '# Reading group\n\nWhat changes when another bird watches? Separate the role of memory from the cost of moving food.'
        },
        {
            name: 'Replication methods',
            ids: [...methods],
            notebook:
                '# Review protocol\n\nTwo readers code every paper independently. Keep a separate column for unresolved disagreements.'
        }
    ]);
    projectIndex = $state(0);
    showArchived = $state(false);
    activeProjects = $derived(this.projects.filter((entry) => !entry.archived));
    managerProjects = $derived(this.projects.filter((entry) => !!entry.archived === this.showArchived));
    readings = $state<Record<string, Reading>>(
        Object.fromEntries(savedIds.map((id) => [id, firstRead(paperById(id))]))
    );

    paper = $derived(paperById(this.activeId));
    reading = $derived(this.readings[this.activeId]);
    side = $derived<Side>(this.reading.side ?? this.defaultTab ?? 'AI Chat');
    sidebarVisible = $derived(this.reading.sidebarVisible ?? this.sidebarDefault);
    drawerOpen = $derived(this.screen === 'reader' && this.pane !== 'tree' && !!this.reading.drawer);
    selected = $derived(paperById(this.selectedId));
    project = $derived(this.projects[this.projectIndex]);
    noted = $derived(
        Object.keys(this.readings)
            .filter((id) => this.saved.includes(id) && this.readings[id].note.trim())
            .map(paperById)
    );
    feed = $derived(
        papers.filter((paper) => this.following.some((code) => includesSubject(code, paper.subjects)))
    );

    // Discovery is grouped by the day a paper reached the library, not its publication year.
    arrivals = $derived(
        this.feed
            .map((paper, index) => {
                const arrival = dateAgo(Math.floor(index / 3));
                return { paper, date: paper.published > arrival ? paper.published : arrival };
            })
            .filter(({ paper }) => fromProvider(paper, this.inboxProviders))
            .sort((a, b) => b.date.localeCompare(a.date))
    );
    latestCount = $derived(this.arrivals.filter(({ date }) => date === this.arrivals[0]?.date).length);
    unread = $derived(this.feed.filter((paper) => !this.readIds.includes(paper.id)));

    // A jump to the current page must also return the reader to the top of that page.
    jump = $state(0);
    focusChange = $state(0);
    noteAppendFocus?: number;

    focus(pane: Pane) {
        if (pane === 'tree') {
            this.treeHidden = false;
        }

        if (pane === 'side' && !this.sidebarVisible) {
            this.reading.sidebarVisible = true;
        }

        this.pane = pane;
        this.focusChange += 1;
    }

    actionFor(id: string, dialog: Dialog = 'actions') {
        this.selectedId = id;
        this.dialog = dialog;
    }

    record(message: string, id?: string, subject?: string) {
        this.status = message;
        const action = id ? message.split(' — ')[0] : message;
        this.history.unshift(activityEntry(action, id, 0, subject));
    }

    cycleDefaultTab() {
        const tabs = [undefined, 'AI Chat', 'Notes', 'Citations'] as const;
        const index = tabs.indexOf(this.defaultTab);
        this.defaultTab = tabs[(index + 1) % tabs.length];
        if (this.defaultTab && this.screen === 'reader') {
            this.reading.side = this.defaultTab;
        }
    }

    openSidebar() {
        this.showSide(this.defaultTab ?? this.side);
    }

    toggleSidebarDefault() {
        this.sidebarDefault = !this.sidebarDefault;
        for (const reading of Object.values(this.readings)) {
            delete reading.sidebarVisible;
        }

        if (this.sidebarDefault && this.defaultTab && this.screen === 'reader') {
            this.reading.side = this.defaultTab;
        }
        if (!this.sidebarDefault && this.pane === 'side') {
            this.focus('main');
        }
    }

    toggleTree() {
        this.treeHidden = !this.treeHidden;
        if (this.treeHidden && this.pane === 'tree') {
            this.focus('main');
        }
    }

    showCollection(collection: Collection, subject?: Subject) {
        // A new visit also resets the subject picker when Browse is already open.
        this.undoQueue = undefined;
        this.collectionVisit += 1;
        this.chosenTab = undefined;
        this.titleDraft = undefined;
        this.collection = collection;
        if (collection === 'Activity') this.activityCursor = 0;
        if (collection === 'What’s new') this.selectedId = this.feed[0]?.id ?? this.activeId;
        if (collection === 'Manage projects') {
            this.showArchived = false;
            this.selectVisibleProject();
        }
        this.subject = subject;
        this.subjectFilter = '';
        this.subjectCursor = subject ?? '';
        this.subjectScroll = 0;
        this.favoritesOnly = false;
        this.publicationWindow = 0;
        this.search = '';
        this.sort = 'Original';
        this.feedSort = 'Newest';
        this.returnToCollection();
    }

    returnToCollection() {
        this.screen = this.collection;
        this.focus('main');
        this.status = '';
    }

    showSide(side: Side) {
        if (this.screen !== 'reader') {
            this.openPaper(this.activeId);
        }

        this.reading.side = side;
        this.focus('side');
    }

    openPaper(id: string) {
        this.readings[id] ??= firstRead(paperById(id));
        const previous = this.history[0];
        const repeated =
            previous?.action === 'Opened' &&
            previous.paperId === id &&
            Date.now() - previous.timestamp < 300_000;
        if (repeated) this.history.shift();
        this.history.unshift(activityEntry('Opened', id));
        if (this.screen === 'What’s new' && !this.readIds.includes(id)) this.readIds.push(id);
        this.lastOpened = [id, ...this.lastOpened.filter((paper) => paper !== id)];
        this.undoQueue = undefined;
        if (!this.tabIds.includes(id)) {
            this.readings[id].side = this.defaultTab ?? this.side;
            this.tabIds.push(id);
        }

        this.activeId = id;
        this.selectedId = id;
        this.screen = 'reader';
        this.focus('main');
        this.status = '';
        this.dialog = undefined;
    }

    closeTab(id: string) {
        delete this.readings[id].sidebarVisible;
        delete this.readings[id].side;
        const index = this.tabIds.indexOf(id);
        this.tabIds = this.tabIds.filter((tab) => tab !== id);

        if (id !== this.activeId) {
            this.focus(this.pane);
            return;
        }

        if (this.tabIds.length === 0) {
            this.returnToCollection();
            return;
        }

        const neighbor = this.tabIds[Math.min(index, this.tabIds.length - 1)];
        if (this.screen === 'reader') {
            this.openPaper(neighbor);
        } else {
            this.activeId = neighbor;
            this.focus('main');
        }
    }

    private position(): Destination {
        const { page, offset, left, zoom } = this.reading;
        return { page, top: offset, left, zoom };
    }

    // Like the native reader, remember deliberate jumps separately from page turns and scrolling.
    goTo(target: number | Destination, focus = true) {
        const reading = this.reading;
        const next = typeof target === 'number' ? { page: target, top: 0 } : target;
        if (
            reading.page !== next.page ||
            Math.abs(reading.offset - next.top) > 0.003 ||
            Math.abs(reading.left - (next.left ?? 0)) > 0.003
        ) {
            reading.back.push(this.position());
            if (reading.back.length > 100) {
                reading.back.shift();
            }
            reading.forward = [];
        }

        this.move(next, focus);
    }

    turnPage(page: number) {
        if (page >= 1 && page <= this.paper.pages) {
            this.move({ page, top: 0 }, true);
        }
    }

    traverse(direction: 'back' | 'forward') {
        const reading = this.reading;
        const next = reading[direction].pop();
        if (next) {
            const reverse = direction === 'back' ? reading.forward : reading.back;
            reverse.push(this.position());
            this.move(next, true);
        }
    }

    private move(destination: Destination, focus: boolean) {
        if (destination.zoom !== undefined) this.reading.zoom = destination.zoom;
        this.reading.page = destination.page;
        this.reading.offset = destination.top;
        this.reading.left = destination.left ?? 0;
        this.jump += 1;
        if (focus) {
            this.focus('main');
        }
        this.status = '';
    }

    save(id: string) {
        this.readings[id] ??= firstRead(paperById(id));
        if (!this.saved.includes(id)) {
            this.saved.unshift(id);
        }
    }

    toggleSaved(id: string) {
        if (this.saved.includes(id)) {
            this.selectedId = id;
            this.dialog = 'remove';
            return;
        }

        this.save(id);
        this.record('Saved to library — ' + paperById(id).shortTitle, id);
    }

    removeSaved() {
        const id = this.selectedId;
        this.saved = this.saved.filter((entry) => entry !== id);
        this.queue = this.queue.filter((entry) => entry !== id);
        this.finished = this.finished.filter((entry) => entry !== id);

        for (const project of this.projects) {
            project.ids = project.ids.filter((entry) => entry !== id);
        }

        this.undoQueue = undefined;
        this.record('Removed from saved papers — ' + this.selected.shortTitle, this.selectedId);
        this.dialog = undefined;
    }

    toggleQueue(id: string, finished = false) {
        const index = this.queue.indexOf(id);

        if (index >= 0 || finished) {
            if (index >= 0) this.queue.splice(index, 1);
            if (finished) this.finished.push(id);
            this.undoQueue = index >= 0 ? { id, index } : undefined;
            this.record(
                (finished ? 'Finished' : 'Removed from queue') + ' — ' + paperById(id).shortTitle,
                id
            );
            return;
        }

        this.save(id);
        this.finished = this.finished.filter((entry) => entry !== id);
        this.queue.push(id);
        this.undoQueue = undefined;
        this.record('Added to reading queue — ' + paperById(id).shortTitle, id);
    }

    moveInQueue(id: string, step: number) {
        const position = this.upNext.indexOf(id);
        const neighbor = this.upNext[position + step];
        if (position < 0 || !neighbor || this.search) return;

        const current = this.queue.indexOf(id);
        const next = this.queue.indexOf(neighbor);
        this.queue[current] = neighbor;
        this.queue[next] = id;
        this.undoQueue = undefined;
        this.record('Moved ' + paperById(id).shortTitle + (step > 0 ? ' later' : ' earlier'));
    }

    restoreQueue() {
        if (!this.undoQueue) {
            return;
        }

        const { index, id } = this.undoQueue;
        this.finished = this.finished.filter((entry) => entry !== id);
        this.queue.splice(index, 0, id);
        this.selectedId = id;
        this.undoQueue = undefined;
        this.record('Restored to queue — ' + paperById(id).shortTitle, id);
    }

    selectVisibleProject() {
        const first = this.managerProjects[0];
        if (first && !this.managerProjects.includes(this.project)) {
            this.projectIndex = this.projects.indexOf(first);
        }
    }

    archiveProject(archived: boolean) {
        const project = this.project;
        project.archived = archived;
        this.record((archived ? 'Archived ' : 'Restored ') + project.name);
        this.selectVisibleProject();
        this.dialog = undefined;
        this.focus('main');
    }

    removeMember() {
        this.project.ids = this.project.ids.filter((id) => id !== this.selectedId);
        this.record('Removed from ' + this.project.name + ' — ' + this.selected.shortTitle, this.selectedId);
        this.dialog = undefined;
        this.focus('main');
    }

    addToProject(index: number, id: string) {
        const project = this.projects[index];
        if (project.archived || project.ids.includes(id)) return;

        this.save(id);
        project.ids.push(id);
        this.record('Added to ' + project.name + ' — ' + paperById(id).shortTitle, id);
    }

    toggleRead(id: string) {
        if (this.readIds.includes(id)) {
            this.readIds = this.readIds.filter((entry) => entry !== id);
            this.record('Marked unread — ' + paperById(id).shortTitle, id);
        } else {
            this.readIds.push(id);
            this.record('Marked read — ' + paperById(id).shortTitle, id);
        }
    }

    toggleSubject(subject: Subject) {
        if (this.following.includes(subject)) {
            this.following = this.following.filter((entry) => entry !== subject);
            this.record('Unfollowed', undefined, subject);
        } else {
            this.following.push(subject);
            this.record('Following', undefined, subject);
        }
    }

    appendNote(page: number, text = '') {
        const separator = this.reading.note && !this.reading.note.endsWith('\n') ? '\n' : '';
        this.appendNoteBlock(separator + 'p. ' + page + ' — ' + text);
    }

    appendNoteBlock(block: string) {
        this.noteEdited[this.activeId] = Date.now();
        this.reading.note += block;
        this.save(this.activeId);
        this.showSide('Notes');
        this.status = '';
    }

    ask(question: string) {
        const prompt = question.trim();

        if (!prompt) {
            return;
        }

        const answer = answerFor(this.paper, prompt, this.reading.page);
        this.reading.chat.push({ question: prompt, answer });

        if (prompt === this.reading.draft.trim()) {
            this.reading.draft = '';
        }
        this.status = '';
    }
}

export const [useWorkspace, setWorkspace] = createContext<Workspace>();

export const [useSession, setSession] = createContext<{ current: Workspace; ready: boolean }>();
