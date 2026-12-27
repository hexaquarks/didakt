<script lang="ts">
    import { ArrowUpRight } from '@lucide/svelte';
    import Guide from '../../lib/components/Guide.svelte';
    import { doi, publishedPapers as papers } from '../../lib/playground/papers';
    import { repository } from '../../lib/site';

    const chapters = [
        { id: 'papers', title: 'Papers' },
        { id: 'artwork', title: 'Artwork' },
        { id: 'software', title: 'Fonts and software' }
    ];
</script>

<svelte:head>
    <title>Papers and credits — Didakt</title>
    <meta name="description" content="Sources, original papers and reuse terms for the Didakt playground." />
</svelte:head>

<Guide
    {chapters}
    title="Papers and credits"
    summary="Six studies of how crows, ravens and other birds solve problems."
>
    <section id="papers">
        <h2>Sample library</h2>
        <p>
            Only the six studies below are published papers. Entries marked “Sample” are fictional. Didakt
            generates their PDFs in your browser with <a
                href="https://github.com/Hopding/pdf-lib"
                target="_blank"
                rel="noreferrer"
            >
                pdf-lib
            </a>. Their authors, results and citations are invented.
        </p>
        <p>
            The authors published these papers in <em>PLOS ONE</em> under the
            <a
                href="https://journals.plos.org/plosone/s/licenses-and-copyright"
                target="_blank"
                rel="noreferrer"
            >
                Creative Commons Attribution license
            </a>. Each PDF includes its copyright notice. The two 2014 papers specify
            <a href="https://creativecommons.org/licenses/by/4.0/" target="_blank" rel="noreferrer">
                CC BY 4.0
            </a>.
        </p>
        <p>
            The <a href="/#playground">playground</a> uses the original PDFs and smaller previews of their pages.
            We added labels and results to figure 1 from Jelbert et al. (2014) under CC BY 4.0. We selected the
            subjects and citation links for this sample. The summaries and chat replies are our own descriptions
            of the studies.
        </p>

        {#each papers as paper}
            <div class="paper">
                <img
                    src={'/papers/covers/' + paper.id + '.webp'}
                    alt=""
                    loading="lazy"
                    width="84"
                    height="110"
                />
                <div>
                    <h3>{paper.title}</h3>
                    <p>
                        {paper.authors.join(', ')} ({paper.year}). <em>PLOS ONE</em>
                        {paper.issue}, e{Number(paper.id)}.
                    </p>
                    <div class="links">
                        <a href={'https://doi.org/' + doi(paper)} target="_blank" rel="noreferrer">
                            {doi(paper)}
                            <ArrowUpRight size={15} />
                        </a>
                        <a
                            href={'/papers/' + paper.id + '.pdf'}
                            target="_blank"
                            rel="noreferrer"
                            aria-label={'PDF of ' + paper.title}
                        >
                            PDF
                        </a>
                    </div>
                </div>
            </div>
        {/each}
    </section>

    <section id="artwork">
        <h2>Artwork</h2>
        <p>
            The landing page pairs the <a
                href={repository + '/tree/main/assets'}
                target="_blank"
                rel="noreferrer"
            >
                Didakt wordmark
            </a>
            with a
            <a
                href="https://commons.wikimedia.org/wiki/File:Natural_History,_Birds_-_Raven.jpg"
                target="_blank"
                rel="noreferrer"
            >
                public-domain illustration of a raven
            </a>
            from Philip Henry Gosse’s <em>Natural History, Birds</em> (1849). The website uses a smaller WebP copy.
        </p>
    </section>

    <section id="software">
        <h2>Fonts and software</h2>
        <p>
            The bundled JetBrains Mono uses the SIL Open Font License. The icons come from Lucide. Mozilla’s
            PDF.js renders the browser edition of the reader. The terminal app uses MuPDF tools.
        </p>
        <p>
            Didakt uses the MIT license. See the <a
                href="/credits/notices.txt"
                target="_blank"
                rel="noreferrer"
                data-sveltekit-reload
            >
                copyright and license notices
            </a> for the website and its dependencies.
        </p>
    </section>
</Guide>

<style>
    .paper {
        display: grid;
        grid-template-columns: 84px 1fr;
        gap: 26px;
        padding: 30px 0;
        border-bottom: 1px solid var(--rule);
    }

    .paper:last-child {
        border-bottom: none;
        padding-bottom: 0;
    }

    .paper h3 {
        margin: 0;
        font: 600 1.14em/1.3 var(--mono);
    }

    .paper p {
        margin: 10px 0;
        font-size: 17px;
        color: var(--secondary);
    }

    .links {
        display: flex;
        flex-wrap: wrap;
        gap: 8px 20px;
        font: 500 14px/1.5 var(--mono);
    }

    .links a {
        display: inline-flex;
        align-items: center;
        gap: 4px;
    }

    img {
        height: auto;
        border: 1px solid var(--rule);
        box-shadow: 0 2px 5px #15211f13;
    }

    @media (max-width: 520px) {
        .paper {
            display: block;
        }

        img {
            display: none;
        }
    }
</style>
