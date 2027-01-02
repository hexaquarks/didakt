<script lang="ts">
    import About from './About.svelte';
    import { ArrowUpRight, Folder, X } from '@lucide/svelte';
    import { onMount, untrack } from 'svelte';
    import CopyButton from '../components/CopyButton.svelte';
    import { coverage, providers, subjects, type Provider } from './catalog';
    import { citationFor, styles, type Style } from './citations';
    import { doi, matchesPaper, paperById } from './papers';
    import { useWorkspace, type Dialog } from './workspace.svelte';

    let { kind, onreset }: { kind: Dialog; onreset: () => void } = $props();
    const w = useWorkspace();
    let dialog: HTMLDialogElement;
    type Option = Provider | 'All enabled' | 'Custom';
    let provider = $state<Provider[]>([]);
    let providerCursor = $state<Option>('All enabled');
    const all = $derived(provider.length === providers.length);

    function toggleProvider(name: Option) {
        providerCursor = name;
        if (name === 'All enabled') {
            provider = [...providers];
        } else if (name === 'Custom') {
            if (all) {
                provider = [providers[0]];
            }
        } else if (!provider.includes(name)) {
            provider = providers.filter((item) => item === name || provider.includes(item));
        } else if (provider.length > 1) {
            provider = provider.filter((item) => item !== name);
        }
    }

    const renaming = untrack(() => kind === 'rename-project');
    const includePaper = untrack(() => kind === 'project-name' && w.screen !== 'Manage projects');
    let projectName = $state(untrack(() => (renaming ? w.project.name : '')));
    const exportData = $derived(w.project.ids.map((id) => citationFor(id, 'BibTeX')).join('\n\n'));
    let projectError = $state('');
    let additions = $state<string[]>([]);
    let savedQuery = $state('');
    const available = $derived(w.saved.map(paperById).filter((entry) => matchesPaper(entry, savedQuery)));
    let format = $state<Style>('APA 7');
    let paper = $derived(w.selected);
    let reference = $derived(citationFor(paper.id, format));
    const citationParts = $derived.by(() => {
        if (format !== 'BibTeX') {
            return [{ text: reference, field: false }];
        }

        // Retain separators and line breaks so selecting the preview copies the original.
        return reference.split(/^(  [a-zA-Z]+)(?= = )/m).map((text, index) => ({
            text,
            field: index % 2 === 1
        }));
    });

    let saved = $derived(w.saved.includes(paper.id));
    const pendingIndex = $derived(w.upNext.indexOf(paper.id));
    let queueIndex = $derived(w.queue.indexOf(paper.id));

    const removalTargets = $derived.by(() => {
        const projects = w.projects.filter((project) => project.ids.includes(paper.id));
        const archived = projects.filter((project) => project.archived).length;
        const active = projects.length - archived;
        const targets = [];

        if (active) targets.push(`${active} active ${active === 1 ? 'project' : 'projects'}`);
        if (archived) targets.push(`${archived} archived ${archived === 1 ? 'project' : 'projects'}`);
        if (queueIndex !== -1) targets.push('the reading queue');

        return targets.join(', ');
    });

    let citation = $derived(w.screen === 'reader' && w.pane === 'side' && w.side === 'Citations');
    let fromNotes = $derived(w.screen === 'reader' && w.pane === 'side' && w.side === 'Notes');
    let canCite = $derived(w.screen !== 'reader' || citation);
    let queueLabel = $derived(!saved && canCite ? 'Bookmark & queue' : 'Add to queue');

    const titles: Record<Dialog, string> = {
        'recent-papers': 'Recent papers',
        'open-papers': 'Open papers',
        providers: 'Providers',
        actions: 'Actions',
        projects: 'Add to project',
        'project-name': includePaper ? 'New project for this paper' : 'New project',
        'rename-project': 'Rename project',
        'archive-project': 'Archive project?',
        'remove-member': 'Remove from project?',
        'project-actions': 'Actions',
        'add-papers': 'Add saved papers',
        about: 'About Didakt',
        shortcuts: 'Playground keys',
        paper: 'Paper details',
        remove: 'Remove from library?',
        cite: 'Cite paper',
        settings: 'Playground settings',
        reset: 'Reset playground?'
    };

    const commands = [
        ['Ctrl+x A', 'About Didakt'],
        ['Ctrl+x n', 'Browse'],
        ['Ctrl+x r / Ctrl+x p', 'Library tree / PDF'],
        ['Ctrl+x 0', 'Show or hide reader sidebar'],
        ['Ctrl+x 1 / Ctrl+x 2 / Ctrl+x 3', 'AI Chat / Notes / Citations'],
        ['Ctrl+x [ / Ctrl+x ]', 'Previous / next tab'],
        ['Ctrl+x w', 'Close tab'],
        ['j / k', 'Scroll down / up'],
        ['h / l', 'Previous / next page'],
        ['+ / -', 'Zoom in / out'],
        ['w / 0', 'Fit width / page'],
        ['t / A', 'Sections / Annotations'],
        ['p', 'Show or hide the thumbnail grid'],
        ['Enter', 'Focus the PDF toolbar'],
        ['← / →', 'Move between toolbar controls'],
        ['n / N', 'Next / previous Find match'],
        ['[ / ]', 'Pan the PDF left / right'],
        ['b / f', 'Jump back / forward'],
        ['i', 'Paper details'],
        ['/', 'Find in the PDF or filter sections'],
        ['h / U', 'Highlight / underline selection'],
        ['c / u', 'Choose annotation color / remove annotation'],
        ['Ctrl+x e', 'Explain page in chat or export a note'],
        ['Ctrl+x f', 'Focus a page link in chat'],
        ['s', 'Save or remove paper'],
        ['a', 'Actions'],
        ['y', 'Cite paper'],
        ['Esc', 'Back']
    ];

    let shortcutQuery = $state('');
    const matches = $derived.by(() => {
        const terms = shortcutQuery
            .toLowerCase()
            .trim()
            .replaceAll('ctrl-', 'ctrl+')
            .replaceAll('prefix', 'ctrl+x')
            .split(/\s+/);
        return commands.filter(([key, action]) => {
            const text = (key + ' ' + action).toLowerCase().replaceAll('prefix', 'ctrl-x');
            return terms.every((term) => text.includes(term));
        });
    });

    onMount(() => {
        dialog.showModal();

        // Paper details can be taller than the screen. Leave focus on Close at the top.
        if (kind === 'add-papers') {
            const first = dialog.querySelector<HTMLInputElement>('.addition input:enabled');
            (first ?? dialog.querySelector('input'))?.focus();
        } else if (kind === 'providers') {
            provider = [...w.provider];
            dialog.querySelector<HTMLButtonElement>('.providers button')?.focus();
        } else if (kind !== 'paper') {
            const first = dialog.querySelector<HTMLElement>(
                'input, .choices button, .options button:enabled'
            );
            first?.focus();
        }

        return () => dialog.close();
    });

    function close() {
        w.dialog = undefined;
    }

    function choosePaper(id: string) {
        if (kind === 'recent-papers') {
            w.showCollection('Browse');
            w.titleDraft = paperById(id).title;
        } else {
            w.chosenTab = id;
            w.focus('main');
        }
        close();
    }

    function createProject(event: SubmitEvent) {
        event.preventDefault();
        const name = projectName.trim();

        if (!name) {
            projectError = 'Enter a project name.';
            return;
        }

        if (
            w.projects.some(
                (entry) =>
                    (!renaming || entry !== w.project) && entry.name.toLowerCase() === name.toLowerCase()
            )
        ) {
            projectError = 'That project already exists.';
            return;
        }

        if (renaming) {
            w.project.name = name;
            w.record('Renamed project to ' + name);
            close();
            return;
        }

        w.projects.push({ name, ids: [] });
        const index = w.projects.length - 1;

        if (includePaper) {
            w.addToProject(index, paper.id);
        } else {
            w.showArchived = false;
            w.projectIndex = index;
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

    function queueAction() {
        close();
        if (queueIndex >= 0) {
            w.showCollection('Reading queue');
        } else {
            w.toggleQueue(paper.id);
        }
    }

    function removeFromQueue(finished: boolean) {
        w.toggleQueue(paper.id, finished);
        close();
        w.focus('main');
    }

    function moveInQueue(step: number) {
        w.moveInQueue(paper.id, step);
        close();
    }

    function applyProvider() {
        const changed =
            provider.length !== w.provider.length || provider.some((name) => !w.provider.includes(name));
        if (changed) {
            if (w.collection === 'What’s new') {
                w.inboxProviders = provider;
            } else {
                w.browseProviders = provider;
            }
        }

        close();
        w.focus('main');
    }

    function changeFormat(style: Style) {
        if (style !== format) {
            window.getSelection()?.removeAllRanges();
            format = style;
        }
    }

    function navigateProviders(event: KeyboardEvent) {
        const buttons = (selector: string) =>
            Array.from(dialog.querySelectorAll<HTMLButtonElement>(selector));
        const modes = buttons('.modes button');
        const rows = buttons('.providers > button');
        const footer = buttons('.dialog-footer button');
        const sections = [modes, rows, footer];
        const section = sections.findIndex((group) =>
            group.some((button) => button === document.activeElement)
        );

        if (
            event.key === 'Enter' &&
            (sections[section] === modes || sections[section] === rows || event.target === dialog)
        ) {
            event.preventDefault();
            applyProvider();
            return;
        }

        if (event.key === 'Home' || event.key === 'End') {
            event.preventDefault();
            const target = event.key === 'Home' ? modes[0] : rows.at(-1);
            target?.focus();
            return;
        }

        if (event.key === 'Tab') {
            event.preventDefault();
            const step = event.shiftKey ? -1 : 1;
            const next = (section + step + sections.length) % sections.length;
            sections[next][0].focus();
            return;
        }

        const previous = ['ArrowLeft', 'ArrowUp', 'h', 'k'].includes(event.key);
        const next = ['ArrowRight', 'ArrowDown', 'l', 'j'].includes(event.key);
        if (section >= 0 && (previous || next)) {
            event.preventDefault();
            const group = sections[section];
            const index = group.findIndex((button) => button === document.activeElement);
            group[index + (previous ? -1 : 1)]?.focus();
        }
    }

    function navigate(event: KeyboardEvent) {
        if (kind === 'about' && ['ArrowLeft', 'ArrowRight', 'Tab'].includes(event.key)) {
            event.preventDefault();
            const actions = Array.from(dialog.querySelectorAll<HTMLElement>('button, a'));
            const index = actions.findIndex((node) => node === document.activeElement);
            const reverse = event.shiftKey || event.key === 'ArrowLeft';
            actions[(index + (reverse ? -1 : 1) + actions.length) % actions.length].focus();
            return;
        }
        if (kind === 'paper' && !event.ctrlKey && !event.metaKey && !event.altKey) {
            if (event.key === 'y') {
                event.preventDefault();
                w.dialog = 'cite';
            } else if (event.key === 'd' && !paper.sample) {
                event.preventDefault();
                dialog.querySelector<HTMLButtonElement>('.doi .copy')?.click();
            }
            return;
        }

        if (kind === 'providers') {
            navigateProviders(event);
            return;
        }
        if ((kind === 'project-name' || renaming) && event.key === 'Tab') {
            event.preventDefault();
            const field = dialog.querySelector('input')!;
            const actions = dialog.querySelectorAll<HTMLButtonElement>('form button');
            const controls = [field, actions[1], actions[0]];
            const index = controls.findIndex((node) => node === document.activeElement);
            controls[(index + (event.shiftKey ? 2 : 1)) % 3].focus();
            return;
        }
        if (
            ['remove', 'remove-member', 'archive-project'].includes(kind) &&
            ['ArrowLeft', 'ArrowRight'].includes(event.key)
        ) {
            event.preventDefault();
            const choices = dialog.querySelectorAll<HTMLButtonElement>('.choices button');
            choices[event.key === 'ArrowLeft' ? 0 : 1].focus();
            return;
        }

        if (kind === 'cite') {
            const selection = window.getSelection();
            if (event.key === 'Escape' && selection && !selection.isCollapsed) {
                event.preventDefault();
                selection.removeAllRanges();
                return;
            }

            if (
                event.key === 'Enter' &&
                event.target instanceof Element &&
                event.target.closest('.formats')
            ) {
                event.preventDefault();
                dialog.querySelector<HTMLButtonElement>('.copy')?.click();
                return;
            }

            if (['Tab', 'ArrowLeft', 'ArrowRight', 'h', 'l'].includes(event.key)) {
                event.preventDefault();
                const reverse = event.shiftKey || event.key === 'ArrowLeft' || event.key === 'h';
                const step = reverse ? -1 : 1;
                const next = (styles.indexOf(format) + step + styles.length) % styles.length;
                changeFormat(styles[next]);
                dialog.querySelectorAll<HTMLButtonElement>('.formats button')[next].focus();
                return;
            }
        }

        if (kind === 'add-papers') {
            const search = dialog.querySelector('input')!;
            if (event.target === search) {
                if (event.key === 'Enter' || event.key === 'Tab' || event.key === 'ArrowDown') {
                    event.preventDefault();
                    const row = dialog.querySelector<HTMLElement>('.addition input:enabled');
                    const fallback = additions.length ? '.choices .t-action' : '.choices button';
                    (row ?? dialog.querySelector<HTMLElement>(fallback))?.focus();
                }
                return;
            }
            if (event.key === '/' || event.key === 'Tab') {
                event.preventDefault();
                search.focus();
                return;
            }
            if (event.target instanceof HTMLInputElement && event.key === 'Enter') {
                event.preventDefault();
                if (additions.length) addPapers();
                return;
            }
        }
        if (!['ArrowDown', 'ArrowUp', 'j', 'k'].includes(event.key)) {
            return;
        }

        const items = [
            ...dialog.querySelectorAll<HTMLElement>('.options :is(button:enabled, input:enabled, a)')
        ];
        const index = items.findIndex((item) => item === document.activeElement);
        if (index !== -1) {
            event.preventDefault();
            const step = event.key === 'ArrowDown' || event.key === 'j' ? 1 : -1;
            items[index + step]?.focus();
        }
    }
</script>

<dialog
    closedby="any"
    class={{ menu: ['actions', 'projects', 'project-actions'].includes(kind), citation: kind === 'cite' }}
    aria-labelledby="overlay-title"
    bind:this={dialog}
    oncancel={close}
    onkeydown={navigate}
>
    {#if kind !== 'about'}
        <div class="title">
            <h3 id="overlay-title">{titles[kind]}</h3>
            <button class="close" aria-label="Close dialog" onclick={close}><X size={17} /></button>
        </div>
    {/if}

    {#if kind === 'recent-papers' || kind === 'open-papers'}
        <div class="options">
            {#each kind === 'recent-papers' ? w.recentPapers : w.tabIds as id (id)}
                <button onclick={() => choosePaper(id)}>{paperById(id).title}</button>
            {/each}
        </div>
    {:else if kind === 'providers'}
        <div class="options providers">
            <div class="modes">
                {#each ['All enabled', 'Custom'] as mode}
                    <button
                        aria-pressed={mode === 'Custom' ? !all : all}
                        onfocus={() => (providerCursor = mode as Option)}
                        onclick={() => toggleProvider(mode as Option)}
                    >
                        <span aria-hidden="true">{(mode === 'Custom' ? !all : all) ? '●' : '○'}</span>{mode}
                    </button>
                {/each}
                <small>{provider.length} of {providers.length} selected</small>
            </div>
            {#each providers as name}
                {const [field, level, records] = $derived(coverage[name])}
                <button
                    aria-label={name}
                    aria-pressed={provider.includes(name)}
                    onfocus={() => (providerCursor = name)}
                    onclick={(event) => {
                        toggleProvider(name);
                        event.currentTarget.focus();
                    }}
                >
                    <span aria-hidden="true">{provider.includes(name) ? '☑' : '☐'}</span>{name}
                    <small>{field}</small>
                    <span class={['scale', { low: level < 3, high: level > 3 }]} aria-hidden="true">
                        {'■'.repeat(level)}{'□'.repeat(5 - level)}
                    </span>
                    <span class="records">{records}</span>
                </button>
            {/each}
        </div>
        <div class="dialog-footer">
            <button onclick={applyProvider}><kbd>Enter</kbd> Apply</button>
            <button onclick={close}><kbd>Esc</kbd> Cancel</button>
            <button
                onclick={() => toggleProvider(providerCursor)}
                onmousedown={(event) => event.preventDefault()}
            >
                <kbd>Space</kbd> Toggle
            </button>
        </div>
    {:else if kind === 'reset'}
        <p>This clears notes, highlights, chats and library changes and restores the sample library.</p>
        <div class="choices">
            <button onclick={close}>Cancel</button>
            <button class="t-action" onclick={onreset}>Reset playground</button>
        </div>
    {:else if kind === 'actions'}
        <p class="paper-name">{paper.title}</p>
        <p class="muted">{paper.pmcid}</p>
        <div class="options">
            {#if w.screen === 'Reading queue'}
                {#if pendingIndex >= 0}
                    <button disabled={!!w.search || pendingIndex === 0} onclick={() => moveInQueue(-1)}>
                        Move earlier
                    </button>
                    <button
                        disabled={!!w.search || pendingIndex === w.upNext.length - 1}
                        onclick={() => moveInQueue(1)}
                    >
                        Move later
                    </button>
                {/if}
                <button onclick={() => removeFromQueue(true)}>Finish</button>
                <button onclick={() => removeFromQueue(false)}>Remove from queue</button>
            {:else}
                {#if !saved}
                    <button
                        onclick={() => {
                            w.toggleSaved(paper.id);
                            close();
                        }}
                    >
                        Bookmark
                    </button>
                {/if}
                {#if queueIndex < 0 || w.screen !== 'reader' || w.collection !== 'Reading queue'}
                    <button onclick={queueAction}>{queueIndex >= 0 ? 'Open queue' : queueLabel}</button>
                {/if}
                {#if citation}
                    {#if !paper.sample}<a
                            href={'https://doi.org/' + doi(paper)}
                            target="_blank"
                            rel="noreferrer"
                            onclick={close}
                        >
                            Open externally
                        </a>{/if}
                    <button
                        onclick={() => {
                            w.openPaper(paper.id);
                            w.showSide('Notes');
                        }}
                    >
                        Paper notes
                    </button>
                {/if}
            {/if}
            {#if w.screen !== 'What’s new'}
                <button onclick={() => (w.dialog = 'projects')}>
                    {saved ? 'Add to project…' : 'Bookmark & add to project…'}
                </button>
            {/if}
            {#if w.screen === 'Saved papers' && !w.finished.includes(paper.id)}
                <button onclick={() => removeFromQueue(true)}>Finish</button>
            {/if}
            {#if fromNotes}
                <button
                    onclick={() => {
                        w.appendNote(w.reading.page);
                        close();
                        w.focus('side');
                    }}
                >
                    Insert link to PDF page {w.reading.page}
                </button>
                <a
                    download={paper.shortTitle + '.md'}
                    href={'data:text/markdown;charset=utf-8,' + encodeURIComponent(w.reading.note)}
                    onclick={close}
                >
                    Export note as Markdown…
                </a>
            {/if}
            {#if canCite}
                <button onclick={() => (w.dialog = 'cite')}>Cite…</button>
            {/if}
        </div>
    {:else if kind === 'projects'}
        <p>{paper.shortTitle}</p>
        <div class="options">
            {#each w.activeProjects as project}
                {const member = $derived(project.ids.includes(paper.id))}
                <button
                    aria-disabled={member}
                    onclick={() => {
                        if (member) return;
                        w.addToProject(w.projects.indexOf(project), paper.id);
                        close();
                    }}
                >
                    {#if member}<span class="member">[Already added]</span>{/if}
                    {project.name}
                </button>
            {/each}
            <button onclick={() => (w.dialog = 'project-name')}><Folder size={16} /> New project…</button>
        </div>
    {:else if kind === 'add-papers'}
        <p>{w.project.name}</p>
        <input
            class="picker-filter"
            aria-label="Search saved papers"
            placeholder="Search saved papers"
            bind:value={savedQuery}
        />
        <div class="options">
            {#each available as entry (entry.id)}
                {const added = $derived(w.project.ids.includes(entry.id))}
                <label class="addition">
                    <input
                        type="checkbox"
                        value={entry.id}
                        disabled={added}
                        checked={additions.includes(entry.id)}
                        onchange={(event) => {
                            additions = event.currentTarget.checked
                                ? [...additions, entry.id]
                                : additions.filter((id) => id !== entry.id);
                        }}
                    />
                    <span>
                        {#if added}<strong class="member">[Added]</strong>
                        {/if}{entry.pmcid}
                        {entry.title}
                    </span>
                </label>
            {:else}
                <p>{savedQuery ? 'No matching papers' : 'No saved papers'}</p>
            {/each}
        </div>
        <div class="choices">
            <span class="muted"><kbd>Space</kbd> Toggle</span>
            <button onclick={close}>Cancel</button>
            <button class="t-action" disabled={!additions.length} onclick={addPapers}>
                Add selected ({additions.length})
            </button>
        </div>
    {:else if kind === 'project-actions'}
        <p>{w.project.name}</p>
        <div class="options">
            {#if w.project.archived}
                <button onclick={() => w.archiveProject(false)}>Restore</button>
            {:else}
                <button onclick={() => (w.dialog = 'rename-project')}>Rename…</button>
                <button onclick={() => (w.dialog = 'archive-project')}>Archive…</button>
                {#if exportData}
                    <a
                        download={w.project.name + '.bib'}
                        href={'data:application/x-bibtex;charset=utf-8,' + encodeURIComponent(exportData)}
                        onclick={close}
                    >
                        Export bibliography…
                    </a>
                {:else}
                    <button disabled>Export bibliography…</button>
                {/if}
            {/if}
        </div>
    {:else if kind === 'archive-project' || kind === 'remove-member'}
        {#if kind === 'remove-member'}<p class="muted">{paper.pmcid}</p>{/if}
        <p>{w.project.name}</p>
        {#if kind === 'remove-member'}<p>{paper.title}</p>{/if}
        <p class="summary">
            {kind === 'remove-member' ? 'The saved paper is kept.' : 'Papers and project work are kept.'}
        </p>
        <div class="choices confirm">
            <button onclick={close}>Cancel</button>
            {#if kind === 'remove-member'}
                <button class="destructive" onclick={() => w.removeMember()}>Remove</button>
            {:else}
                <button class="destructive" onclick={() => w.archiveProject(true)}>Archive</button>
            {/if}
        </div>
    {:else if kind === 'project-name' || renaming}
        <form onsubmit={createProject}>
            <label>
                Project name
                <input bind:value={projectName} maxlength="64" oninput={() => (projectError = '')} />
            </label>
            {#if projectError}<p role="alert">{projectError}</p>{/if}
            <div class="choices">
                <button type="button" onclick={close}>Cancel</button>
                <button class="t-action">
                    {renaming ? 'Save' : includePaper ? 'Create & add' : 'Create'}
                </button>
            </div>
        </form>
    {:else if kind === 'paper'}
        <article class="paper-details">
            <strong>{paper.title}</strong>
            <p class="authors">{paper.authors.join(', ')}</p>
            <div class="reading">
                <section>
                    <h4>Abstract</h4>
                    <p class="summary">{paper.summary}</p>
                </section>
                <dl>
                    <dt>◷ Published</dt>
                    <dd>{paper.sample ? paper.year : paper.published}</dd>
                    <dt>↗ Source</dt>
                    <dd>
                        {#if paper.sample}
                            Fictional sample
                        {:else}
                            <a
                                href={'https://europepmc.org/article/PMC/' + paper.pmcid}
                                target="_blank"
                                rel="noreferrer"
                            >
                                Europe PMC {paper.pmcid}
                                <ArrowUpRight size={14} />
                            </a>
                        {/if}
                    </dd>
                    {#if !paper.sample}
                        <dt>▤ Venue</dt>
                        <dd>PLOS ONE {paper.issue}</dd>
                        <dt># DOI</dt>
                        <dd class="doi">
                            <a href={'https://doi.org/' + doi(paper)} target="_blank" rel="noreferrer">
                                {doi(paper)}
                                <ArrowUpRight size={14} />
                            </a>
                            <CopyButton value={'https://doi.org/' + doi(paper)} label="Copy DOI link" />
                        </dd>
                    {/if}
                    <dt>◇ Subjects</dt>
                    <dd>{paper.subjects.map((code) => subjects[code] ?? code).join(', ')}</dd>
                </dl>
            </div>
        </article>
        <div class="choices">
            <button onclick={() => (w.dialog = 'cite')}>Cite paper</button>
            <button class="t-action" onclick={() => w.openPaper(paper.id)}>Open paper</button>
        </div>
    {:else if kind === 'cite'}
        <strong class="citation-title">{paper.title}</strong>
        <p class="muted">{paper.sample ? 'Fictional sample' : 'Europe PMC ' + paper.pmcid}</p>
        <div class="choices formats">
            {#each styles as style}
                <button aria-pressed={format === style} onclick={() => changeFormat(style)}>{style}</button>
            {/each}
        </div>
        {#key reference}
            <pre>{#each citationParts as part}<span class={{ field: part.field }}>{part.text}</span
                    >{/each}</pre>
        {/key}
        <div class="dialog-footer">
            {#key reference}
                <CopyButton value={reference} label="Copy citation" showLabel />
            {/key}
            <button onclick={close}><kbd>Esc</kbd> Back</button>
            <button onclick={() => changeFormat(styles[(styles.indexOf(format) + 1) % styles.length])}>
                <kbd>Tab</kbd> Format
            </button>
        </div>
    {:else if kind === 'remove'}
        <p class="muted">{paper.pmcid}</p>
        {#if removalTargets}<p>Remove from {removalTargets}</p>{/if}
        {#if w.finished.includes(paper.id)}<p>Finished status cleared</p>{/if}
        <p>{paper.title}</p>
        <p class="summary">The PDF, notes, and chat are kept.</p>
        <div class="choices">
            <button onclick={close}>Cancel</button>
            <button class="destructive" onclick={() => w.removeSaved()}>Remove</button>
        </div>
        <div class="dialog-footer">
            <span><kbd>Enter</kbd> activate</span>
            <span><kbd>Esc</kbd> cancel</span>
        </div>
    {:else if kind === 'settings'}
        <div class="options">
            <button aria-pressed={!w.treeHidden} onclick={() => w.toggleTree()}>
                Library tree <span>{w.treeHidden ? 'Hidden' : 'Visible'}</span>
            </button>
            <button aria-pressed={w.sidebarDefault} onclick={() => w.toggleSidebarDefault()}>
                Reader sidebar <span>{w.sidebarDefault ? 'Show' : 'Hide'}</span>
            </button>
            <button onclick={() => w.cycleDefaultTab()}>
                Default tab <span>{w.defaultTab ?? 'Last used'}</span>
            </button>
            <button aria-pressed={w.thumbnails} onclick={() => (w.thumbnails = !w.thumbnails)}>
                PDF thumbnails <span>{w.thumbnails ? 'On' : 'Off'}</span>
            </button>
        </div>
    {:else if kind === 'about'}
        <About {close} />
    {:else if kind === 'shortcuts'}
        <input
            type="search"
            aria-label="Search commands or shortcuts"
            placeholder="Search commands or shortcuts"
            bind:value={shortcutQuery}
        />
        <dl class="commands">
            {#each matches as [key, action]}
                <dt><kbd>{key}</kbd></dt>
                <dd>{action}</dd>
            {:else}
                <div role="status">No matching shortcuts</div>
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
        width: min(76ch, 100% - 32px);
        padding: 1.2em 2ch;
        border-radius: 5px;
        outline: 4px solid var(--surface);
        margin: auto;
        max-height: min(82dvh, 720px);

        overflow-wrap: anywhere;
        overflow: auto;
        scrollbar-width: thin;
    }

    dialog:has(:global(.about)) {
        width: min(66ch, 100% - 32px);
        border: 0;
        outline: none;
        border-radius: 12px;
        box-shadow: 0 18px 60px #0008;
    }

    dialog::backdrop {
        background: #0009;
    }

    h3 {
        font: 500 1em/1.35 var(--mono);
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
        margin-bottom: 0.6em;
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

    dialog:has(.paper-details) {
        width: min(110ch, 100% - 32px);
    }

    .paper-details {
        user-select: text;
    }

    .reading {
        display: grid;
        grid-template-columns: minmax(0, 2fr) minmax(0, 1fr);
        gap: 3ch;
        border-block: 1px solid var(--muted-terminal);
        padding-block: 1.2em;
        margin-bottom: 1em;
    }

    .reading h4,
    .reading dt {
        color: var(--cyan);
        font: 600 1em var(--mono);
    }

    .reading dl {
        border-left: 1px solid var(--muted-terminal);
        padding-left: 2ch;
    }

    .reading dd {
        margin: 0.35em 0 1em;
    }

    .doi {
        display: flex;
        align-items: center;
    }

    .summary {
        -webkit-user-select: text;
        user-select: text;
        line-height: 1.6;
    }

    @media (max-width: 800px) {
        .reading {
            grid-template-columns: minmax(0, 1fr);
            gap: 1em;
        }

        .reading dl {
            border: 0;
            padding: 0;
        }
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

    .providers span {
        margin-left: 0;
    }
    .providers button {
        display: flex;
        align-items: center;
        gap: 1ch;
        min-height: 24px;
        margin: 0;
        padding: 0 0.5ch;
    }
    .modes {
        display: flex;
        align-items: center;
        gap: 1ch;
        border-bottom: 1px solid var(--border);
    }
    .modes button {
        width: auto;
        white-space: nowrap;
    }
    .modes small {
        margin-left: auto;
        white-space: nowrap;
    }
    .providers > button {
        display: grid;
        grid-template-columns: 2ch 11ch 1fr 7ch 6ch;
        text-align: left;
    }
    .providers small {
        color: var(--muted);
        font-size: inherit;
    }
    .providers .scale {
        color: #efbd74;
        letter-spacing: 0.25ch;
    }
    .providers .low {
        color: #f3959c;
    }
    .providers .high {
        color: #95d7ac;
    }
    .providers .records {
        text-align: right;
        color: inherit;
    }
    @media (max-width: 660px) {
        .providers > button {
            grid-template-columns: 2ch 1fr 7ch 6ch;
        }
        .providers > button small {
            grid-column: 2/-1;
            grid-row: 2;
            font-size: 0.9em;
        }
        .modes {
            flex-wrap: wrap;
        }
    }
    .providers + .dialog-footer {
        justify-content: space-between;
        gap: 0.5ch;
    }
    @media (max-width: 460px) {
        .providers + .dialog-footer {
            font-size: 0.88em;
        }
    }
    .options .member {
        margin-left: 0;
        color: #a6da70;
    }
    form .choices,
    .choices.confirm {
        justify-content: space-between;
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

    .picker-filter {
        width: 100%;
        color: inherit;
        background: transparent;
        border: 1px solid var(--line);
        padding: 0.5em;
        font: inherit;
    }
    .addition:focus-within {
        background: var(--select);
    }
    .options .addition span {
        margin: 0;
        white-space: normal;
        color: inherit;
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

    .dialog-footer {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: 5px 1.5ch;
        padding-top: 0.4em;
        border-top: 1px solid var(--line);
        margin-top: 1em;
        color: var(--meta);
    }

    .destructive {
        color: #ff99ad;
    }

    .choices button:focus,
    .options button:focus,
    .options a:focus {
        background: var(--select);
        color: var(--cyan);
        outline: none;
    }

    .menu .options button,
    .menu .options a {
        display: flex;
        gap: 0.8ch;
        color: var(--text);
        text-decoration: none;
        min-height: 1.4em;
        padding: 0 0.25em;
        margin: 0;
    }

    .menu .options :is(button, a)::before {
        content: '';
        width: 1ch;
        flex: none;
        color: var(--cyan);
    }

    .menu .options :is(button, a):focus::before {
        background: var(--cyan);
        height: 0.9em;
        clip-path: polygon(10% 0, 46% 0, 90% 50%, 46% 100%, 10% 100%, 55% 50%);
    }

    .menu {
        width: min(68ch, 100% - 32px);
        padding: 0.7em 1.5ch;
    }

    .menu .options {
        margin: 1.4em 0 0;
    }

    .paper-name {
        text-overflow: ellipsis;
        overflow: hidden;
        white-space: nowrap;
    }

    .citation-title {
        display: block;
        margin-top: 1em;
        overflow-wrap: anywhere;
    }

    .citation .field {
        color: var(--cyan);
    }

    .citation pre {
        white-space: pre-wrap;
        overflow-wrap: anywhere;
        user-select: text;
        -webkit-user-select: text;
        background: transparent;
        border: none;
        padding: 0;
        min-height: min(24dvh, 12em);
        max-height: 40dvh;
        overflow: auto;
    }

    @media (min-height: 640px) and (min-width: 701px) {
        .menu,
        .citation,
        dialog:has(.destructive) {
            overflow: visible;
        }

        .menu .title,
        .citation .title,
        dialog:has(.destructive) .title {
            position: absolute;
            top: -0.7em;
            left: 1ch;
            padding-inline: 1ch;
            background: var(--surface);
        }

        .menu .close,
        .citation .close,
        dialog:has(.destructive) .close {
            position: absolute;
            left: -200vw;
        }

        dialog .title .close:focus-visible {
            position: static;
        }
    }

    @media (max-height: 639px), (max-width: 700px) {
        dialog {
            overflow: auto;
            padding: 0.7em 1.4ch;
        }
    }

    @media (pointer: coarse) {
        .menu .options button,
        .menu .options a {
            min-height: 42px;
        }
    }

    @media (prefers-reduced-motion: no-preference) {
        dialog[open] {
            animation: appear 125ms ease-out;
        }
    }

    @keyframes appear {
        from {
            opacity: 0;
            transform: translateY(4px);
        }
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

    .commands {
        margin-top: 16px;
        grid-template-columns: minmax(0, 40%) minmax(0, 1fr);
        overflow-wrap: anywhere;
    }

    .commands kbd {
        white-space: normal;
    }

    @media (pointer: coarse) {
        input {
            font-size: 16px;
        }
    }
</style>
