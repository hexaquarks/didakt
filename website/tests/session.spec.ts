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
