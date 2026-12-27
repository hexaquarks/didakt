import { createContext } from 'svelte';
import { includesSubject, type Provider } from './catalog';
import type { Annotation, Ink } from './highlights';
import { answerFor, questions, type Answer } from './answers';
import { openingPaper, paperById, papers, type Destination, type Paper, type Subject } from './papers';

export type Pane = 'tree' | 'main' | 'side';
export type Side = 'AI Chat' | 'Notes' | 'Citations';
export type Collection =
    | 'Saved papers'
    | 'Reading queue'
    | 'All notes'
    | 'Browse'
    | 'What’s new'
    | 'Project'
    | 'Manage projects'
    | 'Activity';
export type Dialog =
    | 'actions'
    | 'projects'
    | 'shortcuts'
    | 'reset'
    | 'paper'
    | 'remove'
    | 'settings'
    | 'providers'
    | 'cite'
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
    ids: string[];
}

function firstRead(paper: Paper): Reading {
    const opening = paper.id === openingPaper.id;
    const chat = opening
        ? questions(paper)
              .slice(0, 2)
              .map((answer) => ({
                  question: answer.question,
                  answer
              }))
        : [];

    return {
        page: opening ? 4 : 1,
        viewed: opening ? [1, 2, 3, 4] : [],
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
            : '',
        draft: '',
        chat
    };
}

export class Workspace {
    pane = $state<Pane>('main');
    side = $state<Side>('AI Chat');
    screen = $state<Collection | 'reader'>('reader');
    collection = $state<Collection>('Saved papers');
    collectionVisit = $state(0);
    treeHidden = $state(false);
    thumbnails = $state(true);
    ink = $state<Ink>('Yellow');
    expanded = $state(false);
    prefix = $state(false);
    history = $state<string[]>([]);
    dialog = $state<Dialog>();
    status = $state('');
    subject = $state<Subject>();
    provider = $state<Provider>('All providers');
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
    activeId = $state(openingPaper.id);
    tabIds = $state(['0009345', '0006368', openingPaper.id]);
    selectedId = $state(openingPaper.id);
    saved = $state([openingPaper.id, '0009345', '0006368']);
    queue = $state(['0006368', '0009345']);
    undoQueue = $state<{ id: string; index: number }>();
    following = $state<Subject[]>(['bio.ASZ', 'psy.ECP']);
    projects = $state<Project[]>([{ name: 'Corvid cognition', ids: [openingPaper.id, '0006368'] }]);
    projectIndex = $state(0);
    readings = $state<Record<string, Reading>>(
        Object.fromEntries(papers.map((paper) => [paper.id, firstRead(paper)]))
    );

    paper = $derived(paperById(this.activeId));
    reading = $derived(this.readings[this.activeId]);
    drawerOpen = $derived(this.screen === 'reader' && this.pane !== 'tree' && !!this.reading.drawer);
    selected = $derived(paperById(this.selectedId));
    project = $derived(this.projects[this.projectIndex]);
    noted = $derived(papers.filter((paper) => this.readings[paper.id].note.trim()));
    feed = $derived(
        papers.filter((paper) => this.following.some((code) => includesSubject(code, paper.subjects)))
    );

    unread = $derived(this.feed.filter((paper) => !this.readIds.includes(paper.id)));

    // A jump to the current page must also return the reader to the top of that page.
    jump = $state(0);
    focusChange = $state(0);

    focus(pane: Pane) {
        if (pane === 'tree') {
            this.treeHidden = false;
        }

        this.pane = pane;
        this.focusChange += 1;
    }

    actionFor(id: string, dialog: Dialog = 'actions') {
        this.selectedId = id;
        this.dialog = dialog;
    }

    record(message: string) {
        this.status = message;
        this.history.unshift(message);
    }

    toggleTree() {
        this.treeHidden = !this.treeHidden;
        if (this.treeHidden && this.pane === 'tree') {
            this.focus('main');
        }
    }

    showCollection(collection: Collection, subject?: Subject) {
        // A new visit also resets the subject picker when Browse is already open.
        this.collectionVisit += 1;
        this.collection = collection;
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

        this.side = side;
        this.focus('side');
    }

    openPaper(id: string) {
        if (!this.tabIds.includes(id)) {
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
        const { page, offset, left } = this.reading;
        return { page, top: offset, left };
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
        this.record('Saved to library — ' + paperById(id).shortTitle);
    }

    removeSaved() {
        const id = this.selectedId;
        this.saved = this.saved.filter((entry) => entry !== id);
        this.queue = this.queue.filter((entry) => entry !== id);

        for (const project of this.projects) {
            project.ids = project.ids.filter((entry) => entry !== id);
        }

        this.undoQueue = undefined;
        this.record('Removed from saved papers — ' + this.selected.shortTitle);
        this.dialog = undefined;
    }

    toggleQueue(id: string, finished = false) {
        const index = this.queue.indexOf(id);

        if (index >= 0) {
            this.queue.splice(index, 1);
            this.undoQueue = { id, index };
            this.record((finished ? 'Finished' : 'Removed from queue') + ' — ' + paperById(id).shortTitle);
            return;
        }

        this.save(id);
        this.queue.push(id);
        this.undoQueue = undefined;
        this.record('Added to reading queue — ' + paperById(id).shortTitle);
    }

    moveInQueue(id: string, step: number) {
        const current = this.queue.indexOf(id);
        const next = current + step;
        if (current < 0 || next < 0 || next >= this.queue.length) {
            return;
        }

        this.queue.splice(current, 1);
        this.queue.splice(next, 0, id);
        this.record('Moved ' + paperById(id).shortTitle + (step > 0 ? ' later' : ' earlier'));
    }

    restoreQueue() {
        if (!this.undoQueue) {
            return;
        }

        const { index, id } = this.undoQueue;
        this.queue.splice(index, 0, id);
        this.selectedId = id;
        this.undoQueue = undefined;
        this.record('Restored to queue — ' + paperById(id).shortTitle);
    }

    toggleProject(index: number, id: string) {
        const project = this.projects[index];

        if (project.ids.includes(id)) {
            project.ids = project.ids.filter((entry) => entry !== id);
            this.record('Removed from ' + project.name + ' — ' + paperById(id).shortTitle);
            return;
        }

        this.save(id);
        project.ids.push(id);
        this.record('Added to ' + project.name + ' — ' + paperById(id).shortTitle);
    }

    toggleRead(id: string) {
        if (this.readIds.includes(id)) {
            this.readIds = this.readIds.filter((entry) => entry !== id);
            this.record('Marked unread — ' + paperById(id).shortTitle);
        } else {
            this.readIds.push(id);
            this.record('Marked read — ' + paperById(id).shortTitle);
        }
    }

    toggleSubject(subject: Subject) {
        if (this.following.includes(subject)) {
            this.following = this.following.filter((entry) => entry !== subject);
            this.record('Unfollowed ' + subject);
        } else {
            this.following.push(subject);
            this.record('Following ' + subject);
        }
    }

    appendNote(page: number, text = '') {
        const separator = this.reading.note && !this.reading.note.endsWith('\n') ? '\n' : '';
        this.reading.note += separator + 'p. ' + page + ' — ' + text;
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
