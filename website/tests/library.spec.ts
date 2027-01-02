import { readFile } from 'node:fs/promises';
import { type Page } from '@playwright/test';
import {
    expectDownloadName,
    selectOnlyProvider,
    test,
    expect,
    button,
    openTree,
    prefix,
    rendered,
    start
} from './fixtures';

async function browse(page: Page) {
    await start(page);
    await button(page, 'Browse papers').click();
    await expect(page.locator('[data-subject="bio"]')).toBeVisible();
    await page.keyboard.press('Enter');
    await expect(page.locator('.open-paper')).toHaveCount(86);
}

test('search papers, recover from zero results and return from the reader', async ({ page }) => {
    await browse(page);
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('not a matching title');
    await search.press('Enter');
    await expect(page.locator('.open-paper')).toHaveCount(0);
    await button(page, 'Reset playground').click();
    await button(page.getByRole('dialog'), 'Cancel').click();
    await button(page, 'Clear search').click();
    await expect(search).toBeFocused();
    await search.fill('logAn 2014');
    await search.press('Enter');
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await page.keyboard.press('Enter');
    await expect(rendered(page, 1)).toContainText('Logan');
    await button(page, 'Esc Back').first().click();
    await expect(search).toHaveValue('logAn 2014');
    await button(page, 'Clear search').click();
    await search.fill('10.1371/journal.pone.0006471');
    await search.press('Enter');
    await page.keyboard.press('Enter');
    await expect(rendered(page, 1)).toContainText('Wimpenny');
    await page.keyboard.press('Escape');
    await expect(search).toHaveValue('10.1371/journal.pone.0006471');
    await page.keyboard.press('x');
    await expect(search).toHaveValue('');
    await expect(page.locator('.open-paper')).toHaveCount(86);
});

test('follow a filtered subject and manage unread papers', async ({ page }) => {
    await browse(page);
    await page.keyboard.press('f');
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await expect(filter).toBeFocused();
    await filter.fill('math.MS');
    await filter.press('Enter');
    await page.keyboard.press('s');
    await expect(button(page, 'Unfollow Modeling and Simulation')).toBeVisible();
    await page.keyboard.press('Enter');
    const subjectPapers = page.locator('.open-paper');
    await expect(subjectPapers).toHaveCount(6);
    await expect(subjectPapers.filter({ hasText: 'Re-Caching' })).toHaveCount(1);
    await expect(subjectPapers.filter({ hasText: 'seasonal demand in bike share networks' })).toHaveCount(5);
    await button(await openTree(page), /What’s new/).click();
    const updates = page.locator('.open-paper');
    const followedSample = updates.filter({ hasText: 'A replication checklist for seasonal demand' });
    await expect(followedSample).toHaveCount(1);
    await expect(page.locator('.updates .day').first()).toBeVisible();
    await expect(button(page, 'f All updates')).toBeVisible();

    const initial = await updates.count();
    await page.keyboard.press('f');
    await expect(button(page, 'f Unread only')).toBeVisible();
    await followedSample.focus();
    await page.keyboard.press('m');
    await expect(updates).toHaveCount(initial - 1);
    await expect(followedSample).toHaveCount(0);

    await button(page, 'f Unread only').click();
    await expect(button(page, 'f All updates')).toBeVisible();
    await expect(updates).toHaveCount(initial);
    await followedSample.click();
    await button(page, 'm Mark unread').click();
    await expect(button(page, 'm Mark read')).toBeVisible();
    await button(page, 'y Cite').click();
    await expect(page.getByRole('dialog').locator('pre')).toContainText('seasonal demand');
    await page.keyboard.press('Escape');
    await button(page, 'Enter Open').click();
    await expect(page.locator('.paper-title')).toContainText('seasonal demand');
});

test('save, queue, finish and undo, then remove with confirmation', async ({ page }) => {
    await browse(page);
    const dialog = page.getByRole('dialog');
    const papers = page.locator('.open-paper');
    const logan = papers.filter({ hasText: 'Logan' });
    const actions = button(page, 'a Actions');
    await logan.click();
    await expect(logan).toHaveAttribute('aria-pressed', 'true');
    await expect(logan.locator('time')).toHaveText('2014-07-23');
    await expect(logan).toContainText('Corina J. Logan');
    await expect(page.locator('.result button:not(.open-paper)')).toHaveCount(0);

    await actions.click();
    await expect(dialog.locator('.options button')).toHaveText([
        'Bookmark',
        'Bookmark & queue',
        'Bookmark & add to project…',
        'Cite…'
    ]);
    await button(dialog, 'Bookmark').click();
    await actions.click();
    await button(dialog, 'Add to queue').click();
    await actions.click();
    await button(dialog, 'Open queue').click();
    await expect(papers).toHaveCount(3);
    await expect(logan).toHaveAttribute('aria-pressed', 'true');

    await button(page, 'f Finish').click();
    await expect(papers).toHaveCount(2);
    await page.keyboard.press('u');
    await expect(papers.last()).toContainText('Logan');
    await button(await openTree(page), /Saved papers/).click();
    await logan.click();
    await button(page, 'x Remove').click();
    await expect(dialog).toHaveAccessibleName('Remove from library?');
    await expect(dialog).not.toContainText('←/→');
    await expect(dialog).toContainText('Enter activate');
    await expect(dialog).toContainText('Esc cancel');

    await page.keyboard.press('ArrowRight');
    await expect(button(dialog, 'Remove')).toBeFocused();
    await page.keyboard.press('ArrowLeft');
    await expect(button(dialog, 'Cancel')).toBeFocused();
    await button(dialog, 'Cancel').click();
    await expect(papers).toHaveCount(14);
    await expect(logan).toBeVisible();
    await button(page, 'x Remove').click();
    await button(dialog, 'Remove').click();
    await expect(papers).toHaveCount(13);
    await expect(logan).toHaveCount(0);
    await button(await openTree(page), /Reading queue/).click();
    await expect(papers).toHaveCount(2);
});

test('finish from Saved papers without queuing and restore page progress on requeue', async ({ page }) => {
    await browse(page);
    const dialog = page.getByRole('dialog');
    const paper = page.locator('.open-paper').filter({ hasText: 'Logan' });
    const actions = button(page, 'a Actions');
    await paper.click();
    await actions.click();
    await button(dialog, 'Bookmark').click();
    await button(await openTree(page), /Saved papers/).click();
    await paper.click();
    const progress = paper.locator('.progress');
    await expect(progress).toHaveText('0%');
    await actions.click();
    await button(dialog, 'Finish').click();
    await expect(progress).toContainText('100% ✓');
    await actions.click();
    await expect(button(dialog, 'Finish')).toHaveCount(0);
    await button(dialog, 'Add to queue').click();
    await expect(progress).toHaveText('0%');
    await actions.click();
    await button(dialog, 'Finish').click();
    await expect(progress).toContainText('100% ✓');
    await button(await openTree(page), /Reading queue/).click();
    await expect(paper).toHaveCount(0);
});

test('a queue with no saved papers offers discovery beside the empty message', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Saved papers/).click();

    const papers = page.locator('.open-paper');
    const count = await papers.count();
    for (let remaining = count; remaining > 0; remaining--) {
        await button(page, 'x Remove').click();
        await button(page.getByRole('dialog'), 'Remove').click();
        await expect(papers).toHaveCount(remaining - 1);
    }

    const search = page.getByRole('textbox', { name: 'Search papers' });
    await expect(search).toBeDisabled();
    await expect(page.locator('.filter kbd')).toHaveText('/');
    await expect(page.locator('.paper-list')).toHaveCSS('border-top-style', 'solid');
    await expect(button(page, 'x Remove')).toBeDisabled();
    await expect(button(page, 'a Actions')).toBeDisabled();

    await button(await openTree(page), /Reading queue/).click();
    await expect(search).toBeDisabled();
    await expect(page.locator('.filter kbd')).toHaveText('/');
    await expect(page.locator('.paper-list')).toHaveCSS('border-top-style', 'solid');
    await expect(button(page, 'f Finish')).toBeDisabled();
    await expect(button(page, 'y Cite')).toBeDisabled();
    await expect(page.locator('.empty .invitation img')).toBeVisible();
    await button(page, 's Choose a paper to queue…').click();
    const tabs = page.getByRole('dialog').locator('.options button');
    await expect(tabs).toHaveCount(3);
    await tabs.nth(1).click();
    await expect(button(page, 's Bookmark & queue')).toBeVisible();
    await expect(papers).toHaveCount(0);
    await button(page, 't Choose another paper…').click();
    await page.keyboard.press('Escape');
    await button(page.locator('.empty'), 'Enter Browse papers').click();

    const papersTab = button(page, 'Papers');
    if (await papersTab.isVisible()) {
        await papersTab.click();
    }

    await expect(page.getByText('Suggested searches')).toBeVisible();
});

test('create a project, reject duplicates, add papers and export the whole bibliography', async ({
    page
}) => {
    await browse(page);
    await page.locator('.open-paper').filter({ hasText: 'Logan' }).click();
    await button(page, 'a Actions').click();
    const dialog = page.getByRole('dialog');
    await button(dialog, 'Bookmark & add to project…').click();
    await button(dialog, 'New project…').click();

    const name = dialog.getByRole('textbox', { name: 'Project name' });
    await name.fill('  ');
    await name.press('Enter');
    await expect(dialog.getByRole('alert')).toHaveText('Enter a project name.');
    await name.fill('  corvid COGNITION ');
    await name.press('Enter');
    await expect(dialog.getByRole('alert')).toHaveText('That project already exists.');
    await name.fill('Water tests');
    await name.press('Enter');
    await button(await openTree(page), /Water tests/).click();
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await button(page, 'Add papers').click();
    await dialog.getByRole('checkbox', { name: /Using the Aesop/ }).check();
    await button(dialog, 'Add selected (1)').click();
    await expect(page.locator('.open-paper')).toHaveCount(2);

    await button(page, /Sort papers/).click();
    await expect(button(page, 'Sort papers — Title')).toBeVisible();
    await page.getByRole('textbox', { name: 'Search papers' }).fill('logan');
    await expect(page.locator('.open-paper')).toHaveCount(1);

    const link = page.getByRole('link', { name: 'Export bibliography as BibTeX' });
    const download = page.waitForEvent('download');
    await link.click();
    const file = await download;
    await expectDownloadName(link, file, 'Water tests.bib');
    const bibtex = await readFile(await file.path(), 'utf8');
    expect(bibtex.match(/@article/g)).toHaveLength(2);
    expect(bibtex).toContain('journal.pone.0092895');
    expect(bibtex).toContain('journal.pone.0103049');
});

test('build a project from multiple saved papers using the keyboard', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Manage projects/).click();
    await page.keyboard.press('n');
    const dialog = page.getByRole('dialog');
    const name = dialog.getByRole('textbox', { name: 'Project name' });
    await name.fill('Field notes');
    await name.press('Enter');
    await button(page.locator('.simple-list'), /Field notes/).click();
    await page.keyboard.press('Enter');
    await page.keyboard.press('+');

    const papers = dialog.getByRole('checkbox');
    await expect(papers.first()).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(dialog).toBeVisible();
    await page.keyboard.press('Space');
    await page.keyboard.press('ArrowDown');
    await expect(papers.nth(1)).toBeFocused();
    await page.keyboard.press('Space');
    await page.keyboard.press('Enter');
    await expect(dialog).toBeHidden();
    await expect(page.locator('.open-paper')).toHaveCount(2);
});

test('closing the last reader tab and reopening notes keeps one valid active paper', async ({ page }) => {
    await start(page);
    for (const paper of ['Water displacement', 'Ravens and keas', 'String pulling']) {
        await button(page, 'Close ' + paper).click();
    }

    await expect(page.locator('.open-paper')).toHaveCount(13);
    await prefix(page, '2');
    await expect(page.getByRole('textbox', { name: 'Paper notes' })).toBeVisible();
    await prefix(page, 'p');
    await expect(page.locator('.select-tab')).toHaveCount(1);
    await expect(page.locator('[data-tab="0009345"] .select-tab')).toHaveAttribute('aria-pressed', 'true');
    await button(page, 'Close String pulling').click();
    await prefix(page, 'n');
    await expect(page.getByRole('group', { name: 'Open papers' })).toBeHidden();
    await page.keyboard.press('/');
    await page.getByRole('textbox', { name: 'Search papers' }).fill('Sequential');
    await page.keyboard.press('Enter');
    await button(page, /Sequential/i).click();
    await button(page, 'Enter Open').click();
    await expect(page.locator('.select-tab')).toHaveCount(1);
    await expect(rendered(page, 1)).toContainText('Wimpenny');
});

test('row shortcuts act on the paper selected before moving to the footer', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Corvid cognition/).click();
    const papers = page.locator('.open-paper');
    await papers.nth(1).focus();
    await page.keyboard.press('ArrowUp');
    await expect(papers.first()).toBeFocused();
    await button(page, 'a Actions').focus();
    await page.keyboard.press('x');
    await expect(page.getByRole('dialog')).toContainText('Remove from project?');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('Enter');
    await expect(papers).toHaveCount(1);
    await expect(papers).toContainText('What You See Is What You Get', { ignoreCase: true });
});

test('sorting a project keeps removal on the focused paper', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Corvid cognition/).click();
    const actions = page.locator('.open-paper').filter({ hasText: 'What You See Is What You Get' });
    await actions.press('s');
    await expect(button(page, 'Sort papers — Title')).toBeVisible();
    await expect(actions).toBeFocused();
    await page.keyboard.press('x');
    const confirmation = page.getByRole('dialog');
    await expect(button(confirmation, 'Cancel')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.locator('.open-paper')).toHaveCount(2);
    await actions.press('x');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('Enter');
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await expect(page.locator('.open-paper')).toContainText('Water Displacement');
});

test('clearing a filter and toggling unread leave actions on the focused result', async ({ page }) => {
    await browse(page);
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('Logan');
    await search.press('Enter');
    await page.locator('.open-paper').focus();
    await page.keyboard.press('x');
    await expect(search).toHaveValue('');
    await page.keyboard.press('a');
    await expect(page.getByRole('dialog')).toContainText('Modifications to the Aesop');
    await page.keyboard.press('Escape');

    await button(await openTree(page), /What’s new/).click();
    const sample = page.locator('.open-paper').filter({ hasText: 'reproduce the coding of food caching' });
    await sample.press('f');
    await expect(button(page, 'f Unread only')).toBeVisible();
    await expect(sample).toBeFocused();
    await expect(page.locator('.result[aria-current] .open-paper')).toBeFocused();

    await sample.press('f');
    await expect(button(page, 'f All updates')).toBeVisible();
    await sample.press('m');
    await expect(sample).toBeFocused();
    await sample.press('f');
    await expect(sample).toHaveCount(0);
    await expect(page.locator('.main-pane')).toBeFocused();

    const current = page.locator('.result[aria-current] .title-text');
    const title = (await current.innerText()).replace(/^Sample\s*/, '');
    await page.keyboard.press('y');
    await expect(page.getByRole('dialog').locator('pre')).toContainText(title);
});

test('Enter exports a project bibliography without opening a paper', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Corvid cognition/).click();
    const link = page.getByRole('link', { name: 'Export bibliography as BibTeX' });
    const download = page.waitForEvent('download', { timeout: 4000 });
    await link.press('Enter');
    const file = await download;
    await expectDownloadName(link, file, 'Corvid cognition.bib');
    const bibtex = await readFile(await file.path(), 'utf8');
    expect(bibtex.match(/@article/g)).toHaveLength(2);
    await expect(page.locator('.open-paper')).toHaveCount(2);
});

test('closing actions or a nested dialog restores keyboard focus to its opener', async ({ page }) => {
    await browse(page);
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('Logan');
    await search.press('Enter');
    const row = page.locator('.open-paper');
    await row.focus();
    await expect(row).toBeFocused();
    await row.press('a');
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(row).toBeFocused();

    const actions = button(page, 'a Actions');
    await actions.press('Enter');
    await button(dialog, 'Bookmark & add to project…').click();
    await button(dialog, 'New project…').click();
    await expect(dialog.getByRole('textbox')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(actions).toBeFocused();
});

test('queue movement respects boundaries and selection', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Reading queue/).click();
    const papers = page.locator('.open-paper');
    await papers.first().click();
    await button(page, 'a Actions').click();
    const dialog = page.getByRole('dialog');
    await expect(button(dialog, 'Move earlier')).toBeDisabled();
    await expect(button(dialog, 'Move later')).toBeFocused();
    await page.keyboard.press('k');
    await expect(button(dialog, 'Move later')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(papers.last()).toContainText('What You See Is What You Get');
    await expect(papers.last()).toHaveAttribute('aria-pressed', 'true');
    await button(page, 'a Actions').click();
    await expect(button(dialog, 'Move later')).toBeDisabled();
    await button(dialog, 'Move earlier').click();
    await expect(papers.first()).toHaveAttribute('aria-pressed', 'true');
});

test('publication dates follow the source and selecting a result does not open it', async ({ page }) => {
    await browse(page);
    const published = page.locator('.open-paper').filter({ hasNot: page.locator('.title-text .accent') });
    await expect(published.locator('time')).toHaveText([
        '2014-07-23',
        '2014-03-26',
        '2012-03-01',
        '2010-02-22',
        '2009-08-05',
        '2009-08-05'
    ]);
    const stringPulling = page.locator('.open-paper').filter({ hasText: 'String Pulling' });
    await stringPulling.click();
    await expect(stringPulling).toHaveAttribute('aria-pressed', 'true');
    await expect(page.locator('.open-paper')).toHaveCount(86);
    await button(page, 'Enter Open').click();
    await expect(page.locator('.paper-title')).toContainText('String Pulling');
    await button(page, 'a Actions').click();
    await expect(page.getByRole('dialog').locator('.options button')).toHaveText([
        'Open queue',
        'Add to project…'
    ]);
});

test('project picker protects existing members and filters the full library', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Corvid cognition/).click();
    await page.keyboard.press('a');
    const dialog = page.getByRole('dialog');
    await button(dialog, 'Add to project…').click();
    await expect(button(dialog, /Already added.*Corvid/)).toBeDisabled();
    await page.keyboard.press('Escape');
    await button(page, 'Add papers').click();
    await expect(dialog.getByRole('checkbox', { disabled: true })).toHaveCount(2);
    await page.keyboard.press('/');
    const filter = dialog.getByRole('textbox', { name: 'Search saved papers' });
    await expect(filter).toBeFocused();
    await filter.fill('Jelbert');
    await expect(dialog.getByRole('checkbox')).toHaveCount(1);
    await expect(dialog.getByRole('checkbox')).toBeDisabled();
    await page.keyboard.press('Escape');
    await expect(page.locator('.open-paper')).toHaveCount(2);
});

test('collapse the project list independently of the current view and nested projects', async ({
    page,
    isMobile
}) => {
    await start(page);
    const tree = await openTree(page);
    const manager = button(tree, /Manage projects/);
    const project = button(tree, /Corvid cognition/);
    const following = button(tree, /Following/);

    const disclosure = button(tree, 'Collapse project list');
    if (isMobile) {
        // Mobile WebKit skips buttons in its default Tab order.
        await disclosure.focus();
    } else {
        await manager.press('Tab');
    }

    await expect(disclosure).toBeFocused();
    await page.keyboard.press('ArrowDown');
    await expect(project).toBeFocused();

    const projectRow = await project.boundingBox();
    const arrow = await button(tree, 'Expand project').first().boundingBox();
    expect(arrow?.y).toBe(projectRow?.y);

    await project.press('ArrowRight');
    await expect(button(tree, 'Notebook')).toBeVisible();
    await button(tree, 'Collapse project list').click();
    await expect(project).toHaveCount(0);
    await expect(manager).not.toHaveAttribute('aria-current', 'true');
    await expect(following).toHaveAttribute('aria-expanded', 'true');

    await expect(manager).toBeFocused();
    await page.keyboard.press('ArrowDown');
    await expect(button(tree, /Activity/)).toBeFocused();
    await manager.press('l');
    await expect(button(tree, 'Notebook')).toBeVisible();
    await manager.press('h');
    await button(tree, 'Expand project list').click();
    await expect(button(tree, 'Notebook')).toBeVisible();

    await manager.press('Enter');
    await expect(page.locator('.simple-list')).toContainText('Corvid cognition');
});

test('open a project notebook, rename, archive and restore the project', async ({ page }) => {
    await start(page);
    const rail = await openTree(page);
    const project = button(rail, /Corvid cognition/);
    await project.press('ArrowRight');
    await button(rail, 'Notebook').click();
    await page.keyboard.press('e');
    const note = page.getByRole('textbox', { name: 'Project notebook' });
    await note.fill('Compare the two tasks.');
    await note.press('Escape');
    await button(await openTree(page), /Manage projects/).click();
    await page.keyboard.press('a');
    const dialog = page.getByRole('dialog');
    await button(dialog, 'Rename…').click();
    await dialog.getByRole('textbox').fill('Tool use');
    await page.keyboard.press('Enter');
    await expect(page.locator('.simple-list')).toContainText('Tool use');
    await button(page, 'a Actions').click();
    await button(dialog, 'Archive…').click();
    await expect(button(dialog, 'Cancel')).toBeFocused();
    await button(dialog, 'Archive').click();
    const projects = page.locator('.simple-list');
    await expect(projects).not.toContainText('Tool use');
    await expect(projects).toContainText('Memory & caching');
    await expect(projects).toContainText('Replication methods');
    await page.keyboard.press('f');
    await page.keyboard.press('a');
    await button(dialog, 'Restore').click();
    await expect(page.locator('.simple-list')).toContainText('No archived projects');
    await button(await openTree(page), /Tool use/).click();
    await expect(page.locator('.open-paper')).toHaveCount(2);
});

test('empty All notes offers a paper or a project and shows new notes', async ({ page }) => {
    await start(page);
    await button(await openTree(page), 'All notes').click();
    const main = page.locator('.main-pane');
    const entries = main.locator('.entries button');
    const edit = button(main, 'Enter Edit');

    for (let remaining = await entries.count(); remaining > 0; remaining--) {
        await edit.click();
        const editor = main.getByRole('textbox', { name: /Paper notes|Project notebook/ });
        await editor.fill('');
        await editor.press('Escape');
        await expect(entries).toHaveCount(remaining - 1);
    }

    await expect(main).toContainText('No notes yet');
    await expect(main.locator('.invitation img')).toBeVisible();
    await expect(edit).toBeDisabled();
    await expect(button(main, '/ Search')).toBeDisabled();
    await expect(main.getByRole('combobox', { name: 'Note type' })).toBeDisabled();
    await button(main, 'n Choose a paper for a note…').click();
    const options = page.getByRole('dialog').locator('.options button');
    await expect(options).toHaveCount(3);
    await options.nth(1).click();
    await expect(button(main, 'n Write a note')).toBeVisible();
    await page.keyboard.press('t');
    await expect(options).toHaveCount(3);
    await page.keyboard.press('Escape');
    await page.keyboard.press('n');
    const note = page.getByRole('textbox', { name: 'Paper notes' });
    await expect(note).toBeFocused();
    await note.fill('Check the second experiment.');
    await button(await openTree(page), 'All notes').click();
    await expect(entries).toHaveCount(1);
    await expect(entries).toContainText('Check the second experiment.');
    await edit.click();
    await note.fill('');
    await note.press('Escape');

    await prefix(page, '2');
    await prefix(page, 'p');
    for (const title of ['Water displacement', 'Ravens and keas']) {
        await button(page, 'Close ' + title).click();
    }
    await button(await openTree(page), 'All notes').click();
    await button(main, 'n Write a note').click();
    await expect(note).toBeFocused();
    await prefix(page, 'p');
    await button(page, 'Close String pulling').click();
    await button(await openTree(page), 'All notes').click();
    await button(main, 'n New project').click();
    await expect(page.getByRole('textbox', { name: 'Project name' })).toBeVisible();
    await page.keyboard.press('Escape');
    await button(await openTree(page), 'All notes').click();
    await button(main, 'b Browse papers').click();
    await expect(main.locator('[data-subject="bio"]')).toBeVisible();
});

test('All notes search stays in the collection and Enter edits the matching note', async ({ page }) => {
    await start(page);
    await button(await openTree(page), 'All notes').click();
    const notes = page.locator('.main-pane');
    const stringPulling = button(notes, /String Pulling/);
    await expect(stringPulling).toBeVisible();
    await button(notes, '/ Search').click();
    const search = notes.getByRole('textbox', { name: 'Search notes' });
    await search.fill('Looking below the perch');
    await search.press('Enter');
    await expect(stringPulling).toBeVisible();
    await expect(page.locator('.pdf-scroll')).toHaveCount(0);

    await button(notes, '/ Looking below the perch').click();
    await search.fill('No such seeded note');
    await expect(notes).toContainText('No matching notes');
    await expect(notes.locator('.invitation')).toHaveCount(0);
    await expect(stringPulling).toHaveCount(0);
    await search.press('Escape');
    await expect(button(notes, '/ Looking below the perch')).toBeVisible();
    await expect(stringPulling).toBeVisible();
    await expect(button(notes, /Sequential Tool Use/)).toHaveCount(0);

    await stringPulling.click();
    await button(notes, 'Enter Edit').click();
    const editor = notes.getByRole('textbox', { name: 'Paper notes' });
    await expect(editor).toHaveValue(/Looking below the perch/);
    await editor.fill('# Looking below the perch\n\nLook at p. 2 before comparing the trials.');
    await editor.press('Escape');
    await expect(notes).toContainText('Look at p. 2 before comparing the trials.');
});

test('removal warns about archived and active projects before changing either', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Manage projects/).click();
    await page.keyboard.press('a');
    const dialog = page.getByRole('dialog');
    await button(dialog, 'Archive…').click();
    await button(dialog, 'Archive').click();

    await button(await openTree(page), /Saved papers/).click();
    const paper = page.locator('.open-paper').filter({ hasText: 'Using the Aesop' });
    await paper.click();
    await button(page, 'x Remove').click();
    await expect(dialog).toContainText('Remove from 1 archived project');
    await expect(dialog).not.toContainText('active project');
    await button(dialog, 'Cancel').click();

    await page.keyboard.press('a');
    await button(dialog, 'Add to project…').click();
    await button(dialog, 'Memory & caching').click();
    await button(page, 'x Remove').click();
    await expect(dialog).toContainText('Remove from 1 active project, 1 archived project');
    await button(dialog, 'Remove').click();
    await expect(paper).toHaveCount(0);

    await button(await openTree(page), /Manage projects/).click();
    await page.keyboard.press('f');
    await page.keyboard.press('a');
    await button(dialog, 'Restore').click();
    await button(await openTree(page), /Corvid cognition/).click();
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await expect(paper).toHaveCount(0);
});

test('leaving All notes with the prefix saves the open draft', async ({ page }) => {
    await start(page);
    const editor = page.getByRole('textbox', { name: 'Paper notes' });
    async function editNote() {
        await button(await openTree(page), 'All notes').click();
        await button(page.locator('.main-pane'), /String Pulling/).click();
        await button(page, 'Enter Edit').click();
    }

    await editNote();
    await editor.fill('Compare the two groups.');
    await prefix(page, 'n');
    await expect(page.locator('[data-subject="bio"]')).toBeVisible();
    await editNote();
    await expect(editor).toHaveValue('Compare the two groups.');
});

test('What’s new keeps the daily total after reading and opens Browse by key or click', async ({ page }) => {
    await start(page);
    const inbox = button(await openTree(page), /What’s new/);
    await expect(inbox).toContainText('5 papers today');
    const dailyTotal = await inbox.innerText();
    await inbox.click();

    await page.locator('.open-paper').first().press('m');
    await page.keyboard.press('b');
    await expect(page.getByRole('textbox', { name: 'Filter subjects' })).toBeVisible();

    const reopened = button(await openTree(page), /What’s new/);
    await expect(reopened).toHaveText(dailyTotal);
    await reopened.click();
    await button(page, 'b Browse subjects').click();
    await expect(page.getByRole('textbox', { name: 'Filter subjects' })).toBeVisible();
});

test('the sidebar hides the daily count when a provider has no updates', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /What’s new/).click();
    await button(page, /u All enabled/).click();
    await selectOnlyProvider(page.getByRole('dialog'), 'arXiv');
    await button(page, 'Enter Apply').click();
    await expect(page.getByText('No updates for this provider.')).toBeVisible();

    const inbox = button(await openTree(page), /What’s new/);
    await expect(inbox).toHaveText('What’s new');
    await inbox.click();
    await button(page, /u arXiv/).click();
    await button(page.getByRole('dialog'), 'All enabled').click();
    await button(page, 'Enter Apply').click();
    await expect(button(await openTree(page), /What’s new/)).toContainText('5 papers today');
});
