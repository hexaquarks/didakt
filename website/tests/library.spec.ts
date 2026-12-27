import { readFile } from 'node:fs/promises';
import { type Page } from '@playwright/test';
import { test, expect, button, openTree, prefix, rendered, start } from './fixtures';

async function browse(page: Page) {
    await start(page);
    await button(page, 'Browse papers').click();
    await expect(page.locator('.open-paper')).toHaveCount(6);
}

test('search papers, recover from zero results and return from the reader', async ({ page }) => {
    await browse(page);
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('not a matching title');
    await expect(page.locator('.open-paper')).toHaveCount(0);
    await button(page, 'Reset playground').click();
    await button(page.getByRole('dialog'), 'Cancel').click();
    await button(page, 'Clear search').click();
    await expect(search).toBeFocused();
    await search.fill('logAn 2014');
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await search.press('Enter');
    await expect(rendered(page, 1)).toContainText('Logan');
    await button(page, 'Esc Back').first().click();
    await expect(search).toHaveValue('logAn 2014');
    await button(page, 'Clear search').click();
    await search.fill('10.1371/journal.pone.0006471');
    await search.press('Enter');
    await expect(rendered(page, 1)).toContainText('Wimpenny');
    await page.keyboard.press('Escape');
    await expect(search).toHaveValue('10.1371/journal.pone.0006471');
    await page.keyboard.press('Escape');
    await expect(search).toHaveValue('');
    await expect(page.locator('.open-paper')).toHaveCount(6);
});

test('follow a filtered subject and manage unread papers', async ({ page }) => {
    await browse(page);
    await page.keyboard.press('g');
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await expect(filter).toBeFocused();
    await filter.fill('modeling');
    await filter.press('ArrowDown');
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
    await button(page, /^Mark unread/).click();
    await expect(button(page, /^Mark unread/)).toHaveCount(0);
});

test('save, queue, finish and undo, then remove with confirmation', async ({ page }) => {
    await browse(page);
    const dialog = page.getByRole('dialog');
    await button(page, 'Save The U-tube test').click();
    await button(page, 'Actions for The U-tube test').click();
    await button(dialog, 'Add to reading queue').click();
    await button(await openTree(page), /Reading queue/).click();
    await expect(page.locator('.open-paper')).toHaveCount(3);
    await button(page, 'Finish The U-tube test').click();
    await expect(page.locator('.open-paper')).toHaveCount(2);
    await page.keyboard.press('u');
    await expect(page.locator('.open-paper').last()).toContainText('Logan');
    await button(page, 'Actions for The U-tube test').click();
    await button(dialog, 'Remove from saved papers').click();
    await button(dialog, 'Cancel').click();
    await expect(page.locator('.open-paper')).toHaveCount(3);
    await button(page, 'Actions for The U-tube test').click();
    await button(dialog, 'Remove from saved papers').click();
    await button(dialog, 'Remove').click();
    await expect(page.locator('.open-paper')).toHaveCount(2);
    await button(await openTree(page), /Saved papers/).click();
    await expect(page.locator('.open-paper')).toHaveCount(3);
});

test('create a project, reject duplicates, add papers and export the whole bibliography', async ({
    page
}) => {
    await browse(page);
    await button(page, 'Actions for The U-tube test').click();
    const dialog = page.getByRole('dialog');
    await button(dialog, 'Add to project').click();
    await button(dialog, 'New project').click();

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
    await button(dialog, 'Add 1 paper').click();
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
    await expect(button(page, 'String pulling')).toHaveAttribute('aria-pressed', 'true');
    await prefix(page, 'n');
    await button(page, 'Close String pulling').click();
    await expect(page.locator('.open-paper')).toHaveCount(6);
    await button(page, /Open .+Sequential/i).click();
    await expect(page.locator('.select-tab')).toHaveCount(1);
    await expect(rendered(page, 1)).toContainText('Wimpenny');
});

test('row shortcuts act on the paper whose tools have focus', async ({ page, browserName }) => {
    await start(page);
    await button(await openTree(page), /Corvid cognition/).click();
    const papers = page.locator('.open-paper');
    await papers.nth(1).focus();
    const actions = button(page, 'Actions for Water displacement');

    if (browserName === 'chromium') {
        await page.keyboard.press('Shift+Tab');
    } else {
        // WebKit's default Tab order skips buttons.
        await actions.focus();
    }

    await expect(actions).toBeFocused();
    await page.keyboard.press('x');
    await expect(papers).toHaveCount(1);
    await expect(papers).toContainText('What You See Is What You Get', { ignoreCase: true });
});

test('sorting a project keeps removal on the focused paper', async ({ page }) => {
    await start(page);
    await button(await openTree(page), /Corvid cognition/).click();
    const actions = button(page, 'Actions for Ravens and keas');
    await actions.press('s');
    await expect(button(page, 'Sort papers — Title')).toBeVisible();
    await expect(actions).toBeFocused();
    await page.keyboard.press('x');
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await expect(button(page, 'Actions for Water displacement')).toBeVisible();
});

test('clearing a filter and toggling unread leave actions on the focused result', async ({ page }) => {
    await browse(page);
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('Logan');
    await search.press('ArrowDown');
    await page.keyboard.press('Escape');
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
    await search.press('ArrowDown');
    const row = page.locator('.open-paper');
    await expect(row).toBeFocused();
    await row.press('a');
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(row).toBeFocused();

    const actions = button(page, 'Actions for The U-tube test');
    await actions.press('Enter');
    await button(dialog, 'Add to project').click();
    await button(dialog, 'New project').click();
    await expect(dialog.getByRole('textbox')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(actions).toBeFocused();
});
