import { readFile } from 'node:fs/promises';
import AxeBuilder from '@axe-core/playwright';
import type { Locator, Page } from '@playwright/test';
import { test, expect, button, rendered, selectTool, start } from './fixtures';

async function checkAccessibility(page: Page) {
    await page.evaluate(() => document.fonts.ready);
    const result = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();

    const issues = result.violations.map(({ id, nodes }) => ({
        id,
        targets: nodes.map((node) => node.target.join(' '))
    }));
    expect.soft(issues).toEqual([]);
}

test('the static site uses the original wordmark and links to real local pages and papers', async ({
    page
}) => {
    const targets = new Map<string, Set<string>>();

    for (const path of ['/', '/docs/', '/shortcuts/', '/changelog/']) {
        await page.goto(path);
        if (path === '/') {
            // Let the opening PDF finish before navigating away in WebKit.
            await expect(rendered(page, 4)).toContainText('Figure 1');
        }

        await expect(page.locator('html')).toHaveCSS('color-scheme', 'dark');
        await expect(page.locator('h1')).toHaveCount(1);
        const logo = page.locator('header .brand img');
        await expect(logo).toBeVisible();
        const image = await page.request.get(await logo.evaluate((element: HTMLImageElement) => element.src));
        expect(await image.body()).toEqual(await readFile('../docs/assets/didakt-dark.svg'));
        const links = await page
            .locator('a[href]')
            .evaluateAll((links) => links.map((link) => (link as HTMLAnchorElement).href));

        for (const link of links) {
            const url = new URL(link);
            if (url.origin !== new URL(page.url()).origin) {
                expect(url.protocol).toBe('https:');
                continue;
            }

            const anchors = targets.get(url.pathname) ?? new Set<string>();
            if (url.hash) {
                anchors.add(url.hash.slice(1));
            }
            targets.set(url.pathname, anchors);
        }
    }

    expect(targets.has('/licenses.txt')).toBe(true);
    expect(targets.has('/credits/')).toBe(false);
    for (const [path, anchors] of targets) {
        const response = await page.request.get(path);
        expect(response.status(), path).toBe(200);
        const source = await response.text();
        for (const anchor of anchors) {
            expect(source, path + '#' + anchor).toContain('id="' + anchor + '"');
        }
    }
});

test('the changelog links each dated entry to its release and accepts direct links', async ({ page }) => {
    await page.goto('/changelog/#v0.2.0');
    await expect(page.getByRole('heading', { name: 'v0.2.0' })).toBeInViewport();

    const entries = page.locator('main section');
    const published = [
        ['v0.5.0', '2026-12-30'],
        ['v0.4.0', '2026-12-29'],
        ['v0.3.0', '2026-12-27'],
        ['v0.2.0', '2026-12-19'],
        ['v0.1.0', '2026-12-15']
    ];

    await expect(entries).toHaveCount(published.length);
    for (const [index, [version, date]] of published.entries()) {
        const entry = entries.nth(index);
        await expect(entry).toHaveAttribute('id', version);
        await expect(entry.locator('time')).toHaveAttribute('datetime', date);
        await expect(entry.getByRole('link', { name: version, exact: true })).toHaveAttribute(
            'href',
            '#' + version
        );
        await expect(entry.getByRole('link', { name: 'GitHub release' })).toHaveAttribute(
            'href',
            'https://github.com/hexaquarks/didakt/releases/tag/' + version
        );
    }
});

test('changelog highlights open the matching guide and return to the release', async ({ page }) => {
    await page.goto('/changelog/#v0.4.0');
    const link = page.getByRole('link', { name: 'Import from Zotero', exact: true });
    await link.click();
    await expect(page).toHaveURL('/docs/#zotero');
    await expect(page.getByRole('heading', { name: 'Import from Zotero' })).toBeInViewport();

    await page.goBack();
    await expect(page).toHaveURL('/changelog/#v0.4.0');
    await expect(link).toBeInViewport();
});

test('visiting the changelog and going back preserves a playground draft', async ({ page, hasTouch }) => {
    await page.goto('/?demo=notes#playground');
    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    const draft = 'Check the units in figure 1.';
    await notes.fill(draft);

    const navigation = page.locator('#navigation');
    const changelog = navigation.getByRole('link', { name: 'Changelog' });
    if (hasTouch) {
        await button(page, 'Open menu').tap();
        await changelog.tap();
    } else {
        await navigation.getByRole('link', { name: 'Shortcuts' }).focus();
        await page.keyboard.press('Tab');
        await expect(changelog).toBeFocused();
        await page.keyboard.press('Enter');
    }

    await expect(page).toHaveURL('/changelog/');
    await expect(navigation.locator('[aria-current="page"]')).toHaveText('Changelog');
    if (hasTouch) {
        await expect(navigation).toBeHidden();
    }

    await page.getByRole('link', { name: 'v0.3.0', exact: true }).press('Enter');
    await expect(page).toHaveURL('/changelog/#v0.3.0');
    await page.goBack();
    await expect(page).toHaveURL('/changelog/');
    await page.goBack();
    await expect(notes).toHaveValue(draft);
});

test('controls wait for scripts while guide links stay available', async ({ page }) => {
    const scripts = Promise.withResolvers<void>();

    await page.route('**/*.js', async (route) => {
        await scripts.promise;
        await route.fallback();
    });

    const install = page.locator('#install');

    try {
        await page.goto('/#install', { waitUntil: 'commit' });
        await expect(button(install, 'Copy command')).toBeDisabled();
        await expect(button(page, 'Try the playground')).toBeDisabled();
        await expect(install.getByRole('link', { name: 'Installation guide' })).toBeVisible();
    } finally {
        scripts.resolve();
    }

    await expect(button(install, 'Copy command')).toBeEnabled();
    await expect(button(page, 'Try the playground')).toBeEnabled();
});

test('the playground and install precede the optional walkthrough', async ({ page }) => {
    await page.goto('/');
    await expect(
        page.locator('main h2').filter({ hasText: /^(Playground|Install Didakt|Playground walkthrough)$/ })
    ).toHaveText(['Playground', 'Install Didakt', 'Playground walkthrough']);
    await expect(page.locator('#playground')).toBeInViewport();
    await page.getByRole('link', { name: 'Walkthrough' }).click();
    await expect(page.locator('#walkthrough')).toBeInViewport();
});

async function expectCommandFits(command: Locator) {
    const code = command.locator('code');
    const copy = button(command, 'Copy command');

    await expect(code).toBeInViewport({ ratio: 1 });
    await expect(copy).toBeInViewport({ ratio: 1 });
    await expect
        .poll(() => code.evaluate((element) => element.scrollWidth <= element.clientWidth))
        .toBe(true);

    const codeBounds = (await code.boundingBox())!;
    const copyBounds = (await copy.boundingBox())!;
    expect(codeBounds.x + codeBounds.width).toBeLessThanOrEqual(copyBounds.x);
}

test('installation methods switch on the homepage and link to the guide', async ({ page }) => {
    const cargoCommand = 'cargo install --locked --git https://github.com/hexaquarks/didakt --tag v0.5.0';

    await page.goto('/#install');
    const install = page.locator('#install');
    await button(install, 'Copy command').click();
    await expect(page.locator('html')).toHaveAttribute('data-copied', 'brew install hexaquarks/tap/didakt');

    await page.evaluate(() => Object.defineProperty(navigator, 'clipboard', { value: undefined }));
    await button(install, 'Copy command').click();
    await expect(install.getByRole('status')).toHaveText('Copy unavailable. Select the text.');

    // WebKit can cancel the opening PDF request when leaving either homepage visit.
    await expect(rendered(page, 4)).toContainText('Figure 1');
    await page.reload();

    await button(install, 'Cargo').click();
    await expect(install.locator('code')).toHaveText(cargoCommand);
    await expectCommandFits(install.locator('.command'));
    const guide = install.getByRole('link', { name: 'Installation guide' });
    await expect(guide).toBeInViewport({ ratio: 1 });
    await button(install, 'Copy command').click();
    await expect(page.locator('html')).toHaveAttribute('data-copied', cargoCommand);
    await button(install, 'Download').click();
    await expect(install.getByRole('link', { name: 'Download' })).toHaveAttribute(
        'href',
        'https://github.com/hexaquarks/didakt/releases/tag/v0.5.0'
    );
    await button(install, 'Homebrew').click();
    await expect(install.locator('code')).toHaveText('brew install hexaquarks/tap/didakt');

    await expect(rendered(page, 4)).toContainText('Figure 1');
    await guide.click();
    await expect(page).toHaveURL(/\/docs\/#install$/);
    await expect(install.locator('h2')).toHaveText('Install Didakt');
    await expect(install.locator('details')).toHaveCount(0);
    await expect(install.getByRole('heading', { level: 3 })).toHaveText([
        'Homebrew (macOS and Linux)',
        'Download a binary',
        'Build with Cargo',
        'Run from source',
        'If a Cargo build reports missing tools or libraries',
        'PDF tools'
    ]);
    await expect(install.getByRole('link', { name: 'Download' })).toHaveAttribute(
        'href',
        'https://github.com/hexaquarks/didakt/releases/tag/v0.5.0'
    );
    await expect(install).toContainText('didakt-x86_64-pc-windows-msvc.zip');
    await expect(install).toContainText('Windows Smart App Control may block the unsigned executable');
    await expect(install).toContainText('Install Didakt 0.5.0, then run didakt.');

    await expect(install.locator('.command code')).toHaveText([
        'brew install hexaquarks/tap/didakt',
        cargoCommand,
        'git clone https://github.com/hexaquarks/didakt.git',
        'cd didakt',
        'cargo run --locked'
    ]);

    const cargo = install.locator('.command').filter({ hasText: 'cargo install' });
    await cargo.scrollIntoViewIfNeeded();
    await expectCommandFits(cargo);
    await page.locator('html').evaluate((element) => element.removeAttribute('data-copied'));
    await button(cargo, 'Copy command').click();
    await expect(page.locator('html')).toHaveAttribute('data-copied', cargoCommand);

    await page.goto('/docs/#run-from-source');
    await expect(install.getByRole('heading', { name: 'Run from source' })).toBeInViewport();
    await install.getByRole('link', { name: 'Cargo', exact: true }).click();
    await expect(page).toHaveURL(/\/docs\/#source$/);
    await expect(install.getByRole('heading', { name: 'Build with Cargo' })).toBeInViewport();
});

test('the guide and shortcuts work on a direct visit, filtered searches and empty states', async ({
    page
}) => {
    await page.goto('/docs/');
    await page.getByRole('navigation', { name: 'On this page' }).getByText('Notes and notebooks').click();
    await page.getByRole('link', { name: 'editor shortcuts' }).click();
    await expect(page).toHaveURL(/\/shortcuts\/#notes$/);

    const filter = page.getByRole('searchbox', { name: 'Search shortcuts' });
    await filter.fill('prefix browse');
    await expect(page.getByText('Open Browse for a new paper tab')).toBeVisible();
    await filter.fill('ctrl+x browse');
    await expect(page.getByText('Open Browse for a new paper tab')).toBeVisible();
    await filter.fill('/level');
    await expect(page.getByText('Choose explanation level')).toBeVisible();
    await filter.fill('zotero');
    await expect(page.locator('.binding kbd')).toHaveText('i');
    await filter.fill('this is not a real binding');
    await expect(page.getByText('No shortcuts found')).toBeVisible();
    await button(page, 'Show all shortcuts').click();
    await expect(filter).toBeFocused();
    await expect(page.locator('.binding')).toHaveCount(164);
    await expect(page.getByText('About Didakt', { exact: true })).toBeVisible();
});

test('illustrated examples open their playground panes and preserve edits', async ({ page }) => {
    await page.goto('/docs/#notes');
    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    const draft = 'Compare the U-tube in the two studies.';

    for (const feature of ['notes', 'browse', 'sections', 'citations']) {
        const link = page.locator('figure a[href="/?demo=' + feature + '#playground"]');
        const image = page.locator('figure img[src="/guide/' + feature + '.webp"]');
        await link.scrollIntoViewIfNeeded();
        await expect
            .poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth))
            .toBeGreaterThan(0);
        await link.click();
        await expect(page.locator('#playground')).toBeInViewport();
        if (feature === 'notes') {
            await expect(notes).toBeVisible();
            await notes.fill(draft);
        } else if (feature === 'sections') {
            await expect(page.getByRole('complementary', { name: 'Paper navigation' })).toBeVisible();
            await expect(page.locator('.count')).toHaveText('4/9');
        } else if (feature === 'browse') {
            await expect(page.locator('.papers .result')).toHaveCount(2);
        } else {
            await expect(button(page, 'References 1')).toBeVisible();
        }
        await page.goBack();
        await expect(page.locator('h1')).toHaveText('Getting started');
    }
    await page.locator('figure a[href="/?demo=notes#playground"]').click();
    await expect(notes).toHaveValue(draft);
});

test('returning to the same Sections example keeps the linked drawer open', async ({ page }) => {
    await page.goto('/?demo=sections#playground');
    const docs = page.locator('footer').getByRole('link', { name: 'Docs' });
    const drawer = page.getByRole('complementary', { name: 'Paper navigation' });
    await expect(drawer).toBeVisible();

    for (const method of ['history', 'guide']) {
        await docs.click();
        const example = page.locator('figure a[href="/?demo=sections#playground"]');
        await expect(example).toBeVisible();
        if (method === 'history') {
            await page.goBack();
        } else {
            await example.click();
        }
        await expect(button(drawer, /The six experiments/)).toBeFocused();
    }
});

test('browser history restores the linked example in both directions', async ({ page }) => {
    await page.goto('/docs/#read');
    const drawer = page.getByRole('complementary', { name: 'Paper navigation' });
    const results = page.locator('.papers .result');
    const guide = page.getByRole('heading', { level: 1, name: 'Getting started' });
    await page.locator('figure a[href="/?demo=sections#playground"]').click();
    await expect(drawer).toBeVisible();
    await page.locator('footer').getByRole('link', { name: 'Docs' }).click();
    await page.locator('figure a[href="/?demo=browse#playground"]').click();
    await expect(results).toHaveCount(2);

    await page.goBack();
    await expect(guide).toBeVisible();
    await page.goBack();
    await expect(page).toHaveURL(/demo=sections#playground$/);
    await expect(drawer).toBeVisible();
    await page.goForward();
    await expect(guide).toBeVisible();
    await page.goForward();
    await expect(page).toHaveURL(/demo=browse#playground$/);
    await expect(results).toHaveCount(2);
});

test('returning to the guide cancels a pending reset without discarding a draft', async ({ page }) => {
    await page.goto('/docs/#read');
    const openNotes = page.locator('figure a[href="/?demo=notes#playground"]');
    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    await openNotes.click();
    await notes.fill('Compare p. 4 with p. 8');
    await page.goBack();
    await page.locator('figure a[href="/?demo=sections#playground"]').click();
    await expect(page.getByRole('complementary', { name: 'Paper navigation' })).toBeVisible();
    await button(page, 'Reset playground').click();
    await expect(page.getByRole('dialog')).toBeVisible();

    await page.goBack();
    await page.locator('figure a[href="/?demo=browse#playground"]').click();
    await expect(page.locator('.papers .result')).toHaveCount(2);
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await page.locator('.papers .result .open-paper').first().click({ trial: true });
    await page.goBack();
    await openNotes.click();
    await expect(notes).toHaveValue('Compare p. 4 with p. 8');
});

test('direct example links open Sections and ignore unknown features', async ({ page }) => {
    await page.goto('/?demo=sections#playground');
    const drawer = page.getByRole('complementary', { name: 'Paper navigation' });
    await expect(drawer).toBeVisible();
    await expect(button(drawer, /The six experiments/)).toBeFocused();
    await checkAccessibility(page);

    await page.goto('/?demo=unknown#playground');
    await expect(page.locator('.pdf-scroll')).toBeVisible();
    await expect(drawer).toBeHidden();
});

test('expand, reset and return from documentation without losing draft notes', async ({ page }) => {
    await start(page);
    await button(page, 'Expand playground').click();
    await expect(page.locator('.expanded')).toBeVisible();
    await selectTool(page, 'Notes');
    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    await notes.fill('A draft note.');
    await button(page, 'Reset playground').click();
    await button(page.getByRole('dialog'), 'Cancel').click();
    await expect(notes).toHaveValue('A draft note.');
    await page.keyboard.press('Escape');
    await expect(page.locator('.expanded')).toHaveCount(0);

    await page.locator('footer').getByRole('link', { name: 'Docs' }).click();
    await page.locator('#chat').getByRole('link', { name: 'playground', exact: true }).click();
    await expect(notes).toHaveValue('A draft note.');
    await button(page, 'Reset playground').click();
    await button(page.getByRole('dialog'), 'Reset playground').click();
    await selectTool(page, 'Notes');
    await expect(notes).toHaveValue(/Figure 1/);
});

test('the study links always return to the correct paper and figure', async ({ page }) => {
    await start(page);
    await page.locator('[data-tab="0006368"] .select-tab').click();
    await button(page, 'Explore citations').click();
    await expect(button(page, 'Cited by 1')).toBeVisible();
    await button(page, 'Open paper notes').click();
    await expect(page.getByRole('textbox', { name: 'Paper notes' })).toHaveValue(/Figure 1/);
    await button(page, 'Page 4, read the result').click();
    await expect(page.locator('.count')).toHaveText('4/9');
});

test('WCAG A and AA rules across the home page, results and static guides', async ({ page }) => {
    test.setTimeout(60000);
    await start(page);
    await checkAccessibility(page);
    await button(page, 'Browse papers').click();
    await checkAccessibility(page);

    for (const route of ['/docs/', '/shortcuts/', '/changelog/']) {
        await page.goto(route);
        await checkAccessibility(page);
    }
});

test('the compact menu supports keyboard navigation, dismissal and same-site links', async ({
    page,
    isMobile
}) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await page.goto('/');
    const menu = button(page, 'Open menu');
    const navigation = page.getByRole('navigation', { name: 'Main' });

    await expect(menu).toBeEnabled();
    await menu.focus();
    await page.keyboard.press('Enter');
    await expect(navigation.getByRole('link', { name: 'Playground' })).toBeFocused();
    if (!isMobile) {
        await page.keyboard.press('Tab');
        await expect(navigation.getByRole('link', { name: 'Docs' })).toBeFocused();
    }
    await page.keyboard.press('Escape');
    await expect(menu).toBeFocused();

    await menu.click();
    await page.getByRole('heading', { level: 1 }).click({ position: { x: 5, y: 10 } });
    await expect(navigation).toBeHidden();
    if (isMobile) {
        await menu.tap();
        await navigation.getByRole('link', { name: 'Docs' }).tap();
    } else {
        await menu.click();
        await navigation.getByRole('link', { name: 'Docs' }).click();
    }
    await expect(page).toHaveURL(/\/docs\/$/);
    await expect(navigation).toBeHidden();
});

test('toolbar focus returns after cancelling reset or paper details', async ({ page }) => {
    await start(page);
    const reset = button(page, 'Reset playground');
    await reset.press('Enter');
    await button(page.getByRole('dialog'), 'Cancel').press('Enter');
    await expect(reset).toBeFocused();

    await page.setViewportSize({ width: 320, height: 568 });
    const title = page.locator('.paper-title button').first();
    await title.press('Enter');
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveJSProperty('scrollTop', 0);
    await expect(button(dialog, 'Close dialog')).toBeInViewport({ ratio: 1 });
    await page.keyboard.press('Escape');
    await expect(title).toBeFocused();
});

test('pointer cancellation restores each dialog opener', async ({ page, isMobile }) => {
    await start(page);
    const reset = button(page, 'Reset playground');
    const title = page.locator('.paper-title button').first();
    const dialog = page.getByRole('dialog');

    for (const opener of [reset, title]) {
        if (isMobile) {
            await opener.tap();
            await button(dialog, 'Close dialog').tap();
        } else {
            await opener.click();
            await button(dialog, 'Close dialog').click();
        }
        await expect(opener).toBeFocused();
    }
});

test('keyboard traversal reveals the entire focused tab at 320 px', async ({ page, browserName }) => {
    await page.setViewportSize({ width: 320, height: 568 });
    await start(page);
    const tabs = page.locator('.paper-tab');
    await expect(tabs).toHaveCount(3);
    await tabs.first().locator('.select-tab').focus();

    for (const control of await tabs.getByRole('button').all()) {
        if (browserName === 'webkit') {
            await control.focus();
        }
        await expect(control).toBeFocused();
        await expect(control).toBeInViewport({ ratio: 1 });
        if (browserName === 'chromium') {
            await page.keyboard.press('Tab');
        }
    }
});

test('keyboard focus remains visible on selected paper and compact pane controls', async ({ page }) => {
    await start(page);
    const active = page.locator('.paper-tab:has([aria-pressed="true"])');
    const controls = [active.locator('.select-tab'), active.locator('.close-tab')];

    await page.setViewportSize({ width: 390, height: 844 });
    controls.push(page.locator('.mobile-nav [aria-pressed="true"]'));
    for (const control of controls) {
        // WebKit treats programmatic focus as a pointer interaction until a non-modifier key.
        await control.press('F2');
        await expect(control).toHaveCSS('outline-style', 'solid');
        await expect(control).toHaveCSS('outline-color', 'rgb(0, 0, 0)');
    }
});

test('the field guide opens fresh results from the subject picker', async ({ page }) => {
    await start(page);
    await button(page, 'Browse papers').click();
    await page.keyboard.press('f');
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await filter.fill('modeling');
    await button(page, 'Find Jelbert’s papers').click();
    const search = page.getByRole('textbox', { name: 'Search papers' });
    await expect(search).toBeVisible();
    await expect(search).toHaveValue('Jelbert');
    await expect(page.locator('.open-paper:visible')).toHaveCount(2);
    await page.keyboard.press('f');
    await expect(filter).toHaveValue('');
});

test('the field guide pairs each experiment with its source in the reader', async ({ page, isMobile }) => {
    await start(page);
    const plate = page.getByRole('group', { name: 'Water displacement experiments' });
    const choices = plate.getByRole('radio');
    const result = page.locator('figcaption [aria-live]');
    const findings = ['76%', '88%', '89%', 'two drops', '87%', 'about half'];

    await expect(choices).toHaveCount(findings.length);
    for (const [index, finding] of findings.entries()) {
        const label = plate.locator('label').nth(index);
        if (isMobile) {
            await label.tap();
        } else {
            await label.click();
        }

        await expect(choices.nth(index)).toBeChecked();
        await expect(result).toContainText(finding);
        await expect(button(result, 'Page ' + (index ? 5 : 4) + ', read the result')).toBeVisible();
    }

    await choices.last().press('ArrowLeft');
    await expect(choices.nth(4)).toBeChecked();
    await expect(result).toContainText('87%');
    await page.locator('[data-tab="0006368"] .select-tab').click();
    await button(result, 'Page 5, read the result').click();
    await expect(page.locator('.count')).toHaveText('5/9');
    await expect(page.locator('.pdf-scroll [data-page="5"] .pdf-text')).toContainText('Experiment 5');

    await button(page, 'Find Jelbert’s papers').click();
    await expect(page.getByRole('textbox', { name: 'Search papers' })).toHaveValue('Jelbert');
    await expect(page.locator('.open-paper')).toHaveCount(2);
    await button(page, 'Clear search').click();
    await expect(page.getByText('Choose a subject or search papers')).toBeVisible();
});

test('guide navigation tracks reading position without rewriting the link', async ({ page }) => {
    await page.goto('/docs/#read');
    const current = page
        .getByRole('navigation', { name: 'On this page' })
        .locator('[aria-current="location"]');
    await expect(current).toHaveText('Read a PDF');
    await page.locator('#notes').evaluate((section) => section.scrollIntoView());
    await expect(current).toHaveText('Notes and notebooks');
    await expect(page).toHaveURL(/#read$/);
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    await expect(current).toHaveText('Troubleshooting');
    await page.evaluate(() => window.scrollTo(0, 0));
    await expect(current).toHaveText('Installation');
});

test('wheel scrolling updates the guide while the pointer stays over a different link', async ({
    page,
    hasTouch
}) => {
    await page.goto('/');
    await expect(rendered(page, 4)).toContainText('Figure 1');
    await expect(page.locator('svg.raven')).toBeVisible();
    if (hasTouch) {
        await button(page, 'Open menu').click();
    }
    await page.locator('header').getByRole('link', { name: 'Docs', exact: true }).click();
    const nav = page.getByRole('navigation', { name: 'On this page' });
    const current = nav.locator('[aria-current="location"]');
    await expect(current).toHaveText('Installation');
    if (hasTouch) {
        await page.locator('#cite').evaluate((node) => node.scrollIntoView());
    } else {
        await page.mouse.wheel(0, 500);
        const first = nav.getByRole('link', { name: 'Installation' });
        await first.hover();
        const distance = await page
            .locator('#cite')
            .evaluate((node) => node.getBoundingClientRect().top - 80);
        await page.mouse.wheel(0, distance);
        await expect(current).toHaveText('Citations and export');
        await expect(first).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
    }
    await expect(current).toHaveText('Citations and export');
    await page.locator('#browse').evaluate((node) => node.scrollIntoView());
    await expect(current).toHaveText('Find a paper');
});

test('the plain-text licenses cover all six bundled PDFs', async ({ page }) => {
    const response = await page.request.get('/licenses.txt');
    expect(response.headers()['content-type']).toContain('text/plain');
    const text = await response.text();
    expect(text).toContain('MIT License');
    expect(text).toContain('CC BY 4.0');
    expect(text).toContain('PDF.js');
    const papers = [...text.matchAll(/doi\.org\/10\.1371\/journal\.pone\.(\d+)/g)];
    expect(papers).toHaveLength(6);
    for (const [, id] of papers) {
        const pdf = await page.request.get('/papers/' + id + '.pdf');
        expect((await pdf.body()).subarray(0, 5).toString()).toBe('%PDF-');
    }
});

test('the terminal caret keeps blinking after a click unless motion is reduced', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('/');
    await expect(rendered(page, 4)).toContainText('Figure 1');
    await page.locator('h1').click();
    const cursor = page.locator('.cursor');
    await expect(cursor).toHaveCSS('animation-iteration-count', 'infinite');
    await expect(cursor).toHaveCSS('animation-play-state', 'running');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await expect(cursor).toHaveCSS('animation-name', 'none');
});

test('the homepage highlights search and the guide lists all ten providers', async ({ page, hasTouch }) => {
    await page.goto('/');
    await expect(page.locator('.summary')).toContainText('Search millions of papers across 10 providers');
    await expect(page.locator('.summary')).not.toContainText('Zotero');

    if (hasTouch) {
        await button(page, 'Open menu').click();
    }
    const docs = page.locator('header').getByRole('link', { name: 'Docs' });
    if (!hasTouch) {
        await docs.hover();
        await expect(docs).toHaveCSS('text-decoration-line', 'none');
    }
    await docs.click();

    await page.getByRole('link', { name: 'Search providers' }).click();
    await expect(page.locator('#providers dt')).toHaveText([
        'arXiv',
        'OpenAlex',
        'Europe PMC',
        'DOAJ',
        'HAL',
        'PsyArXiv',
        'OSTI',
        'World Bank',
        'eLife',
        'USGS'
    ]);
    await expect(page.locator('#library')).toContainText('Zotero RDF');
    await expect(page.locator('#help')).toContainText('Open in PDF viewer');
});

test('paper details show the abstract and copy the reference link', async ({ page }) => {
    await start(page);
    await page.locator('.paper-title button').first().press('Enter');
    const dialog = page.getByRole('dialog');
    await expect(dialog.getByRole('heading', { name: 'Abstract' })).toBeVisible();
    const source = dialog.getByRole('link', { name: 'Europe PMC PMC3966847' });
    await expect(source).toHaveAttribute('href', 'https://europepmc.org/article/PMC/PMC3966847');
    await expect(source).toHaveAttribute('target', '_blank');
    await expect(dialog).toContainText('2014-03-26');
    await expect(dialog.locator('.summary')).toHaveCSS('user-select', 'text');
    await expect.poll(() => dialog.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);

    await page.keyboard.press('d');
    await expect(page.locator('html')).toHaveAttribute(
        'data-copied',
        'https://doi.org/10.1371/journal.pone.0092895'
    );
    await page.keyboard.press('y');
    await expect(dialog).toHaveAccessibleName('Cite paper');
});
