<script lang="ts">
    import { untrack, tick } from 'svelte';
    import { MediaQuery } from 'svelte/reactivity';
    import { Menu, Plus, X } from '@lucide/svelte';
    import { paperById } from './papers';
    import { setWorkspace, type Pane, type Side as Tool, type Workspace } from './workspace.svelte';
    import Tree from './Tree.svelte';
    import Reader from './Reader.svelte';
    import Collection from './Collection.svelte';
    import Activity from './Activity.svelte';
    import AllNotes from './AllNotes.svelte';
    import Inbox from './Inbox.svelte';
    import Side from './Side.svelte';
    import Overlay from './Overlay.svelte';
    import './terminal.css';

    let { workspace, onreset }: { workspace: Workspace; onreset: () => void } = $props();

    const w = untrack(() => workspace);
    setWorkspace(w);
    const paperActions = { a: 'actions', b: 'paper', y: 'cite' } as const;
    const tools: Tool[] = ['AI Chat', 'Notes', 'Citations'];

    let terminal: HTMLElement;
    let tree: Tree;
    let treeWidth = $state(0);
    // Match the single-pane and stacked navigation breakpoints in terminal.css.
    const singlePane = new MediaQuery('(max-width: 800px), (max-width: 1100px) and (max-height: 540px)');
    const narrow = new MediaQuery('(max-width: 1100px)');
    const sidebarShown = $derived.by(() => {
        if (singlePane.current) {
            return w.pane === 'side';
        }

        return w.sidebarVisible && !(narrow.current && w.pane === 'tree');
    });
    let reader = $state<Reader>()!;
    let side = $state<Side>()!;
    let collection = $state<{ key: (key: string) => boolean; hasActiveFilter: () => boolean }>()!;
    let reading = $derived(w.screen === 'reader');
    let tabList: HTMLDivElement;
    let clippedStart = $state(false);
    let clippedEnd = $state(false);
    const openPapers = $derived(w.tabIds.map(paperById));

    export function focusPane() {
        const panel = terminal.querySelector<HTMLElement>('[data-pane="' + w.pane + '"]');
        if (!panel) {
            return;
        }

        let target = panel;
        if (w.pane === 'tree') {
            target = panel.querySelector<HTMLElement>('[aria-current]') ?? panel;
        } else if (w.pane === 'main' && w.titleDraft) {
            target = panel.querySelector<HTMLElement>('[data-paper-search]') ?? panel;
        } else if (w.pane === 'side') {
            target = panel.querySelector<HTMLElement>('textarea, input') ?? panel;
        }

        target.focus({ preventScroll: true });
        if (target instanceof HTMLTextAreaElement && w.noteAppendFocus === w.focusChange) {
            const end = target.value.length;
            target.setSelectionRange(end, end);
            target.scrollTop = target.scrollHeight;
            w.noteAppendFocus = undefined;
        }

        if (w.pane === 'main' && w.drawerOpen) {
            reader?.focusDrawer();
        }
    }

    let handledFocus = untrack(() => w.focusChange);
    let dialogOrigin: HTMLElement | undefined;
    let pointerButton: HTMLButtonElement | null = null;

    $effect.pre(() => {
        if (w.dialog) {
            // Keep the original control while a menu opens a second dialog.
            if (!dialogOrigin && document.activeElement instanceof HTMLElement) {
                // WebKit does not give pointer-activated buttons keyboard focus.
                dialogOrigin = pointerButton ?? document.activeElement;
            }
            return;
        }

        const requested = w.focusChange !== handledFocus;
        const origin = dialogOrigin;
        handledFocus = w.focusChange;
        dialogOrigin = undefined;

        if (requested || origin) {
            tick().then(() => {
                if (!requested && origin?.isConnected && origin !== document.body) {
                    origin.focus({ preventScroll: true });
                } else {
                    // A command may have changed panes or removed the originating row.
                    focusPane();
                }
            });
        }
    });

    function measureTabEdges() {
        // WebKit can deliver a queued scroll while navigating back to the guide.
        if (!tabList) {
            return;
        }

        clippedStart = tabList.scrollLeft > 1;
        clippedEnd = tabList.scrollLeft + tabList.clientWidth < tabList.scrollWidth - 1;
    }

    // Only move the strip itself. The surrounding page may already be scrolled to the reader.
    function revealTab(tab: HTMLElement) {
        const edge = 14;
        const left = tab.offsetLeft - edge;
        const right = tab.offsetLeft + tab.offsetWidth + edge;
        if (left < tabList.scrollLeft) {
            tabList.scrollLeft = left;
        } else if (right > tabList.scrollLeft + tabList.clientWidth) {
            tabList.scrollLeft = right - tabList.clientWidth;
        }
        measureTabEdges();
    }

    $effect(() => {
        if (!openPapers.length || !reading) {
            measureTabEdges();
            return;
        }

        const active = w.activeId;

        const tab = tabList.querySelector<HTMLElement>('[data-tab="' + active + '"]');
        if (!tab) {
            return;
        }

        const observer = new ResizeObserver(() => {
            const focused = tabList.querySelector<HTMLElement>('.paper-tab:focus-within');
            revealTab(focused ?? tab);
        });
        observer.observe(tabList);
        observer.observe(tab);

        return () => observer.disconnect();
    });

    $effect(() => {
        if (w.status) {
            const timer = setTimeout(() => (w.status = ''), 3600);
            return () => clearTimeout(timer);
        }
    });

    function selectPane(event: Event) {
        if (!(event.target instanceof Element)) {
            return;
        }

        if (event.type === 'pointerdown') {
            pointerButton = event.target.closest('button');
            if (!event.target.closest('.terminal-status')) {
                w.prefix = false;
            }
        }

        const tab = event.target.closest<HTMLElement>('.paper-tab');
        if (event.type === 'focusin' && tab) {
            revealTab(tab);
        }

        const pane = event.target.closest<HTMLElement>('[data-pane]')?.dataset.pane;
        if (pane === 'main' || pane === 'tree' || pane === 'side') {
            w.pane = pane;
        } else if (!terminal?.contains(event.target) && !w.dialog) {
            w.prefix = false;
        }
    }

    function cycle(step: number) {
        const panes: Pane[] = [];
        if (!w.treeHidden) {
            panes.push('tree');
        }
        panes.push('main');
        if (reading && w.sidebarVisible) {
            panes.push('side');
        }
        const index = panes.indexOf(w.pane) + step;
        w.focus(panes[(index + panes.length) % panes.length]);
    }

    function toggleSidebar() {
        if (sidebarShown) {
            w.reading.sidebarVisible = false;
            w.focus('main');
        } else {
            w.openSidebar();
        }
    }

    function startPrefix() {
        w.prefix = true;
        w.focus(w.pane);
    }

    function prefixKey(key: string) {
        w.prefix = false;
        if (reading && w.pane === 'side' && side.prefixKey(key)) {
            return;
        }

        switch (key) {
            case 'n':
                w.showCollection('Browse');
                break;
            case 'r':
                w.focus('tree');
                break;
            case 'p':
                w.focus('main');
                break;
            case 't':
                w.toggleTree();
                break;
            case '0':
                if (reading) {
                    toggleSidebar();
                }
                break;
            case '1':
            case '2':
            case '3':
                w.showSide(tools[Number(key) - 1]);
                break;
            case 'm':
                w.showSide(!w.sidebarVisible || w.side === 'AI Chat' ? 'Notes' : 'AI Chat');
                break;
            case 'c':
            case 'l':
                cycle(1);
                break;
            case 'h':
                cycle(-1);
                break;
            case '[':
            case ']': {
                if (w.tabIds.length) {
                    const offset = key === '[' ? -1 : 1;
                    const index = w.tabIds.indexOf(w.activeId) + offset;
                    w.openPaper(w.tabIds[(index + w.tabIds.length) % w.tabIds.length]);
                }
                break;
            }
            case 'w':
                if (reading) {
                    w.closeTab(w.activeId);
                }
                break;
            case 'a':
                if (reading) {
                    w.actionFor(w.activeId);
                } else {
                    collection.key('a');
                }
                break;
            case 'A':
                w.dialog = 'about';
                break;
            case '?':
                w.dialog = 'shortcuts';
                break;
            case 's':
                w.dialog = 'settings';
                break;
            case 'Escape':
                break;
            default:
                w.status = 'That command is unavailable in the playground';
        }
    }

    function paneKey(event: KeyboardEvent) {
        const key = event.key;
        const control =
            event.target instanceof HTMLButtonElement || event.target instanceof HTMLAnchorElement;
        if (control && (key === 'Enter' || key === ' ')) {
            return false;
        }

        if (w.pane === 'tree') {
            return tree.key(key);
        }

        if (!reading) {
            return collection.key(key);
        }

        if (w.pane === 'side' && side.key(key)) {
            return true;
        }

        if (key === 'y' || key === 'a' || (key === 'b' && w.pane === 'side')) {
            w.actionFor(w.activeId, paperActions[key]);
            return true;
        }

        if (key === 's') {
            w.toggleSaved(w.activeId);
            return true;
        }

        if (key === 'o') {
            w.showCollection('Reading queue');
            return true;
        }

        return w.pane === 'main' && reader.key(key, event.shiftKey);
    }

    function handleKey(event: KeyboardEvent) {
        pointerButton = null;
        if (event.defaultPrevented || event.isComposing || w.dialog || event.metaKey || event.altKey) {
            return;
        }

        // The expanded view includes Reset and Restore, which sit outside the terminal.
        if (event.key === 'Escape' && w.expanded && !w.prefix) {
            event.preventDefault();
            if (reader?.hasActiveTool()) {
                reader.key('Escape');
            } else if (collection?.hasActiveFilter()) {
                collection.key('Escape');
            } else {
                w.expanded = false;
            }
            return;
        }

        const target = event.target;
        if (!(target instanceof HTMLElement) || !terminal.contains(target)) {
            return;
        }

        if (target instanceof HTMLSelectElement) return;
        const editing = target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement;
        if (w.prefix && !['Shift', 'Control', 'Alt', 'Meta'].includes(event.key)) {
            event.preventDefault();
            if (event.ctrlKey) w.prefix = false;
            else prefixKey(event.key);
            return;
        }

        if (!editing && event.ctrlKey && event.key === 'd') {
            event.preventDefault();
            w.showCollection('Browse');
            return;
        }

        if (event.ctrlKey && event.key === 'x') {
            if (editing && target.selectionStart !== target.selectionEnd) {
                return;
            }
            event.preventDefault();
            w.prefix = true;
            return;
        }

        if (event.ctrlKey && event.key === 'j' && reading && !editing) {
            event.preventDefault();
            if (sidebarShown) {
                w.focus('side');
            } else {
                w.openSidebar();
            }
            return;
        }

        if (event.ctrlKey) {
            if (reading && w.pane === 'main' && !editing && ['n', 'p'].includes(event.key)) {
                if (reader.searchShortcut(event.key === 'n')) {
                    event.preventDefault();
                }
            }
            return;
        }

        if (editing) {
            if (event.key === 'Escape') {
                event.preventDefault();
                w.focus('main');
            }
            return;
        }

        if (event.repeat && w.screen === 'Browse' && ['s', 'v', 'Enter'].includes(event.key)) {
            event.preventDefault();
            return;
        }
        if (paneKey(event)) {
            event.preventDefault();
        }
    }
</script>

<svelte:window onkeydown={handleKey} onfocusin={selectPane} onpointerdown={selectPane} />

<section
    class={['terminal', { 'no-tree': w.treeHidden, 'with-drawer': w.drawerOpen, reading }]}
    style:--tree-size={treeWidth + 'px'}
    data-pane-active={w.pane}
    aria-label="Interactive Didakt sample"
    bind:this={terminal}
>
    <div class="mobile-nav" role="group" aria-label="Playground panes">
        <button aria-pressed={w.pane === 'tree' || !reading} onclick={() => w.focus('tree')}>Library</button>
        <button aria-pressed={w.pane === 'main' && reading} onclick={() => w.openPaper(w.activeId)}>
            PDF
        </button>
        {#each tools as tool}
            <button aria-pressed={w.pane === 'side' && w.side === tool} onclick={() => w.showSide(tool)}>
                {tool}
            </button>
        {/each}
    </div>
    <div class="terminal-workspace">
        <div class="tree" data-pane="tree" tabindex="-1" bind:offsetWidth={treeWidth} inert={w.drawerOpen}>
            <Tree bind:this={tree} />
        </div>
        <div class="tab-line">
            <button class="tree-button" aria-label="Library tree" onclick={() => w.focus('tree')}>
                <Menu size={16} />
            </button>
            <div
                class={['tab-list', { clippedStart, clippedEnd }]}
                bind:this={tabList}
                onscroll={measureTabEdges}
                role="group"
                aria-label="Open papers"
            >
                {#each openPapers as paper (paper.id)}
                    <div class="paper-tab" data-tab={paper.id}>
                        <button
                            class="select-tab"
                            aria-pressed={reading && w.activeId === paper.id}
                            title={paper.title}
                            onclick={() => w.openPaper(paper.id)}
                        >
                            {paper.title}
                        </button>
                        <button
                            class="close-tab"
                            aria-label={'Close ' + paper.shortTitle}
                            onclick={() => w.closeTab(paper.id)}
                        >
                            <X size={12} />
                        </button>
                    </div>
                {/each}
            </div>
            <button
                class="browse-tab"
                aria-label="Browse papers"
                title="Browse papers"
                onclick={() => w.showCollection('Browse')}
            >
                <Plus size={15} />
            </button>
            <button class="toggle-sidebar" onclick={toggleSidebar}>
                {sidebarShown ? 'Hide sidebar' : 'Show sidebar'}
            </button>
        </div>
        <div
            class={['main-pane', { 'full-reader': reading && !w.sidebarVisible }]}
            tabindex="-1"
            data-pane="main"
        >
            {#if reading}
                {#key w.activeId}
                    <Reader bind:this={reader} {sidebarShown} />
                {/key}
            {:else}
                {#key w.collectionVisit}
                    {#if w.collection === 'Activity'}<Activity bind:this={collection} />
                    {:else if w.collection === 'All notes'}<AllNotes bind:this={collection} />
                    {:else if w.collection === 'What’s new'}<Inbox bind:this={collection} />
                    {:else}<Collection bind:this={collection} />{/if}
                {/key}
            {/if}
        </div>
        {#if reading}
            <div
                hidden={!w.sidebarVisible}
                inert={!w.sidebarVisible}
                class="side-pane"
                tabindex="-1"
                data-pane="side"
            >
                {#key w.activeId}
                    <Side bind:this={side} />
                {/key}
            </div>
        {/if}
    </div>
    <div class="terminal-status">
        {#if w.prefix}
            <span class="accent">Ctrl+x</span>
            <button onclick={() => prefixKey('n')}><kbd>n</kbd> Browse</button>
            <button onclick={() => prefixKey('a')}><kbd>a</kbd> Actions</button>
            <button onclick={() => prefixKey('?')}><kbd>?</kbd> Keys</button>
        {:else}
            <button class="toggle-tree" onclick={() => w.toggleTree()}>
                <kbd>prefix t</kbd>
                {w.treeHidden ? 'Show' : 'Hide'} tree
            </button>
            <span class="feedback" role="status">{w.status}</span>
            <button class="prefix" onclick={startPrefix}><kbd>Ctrl+x</kbd> Prefix</button>
            <button class="settings" onclick={() => (w.dialog = 'settings')}>
                <kbd>prefix s</kbd> Settings
            </button>
            <button class="keys" onclick={() => (w.dialog = 'shortcuts')}>
                <kbd>prefix ?</kbd> Keybindings
            </button>
        {/if}
    </div>
    {#if w.dialog}
        {#key w.dialog}
            <Overlay kind={w.dialog} {onreset} />
        {/key}
    {/if}
</section>
