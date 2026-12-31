<script lang="ts">
    import type { Snippet } from 'svelte';

    interface Props {
        title: string;
        summary: string;
        chapters: { id: string; title: string }[];
        children: Snippet;
        appearance?: 'docs';
    }

    let { title, summary, chapters, children, appearance }: Props = $props();

    let article: HTMLElement;
    let navigation: HTMLElement;
    let active = $state('');

    $effect(() => {
        const sections = chapters.map(({ id }) =>
            article.querySelector<HTMLElement>(`section#${CSS.escape(id)}`)
        );
        const observer = new ResizeObserver(trackSection);

        function trackSection() {
            const bottom = scrollY + innerHeight >= document.documentElement.scrollHeight - 2;
            const line = Math.min(360, innerHeight * 0.35);
            const current = sections.findLast(
                (section) => section && section.getBoundingClientRect().top <= line
            );
            const visible = bottom ? sections.at(-1) : (current ?? sections[0]);
            active = visible?.id ?? '';
        }

        observer.observe(article);
        window.addEventListener('scroll', trackSection, { passive: true });
        window.addEventListener('resize', trackSection);
        trackSection();

        return () => {
            observer.disconnect();
            window.removeEventListener('scroll', trackSection);
            window.removeEventListener('resize', trackSection);
        };
    });

    $effect(() => {
        const link = navigation.querySelector<HTMLAnchorElement>(`a[href="#${CSS.escape(active)}"]`);
        if (!link || navigation.scrollHeight <= navigation.clientHeight) {
            return;
        }

        const top = link.offsetTop;
        const bottom = top + link.offsetHeight;
        if (top < navigation.scrollTop) {
            navigation.scrollTop = top;
        } else if (bottom > navigation.scrollTop + navigation.clientHeight) {
            navigation.scrollTop = bottom - navigation.clientHeight;
        }
    });
</script>

<div class={['guide wrap', { docs: appearance === 'docs' }]}>
    <nav bind:this={navigation} aria-label="On this page">
        {#each chapters as chapter}
            <a href={'#' + chapter.id} aria-current={active === chapter.id ? 'location' : undefined}>
                {chapter.title}
            </a>
        {/each}
    </nav>
    <article bind:this={article}>
        <header>
            <h1>{title}</h1>
            <p>{summary}</p>
        </header>
        {@render children()}
    </article>
</div>

<style>
    .guide {
        display: grid;
        grid-template-columns: minmax(175px, 1fr) minmax(0, 760px) minmax(0, 0.4fr);
        gap: clamp(30px, 4vw, 64px);
        padding-block: clamp(42px, 5.6vw, 82px) 90px;
    }

    nav {
        position: sticky;
        top: 35px;
        align-self: start;
        display: grid;
        padding-top: 8px;
        max-height: calc(100dvh - 55px);
        overflow: auto;
        font: 550 14px/1.4 var(--body);
    }

    nav a {
        padding: 9px 16px;
        border-left: 2px solid var(--rule);
        color: var(--secondary);
        transition:
            color 150ms,
            background 150ms,
            border-color 150ms;
    }

    nav a:focus-visible {
        outline-offset: -3px;
    }

    nav a:hover {
        color: var(--ink);
    }

    nav a[aria-current] {
        border-color: var(--accent);
        color: var(--accent);
        background: var(--tint);
        font-weight: 700;
    }

    article {
        min-width: 0;
        color: var(--ink);
        font-size: clamp(15px, 1.15vw, 16px);
        overflow-wrap: anywhere;
    }

    header {
        margin-bottom: 36px;
    }

    h1 {
        color: var(--ink);
        font-size: clamp(31px, 3.95vw, 54px);
        letter-spacing: -0.045em;
        margin-bottom: 12px;
    }

    header p {
        color: var(--secondary);
        font-size: clamp(16px, 1.45vw, 19px);
        line-height: 1.4;
    }

    article :global(section) {
        padding: 36px 0 44px;
        border-top: 1px solid var(--rule);
        scroll-margin-top: 0;
    }

    article :global(h2) {
        margin-bottom: 20px;
        color: var(--ink);
        font-size: clamp(23px, 2.3vw, 32px);
    }

    article :global(h3) {
        margin: 27px 0 10px;
        font: 620 1.11em/1.25 var(--body);
        color: var(--ink);
        letter-spacing: -0.012em;
    }

    article :global(p + p),
    article :global(p + div),
    article :global(div + p),
    article :global(ol + p) {
        margin-top: 15px;
    }

    article :global(p code),
    article :global(li code) {
        font-size: 0.85em;
        color: var(--lavender);
    }

    article :global(kbd) {
        display: inline-block;
        padding: 2px 5px;
        color: var(--ink);
        background: var(--page);
        border: 1px solid var(--rule);
        border-bottom-width: 2px;
        border-radius: 5px;
        font-size: 0.77em;
        line-height: 1.35;
        text-align: center;
    }

    article :global(ol),
    article :global(ul) {
        padding-left: 1.3em;
    }

    article :global(li + li) {
        margin-top: 10px;
    }

    article :global(li::marker) {
        color: var(--accent);
        font-weight: 600;
    }

    article :global(a) {
        text-decoration: underline;
        text-decoration-thickness: 1px;
        text-underline-offset: 3px;
    }

    article :global(a:hover) {
        text-decoration: none;
        color: var(--ink);
    }

    .docs {
        --body: system-ui, sans-serif;
        --page: #181c20;
        --rule: #2b3238;
        --tint: #152a30;
        grid-template-columns: minmax(190px, 1fr) minmax(0, 720px) minmax(0, 0.4fr);
        padding-top: clamp(28px, 3vw, 46px);
    }

    .docs nav {
        gap: 2px;
        padding: 8px;
        border: 1px solid var(--rule);
        border-radius: 10px;
        background: #101315;
    }

    .docs nav a {
        padding: 8px 12px;
        border: 1px solid transparent;
        border-radius: 6px;
    }

    .docs nav a[aria-current] {
        border-color: #30616c;
        box-shadow: inset 2px 0 var(--accent);
        font-weight: 650;
    }

    .docs article {
        color: #ccd1d6;
        font: 400 17px/1.65 var(--body);
    }

    .docs article :global(p strong),
    .docs article :global(li strong) {
        color: var(--ink);
    }

    .docs header {
        margin-bottom: 24px;
    }

    .docs h1,
    .docs article :global(h2) {
        font-family: var(--body);
        font-weight: 700;
    }

    .docs h1 {
        margin-bottom: 8px;
        font-size: clamp(34px, 4vw, 48px);
    }

    .docs header p {
        line-height: 1.55;
    }

    .docs article :global(section) {
        padding-top: 26px;
    }

    .docs article :global(h2) {
        margin-bottom: 16px;
        font-size: clamp(25px, 2.5vw, 32px);
    }

    .docs article :global(h3) {
        margin-top: 26px;
        font: 650 1.16em/1.3 var(--body);
    }

    .docs article :global(h2 + h3) {
        margin-top: 0;
    }

    .docs article :global(p + ul),
    .docs article :global(p + ol),
    .docs article :global(ul + p) {
        margin-top: 12px;
    }

    .docs article :global(.command + .command) {
        margin-top: 10px;
    }

    .docs article :global(p code),
    .docs article :global(li code) {
        padding: 0.12em 0.35em;
        border-radius: 4px;
        background: var(--page);
        color: #e1e6eb;
        box-decoration-break: clone;
        -webkit-box-decoration-break: clone;
    }

    @media (max-width: 1100px) {
        .guide {
            grid-template-columns: minmax(170px, 1fr) minmax(0, 3fr);
        }
    }

    @media (max-width: 760px) {
        .guide {
            display: flex;
            flex-direction: column;
            gap: 0;
            padding-block: 30px 48px;
        }

        nav {
            position: static;
            display: flex;
            flex-wrap: wrap;
            padding: 0;
            gap: 2px 18px;
            margin-bottom: 26px;
            font-size: 16px;
            max-height: none;
        }

        nav a {
            padding: 6px 0;
            border: 0;
            color: var(--accent);
        }

        article :global(section) {
            padding-block: 30px;
        }

        .docs {
            padding-top: 22px;
        }

        .docs nav {
            gap: 2px 6px;
            margin-bottom: 24px;
            font-size: 14px;
        }

        .docs nav a {
            padding: 7px 8px;
            color: var(--secondary);
        }

        .docs nav a[aria-current] {
            color: var(--accent);
        }

        .docs article {
            font-size: 16px;
        }
    }
</style>
