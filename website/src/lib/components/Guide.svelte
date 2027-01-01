<script lang="ts">
    import type { Snippet } from 'svelte';

    interface Props {
        title: string;
        summary: string;
        chapters: { id: string; title: string; group?: string }[];
        children: Snippet;
    }

    let { title, summary, chapters, children }: Props = $props();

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

<div class="guide">
    <nav bind:this={navigation} aria-label="On this page">
        {#if chapters.length && !chapters[0].group}
            <span>On this page</span>
        {/if}
        {#each chapters as chapter}
            {#if chapter.group}
                <span>{chapter.group}</span>
            {/if}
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
    :global(html:has(.guide)) {
        --page: #1d2228;
        --rule: #2c3239;
        --ink: #f0f4f7;
        --secondary: #b8c3ce;
        --tint: #143139;
    }

    :global(body:has(.guide) .masthead.wrap) {
        width: 100%;
        padding: 12px clamp(20px, 3vw, 56px);
    }

    :global(body:has(.guide) .masthead .brand img) {
        width: clamp(132px, 13vw, 170px);
    }

    .guide {
        --body: system-ui, sans-serif;
        display: grid;
        grid-template-columns: clamp(250px, 23vw, 340px) minmax(0, 1fr);
    }

    nav {
        position: sticky;
        top: 18px;
        align-self: start;
        display: grid;
        max-height: calc(100dvh - 36px);
        padding: 32px clamp(20px, 2.2vw, 38px);
        overflow: auto;
        font: 450 15px/1.4 var(--body);
    }

    nav span {
        margin: 28px 0 10px;
        font: 600 12px/1.5 var(--mono);
        letter-spacing: 0.11em;
        text-transform: uppercase;
        color: #97a7b6;
    }

    nav span:first-child {
        margin-top: 0;
    }

    nav a {
        padding: 7px 12px;
        border-left: 1px solid var(--rule);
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
        box-shadow: inset 2px 0 var(--accent);
        font-weight: 600;
    }

    article {
        min-width: 0;
        padding: 40px clamp(32px, 6vw, 112px) 80px;
        border-left: 1px solid var(--rule);
        color: #c3cdd7;
        font: 400 18px/1.7 var(--body);
        overflow-wrap: anywhere;
    }

    article > :global(*) {
        max-width: 780px;
    }

    header {
        margin-bottom: 32px;
    }

    h1,
    article :global(h2),
    article :global(h3) {
        font-family: var(--body);
        color: var(--ink);
    }

    h1 {
        margin-bottom: 10px;
        font-size: clamp(38px, 4vw, 54px);
        letter-spacing: -0.04em;
    }

    header p {
        color: var(--secondary);
        font-size: 1.1em;
        line-height: 1.5;
    }

    article :global(section) {
        padding-block: 32px 52px;
        border-top: 1px solid var(--rule);
        scroll-margin-top: 0;
    }

    article :global(h2) {
        margin-bottom: 22px;
        font-size: clamp(29px, 2.6vw, 36px);
    }

    article :global(h3) {
        margin: 36px 0 14px;
        font: 620 1.28em/1.35 var(--body);
        letter-spacing: -0.012em;
    }

    article :global(h2 + h3) {
        margin-top: 0;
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
        padding: 0.12em 0.35em;
        border-radius: 4px;
        background: var(--page);
        color: #e0e6eb;
        -webkit-box-decoration-break: clone;
        box-decoration-break: clone;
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

    @media (max-width: 760px) {
        .guide {
            display: block;
        }

        nav {
            position: static;
            display: flex;
            flex-wrap: wrap;
            gap: 2px 6px;
            padding: 16px var(--edge);
            max-height: none;
            border-bottom: 1px solid var(--rule);
            font-size: 14px;
        }

        nav span {
            display: none;
        }

        nav a {
            padding: 7px 8px;
            border: 0;
        }

        article {
            padding: 26px var(--edge) 48px;
            border: 0;
            font-size: 16px;
        }
    }
</style>
