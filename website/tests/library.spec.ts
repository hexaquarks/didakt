import { readFile } from 'node:fs/promises';
import { type Page } from '@playwright/test';
import { test, expect, button, openTree, prefix, rendered, start } from './fixtures';

async function browse(page: Page) {
    await start(page);
    await button(page, 'Browse papers').click();
    await expect(page.locator('[data-subject="bio"]')).toBeVisible();
    await page.keyboard.press('Enter');
    await expect(page.locator('.open-paper')).toHaveCount(6);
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
    await expect(page.locator('.open-paper')).toHaveCount(6);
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
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await expect(page.locator('.open-paper')).toContainText('Re-Caching', { ignoreCase: true });
    await button(await openTree(page), /What’s new/).click();
    const initial = await page.locator('.open-paper').count();
    await page.keyboard.press('f');
    await page.keyboard.press('m');
    await expect(page.locator('.open-paper')).toHaveCount(initial - 1);
    await button(page, 'Unread only').click();
    await expect(page.locator('.open-paper')).toHaveCount(initial);
    await page.locator('.open-paper').first().click();
    await button(page, 'm Mark unread').click();
    await expect(button(page, 'm Mark read')).toBeVisible();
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
    await expect(logan).toContainText('PMC4108369');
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
    await button(dialog, 'Cancel').click();
    await expect(papers).toHaveCount(4);
    await button(page, 'x Remove').click();
    await button(dialog, 'Remove').click();
    await expect(papers).toHaveCount(3);
    await button(await openTree(page), /Reading queue/).click();
    await expect(papers).toHaveCount(2);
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

    const download = page.waitForEvent('download');
    await page.getByRole('link', { name: 'Export bibliography as BibTeX' }).click();
    const file = await download;
    expect(file.suggestedFilename()).toBe('Water tests.bib');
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

    await expect(page.locator('.open-paper')).toHaveCount(3);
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
    const second = page.locator('.open-paper').nth(1);
    await second.press('f');
    await expect(second).toBeFocused();
    await expect(page.locator('.result[aria-current] .open-paper')).toBeFocused();

    await second.press('m');
    await page.keyboard.press('f');
    await second.press('f');
    await expect(page.locator('.main-pane')).toBeFocused();
    await page.keyboard.press('a');
    await expect(page.getByRole('dialog')).toContainText('Using the Aesop');
});

test('Enter exports a project bibliography without opening a paper', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Corvid cognition/).click();
    const link = page.getByRole('link', { name: 'Export bibliography as BibTeX' });
    const download = page.waitForEvent('download', { timeout: 4000 });
    await link.press('Enter');
    const file = await download;
    expect(file.suggestedFilename()).toBe('Corvid cognition.bib');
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
    await expect(page.locator('.open-paper time')).toHaveText([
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
    await expect(page.locator('.open-paper')).toHaveCount(6);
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
    await expect(page.locator('.simple-list')).toContainText('No active projects');
    await page.keyboard.press('f');
    await page.keyboard.press('a');
    await button(dialog, 'Restore').click();
    await expect(page.locator('.simple-list')).toContainText('No archived projects');
    await button(await openTree(page), /Tool use/).click();
    await expect(page.locator('.open-paper')).toHaveCount(2);
});
