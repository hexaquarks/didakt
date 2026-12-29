import { selectOnlyProvider, test, expect, button, start } from './fixtures';

test.beforeEach(async ({ page }) => {
    await start(page);
    await button(page, 'Browse papers').click();
});

test('browse the native catalog, collapse to a parent and choose a field', async ({ page }) => {
    const rows = page.locator('.subject');
    await expect(rows).toHaveCount(26);
    await expect(rows.first()).toContainText('Agriculture & Biology');
    await expect(page.locator('.open-paper')).toHaveCount(0);

    await button(page, 'Expand Agriculture & Biology').click();
    await expect(rows.nth(1)).toContainText('bio.ACS');
    await expect(rows.nth(2)).toContainText('Animal Science and Zoology');
    await button(page, 'Expand Ecology, Evolution, Behavior and Systematics').click();
    await expect(page.locator('[data-subject="bio.PE"]')).toContainText('Populations and Evolution');
    await page.keyboard.press('ArrowDown');
    await expect(page.locator('.subject.cursor')).toContainText('bio.PE');
    await page.keyboard.press('ArrowLeft');
    await expect(page.locator('.subject.cursor')).toContainText('bio.EEBS');
    await page.keyboard.press('h');
    await expect(page.locator('[data-subject="bio.PE"]')).toHaveCount(0);
    await page.keyboard.press('h');
    await expect(page.locator('.subject.cursor')).toContainText('Agriculture & Biology');
    await page.keyboard.press('h');
    await expect(rows).toHaveCount(26);
    await page.keyboard.press('Enter');
    const papers = page.locator('.open-paper:visible');
    await expect(papers).toHaveCount(86);
    await expect(papers.filter({ hasText: 'nesting site selection in urban sparrows' })).not.toHaveCount(0);
    await expect(papers.filter({ hasText: 'Water Displacement' })).toHaveCount(1);
});

test('filter drafts, keyboard traversal and favorites keep a separate selection', async ({ page }) => {
    await page.keyboard.press('End');
    const previous = await page.locator('.subject.cursor').textContent();
    await page.keyboard.press('f');
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await filter.fill('modeling');
    await expect(page.locator('.subject')).toHaveCount(4);
    await filter.press('Escape');
    await expect(page.locator('.subject.cursor')).toHaveText(previous ?? '');

    await page.keyboard.press('f');
    await filter.fill('math.MS');
    await filter.press('Enter');
    await expect(page.locator('.subject.cursor')).toContainText('Modeling and Simulation');
    await expect(page.locator('.open-paper')).toHaveCount(0);
    await page.keyboard.press('s');
    await page.keyboard.press('Escape');
    await expect(filter).toHaveValue('');
    await page.keyboard.press('v');
    await expect(page.locator('.subject')).toHaveCount(3);
    await expect(page.locator('.subject .branch')).toHaveCount(0);
    await page.keyboard.press('v');
    await expect(button(page, 'Expand Computer Science')).toBeAttached();
});

test('provider picker keeps movement within sections and preserves the draft', async ({ page }) => {
    await page.keyboard.press('u');
    const dialog = page.getByRole('dialog');
    const all = button(dialog, 'All enabled');
    const custom = button(dialog, 'Custom');

    await page.keyboard.press('j');
    await page.keyboard.press('ArrowDown');
    await expect(custom).toBeFocused();
    await expect(all).toHaveAttribute('aria-pressed', 'true');
    await page.keyboard.press('h');
    await expect(all).toBeFocused();

    await page.keyboard.press('Tab');
    await page.keyboard.press('k');
    await expect(button(dialog, 'OpenAlex')).toBeFocused();
    await page.keyboard.press('Space');
    await page.keyboard.press('Tab');
    await expect(button(dialog, 'Enter Apply')).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(all).toBeFocused();
    await expect(custom).toHaveAttribute('aria-pressed', 'true');

    await page.keyboard.press('Shift+Tab');
    await page.keyboard.press('l');
    await expect(button(dialog, 'Esc Cancel')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(button(page, /u All enabled/)).toBeVisible();
});

test('provider picker applies on Enter, cancels on Escape and limits the real catalog', async ({ page }) => {
    await page.keyboard.press('u');
    const dialog = page.getByRole('dialog');
    await button(dialog, 'arXiv').click();
    await page.keyboard.press('Escape');
    await expect(button(page, /u All enabled/)).toBeVisible();
    await page.keyboard.press('u');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('Space');
    await page.keyboard.press('Tab');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Space');
    await page.keyboard.press('ArrowUp');
    await page.keyboard.press('Space');
    await page.keyboard.press('Enter');
    await expect(button(page, /u arXiv/)).toBeVisible();
    await page.keyboard.press('Home');
    await page.keyboard.press('ArrowRight');
    await expect(page.locator('[data-subject="bio.ASZ"]')).toHaveCount(0);
    await expect(page.locator('[data-subject="bio.QM"]')).toBeVisible();
});

test('pointer choice preserves search and keyboard Tab changes panes', async ({ page }) => {
    await page.keyboard.press('/');
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('Logan');
    await expect(page.locator('.open-paper')).toHaveCount(0);
    await search.press('Enter');
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await page.keyboard.press('Tab');
    await button(page, 'Expand Agriculture & Biology').click();
    await page.locator('[data-subject="bio.ASZ"] .subject-name').click();
    await expect(page.locator('.subject.cursor')).toContainText('bio.ASZ');
    await page.keyboard.press('Tab');
    await expect(search).toHaveValue('Logan');
    await expect(page.locator('.open-paper:visible')).toHaveCount(1);
    await page.keyboard.press('Enter');
    await expect(page.locator('.paper-title')).toContainText('Modifications');
    await page.keyboard.press('Escape');
    await expect(search).toHaveValue('Logan');
    await page.keyboard.press('Tab');
    await expect(page.locator('.subject.cursor')).toContainText('bio.ASZ');
});
test('a filtered subject tap commits the filter and scopes results', async ({ page }) => {
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await filter.fill('Animal Science');
    await filter.press('ArrowDown');
    await expect(filter).toBeFocused();
    const animal = page.locator('[data-subject="bio.ASZ"] .subject-name');
    await animal.click();
    await expect(animal).toHaveAttribute('aria-pressed', 'true');
    await expect(filter).toHaveValue('Animal Science');
    await page.keyboard.press('Tab');
    const papers = page.locator('.open-paper:visible');
    await expect(papers).toHaveCount(10);
    await expect(papers.filter({ hasText: 'food caching in urban crows' })).toHaveCount(5);
});

test('provider visibility and toggling agree with the native tree', async ({ page }) => {
    await page.keyboard.press('u');
    await selectOnlyProvider(page.getByRole('dialog'), 'arXiv');
    await page.keyboard.press('Enter');
    await expect(button(page, /u arXiv/)).toBeVisible();
    await expect(button(page, 'Expand Dentistry')).toHaveCount(0);
    await page.keyboard.press('u');
    await page.keyboard.press('Space');
    await page.keyboard.press('Enter');
    await expect(button(page, /u All enabled/)).toBeVisible();
    await expect(button(page, 'Expand Dentistry')).toBeAttached();
});

test('cancel returns to the old row and feed sort follows the applied search', async ({ page }) => {
    await page.keyboard.press('End');
    await page.keyboard.press('f');
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await filter.fill('Animal Science');
    await filter.press('Escape');
    await expect(page.locator('.subject.cursor')).toBeInViewport();
    await page.keyboard.press('/');
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('crow');
    await search.press('ArrowDown');
    await expect(search).toBeFocused();
    await button(page, 'Enter Apply').click();
    await expect(button(page, 's Best match')).toBeVisible();
    await page.keyboard.press('s');
    await expect(button(page, 's Most cited')).toBeVisible();
    await page.keyboard.press('s');
    await expect(button(page, 's Newest')).toBeVisible();
    await page.keyboard.press('/');
    await search.fill('Logan');
    await button(page, 'Clear search').click();
    await search.press('Escape');
    await expect(search).toHaveValue('crow');
});

test('suggested questions search the bundled papers and leave the query editable', async ({ page }) => {
    await page.keyboard.press('Tab');
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await page.keyboard.press('Enter');
    await expect(search).toBeFocused();
    await search.press('Escape');

    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await expect(search).toHaveValue('crows tool use');
    await expect(page.locator('.open-paper').first()).toContainText(/crows/i);
    await page.keyboard.press('x');

    await button(page, 'Spatial memory').click();
    await expect(search).toHaveValue('spatial memory');
    await expect(page.locator('.open-paper').first()).toBeVisible();
    await page.keyboard.press('x');

    await button(page, 'Star clusters').click();
    await expect(search).toHaveValue('star clusters');
    await expect(page.locator('.open-paper').first()).toBeVisible();
});

test('recent papers prefill an editable search and submitted terms stay in the session', async ({ page }) => {
    await page.keyboard.press('Tab');
    await button(page, 'r Find a recent paper…').click();
    const dialog = page.getByRole('dialog');
    const first = dialog.locator('.options button').first();
    const title = await first.innerText();
    await first.click();

    const search = page.getByRole('textbox', { name: 'Search papers' });
    await expect(search).toBeFocused();
    await expect(search).toHaveValue(title);
    await expect(page.locator('.open-paper')).toHaveCount(0);
    await search.fill('Logan');
    await search.press('Enter');
    await expect(page.locator('.open-paper')).toHaveCount(1);
    await page.keyboard.press('x');
    await expect(page.getByText('Recent searches')).toBeVisible();
    await button(page, 'Logan').click();
    await expect(search).toHaveValue('Logan');
});

test('DOAJ includes sample papers for a mapped subject', async ({ page }) => {
    await page.keyboard.press('u');
    await selectOnlyProvider(page.getByRole('dialog'), 'DOAJ');
    await page.keyboard.press('Enter');
    await expect(button(page, /u DOAJ/)).toBeVisible();

    await button(page, 'Expand Agriculture & Biology').click();
    await page.locator('[data-subject="bio.ASZ"] .subject-name').click();
    await page.keyboard.press('Tab');
    await expect(
        page.locator('.open-paper:visible').filter({ hasText: 'food caching in urban crows' })
    ).toHaveCount(5);
});

test('switching to DOAJ clears citation sorting and offers relevance only for searches', async ({ page }) => {
    await page.keyboard.press('Enter');
    await button(page, 's Newest').click();
    await expect(button(page, 's Most cited')).toBeVisible();

    await page.keyboard.press('u');
    await selectOnlyProvider(page.getByRole('dialog'), 'DOAJ');
    await page.keyboard.press('Enter');
    await expect(button(page, 's Newest')).toBeDisabled();

    await page.keyboard.press('/');
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('crow');
    await search.press('Enter');
    await expect(button(page, 's Best match')).toBeVisible();
    await page.keyboard.press('s');
    await expect(button(page, 's Newest')).toBeEnabled();
    await page.keyboard.press('s');
    await expect(button(page, 's Best match')).toBeVisible();
});

test('World Bank limits the subject tree to development', async ({ page }) => {
    await page.keyboard.press('u');
    const dialog = page.getByRole('dialog');
    await expect(dialog.locator('.providers button')).toHaveCount(12);
    await selectOnlyProvider(dialog, 'World Bank');
    await button(dialog, 'Enter Apply').click();
    await expect(button(page, 'Expand Agriculture & Biology')).toHaveCount(0);
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await filter.fill('Development');
    await page.locator('[data-subject="soc.DEV"] .subject-name').click();
    await page.keyboard.press('Tab');
    await expect(page.locator('.open-paper')).toHaveCount(5);
});

test('USGS keeps newest order and only returns mapped sample papers', async ({ page }) => {
    const dialog = page.getByRole('dialog');
    await page.keyboard.press('/');
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await search.fill('crow');
    await search.press('Enter');
    await page.keyboard.press('u');
    await selectOnlyProvider(dialog, 'USGS');
    await button(dialog, 'Enter Apply').click();
    await expect(button(page, 's Newest')).toBeDisabled();
    const results = page.locator('.open-paper');
    await expect(results.filter({ hasText: 'food caching in urban crows' })).toHaveCount(5);
    await expect(results.filter({ hasText: 'Jelbert' })).toHaveCount(0);
});

test('checking the final provider restores all enabled', async ({ page }) => {
    await page.keyboard.press('u');
    const dialog = page.getByRole('dialog');
    await button(dialog, 'arXiv').click();
    await expect(button(dialog, 'Custom')).toHaveAttribute('aria-pressed', 'true');
    const count = dialog.getByText('9 of 10 selected');
    await expect(count).toBeVisible();
    await expect(count).toHaveCSS('white-space', 'nowrap');
    await button(dialog, 'arXiv').click();
    await expect(button(dialog, 'All enabled')).toHaveAttribute('aria-pressed', 'true');
});

test('applying unchanged providers keeps the selected paper in view', async ({ page }) => {
    await page.keyboard.press('Home');
    await page.keyboard.press('Enter');
    const paper = page.locator('.open-paper:visible').nth(16);
    await paper.click();
    await expect(paper).toHaveAttribute('aria-pressed', 'true');

    await button(page, /u All enabled/).click();
    await button(page.getByRole('dialog'), 'Enter Apply').click();
    await expect(paper).toHaveAttribute('aria-pressed', 'true');
    await expect(paper).toBeInViewport();
});
