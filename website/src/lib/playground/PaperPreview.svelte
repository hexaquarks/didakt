<script lang="ts">
    import type { Paper } from './papers';
    import { Image } from '@lucide/svelte';
    let { paper }: { paper: Paper } = $props();
</script>

<div class="preview">
    <div class="heading"><Image size={15} /> Preview</div>
    {#if paper.sample}
        <div class="cover" aria-hidden="true">
            <small>DIDAKT / FICTIONAL SAMPLE</small>
            <b>{paper.title}</b>
            <em>{paper.authors.join(' and ')}</em>
            <strong>Abstract</strong>
            {paper.summary}
            <strong>Methods</strong>
            Two readers screened a simulated collection of reports on {paper.sample.topic}.
        </div>
    {:else}
        <img src={'/papers/covers/' + paper.id + '.webp'} alt="" width="200" height="258" />
    {/if}
    <div class="caption">{paper.title}</div>
    <div class="muted">{paper.sample ? 'Fictional sample' : paper.summary}</div>
</div>

<style>
    .preview {
        height: 100%;
        overflow: auto;
        scrollbar-width: thin;
        overflow-wrap: anywhere;
    }
    .heading {
        display: flex;
        align-items: center;
        gap: 0.4ch;
        font-weight: 600;
        margin-bottom: 1em;
    }
    img,
    .cover {
        display: block;
        width: 86%;
        margin: 0 auto 2.2em;
        height: auto;
    }
    .cover {
        aspect-ratio: 612/791;
        background: white;
        color: #182932;
        padding: 8%;
        font:
            clamp(5px, 0.6cqw, 10px)/1.45 Georgia,
            serif;
        overflow: hidden;
    }
    b,
    em,
    strong,
    small {
        display: block;
        margin-bottom: 1.6em;
    }
    b {
        font-size: 1.55em;
        line-height: 1.1;
    }
    strong,
    small {
        color: #085b62;
    }
    strong {
        margin: 1.5em 0 0.45em;
        font-size: 1.15em;
    }
    small {
        border-bottom: 1px solid;
        padding-bottom: 0.5em;
    }
    .caption,
    .muted {
        display: -webkit-box;
        -webkit-box-orient: vertical;
        -webkit-line-clamp: 3;
        line-clamp: 3;
        overflow: hidden;
    }
</style>
