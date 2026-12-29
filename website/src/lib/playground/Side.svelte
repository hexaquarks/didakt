<script lang="ts">
    import { ArrowUp, ChevronDown, ChevronRight, FileText, Quote } from '@lucide/svelte';
    import { tick } from 'svelte';
    import { questions } from './answers';
    import { byline, paperById, papers } from './papers';
    import { useWorkspace, type Side } from './workspace.svelte';

    const w = useWorkspace();
    const tabs: Side[] = ['AI Chat', 'Notes', 'Citations'];
    const reading = w.reading;
    const prompts = questions(w.paper);
    const references = w.paper.references.map(paperById);
    const citedBy = papers.filter((paper) => paper.references.includes(w.paper.id));

    let transcript = $state<HTMLDivElement>()!;
    let citations = $state<HTMLDivElement>();
    let draft = $state<HTMLInputElement>()!;
    let exportNote = $state<HTMLAnchorElement>()!;
    let showPrompts = $state(false);
    const notePages = $derived.by(() => {
        const matches = reading.note.matchAll(/\bpp?\.\s*(\d+)\b/gi);
        const valid = Array.from(matches, (match) => Number(match[1])).filter(
            (page) => page > 0 && page <= w.paper.pages
        );
        return [...new Set(valid)];
    });
    let selected = $state(0);
    let direction = $state<'References' | 'Cited by'>(references.length ? 'References' : 'Cited by');
    let related = $derived(direction === 'References' ? references : citedBy);
    let suggested = $derived(
        prompts.find((prompt) => !reading.chat.some((item) => item.answer?.question === prompt.question))
    );

    // The phone layout can mount a chat before its pane is visible. Only jump on first reveal.
    $effect(() => {
        const log = transcript;
        if (!log) {
            return;
        }

        const observer = new ResizeObserver(() => {
            if (log.clientHeight) {
                log.scrollTop = log.scrollHeight;
                observer.disconnect();
            }
        });
        observer.observe(log);

        return () => observer.disconnect();
    });

    async function send(question: string) {
        if (!question.trim()) {
            return;
        }

        showPrompts = false;
        w.ask(question);
        await tick();
        if (transcript) {
            transcript.scrollTop = transcript.scrollHeight;
            draft.focus({ preventScroll: true });
        }
    }

    function explainCurrentPage() {
        send('Explain page ' + reading.page + '.');
    }

    function focusSource(step: number) {
        const sources = [...transcript.querySelectorAll<HTMLButtonElement>('.source[data-page-link]')];
        const current = sources.findIndex((button) => button === document.activeElement);
        if (!sources.length) {
            w.status = 'No page links in this chat';
            return;
        }

        const index = current < 0 ? sources.length - 1 : (current + step + sources.length) % sources.length;
        sources[index].focus();
    }

    export function prefixKey(key: string) {
        if (w.side === 'AI Chat' && key === 'e') {
            explainCurrentPage();
        } else if (w.side === 'AI Chat' && key === 'f') {
            focusSource(0);
        } else if (w.side === 'Notes' && key === 'e' && exportNote) {
            exportNote.click();
        } else {
            return false;
        }

        return true;
    }

    function moveInChat(event: KeyboardEvent) {
        if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
            event.preventDefault();
            transcript.scrollBy(0, event.key === 'ArrowUp' ? -78 : 78);
        }

        if (event.key === 'Escape' && showPrompts) {
            event.preventDefault();
            showPrompts = false;
        }
    }

    function writeNote() {
        w.save(w.activeId);
        w.noteEdited[w.activeId] = Date.now();
        w.status = '';
    }

    function chooseDirection(value: 'References' | 'Cited by') {
        direction = value;
        selected = 0;
    }

    async function focusCitation() {
        await tick();

        if (!citations) {
            return;
        }

        const current = citations.querySelector<HTMLButtonElement>('[aria-current] .related-paper');
        const directionButton = citations.querySelector<HTMLButtonElement>('[aria-pressed="true"]');
        (current ?? directionButton)?.focus();
    }

    function citationKey(key: string) {
        if (key === 'ArrowRight' || key === 'ArrowLeft') {
            chooseDirection(key === 'ArrowRight' ? 'Cited by' : 'References');
            focusCitation();
            return true;
        }

        const paper = related[selected];
        if (!paper) {
            return false;
        }

        switch (key) {
            case 'ArrowDown':
            case 'j':
                selected = Math.min(related.length - 1, selected + 1);
                focusCitation();
                break;
            case 'ArrowUp':
            case 'k':
                selected = Math.max(0, selected - 1);
                focusCitation();
                break;
            case 'Enter':
                w.openPaper(paper.id);
                break;
            case 'a':
            case 'y':
                w.actionFor(paper.id, key === 'y' ? 'cite' : 'actions');
                break;
            case 'n':
                w.openPaper(paper.id);
                w.showSide('Notes');
                break;
            default:
                return false;
        }

        return true;
    }

    export function key(key: string) {
        if (w.side === 'Citations' && citationKey(key)) {
            return true;
        }

        if (w.side === 'AI Chat' && document.activeElement?.hasAttribute('data-page-link')) {
            if (key === 'ArrowLeft' || key === 'ArrowRight') {
                focusSource(key === 'ArrowLeft' ? -1 : 1);
                return true;
            }
            if (key === 'Escape') {
                draft.focus();
                return true;
            }
        }

        if (w.side === 'AI Chat' && key === 'Enter') {
            draft.focus();
            return true;
        }

        if (key === 'Escape' && showPrompts) {
            showPrompts = false;
            return true;
        }

        if (key === 'Escape') {
            w.focus('main');
            return true;
        }

        return false;
    }
</script>

<div class="side-body">
    <div class="side-tabs" role="group" aria-label="Reading tools">
        {#each tabs as tab, i}
            {#if i}<span aria-hidden="true">|</span>{/if}
            <button aria-pressed={w.side === tab} onclick={() => w.showSide(tab)}>{tab}</button>
        {/each}
    </div>

    {#if w.side === 'AI Chat'}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (The transcript scrolls independently by keyboard.) -->
        <div class="transcript" bind:this={transcript} role="log" aria-label="Chat history" tabindex="0">
            {#each reading.chat as item}
                <div class="question"><span aria-hidden="true">›</span> {item.question}</div>
                <div class="answer">
                    <span class="bullet" aria-hidden="true">•</span>
                    {#if item.answer}
                        <p>
                            <strong>{item.answer.lead}</strong>
                            {item.answer.detail}
                            <button
                                class="source"
                                data-page-link
                                aria-label={'Open [p. ' + item.answer.page + '] in PDF'}
                                onclick={() => item.answer && w.goTo(item.answer.page)}
                            >
                                [p. {item.answer.page}]
                            </button>
                        </p>
                    {:else}
                        <p>
                            This demo has no answer for that question. <button
                                class="source"
                                onclick={() => (showPrompts = true)}
                            >
                                Available questions
                            </button>
                        </p>
                    {/if}
                </div>
            {:else}
                <div class="crow" aria-hidden="true"></div>
                <p class="muted">Questions about {w.paper.shortTitle}</p>
                {#each prompts as prompt}
                    <button class="prompt" onclick={() => send(prompt.question)}>
                        <ChevronRight size={15} />
                        {prompt.question}
                    </button>
                {/each}
            {/each}
        </div>

        <div class="composer">
            {#if showPrompts}
                <div class="prompts">
                    {#each prompts as prompt}
                        <button class="prompt" onclick={() => send(prompt.question)}>
                            <ChevronRight size={15} />
                            {prompt.question}
                        </button>
                    {/each}
                </div>
            {:else if suggested && reading.chat.length}
                <button class="prompt suggestion" onclick={() => send(suggested!.question)}>
                    <ChevronRight size={15} />
                    {suggested.question}
                </button>
            {/if}

            <form
                onsubmit={(event) => {
                    event.preventDefault();
                    send(reading.draft);
                }}
            >
                <span aria-hidden="true">›</span>
                <input
                    aria-label="Ask about this paper"
                    bind:this={draft}
                    onkeydown={moveInChat}
                    placeholder="Type a question"
                    bind:value={reading.draft}
                    autocomplete="off"
                    maxlength="500"
                />
                <button type="submit" aria-label="Send question" disabled={!reading.draft.trim()}>
                    <ArrowUp size={17} />
                </button>
            </form>
            <button
                class="prompt-toggle"
                aria-expanded={showPrompts}
                onclick={() => (showPrompts = !showPrompts)}
            >
                Sample questions <ChevronDown size={14} />
            </button>
        </div>
        <div class="pane-footer">
            <button onclick={() => w.actionFor(w.activeId)}><kbd>prefix a</kbd> Actions</button>
            <button onclick={() => send('Summarize this paper.')}>Summarize</button>
            <button onclick={explainCurrentPage}>Explain p. {reading.page}</button>
        </div>
    {:else if w.side === 'Notes'}
        <div class="notes">
            <div class="note-heading">
                <span>{byline(w.paper)}</span>
                <button class="accent" onclick={() => w.appendNote(reading.page)}>+ p. {reading.page}</button>
            </div>
            <textarea
                aria-label="Paper notes"
                placeholder="Write a note"
                bind:value={reading.note}
                oninput={writeNote}
                spellcheck="false"></textarea>
            {#if notePages.length}
                <div class="links" role="group" aria-label="Pages in this note">
                    {#each notePages as page}
                        <button class="source" onclick={() => w.goTo(page)}>[p. {page}]</button>
                    {/each}
                </div>
            {/if}
            <div class="note-meta">
                <span>{reading.note.trim() ? 'Saved in this session' : 'No notes yet'}</span>
                {#if reading.note.trim()}
                    <a
                        class="accent"
                        bind:this={exportNote}
                        download={w.paper.shortTitle + '.md'}
                        href={'data:text/markdown;charset=utf-8,' + encodeURIComponent(reading.note)}
                        aria-label="Export note as Markdown"
                    >
                        Export
                    </a>
                {/if}
                <button class="accent" onclick={() => w.showCollection('All notes')}>All notes</button>
            </div>
        </div>
        <div class="pane-footer">
            <button onclick={() => w.focus('main')}><kbd>prefix p</kbd> PDF</button>
            <button onclick={() => w.actionFor(w.activeId)}><kbd>prefix a</kbd> Actions</button>
        </div>
    {:else}
        <div class="citations" bind:this={citations}>
            <div class="citation-title">
                <span>{byline(w.paper)}</span>
                <button class="accent" onclick={() => w.actionFor(w.activeId, 'cite')}>
                    <Quote size={14} /> Cite
                </button>
            </div>
            <div class="directions" role="group" aria-label="Citation direction">
                <button
                    aria-pressed={direction === 'References'}
                    onclick={() => chooseDirection('References')}
                >
                    References {references.length}
                </button>
                <button aria-pressed={direction === 'Cited by'} onclick={() => chooseDirection('Cited by')}>
                    Cited by {citedBy.length}
                </button>
            </div>
            <p class="muted">In the sample library</p>
            {#each related as paper, index (paper.id)}
                <div class="related" aria-current={selected === index ? 'true' : undefined}>
                    <button
                        class="related-paper"
                        onfocus={(event) => {
                            if (event.currentTarget.matches(':focus-visible')) {
                                selected = index;
                            }
                        }}
                        onclick={() => {
                            if (selected === index) {
                                w.openPaper(paper.id);
                            } else {
                                selected = index;
                            }
                        }}
                    >
                        <span>{paper.title}</span>
                        <small>{byline(paper)}</small>
                        <span class="accent"><FileText size={13} /> PDF</span>
                    </button>
                </div>
            {:else}
                <p>No matching papers.</p>
            {/each}
        </div>
        <div class="pane-footer">
            <button onclick={() => w.focus('main')}><kbd>Esc</kbd> Back</button>
            {#if related[selected]}
                <button onclick={() => w.actionFor(related[selected].id)}><kbd>a</kbd> Actions</button>
                <button onclick={() => w.actionFor(related[selected].id, 'cite')}>
                    <kbd>y</kbd> Cite selection
                </button>
            {/if}
        </div>
    {/if}
</div>

<style>
    .side-body,
    .notes {
        display: flex;
        height: 100%;
        flex-direction: column;
        gap: 0;
    }

    .side-body {
        padding: 0 clamp(12px, 1.4vw, 22px);
        container-type: inline-size;
    }

    .side-tabs,
    .directions,
    .note-heading,
    .note-meta,
    .citation-title {
        display: flex;
        align-items: center;
        gap: 7px;
        flex: none;
    }

    .side-tabs {
        margin: 1.25em 0 0.9em;
        color: var(--meta);
    }

    .side-tabs button,
    .directions button {
        min-height: 26px;
        padding: 1px 0.55em;
    }

    [aria-pressed='true'] {
        color: var(--text);
        font-weight: 600;
        background: #354c66;
    }

    .transcript,
    .citations {
        min-height: 0;
        flex: 1;
        overflow: auto;
        scrollbar-width: thin;
        overflow-wrap: anywhere;
    }

    .crow {
        position: relative;
        width: min(50%, 10em);
        aspect-ratio: 1;
        margin: auto;
        background: var(--text);
        mask: url('/raven.svg') center / contain no-repeat;
    }

    /* The eye is a separate circle in the mark's 408-unit viewBox. */
    .crow::after {
        content: '';
        position: absolute;
        inset: 55% auto auto 44.74%;
        width: 6%;
        height: 6%;
        background: #00efb5;
    }

    @media (prefers-reduced-motion: no-preference) {
        .crow::after {
            animation: blink 5s infinite;
        }
    }

    @keyframes blink {
        47%,
        51% {
            background: #00efb5;
        }
        48%,
        50% {
            background: black;
        }
    }

    .question,
    .answer,
    .prompt,
    form {
        display: flex;
        align-items: baseline;
        gap: 0.6em;
        text-align: left;
        padding: 1.05em 0.7em;
        overflow-wrap: anywhere;
    }

    .question,
    form {
        background: var(--surface);
    }

    .question span,
    .composer button,
    .prompt {
        color: var(--cyan);
    }

    .bullet {
        color: var(--lime);
    }

    .answer strong {
        color: #ff7494;
        font-weight: 600;
    }

    .source {
        color: #9ab7e2;
        text-decoration: underline;
        text-underline-offset: 2px;
        min-height: 24px;
    }

    .composer {
        position: relative;
        flex: none;
        padding: 6px 0 10px;
    }

    .prompts {
        position: absolute;
        bottom: 100%;
        width: 100%;
        max-height: min(260px, 32dvh);
        overflow: auto;
        border: 1px solid var(--cyan);
        background: var(--surface);
    }

    .prompt,
    .prompt-toggle,
    form {
        align-items: center;
        padding: 0.5em;
        width: 100%;
    }

    .prompt.suggestion {
        padding-bottom: 0.7em;
    }

    .prompt-toggle {
        display: flex;
        gap: 5px;
        width: auto;
        margin-top: 2px;
        padding-bottom: 0.1em;
        color: var(--meta) !important;
    }

    .prompt-toggle[aria-expanded='true'] :global(svg) {
        transform: rotate(180deg);
    }

    form {
        padding-block: 0.8em;
        color: var(--meta);
    }

    form input {
        flex: 1;
        color: var(--text);
        min-height: 28px;
    }

    form button {
        display: grid;
        place-items: center;
        width: 33px;
        height: 30px;
        flex: none;
    }

    .notes {
        flex: 1;
        min-height: 0;
    }

    .notes textarea {
        width: 100%;
        min-height: 0;
        flex: 1;
        padding: 0.7em;
        margin-block: 0.75em;
        resize: none;
        line-height: 1.55;
        background: var(--surface);
        caret-color: var(--cyan);
    }

    .note-heading,
    .note-meta,
    .citation-title {
        color: var(--meta);
        justify-content: space-between;
        margin-bottom: 8px;
    }

    .note-heading button,
    .note-meta button,
    .citation-title button,
    .related .accent {
        display: inline-flex;
        gap: 6px;
        align-items: center;
        min-height: 30px;
        padding: 3px;
    }

    .links {
        display: flex;
        gap: 12px;
        flex: none;
        overflow: auto;
        white-space: nowrap;
    }

    .links button,
    .note-meta a {
        display: inline-flex;
        align-items: center;
        min-height: 30px;
        flex: none;
    }

    @container (max-width: 405px) {
        .pane-footer button kbd {
            display: none;
        }
    }

    .directions {
        margin-block: 10px;
        gap: 3px;
    }

    .muted {
        margin-bottom: 0.8em;
    }

    .related[aria-current] .related-paper {
        background: #1b2c40;
    }

    .related {
        border-top: 1px solid var(--line);
    }

    .related-paper {
        display: grid;
        gap: 8px;
        width: 100%;
        text-align: left;
        padding: calc(0.6em + 4px) 4px;
    }

    .related-paper small {
        color: var(--lavender);
        font-size: inherit;
    }

    @container (max-width: 305px) {
        .side-tabs,
        .directions {
            gap: 2px;
        }

        .side-tabs button,
        .directions button {
            padding-inline: 4px;
        }
    }

    @media (max-width: 800px), (max-width: 1100px) and (max-height: 540px) {
        .side-tabs {
            display: none;
        }

        .side-body {
            padding: 12px 10px 0;
        }
    }

    @media (pointer: coarse) {
        form input,
        .notes textarea {
            font-size: 16px;
        }
    }
</style>
