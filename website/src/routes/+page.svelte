<script lang="ts">
    import { providers } from '../lib/playground/catalog';
    import { ArrowDown, ArrowRight, ExternalLink, Maximize2, Minimize2, RotateCcw } from '@lucide/svelte';
    import wordmark from '../../../docs/assets/didakt-dark.svg?no-inline';
    import { tick } from 'svelte';
    import { afterNavigate } from '$app/navigation';
    import Command from '../lib/components/Command.svelte';
    import StudyFigure from '../lib/components/StudyFigure.svelte';
    import { openingPaper } from '../lib/playground/papers';
    import Terminal from '../lib/playground/Terminal.svelte';
    import { useSession, Workspace } from '../lib/playground/workspace.svelte';
    import { brew, cargo, download, examples, type Example } from '../lib/site';

    const installMethods = [
        { name: 'Homebrew', note: 'macOS and Linux' },
        { name: 'Cargo', note: 'Requires Rust' },
        { name: 'Download', note: 'macOS, Linux, and Windows x64' }
    ];

    const session = useSession();
    let method = $state('Homebrew');
    let workspace = $derived(session.current);
    let terminal = $state<Terminal>()!;
    let playground: HTMLElement;

    afterNavigate(({ to }) => {
        if (to?.url.hash !== '#playground') {
            return;
        }
        const example = examples.find((name) => name === to.url.searchParams.get('demo'));
        if (example) {
            void start(example);
        }
    });

    async function start(action?: Example | number) {
        if (action === 'browse') {
            workspace.showCollection('Browse');
            workspace.browseProviders = [...providers];
            workspace.search = 'Jelbert';
            workspace.feedSort = 'Best match';
        } else if (action !== undefined) {
            workspace.openPaper(openingPaper.id);
            workspace.reading.drawer = undefined;
            workspace.goTo(typeof action === 'number' ? action : 4);

            if (action === 'sections') {
                workspace.reading.filter = '';
                // Let a previous drawer finish observing the jump before mounting this example.
                await tick();
                workspace.reading.drawer = 'Sections';
            } else if (action === 'citations') {
                workspace.showSide('Citations');
            } else if (action === 'notes') {
                workspace.showSide('Notes');
            }
        }

        await tick();
        playground.scrollIntoView({ block: 'start' });
        terminal.focusPane();
    }

    async function reset() {
        const fresh = new Workspace();
        fresh.expanded = workspace.expanded;
        session.current = fresh;
        await start();
    }
</script>

<svelte:head>
    <title>Didakt — Research papers in your terminal</title>
    <meta
        name="description"
        content="Search millions of papers across 10 providers, including arXiv and OpenAlex. Read PDFs, follow citations and take notes in your terminal. Try Didakt with six open-access studies."
    />
</svelte:head>

<section inert={workspace.expanded} class="wrap intro" aria-labelledby="intro-title">
    <div class="summary">
        <h1 id="intro-title">
            <span aria-hidden="true" class="prompt">❯</span>Research papers<br />
            <em>in your terminal<span aria-hidden="true" class="cursor"></span></em>
        </h1>
        <p>
            Search millions of papers across 10 providers, including arXiv and OpenAlex. Read PDFs, follow
            citations and keep your notes beside the paper.
        </p>
        <div class="start">
            <button class="button" disabled={!session.ready} onclick={() => start()}>
                Try the playground <ArrowDown size={18} />
            </button>
            <a class="text-link" href="#walkthrough">Walkthrough <ArrowDown size={16} /></a>
        </div>
    </div>
    <svg class="raven" viewBox="-6 42 408 408" aria-hidden="true">
        <!-- Match the eye in didakt-dark.svg after its translate and scale. -->
        <mask id="hero-raven-eye-cutout">
            <rect width="1976" height="460" fill="white" />
            <circle cx="188.76" cy="277.96" r="10" fill="black" />
        </mask>
        <image href={wordmark} width="1976" height="460" />
        <circle class="raven-eye" cx="188.76" cy="277.96" r="8.36" fill="#00efb5" />
    </svg>
</section>

<section
    class={['wrap', 'playground', { expanded: workspace.expanded }]}
    id="playground"
    inert={!session.ready}
    aria-label="Playground"
    bind:this={playground}
>
    <div class="demo-heading">
        <h2>Playground</h2>
        <div class="tools">
            <button
                aria-label="Reset playground"
                title="Reset playground"
                onclick={() => (workspace.dialog = 'reset')}
            >
                <RotateCcw size={16} /> <span>Reset</span>
            </button>
            <button
                aria-label={workspace.expanded ? 'Exit expanded view' : 'Expand playground'}
                title={workspace.expanded ? 'Exit expanded view' : 'Expand playground'}
                onclick={() => (workspace.expanded = !workspace.expanded)}
            >
                {#if workspace.expanded}
                    <Minimize2 size={17} /> <span>Restore</span>
                {:else}
                    <Maximize2 size={17} /> <span>Expand</span>
                {/if}
            </button>
        </div>
    </div>
    {#key workspace}
        <Terminal {workspace} onreset={reset} bind:this={terminal} />
    {/key}
    {#if !workspace.expanded}
        <p class="disclosure">Sample library with scripted chat. Reloading clears edits.</p>
    {/if}
</section>

<div class="wrap below" inert={workspace.expanded}>
    <section id="install" aria-labelledby="install-title">
        <h2 id="install-title">Install Didakt</h2>
        <div class="methods">
            <div class="choices" role="group" aria-label="Installation method">
                {#each installMethods as { name }}
                    <button
                        disabled={!session.ready}
                        aria-pressed={method === name}
                        onclick={() => (method = name)}
                    >
                        {name}
                    </button>
                {/each}
            </div>
            <div class="install-content">
                {#if method === 'Download'}
                    <a class="button" href={download} target="_blank" rel="noreferrer">
                        Download
                        <ExternalLink size={16} />
                    </a>
                {:else}
                    {#key method}
                        <Command command={method === 'Homebrew' ? brew : cargo} />
                    {/key}
                {/if}
            </div>
            <div class="install-footer">
                {#each installMethods as { name, note }}
                    <span class={['install-note', { current: method === name }]}>{note}</span>
                {/each}
                <a class="text-link" href="/docs/#install">Installation guide <ArrowRight size={16} /></a>
            </div>
        </div>
    </section>

    <section class="paths" id="walkthrough" aria-labelledby="paths-title">
        <div class="experiment">
            <h2 id="paths-title">Playground walkthrough</h2>
            <p>Can crows solve Aesop’s puzzle? Compare two experiments.</p>
            <StudyFigure openPage={start} />
        </div>
        <div class="descriptions">
            <article>
                <h3>Find a study</h3>
                <p>Which tube did the crows drop stones into?</p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('browse')}>
                    Find Jelbert’s papers <ArrowRight size={18} />
                </button>
            </article>
            <article>
                <h3>Follow a citation</h3>
                <p>Find Logan’s follow-up under “Cited by”.</p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('citations')}>
                    Explore citations <ArrowRight size={18} />
                </button>
            </article>
            <article>
                <h3>Compare the results</h3>
                <p>Link a note about the differences to the results page.</p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('notes')}>
                    Open paper notes <ArrowRight size={18} />
                </button>
            </article>
        </div>
    </section>
</div>

<style>
    .intro {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: clamp(48px, 4.5vw, 72px) 0 clamp(56px, 5vw, 80px);
    }

    h1 {
        font-size: clamp(41px, 4.55vw, 65px);
        line-height: 1.12;
        font-weight: 680;
        letter-spacing: -0.04em;
    }

    .prompt {
        display: inline-block;
        color: var(--accent);
        font-size: 0.81em;
        margin-right: 0.34em;
        user-select: none;
    }

    .cursor {
        display: inline-block;
        background: currentColor;
        width: 0.5em;
        height: 0.95em;
        margin-left: 0.11em;
        vertical-align: -0.115em;
    }

    @media (prefers-reduced-motion: no-preference) {
        .cursor {
            animation: blink 1.1s step-end infinite;
        }

        .start:has(.button:hover) :global(svg) {
            transition: transform 150ms ease;
        }

        .start .button:hover :global(svg) {
            transform: translateY(2px);
        }
    }

    @keyframes blink {
        50% {
            opacity: 0;
        }
    }

    em {
        white-space: nowrap;
        font-weight: 540;
        font-style: normal;
        color: var(--accent);
    }

    .summary {
        flex: 1;
    }

    .summary p {
        max-width: 590px;
        margin: 24px 0 32px;
        font-size: clamp(15px, 1.23vw, 18px);
        line-height: 1.58;
        color: var(--secondary);
    }

    .start {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 28px;
    }

    .raven {
        width: 26%;
        max-width: 310px;
        margin: 0 7% 0 2%;
        overflow: hidden;
    }

    .raven-eye {
        display: none;
    }

    @media (prefers-reduced-motion: no-preference) {
        .raven image {
            mask: url('#hero-raven-eye-cutout');
        }

        .raven-eye {
            display: block;
            transform-box: fill-box;
            transform-origin: center;
            animation: raven-eye-motion 5s ease-in-out infinite;
        }
    }

    @keyframes raven-eye-motion {
        0%,
        10%,
        27%,
        34%,
        51%,
        60%,
        65%,
        100% {
            transform: none;
        }

        14%,
        23% {
            transform: translateX(-10px);
        }

        38%,
        47% {
            transform: translateX(11px);
        }

        62% {
            transform: scaleY(0);
        }
    }

    .playground {
        display: flex;
        flex-direction: column;
        scroll-margin-top: 6px;
    }

    .demo-heading,
    .tools,
    .tools button {
        display: flex;
        align-items: center;
    }

    .demo-heading {
        flex: none;
        gap: 16px;
        margin-bottom: 16px;
    }

    .demo-heading h2 {
        font-size: 24px;
        letter-spacing: -0.03em;
    }

    .disclosure {
        margin-top: 12px;
        font-size: 13px;
        color: var(--muted);
    }

    .tools {
        margin-left: auto;
        gap: 9px;
    }

    .tools button {
        min-height: 40px;
        gap: 8px;
        padding: 0 10px;
        border-radius: 6px;
        font-size: 14px;
        font-weight: 550;
    }

    .tools button:hover {
        color: var(--accent);
        background: var(--tint);
    }

    .expanded {
        position: fixed;
        z-index: 25;
        inset: 0;
        width: 100%;
        height: 100dvh;
        background: black;
    }

    .expanded .demo-heading {
        margin: 0;
        padding: 4px 14px;
        background: var(--paper);
    }

    .expanded h2 {
        font-size: 24px;
    }

    :global(body:has(.expanded)) {
        overflow: hidden;
    }

    .below {
        margin-top: clamp(48px, 5vw, 80px);
    }

    .below section {
        display: grid;
        grid-template-columns: minmax(0, 1fr) minmax(0, 1.1fr);
        gap: 50px;
        padding: clamp(54px, 6vw, 92px) 0;
        border-top: 1px solid var(--rule);
    }

    .below h2 {
        font-size: clamp(29px, 3.1vw, 45px);
        line-height: 1.12;
    }

    h3 {
        font-size: 25px;
    }

    .below p {
        max-width: 56ch;
        margin: 10px 0;
        color: var(--secondary);
        font-size: 16px;
    }

    article {
        position: relative;
        padding-left: 34px;
    }

    article:not(:last-child) {
        padding-bottom: clamp(36px, 5vw, 68px);
    }

    article:not(:last-child)::before {
        content: '';
        position: absolute;
        left: 6px;
        top: 15px;
        height: 100%;
        width: 1px;
        background: var(--rule);
    }

    article::after {
        content: '';
        position: absolute;
        left: 2px;
        top: 11px;
        width: 9px;
        height: 9px;
        border-radius: 50%;
        background: var(--accent);
        box-shadow: 0 0 0 5px var(--paper);
        transition: transform 160ms ease;
    }

    article:is(:hover, :focus-within)::after {
        transform: scale(1.4);
    }

    .methods {
        position: relative;
        min-width: 0;
        border: 1px solid var(--rule);
        border-radius: 8px;
        background: var(--page);
    }

    .choices {
        display: flex;
        border-bottom: 1px solid var(--rule);
        border-radius: 7px 7px 0 0;
        background: var(--paper);
    }

    .choices button {
        min-height: 44px;
        padding-inline: clamp(10px, 2vw, 20px);
        margin-bottom: -1px;
        border-top: 2px solid transparent;
        border-right: 1px solid var(--rule);
        border-bottom: 1px solid var(--rule);
        font-size: clamp(13px, 3.5vw, 15px);
        color: var(--secondary);
    }

    .choices button:first-child {
        border-top-left-radius: 7px;
    }

    .choices button:focus-visible {
        outline-offset: -4px;
    }

    .choices button:hover {
        color: var(--ink);
    }

    .choices button[aria-pressed='true'] {
        border-top-color: var(--accent);
        border-bottom-color: var(--page);
        background: var(--page);
        color: var(--accent);
    }

    .install-content {
        display: grid;
        align-items: center;
        min-height: 68px;
        padding: 4px 6px;
        border-bottom: 1px solid var(--rule);
    }

    .install-content :global(.command) {
        border: 0;
    }

    .install-content :global(.copy) {
        position: static;
    }

    /* Keep copy feedback clear of every control in the panel. */
    .install-content :global(.copy [role='status']) {
        right: 6px;
        bottom: calc(100% + 4px);
        pointer-events: none;
    }

    .install-content .button {
        justify-self: start;
        min-height: 44px;
        margin-inline: 12px;
    }

    .install-footer {
        display: grid;
        grid-template-columns: minmax(0, 1fr) auto;
        align-items: center;
        column-gap: 12px;
        padding-inline: clamp(10px, 2vw, 16px);
        border-radius: 0 0 7px 7px;
        background: var(--paper);
        color: var(--secondary);
        font-size: 13px;
    }

    /* Size the footer for the longest note so switching methods keeps the guide in place. */
    .install-note {
        grid-area: 1 / 1;
        padding-block: 6px;
        visibility: hidden;
    }

    .install-note.current {
        visibility: visible;
    }

    .install-footer .text-link {
        grid-area: 1 / 2;
        min-height: 44px;
        color: inherit;
    }

    .install-footer .text-link:hover {
        color: var(--accent);
    }

    .experiment p {
        margin-top: 20px;
    }

    @media (min-width: 960px) and (max-height: 850px) {
        .intro {
            padding-block: 44px 56px;
        }

        h1 {
            font-size: clamp(41px, min(4.55vw, 8vh), 64px);
        }

        .raven {
            max-width: 32vh;
        }

        .summary p {
            margin: 20px 0 28px;
            font-size: 16px;
        }
    }

    @media (max-width: 1110px) {
        .summary p {
            max-width: 450px;
        }

        .raven {
            margin-right: 0;
        }
    }

    @media (max-width: 900px) {
        .below section {
            gap: 32px;
        }

        #install {
            grid-template-columns: 1fr;
        }

        .below p {
            font-size: 18px;
        }

        h3 {
            font-size: 28px;
        }

        article {
            padding-left: 26px;
        }
    }

    @media (max-width: 740px) {
        .intro {
            display: grid;
            grid-template-columns: minmax(0, 1fr) 31%;
            column-gap: 4%;
            padding-block: 36px 48px;
        }

        .summary {
            display: contents;
        }

        h1 {
            font-size: clamp(20px, 5.6vw, 40px);
            padding-top: 6px;
        }

        .summary p {
            grid-column: 1;
            margin: 18px 0 24px;
            font-size: clamp(14px, 3.3vw, 16px);
            line-height: 1.5;
            text-wrap: pretty;
        }

        .raven {
            grid-column: 2;
            grid-row: 1 / span 2;
            margin: 0;
            width: 100%;
        }

        .start {
            grid-column: 1 / -1;
            gap: 16px;
        }

        .playground {
            width: calc(100% - 16px);
        }

        .demo-heading {
            padding-inline: calc(var(--edge) - 8px);
            margin-bottom: 12px;
        }

        .disclosure {
            padding-inline: calc(var(--edge) - 8px);
        }

        .tools {
            gap: 2px;
        }

        .tools button {
            min-width: 40px;
            justify-content: center;
        }

        .expanded {
            width: 100%;
        }

        .below .paths {
            grid-template-columns: 1fr;
        }
    }

    @media (max-width: 560px) {
        .choices button {
            flex: 1;
        }

        .choices button:last-child {
            border-right: 0;
            border-top-right-radius: 7px;
        }

        .tools span {
            display: none;
        }

        .tools :global(svg) {
            width: 18px;
        }

        .start {
            gap: 12px;
        }

        .start .button {
            padding-inline: 12px;
        }

        .start a {
            font-size: 14px;
            min-height: 44px;
        }
    }

    @media (max-width: 370px) {
        .start {
            gap: 8px;
        }

        .start a,
        .start .button {
            font-size: 13px;
        }

        .start :global(svg) {
            display: none;
        }

        .start .button {
            padding-inline: 10px;
        }
    }

    @media (max-width: 499px) {
        h1 {
            grid-column: 1 / -1;
            font-size: clamp(24px, 8.45vw, 42px);
        }

        .raven {
            grid-row: 2;
        }
    }

    @media (max-height: 540px) and (orientation: landscape) {
        .expanded .demo-heading {
            padding: 0 14px;
        }

        .expanded .tools button {
            min-height: 34px;
        }
    }
</style>
