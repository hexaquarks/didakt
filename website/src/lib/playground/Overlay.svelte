<script lang="ts">
    import {
        ArrowUpRight,
        Bookmark,
        Check,
        FileText,
        Folder,
        Info,
        ListPlus,
        Plus,
        Quote,
        SquarePen,
        X
    } from '@lucide/svelte';
    import { onMount } from 'svelte';
    import CopyButton from '../components/CopyButton.svelte';
    import { citations, styles, type Style } from './citations';
    import { doi, paperById } from './papers';
    import { useWorkspace, type Dialog } from './workspace.svelte';

    let { kind, onreset }: { kind: Dialog; onreset: () => void } = $props();
    const w = useWorkspace();
    let dialog: HTMLDialogElement;
    let projectName = $state('');
    let projectError = $state('');
    let additions = $state<string[]>([]);
    let available = $derived(w.saved.filter((id) => !w.project.ids.includes(id)).map(paperById));
    let format = $state<Style>('APA 7');
    let paper = $derived(w.selected);
    let reference = $derived(citations[paper.id][format]);
    let saved = $derived(w.saved.includes(paper.id));
    let queued = $derived(w.queue.includes(paper.id));

    const titles: Record<Dialog, string> = {
        actions: 'Actions',
        projects: 'Add to project',
        'project-name': 'New project',
        'add-papers': 'Add saved papers',
        shortcuts: 'Playground keys',
        paper: 'Paper details',
        remove: 'Remove saved paper?',
        sections: 'Sections',
        cite: 'Cite paper',
        settings: 'Playground settings',
        reset: 'Reset playground?'
    };

    const commands = [
        ['Ctrl-x n', 'Browse'],
        ['Ctrl-x r / p', 'Library tree / PDF'],
        ['Ctrl-x 1 / 2 / 3', 'AI Chat / Notes / Citations'],
        ['Ctrl-x [ / ]', 'Previous / next tab'],
        ['Ctrl-x w', 'Close tab'],
        ['j / k', 'Scroll down / up'],
        ['h / l', 'Previous / next page'],
        ['+ / -', 'Zoom in / out'],
        ['w / 0', 'Fit width / page'],
        ['/', 'Find'],
        ['h / c / u', 'Highlight selection / choose color / remove'],
        ['Ctrl-x e', 'Explain page in chat or export a note'],
        ['Ctrl-x f', 'Focus a page link in chat'],
        ['s', 'Save or remove paper'],
        ['a', 'Actions'],
        ['y', 'Cite paper'],
        ['Esc', 'Back']
    ];

    onMount(() => {
        dialog.showModal();

        // Paper details can be taller than the screen. Leave focus on Close at the top.
        if (kind !== 'paper') {
            const first = dialog.querySelector<HTMLElement>('input, .choices button, .options button');
            first?.focus();
        }

        return () => dialog.close();
    });

    function close() {
        w.dialog = undefined;
    }

    function createProject(event: SubmitEvent) {
        event.preventDefault();
        const name = projectName.trim();

        if (!name) {
            projectError = 'Enter a project name.';
            return;
        }

        if (w.projects.some((entry) => entry.name.toLowerCase() === name.toLowerCase())) {
            projectError = 'That project already exists.';
            return;
        }

        const includePaper = w.collection !== 'Manage projects' || w.screen === 'reader';
        w.projects.push({ name, ids: [] });
        const index = w.projects.length - 1;

        if (includePaper) {
            w.toggleProject(index, paper.id);
        } else {
            w.record('Created ' + name);
        }

        close();
    }

    function addPapers() {
        w.project.ids.push(...additions);
        const count = additions.length;
        w.record('Added ' + count + (count === 1 ? ' paper to ' : ' papers to ') + w.project.name);
        close();
    }

    function navigate(event: KeyboardEvent) {
        if (kind === 'add-papers' && event.target instanceof HTMLInputElement && event.key === 'Enter') {
            event.preventDefault();
            if (additions.length) {
                addPapers();
            }
            return;
        }

        if (!['ArrowDown', 'ArrowUp'].includes(event.key)) {
            return;
        }

        const items = [...dialog.querySelectorAll<HTMLElement>('.options :is(button, input)')];
        const index = items.findIndex((item) => item === document.activeElement);
        if (index !== -1) {
            event.preventDefault();
            const step = event.key === 'ArrowDown' ? 1 : -1;
            items[(index + step + items.length) % items.length].focus();
        }
    }
</script>

<dialog aria-labelledby="overlay-title" bind:this={dialog} oncancel={close} onkeydown={navigate}>
    <div class="title">
        <h3 id="overlay-title">{titles[kind]}</h3>
        <button class="close" aria-label="Close dialog" onclick={close}><X size={17} /></button>
    </div>

    {#if kind === 'reset'}
        <p>This clears notes, highlights, chats and library changes and restores the six sample papers.</p>
        <div class="choices">
            <button onclick={close}>Cancel</button>
            <button class="t-action" onclick={onreset}>Reset playground</button>
        </div>
    {:else if kind === 'actions'}
        <p>{paper.title}</p>
        <div class="options">
            <button
                onclick={() => {
                    close();
                    w.toggleSaved(paper.id);
                }}
            >
                <Bookmark size={16} />
                {saved ? 'Remove from saved papers' : 'Save paper'}
            </button>
            <button
                onclick={() => {
                    w.toggleQueue(paper.id);
                    close();
                }}
            >
                <ListPlus size={16} />
                {queued ? 'Remove from queue' : 'Add to reading queue'}
            </button>
            <button onclick={() => (w.dialog = 'projects')}><Folder size={16} /> Add to project</button>
            <button
                onclick={() => {
                    w.openPaper(paper.id);
                    w.showSide('Notes');
                }}
            >
                <SquarePen size={16} /> Paper notes
            </button>
            <button onclick={() => (w.dialog = 'cite')}><Quote size={16} /> Cite paper</button>
            <button onclick={() => (w.dialog = 'paper')}><Info size={16} /> Paper details</button>
            <a href={'/papers/' + paper.id + '.pdf'} target="_blank" rel="noreferrer">
                <FileText size={16} /> Open original PDF <ArrowUpRight size={14} />
            </a>
        </div>
    {:else if kind === 'projects'}
        <p>{paper.shortTitle}</p>
        <div class="options">
            {#each w.projects as project, index}
                <button
                    aria-pressed={project.ids.includes(paper.id)}
                    onclick={() => {
                        w.toggleProject(index, paper.id);
                        close();
                    }}
                >
                    {#if project.ids.includes(paper.id)}<Check size={15} /> Remove from{:else}<Plus
                            size={15}
                        /> Add to{/if}
                    {project.name}
                </button>
            {/each}
            <button onclick={() => (w.dialog = 'project-name')}><Folder size={16} /> New project</button>
        </div>
    {:else if kind === 'add-papers'}
        <p>{w.project.name}</p>
        <div class="options">
            {#each available as entry}
                <label class="addition">
                    <input type="checkbox" value={entry.id} bind:group={additions} />
                    {entry.title}
                </label>
            {:else}
                <p>All saved papers are in this project.</p>
            {/each}
        </div>
        <div class="choices">
            <button onclick={close}>Cancel</button>
            {#if available.length}
                <button class="t-action" disabled={!additions.length} onclick={addPapers}>
                    {additions.length ? 'Add ' + additions.length : 'Add'}
                    {additions.length === 1 ? 'paper' : 'papers'}
                </button>
            {:else}
                <button
                    class="t-action"
                    onclick={() => {
                        close();
                        w.showCollection('Browse');
                    }}
                >
                    Browse papers
                </button>
            {/if}
        </div>
    {:else if kind === 'project-name'}
        <form onsubmit={createProject}>
            <label>
                Project name
                <input bind:value={projectName} maxlength="64" oninput={() => (projectError = '')} />
            </label>
            {#if projectError}<p role="alert">{projectError}</p>{/if}
            <div class="choices">
                <button type="button" onclick={close}>Cancel</button>
                <button class="t-action">Create project</button>
            </div>
        </form>
    {:else if kind === 'sections'}
        <div class="options">
            {#each w.paper.sections as [name, page]}
                <button
                    onclick={() => {
                        w.goTo(page);
                        close();
                    }}
                >
                    {name}<span>p. {page}</span>
                </button>
            {/each}
        </div>
    {:else if kind === 'paper'}
        <p>{paper.title}</p>
        <p class="authors">{paper.authors.join(', ')}</p>
        <p>PLOS ONE {paper.issue}, {paper.year}</p>
        <p class="summary">{paper.summary}</p>
        <a href={'https://doi.org/' + doi(paper)} target="_blank" rel="noreferrer">
            {doi(paper)}
            <ArrowUpRight size={14} />
        </a>
        <div class="choices">
            <button onclick={() => (w.dialog = 'cite')}>Cite paper</button>
            <button class="t-action" onclick={() => w.openPaper(paper.id)}>Open paper</button>
        </div>
    {:else if kind === 'cite'}
        <div class="choices formats">
            {#each styles as style}
                <button aria-pressed={format === style} onclick={() => (format = style)}>{style}</button>
            {/each}
            <CopyButton value={reference} label="Copy citation" />
        </div>
        <pre>{reference}</pre>
    {:else if kind === 'remove'}
        <p>{paper.title}</p>
        <p class="summary">
            This also removes the paper from your queue and projects. Your notes, highlights and chat stay in
            this session.
        </p>
        <div class="choices">
            <button onclick={close}>Cancel</button>
            <button class="t-action" onclick={() => w.removeSaved()}>Remove</button>
        </div>
    {:else if kind === 'settings'}
        <div class="options">
            <button aria-pressed={!w.treeHidden} onclick={() => w.toggleTree()}>
                Library tree <span>{w.treeHidden ? 'Hidden' : 'Visible'}</span>
            </button>
            <button aria-pressed={w.thumbnails} onclick={() => (w.thumbnails = !w.thumbnails)}>
                PDF thumbnails <span>{w.thumbnails ? 'On' : 'Off'}</span>
            </button>
        </div>
    {:else if kind === 'shortcuts'}
        <dl>
            {#each commands as [key, action]}
                <dt><kbd>{key}</kbd></dt>
                <dd>{action}</dd>
            {/each}
        </dl>
        <a href="/shortcuts/" onclick={close}>All terminal shortcuts <ArrowUpRight size={14} /></a>
    {/if}
</dialog>

<style>
    dialog {
        background: var(--surface);
        color: var(--text);
        border: 1px solid var(--cyan);
        width: min(510px, 100% - 24px);
        max-height: min(82dvh, 720px);
        padding: 14px 18px 18px;
        overflow-wrap: anywhere;
        scrollbar-width: thin;
    }

    dialog::backdrop {
        background: #0009;
    }

    h3 {
        font: 600 1.08em/1.4 var(--mono);
        color: var(--cyan);
        letter-spacing: normal;
    }

    .title,
    .choices,
    .options button,
    a {
        display: flex;
        gap: 9px;
        align-items: center;
    }

    .title {
        justify-content: space-between;
        margin-bottom: 14px;
    }

    .close {
        width: 32px;
        height: 32px;
        display: grid;
        place-items: center;
    }

    .summary,
    .authors,
    .options {
        margin-block: 1em;
    }

    .authors {
        color: var(--lavender);
    }

    .summary {
        color: var(--meta);
    }

    .options button,
    .options a {
        width: 100%;
        margin-top: 3px;
        min-height: 38px;
        padding: 6px 10px;
        text-align: left;
        overflow-wrap: anywhere;
    }

    .options button:focus-visible,
    .options button:hover {
        background: #354c66;
    }

    .options span {
        margin-left: auto;
        flex: none;
        color: var(--cyan);
    }

    .choices {
        margin-top: 20px;
        justify-content: flex-end;
        flex-wrap: wrap;
    }

    .choices button {
        min-height: 36px;
        padding: 4px 11px;
    }

    .addition {
        display: flex;
        align-items: baseline;
        gap: 12px;
        cursor: pointer;
        padding: 8px;
    }

    .addition input {
        flex: none;
        width: 16px;
        height: 16px;
        accent-color: var(--cyan);
    }

    .formats {
        justify-content: flex-start;
        margin: 0 0 10px;
    }

    .formats button[aria-pressed='true'] {
        background: #354c66;
    }

    .formats :global(.copy) {
        margin-left: auto;
    }

    a {
        color: var(--cyan);
        min-height: 32px;
    }

    pre,
    input {
        display: block;
        width: 100%;
        border: 1px solid var(--muted-terminal);
        padding: 12px;
        margin-top: 8px;
        background: black;
        white-space: pre-wrap;
        user-select: text;
    }

    [role='alert'] {
        margin-top: 8px;
        color: #ff9cb0;
    }

    dl {
        display: grid;
        grid-template-columns: minmax(35%, auto) 1fr;
        gap: 10px 12px;
        margin-bottom: 18px;
    }

    @media (pointer: coarse) {
        input {
            font-size: 16px;
        }
    }
</style>
