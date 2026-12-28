<script lang="ts">
    import { doi, publishedPapers as papers } from '../../lib/playground/papers';
</script>

<svelte:head>
    <title>Credits — Didakt</title>
</svelte:head>

<article class="wrap">
    <h1>Credits</h1>
    <p id="artwork">
        <a
            href="https://commons.wikimedia.org/wiki/File:Natural_History,_Birds_-_Raven.jpg"
            target="_blank"
            rel="noreferrer"
        >
            Raven engraving
        </a>
        by Philip Henry Gosse, 1849. Public domain.
    </p>
    <p>
        Walkthrough adapted from
        <a href="https://doi.org/10.1371/journal.pone.0092895" target="_blank" rel="noreferrer">
            Jelbert et al. (2014), figure 1
        </a>
        with added labels and results.
        <a href="https://creativecommons.org/licenses/by/4.0/" target="_blank" rel="noreferrer">CC BY 4.0</a>
    </p>
    <p id="software">
        <a href="/credits/notices.txt" target="_blank" rel="noreferrer" data-sveltekit-reload>
            Font and software licenses
        </a>
    </p>
    <details id="papers">
        <summary>Playground papers</summary>
        <p>
            Published in <em>PLOS ONE</em> under
            <a
                href="https://journals.plos.org/plosone/s/licenses-and-copyright"
                target="_blank"
                rel="noreferrer"
            >
                CC BY
            </a>. Entries marked “Sample” are fictional.
        </p>
        {#each papers as paper}
            <div>
                <a href={'https://doi.org/' + doi(paper)} target="_blank" rel="noreferrer">{paper.title}</a>
                <small>{paper.authors.join(', ')} ({paper.year})</small>
                <a
                    href={'/papers/' + paper.id + '.pdf'}
                    target="_blank"
                    rel="noreferrer"
                    aria-label={'PDF of ' + paper.title}
                >
                    PDF
                </a>
            </div>
        {/each}
    </details>
</article>

<style>
    article {
        max-width: 720px;
        padding-block: clamp(48px, 7vw, 104px);
        line-height: 1.6;
        color: var(--secondary);
    }
    h1 {
        color: var(--ink);
        font-size: clamp(32px, 4vw, 52px);
    }
    p {
        margin-top: 18px;
    }
    a {
        text-decoration: underline;
        text-underline-offset: 3px;
    }
    a:hover {
        color: var(--accent);
    }
    details {
        margin-top: 32px;
        border-top: 1px solid var(--rule);
    }
    summary {
        cursor: pointer;
        padding-block: 16px;
        color: var(--ink);
    }
    details p {
        margin: 0 0 16px;
    }
    div {
        display: grid;
        grid-template-columns: 1fr auto;
        gap: 6px 20px;
        padding-block: 16px;
        border-top: 1px solid var(--rule);
    }
    small {
        grid-column: 1;
    }
    div a:last-child {
        grid-area: 1 / 2;
        color: var(--accent);
    }
</style>
