<script lang="ts">
    import { Bell } from '@lucide/svelte';
    import { tick } from 'svelte';
    import type { Paper } from './papers';
    import { includesSubject } from './catalog';
    import { useWorkspace } from './workspace.svelte';
    import PaperPreview from './PaperPreview.svelte';
    import inboxArt from '../../../../app/assets/empty/inbox.png';
    const w = useWorkspace();
    interface Row {
        date: string;
        paper?: Paper;
        count: number;
        unread: number;
    }
    let list: HTMLDivElement;
    let jump: HTMLSelectElement;
    let subject = $state('');
    let day = $state('');
    let preview = $state(false);
    let folded = $state<string[]>([]);
    const invitation = $derived(!w.following.length && !subject && !w.unreadOnly);
    const groups = $derived.by(() => {
        const groups = new Map<string, Paper[]>();
        for (const { paper, date } of w.arrivals) {
            if (subject && !includesSubject(subject, paper.subjects)) continue;
            if (w.unreadOnly && w.readIds.includes(paper.id)) continue;
            const papers = groups.get(date) ?? [];
            papers.push(paper);
            groups.set(date, papers);
        }
        return groups;
    });
    const dates = $derived([...groups.keys()]);
    const rows = $derived.by(() => {
        const result: Row[] = [];
        for (const [date, papers] of groups) {
            const unread = papers.filter((p) => !w.readIds.includes(p.id)).length;
            const group = { date, count: papers.length, unread };
            result.push(group);
            if (folded.includes(date)) continue;
            for (const paper of papers) {
                result.push({ ...group, paper });
            }
        }
        return result;
    });
    const selected = $derived(
        rows.find((row) => (day ? !row.paper && row.date === day : row.paper?.id === w.selectedId)) ??
            rows.find((row) => row.paper) ??
            rows[0]
    );
    const paper = $derived(selected?.paper);

    function label(date: string) {
        return new Date(date + 'T12:00:00Z').toLocaleDateString('en-US', {
            weekday: 'short',
            month: 'short',
            day: 'numeric',
            timeZone: 'UTC'
        });
    }

    function choose(row?: Row) {
        day = row && !row.paper ? row.date : '';
        if (row?.paper) w.selectedId = row.paper.id;
        w.focus('main');
        tick().then(() => list.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' }));
    }

    function toggle(row: Row) {
        const date = row.date;
        if (folded.includes(date)) folded = folded.filter((d) => d !== date);
        else folded.push(date);
        choose(row);
    }

    export function hasActiveFilter() {
        return preview || w.unreadOnly || !!subject;
    }
    export function key(key: string) {
        const index = rows.indexOf(selected);
        switch (key) {
            case 'ArrowDown':
            case 'j':
                choose(rows[Math.min(rows.length - 1, index + 1)]);
                break;
            case 'ArrowUp':
            case 'k':
                choose(rows[Math.max(0, index - 1)]);
                break;
            case 'Home':
                choose(rows[0]);
                break;
            case 'End':
                choose(rows.at(-1));
                break;
            case 'Enter':
                if (invitation) {
                    w.showCollection('Browse');
                } else if (paper) {
                    w.openPaper(paper.id);
                } else if (selected) {
                    toggle(selected);
                }
                break;
            case 'm':
                if (paper) {
                    w.toggleRead(paper.id);
                    if (w.unreadOnly) choose(selected);
                }
                break;
            case 'a':
                if (paper) w.actionFor(paper.id);
                break;
            case 'b':
                w.showCollection('Browse');
                break;
            case 'y':
                if (paper) w.actionFor(paper.id, 'cite');
                break;
            case 'u':
                w.dialog = 'providers';
                break;
            case 'f':
                w.unreadOnly = !w.unreadOnly;
                if (
                    !rows.some((row) => row.paper?.id === w.selectedId) ||
                    !list.contains(document.activeElement)
                )
                    choose(selected);
                break;
            case 's':
                subject = w.following[w.following.indexOf(subject) + 1] ?? '';
                choose(selected);
                break;
            case 'g':
                jump.focus();
                break;
            case 'r':
                w.status = 'Sample library up to date';
                break;
            case 'p':
                preview = !preview;
                break;
            case 'Escape':
                if (preview) preview = false;
                else if (hasActiveFilter()) {
                    subject = '';
                    w.unreadOnly = false;
                    choose(selected);
                } else w.focus('tree');
                break;
            default:
                return false;
        }
        return true;
    }
</script>

<div class="shelf">
    <div class="shelf-title">
        <Bell size={15} fill="currentColor" /> What’s new
        <button onclick={() => key('u')}><kbd>u</kbd><span class="choice">{w.providerLabel} ▾</span></button>
    </div>
    <div class="shelf-filters">
        <button onclick={() => key('f')}><kbd>f</kbd> {w.unreadOnly ? 'Unread only' : 'All updates'}</button>
        <label>
            <kbd>s</kbd><select
                aria-label="Filter updates by subject"
                class="choice"
                bind:value={subject}
                onchange={() => choose(selected)}
            >
                <option value="">All subjects</option>{#each w.following as code}<option>
                        {code}
                    </option>{/each}
            </select>
        </label>
        <label>
            <kbd>g</kbd><select
                bind:this={jump}
                aria-label="Jump to date"
                onchange={(e) => {
                    choose(rows.find((row) => row.date === e.currentTarget.value));
                    e.currentTarget.value = '';
                }}
            >
                <option value="">Jump to date</option>
                {#each dates as date}<option value={date}>{label(date)}</option>{/each}
            </select>
        </label>
        <button onclick={() => key('r')}><kbd>r</kbd> Refresh</button>
        <span class="muted">
            {w.following.length || 'No'} starred {w.following.length === 1 ? 'subject' : 'subjects'}
        </span>
    </div>
    <div class={['feed', { preview, invitation }]}>
        <div class="updates" bind:this={list}>
            {#each rows as row (row.paper?.id ?? row.date)}
                {const item = $derived(row.paper)}
                {#if !item}
                    <button
                        class="day"
                        aria-current={selected === row ? 'true' : undefined}
                        aria-expanded={!folded.includes(row.date)}
                        onclick={() => toggle(row)}
                    >
                        <span class="accent">{folded.includes(row.date) ? '▶' : '▼'}</span>
                        {label(row.date)}
                        <span class={{ unread: row.unread > 0 }}>
                            {row.unread
                                ? row.unread + ' unread'
                                : row.count + (row.count === 1 ? ' paper' : ' papers')}
                        </span>
                    </button>
                {:else}
                    <div class="result" aria-current={selected === row ? 'true' : undefined}>
                        <button
                            class="open-paper"
                            onfocus={() => {
                                day = '';
                                w.selectedId = item.id;
                            }}
                            onclick={() => choose(row)}
                            ondblclick={() => w.openPaper(item.id)}
                            onkeydown={(e) => {
                                if (e.key === 'Enter') {
                                    e.preventDefault();
                                    w.openPaper(item.id);
                                }
                            }}
                        >
                            <span class="flag unread">{w.readIds.includes(item.id) ? '' : '•'}</span>
                            <span class="name title-text">{item.sample ? 'Sample  ' : ''}{item.title}</span>
                            <span class="metadata">
                                <span class="accent">{item.subjects[0]}</span>
                                <span class="author">{item.authors[0]}</span>
                                <time class="muted">{item.published}</time>
                            </span>
                        </button>
                    </div>
                {/if}
            {:else}
                {#if invitation}
                    <div class="follow">
                        <img src={inboxArt} alt="" />
                        <div>
                            <strong>Follow a subject</strong>
                            <p class="muted">New papers will appear here.</p>
                            <button onclick={() => key('b')}><kbd>b</kbd> Browse subjects</button>
                        </div>
                    </div>
                {:else}
                    <p>
                        {!w.following.length
                            ? 'No starred subjects'
                            : w.unreadOnly
                              ? 'No unread papers.'
                              : 'No updates for this provider.'}
                    </p>
                {/if}
            {/each}
        </div>
        <div class="cover">
            {#if paper}<PaperPreview {paper} />{/if}
        </div>
    </div>
    <div class="pane-footer">
        {#if !invitation}
            <button onclick={() => key('b')}><kbd>b</kbd> Browse subjects</button>
        {/if}
        {#if selected}
            <button onclick={() => key('Enter')}>
                <kbd>Enter</kbd>
                <strong>{paper ? 'Open' : folded.includes(selected.date) ? 'Expand' : 'Collapse'}</strong>
            </button>
        {/if}
        {#if invitation}
            <button disabled><kbd>a</kbd> Actions</button>
            <button disabled><kbd>m</kbd> Mark read</button>
            <button disabled><kbd>y</kbd> Cite</button>
        {:else if paper}
            <button onclick={() => key('a')}><kbd>a</kbd> Actions</button>
            <button onclick={() => key('m')}>
                <kbd>m</kbd>
                {w.readIds.includes(paper.id) ? 'Mark unread' : 'Mark read'}
            </button>
            <button onclick={() => key('y')}><kbd>y</kbd> Cite</button>
            <button class="compact" onclick={() => key('p')}>
                <kbd>p</kbd>
                {preview ? 'Back' : 'Preview'}
            </button>
        {/if}
    </div>
</div>

<style>
    select {
        background: black;
        color: inherit;
        border: 0;
        font: inherit;
        min-height: 26px;
    }
    .shelf-filters > .muted {
        margin-left: auto;
    }
    .feed {
        display: grid;
        grid-template-columns: minmax(0, 1fr) 24%;
        gap: 3ch;
        min-height: 0;
        flex: 1;
        padding: 0.7em 0;
        grid-template-rows: minmax(0, 1fr);
    }
    .feed.invitation {
        grid-template-columns: 1fr;
    }
    .invitation .cover {
        display: none;
    }
    .follow {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        justify-content: center;
        gap: 2em;
        min-height: 100%;
    }
    .follow img {
        width: 18ch;
    }
    .updates {
        overflow: auto;
        scrollbar-width: thin;
    }
    .day,
    .open-paper {
        width: 100%;
        text-align: left;
    }
    .day {
        font-weight: 600;
        display: flex;
        align-items: center;
        gap: 1.2ch;
        min-height: 1.6em;
    }
    .day:not(:first-child) {
        margin-top: 1em;
    }
    .day span:last-child {
        font-weight: 400;
    }
    .unread {
        color: #f3bb50;
    }
    .result {
        margin-left: 1.3ch;
        border-left: 1px solid var(--line);
    }
    [aria-current] {
        background: var(--select);
    }
    .result[aria-current] {
        box-shadow: -3px 0 var(--cyan);
        border-color: var(--cyan);
    }
    .open-paper {
        display: grid;
        grid-template-columns: 2ch minmax(0, 1fr);
        padding: 0.12em 0.8ch;
    }
    .name {
        display: -webkit-box;
        -webkit-line-clamp: 2;
        line-clamp: 2;
        -webkit-box-orient: vertical;
        overflow: hidden;
    }
    .metadata {
        grid-column: 2;
        display: flex;
        gap: 1.6ch;
        overflow: hidden;
        white-space: nowrap;
    }
    .author {
        color: var(--lavender);
        overflow: hidden;
        text-overflow: ellipsis;
    }
    time {
        margin-left: auto;
    }
    .pane-footer .compact {
        display: none;
    }
    @container (max-width:650px) {
        .feed {
            grid-template-columns: 1fr;
        }
        .cover,
        .preview .updates,
        .shelf-filters > .muted {
            display: none;
        }
        .preview .cover,
        .pane-footer .compact {
            display: block;
        }
        .day {
            min-height: 34px;
        }
        .result {
            margin-left: 0.6ch;
        }
        .metadata {
            gap: 1ch;
        }
        .open-paper {
            padding: 0.4em 0.4ch;
        }
    }
</style>
