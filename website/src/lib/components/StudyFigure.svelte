<script lang="ts">
    import { useSession } from '../playground/workspace.svelte';

    let { openPage }: { openPage: (page: number) => void } = $props();
    const session = useSession();

    const experiments = [
        {
            letter: 'A',
            title: 'Water or sand',
            finding: 'The crows dropped 76% of their stones into the water and the rest into the sand.',
            page: 4
        },
        {
            letter: 'B',
            title: 'Sink or float',
            finding: 'The birds chose a sinking object 88% of the time.',
            page: 5
        },
        {
            letter: 'C',
            title: 'Solid or hollow',
            finding: 'Both objects sank. The birds chose the solid one 89% of the time.',
            page: 5
        },
        {
            letter: 'D',
            title: 'Narrow or wide',
            finding:
                'The narrow tube took two drops on average, the wide one seven. The birds showed no clear preference on the first drop.',
            page: 5
        },
        {
            letter: 'E',
            title: 'High or low water',
            finding: 'With too little water in the narrow tube, 87% of the drops went into the wide one.',
            page: 5
        },
        {
            letter: 'F',
            title: 'Hidden connection',
            finding:
                'Only one side tube raised the water in the middle. The crows picked it about half the time.',
            page: 5
        }
    ];

    let selected = $state(0);
    const experiment = $derived(experiments[selected]);
</script>

<figure>
    <div class="plate">
        <img
            src="/papers/experiments.jpg"
            width="1345"
            height="1266"
            loading="lazy"
            alt="Six setups for testing how crows use objects to raise a floating reward in a tube of water"
        />
        <fieldset disabled={!session.ready}>
            <legend class="sr-only">Water displacement experiments</legend>
            {#each experiments as entry, index}
                <label title={entry.title}>
                    <input
                        class="sr-only"
                        type="radio"
                        name="experiment"
                        aria-label={entry.letter + '. ' + entry.title}
                        bind:group={selected}
                        value={index}
                    />
                    <span>{entry.letter}</span>
                </label>
            {/each}
        </fieldset>
    </div>

    <figcaption>
        <p aria-live="polite" aria-atomic="true">
            <strong>{experiment.letter}. {experiment.title}.</strong>
            {experiment.finding}
            <button
                disabled={!session.ready}
                onclick={() => openPage(experiment.page)}
                aria-label={'Page ' + experiment.page + ', read the result'}
            >
                Page {experiment.page}
            </button>
        </p>
        <button disabled={!session.ready} onclick={() => openPage(4)} aria-label="Read figure 1 on page 4">
            Figure 1
        </button>
        from
        <a href="https://doi.org/10.1371/journal.pone.0092895" target="_blank" rel="noreferrer">
            Jelbert et al. (2014)
        </a>,
        <a href="https://creativecommons.org/licenses/by/4.0/" target="_blank" rel="noreferrer">CC BY 4.0</a>
    </figcaption>
</figure>

<style>
    figure {
        margin: 28px 0 0;
        max-width: 425px;
    }

    .plate {
        --plate-ink: #07445a;
        position: relative;
        isolation: isolate;
        background: var(--ink);
    }

    img {
        display: block;
        width: 100%;
        height: auto;
        mix-blend-mode: multiply;
    }

    fieldset {
        position: absolute;
        inset: 0;
        border: 0;
        padding: 0;
        margin: 0;
        display: grid;
        /* Match the printed dividers in the original figure. */
        grid-template-columns: 49.5% 1fr;
        grid-template-rows: 31.7% 33.9% 1fr;
    }

    label {
        position: relative;
        cursor: pointer;
    }

    label span {
        display: grid;
        place-items: center;
        position: absolute;
        top: 1.5%;
        left: 2%;
        width: 29px;
        height: 27px;
        font: 600 15px/1 var(--mono);
        background: var(--ink);
        color: var(--plate-ink);
    }

    input:checked + span::after {
        content: '';
        position: absolute;
        inset: 1px 0;
        border: 2px solid var(--plate-ink);
        border-radius: 47% 55% 50% 46%;
        transform: rotate(-14deg);
    }

    label:has(input:checked) {
        background: rgb(0 168 214 / 15%);
    }

    @media (hover: hover) {
        label:hover {
            box-shadow: inset 0 0 0 1px var(--plate-ink);
        }
    }

    label:has(input:focus-visible) {
        outline: 2px solid var(--plate-ink);
        outline-offset: -3px;
    }

    figcaption {
        margin-top: 16px;
        color: var(--secondary);
        font-size: 14px;
    }

    p {
        font-size: 16px;
        margin: 0 0 12px;
        line-height: 1.4;
    }

    strong {
        color: var(--ink);
        font-weight: 650;
    }

    button,
    a {
        display: inline;
        color: var(--accent);
        text-decoration: underline;
        text-underline-offset: 3px;
    }

    button,
    a {
        padding: 0;
        white-space: nowrap;
    }

    @media (max-width: 740px) {
        figure {
            max-width: 520px;
        }
    }
</style>
