import { test, expect, start, openTree, button, rendered } from './fixtures';

test('open a generated paper, read the report and cite it as a fictional sample', async ({ page }) => {
    await start(page);
    await button(page, 'Browse papers').click();
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await filter.fill('cs.LG');
    await filter.press('Enter');
    await page.keyboard.press('Enter');
    await expect(page.locator('.open-paper:visible')).toHaveCount(5);
    await page.keyboard.press('b');
    await expect(page.locator('.abstract')).toContainText('Fictional sample');
    await page.keyboard.press('Escape');
    await page.keyboard.press('y');
    const dialog = page.getByRole('dialog');
    await button(dialog, 'BibTeX').click();
    await expect(dialog.locator('pre')).toContainText('Fictional sample');
    await expect(dialog.locator('pre')).not.toContainText('doi.org');
    await page.keyboard.press('Escape');
    await page.keyboard.press('Enter');
    await expect(rendered(page, 1)).toContainText('FICTIONAL SAMPLE');
    await expect(rendered(page, 1)).toContainText('image classifiers');
    await page.keyboard.press('t');
    await button(page, /Results/)
        .first()
        .click();
    await expect(rendered(page, 2)).toContainText('Confirmed');
});

test('Activity starts populated and returns to the selected event after reading', async ({ page }) => {
    await start(page);
    await button(await openTree(page), 'Activity').click();
    const rows = page.locator('.rows button');
    expect(await rows.count()).toBeGreaterThan(30);
    await page.keyboard.press('ArrowDown');
    await expect(rows.nth(1)).toHaveAttribute('aria-current', 'true');
    const event = await rows.nth(1).textContent();
    await page.keyboard.press('Enter');
    await expect(rendered(page, 1)).toBeAttached();
    await page.keyboard.press('Escape');
    await expect(page.locator('.rows [aria-current]')).toHaveText(event!);
    await expect(rows.first()).toContainText('Opened');
});

test('Activity opens the note itself and returns to the same row with one Escape', async ({ page }) => {
    await start(page);
    await button(await openTree(page), 'Activity').click();
    const row = page.locator('.rows button').filter({ hasText: 'Edited note' }).first();
    await row.click();
    await page.keyboard.press('Enter');
    const editor = page.getByRole('textbox', { name: 'Paper notes' });
    await expect(editor).toBeFocused();
    await expect(page.locator('.pdf-scroll')).toHaveCount(0);
    await editor.press('Escape');
    await expect(row).toHaveAttribute('aria-current', 'true');
});

test('the tree wordmark and keyboard open About without leaving the paper', async ({ page }) => {
    await start(page);
    const tree = await openTree(page);
    const endpoint = 'https://api.github.com/repos/hexaquarks/didakt/releases/latest';
    await page.route(endpoint, (route) => route.fulfill({ json: { tag_name: 'v999.0.0' } }));
    await button(tree, 'About Didakt').click();

    const about = page.getByRole('dialog', { name: 'About Didakt' });
    await expect(about).toContainText(/Didakt v\d+\.\d+\.\d+/);
    await expect(button(about, 'Close dialog')).toBeFocused();
    await expect(about.getByRole('img', { name: 'About Didakt' })).toBeVisible();
    await expect(about).toContainText('v999.0.0 available');
    const project = 'https://github.com/hexaquarks/didakt';
    const site = 'https://didakt.vercel.app/';
    for (const [name, href] of Object.entries({
        GitHub: project,
        Releases: project + '/releases',
        Website: site,
        Docs: site + 'docs/'
    })) {
        await page.keyboard.press('Tab');
        const link = about.getByRole('link', { name });
        await expect(link).toBeFocused();
        await expect(link).toHaveAttribute('href', href);
    }
    await page.keyboard.press('Escape');
    await expect(about).toBeHidden();

    await page.route(endpoint, (route) => route.fulfill({ status: 403 }));
    await button(tree, 'About Didakt').focus();
    await page.keyboard.press('Control+x');
    await page.keyboard.press('A');
    await expect(about).toContainText('Check failed');
    await button(about, 'Close dialog').click();
    await expect(about).toBeHidden();
});
