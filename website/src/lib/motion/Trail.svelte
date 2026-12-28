<script lang="ts">
    import Fold from './Fold.svelte';

    let { mode }: { mode: string } = $props();
    let rail: HTMLElement;
    let guide: HTMLElement;
    let active = $state(0);
    let positions = $state<number[]>([]);

    $effect(() => {
        const steps = Array.from(rail.parentElement!.querySelectorAll('article'));
        const headings = steps.map((step) => step.querySelector('h3')!);
        const reduced = matchMedia('(prefers-reduced-motion: reduce)');
        const hover = matchMedia('(hover: hover)');
        const events = new AbortController();
        const { signal } = events;
        let target = -1;
        let position = 0;
        let frame = 0;

        function place(distance: number, travel: number) {
            const arc = Math.sin(travel * Math.PI);
            rail.style.setProperty('--travel', distance + 'px');
            guide.style.transform = `translate(${-arc * 12}px, ${distance}px) scaleX(-1)`;
        }

        function move(index: number, immediate = false) {
            if (positions[index] === undefined || (!immediate && target === index)) {
                return;
            }
            target = index;
            active = index;
            steps.forEach((step, i) => step.classList.toggle('current', index === i));
            cancelAnimationFrame(frame);
            const start = performance.now();
            const origin = position;
            const end = positions[index];

            function update(time: number) {
                const t = Math.max(0, Math.min(1, (time - start) / 430));
                position = origin + (end - origin) * t * t * (3 - 2 * t);
                place(position, t);
                if (t < 1) {
                    frame = requestAnimationFrame(update);
                }
            }

            if (immediate || reduced.matches) {
                position = end;
                place(position, 0);
            } else {
                frame = requestAnimationFrame(update);
            }
        }

        function follow(immediate = false) {
            if (!positions.length) {
                return;
            }
            const top = rail.getBoundingClientRect().top;
            // Make the last stop reachable even on a display taller than the tour.
            const remaining = document.documentElement.scrollHeight - innerHeight - scrollY;
            const focus = Math.max(innerHeight * 0.42 - top, positions[positions.length - 1] - remaining);
            const index = positions.findLastIndex((y, i) => i === 0 || focus >= (y + positions[i - 1]) / 2);
            move(index, immediate);
        }

        function measure() {
            const top = rail.getBoundingClientRect().top;
            positions = headings.map((heading) => {
                const box = heading.getBoundingClientRect();
                return box.top + box.height / 2 - top;
            });
            follow(true);
        }

        const observer = new ResizeObserver(measure);
        steps.forEach((step, index) => {
            observer.observe(step);
            step.addEventListener(
                'pointermove',
                (event) => {
                    if (hover.matches && event.pointerType === 'mouse') {
                        move(index);
                    }
                },
                { signal }
            );
            step.addEventListener('focusin', () => move(index), { signal });
            step.addEventListener('pointerdown', () => move(index), { signal });
        });
        window.addEventListener('scroll', () => follow(), { passive: true, signal });
        reduced.addEventListener('change', measure, { signal });

        return () => {
            observer.disconnect();
            cancelAnimationFrame(frame);
            events.abort();
            steps.forEach((step) => step.classList.remove('current'));
        };
    });
</script>

<div
    class="rail"
    aria-hidden="true"
    bind:this={rail}
    style:--start={positions[0] + 'px'}
    style:--end={positions.at(-1) + 'px'}
>
    {#each positions as pos, i}
        <span class={{ visited: i <= active }} style:top={pos + 'px'}></span>
    {/each}
    <div class="marker" bind:this={guide}><Fold {mode} /></div>
</div>

<style>
    .rail {
        position: absolute;
        top: 0;
        left: 32px;
        bottom: 0;
        pointer-events: none;
        --size: 64px;
    }
    .rail::before,
    .rail::after {
        content: '';
        position: absolute;
        top: var(--start);
        width: 1px;
        background: var(--rule);
        height: calc(var(--end) - var(--start));
    }
    .rail::after {
        height: calc(var(--travel) - var(--start));
        background: var(--accent);
    }
    span {
        position: absolute;
        width: 7px;
        height: 7px;
        background: var(--rule);
        transform: translate(-3px, -3px);
    }
    .visited {
        background: var(--accent);
    }
    .marker {
        position: absolute;
        left: calc(var(--size) / -2);
        width: var(--size);
        background: var(--paper);
        z-index: 1;
        top: calc(var(--size) * -0.4);
    }
    @media (max-width: 960px) {
        .rail {
            left: 19px;
            --size: 44px;
        }
    }
</style>
