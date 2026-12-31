<script lang="ts">
    import { TriangleAlert, SquareTerminal } from '@lucide/svelte';
    import Guide from '../../lib/components/Guide.svelte';
    import Command from '../../lib/components/Command.svelte';
    import { brew, cargo, download, version, type Example } from '../../lib/site';

    const kitty = {
        name: 'Kitty Unicode placeholders',
        url: 'https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders'
    };
    const inlineImages = {
        name: 'Inline images protocol',
        url: 'https://iterm2.com/documentation-images.html'
    };
    const sixel = {
        name: 'Sixel graphics format',
        url: 'https://vt100.net/docs/vt3xx-gp/chapter14.html'
    };

    const terminals = [
        { name: 'Ghostty', url: 'https://ghostty.org/', protocol: kitty },
        { name: 'Kitty', url: 'https://sw.kovidgoyal.net/kitty/', version: '0.28.0', protocol: kitty },
        { name: 'WezTerm', url: 'https://wezterm.org/', protocol: inlineImages },
        { name: 'iTerm2', url: 'https://iterm2.com/', protocol: inlineImages },
        {
            name: 'Windows Terminal',
            url: 'https://github.com/microsoft/terminal',
            version: '1.22.10352.0',
            protocol: sixel
        },
        { name: 'Rio', url: 'https://rioterm.com/', protocol: kitty },
        { name: 'foot', url: 'https://codeberg.org/dnkl/foot', protocol: sixel },
        { name: 'mlterm', url: 'https://mlterm.sourceforge.net/', protocol: sixel },
        { name: 'Konsole', url: 'https://apps.kde.org/konsole/', protocol: sixel, support: 'Limited' }
    ];

    const chapters = [
        { group: 'Setup', id: 'install', title: 'Installation' },
        { id: 'terminal-compatibility', title: 'Terminal compatibility' },
        { group: 'Working with papers', id: 'browse', title: 'Find a paper' },
        { id: 'providers', title: 'Search providers' },
        { id: 'read', title: 'Read a PDF' },
        { id: 'library', title: 'Queue and projects' },
        { id: 'notes', title: 'Notes and notebooks' },
        { group: 'Export and support', id: 'cite', title: 'Citations and export' },
        { id: 'chat', title: 'AI Chat' },
        { id: 'help', title: 'Troubleshooting' }
    ];
</script>

<svelte:head>
    <title>Docs — Didakt</title>
    <meta
        name="description"
        content="Install Didakt on macOS, Linux or Windows x64. Find research papers, read PDFs, save notes and export a bibliography from the terminal."
    />
</svelte:head>

{#snippet example(feature: Example, caption: string, alt: string, width: number, height: number)}
    <figure>
        <img src={'/guide/' + feature + '.webp'} {width} {height} {alt} loading="lazy" />
        <figcaption>
            <a href={'/?demo=' + feature + '#playground'} aria-label={'Open in playground — ' + caption}>
                <SquareTerminal size={16} /> Open in playground
            </a>
        </figcaption>
    </figure>
{/snippet}

<Guide
    {chapters}
    class="docs-guide"
    title="Getting started"
    summary="Install Didakt, find a paper and bring its references into your next draft."
>
    <section id="install">
        <h2>Install Didakt</h2>
        <h3><a href="https://brew.sh/" target="_blank" rel="noreferrer">Homebrew</a> (macOS and Linux)</h3>
        <Command command={brew} />
        <p>Run <code>didakt</code> to open your library.</p>

        <h3>Download a binary</h3>
        <p><a href={download} target="_blank" rel="noreferrer">Download</a> the archive for your system.</p>
        <ul>
            <li>
                <strong>macOS and Linux</strong> — Choose <code>aarch64</code> for Apple silicon or ARM64, or
                <code>x86_64</code>
                for Intel or AMD. Run <code>./didakt</code> from the extracted folder.
            </li>
            <li>
                <strong>Windows x64</strong> — Extract the entire
                <code>didakt-x86_64-pc-windows-msvc.zip</code>
                into a fresh folder. Open PowerShell there and run <code>.\didakt.exe</code>. Windows Smart
                App Control may block the unsigned executable.
            </li>
        </ul>
        <p>
            Linux archives require glibc 2.35 or later on <code>x86_64</code> and 2.39 or later on ARM64. For
            older versions, <a href="#source">build with Cargo</a>.
        </p>
        <p>
            If Linux reports missing libraries, install the D-Bus runtime (<code>libdbus-1-3</code> on Debian
            and Ubuntu) for <code>libdbus-1.so.3</code>, or the OpenSSL 3 runtime for <code>libssl.so.3</code>
            or <code>libcrypto.so.3</code> (ARM64 only).
        </p>

        <h3 id="source">Build with Cargo</h3>
        <p>
            If you don’t have Rust and Cargo, install them with
            <a href="https://rustup.rs/" target="_blank" rel="noreferrer">rustup</a>.
        </p>
        <p>Install the latest stable version, then run <code>didakt</code>.</p>
        <Command command={cargo} />

        <h3 id="run-from-source">Run from source</h3>
        <p>
            Use <a href="https://git-scm.com/install" target="_blank" rel="noreferrer">Git</a> and
            <a href="#source">Cargo</a> to run the latest code on <code>main</code>.
        </p>
        <Command command="git clone https://github.com/hexaquarks/didakt.git" />
        <Command command="cd didakt" />
        <Command command="cargo run --locked" />

        <h3>If a Cargo build reports missing tools or libraries</h3>
        <ul>
            <li>
                <strong>macOS</strong> — If the compiler or linker is missing, run
                <code>xcode-select --install</code> to get the Command Line Tools.
            </li>
            <li>
                <strong>Linux</strong> — Use your package manager for missing C build tools,
                <code>pkg-config</code> or development headers for D-Bus and OpenSSL. On Debian or Ubuntu, run
                <code>sudo apt install build-essential pkg-config libdbus-1-dev libssl-dev</code>.
            </li>
            <li>
                <strong>Windows</strong> — If the MSVC tools are missing, select
                <strong>Desktop development with C++</strong> in
                <a
                    href="https://learn.microsoft.com/en-us/cpp/overview/acquire-msvc"
                    target="_blank"
                    rel="noreferrer"
                >
                    Microsoft C++ Build Tools
                </a>.
            </li>
        </ul>

        <h3 id="pdf-tools">PDF tools</h3>
        <p>
            Homebrew installs MuPDF’s <code>mutool</code> with Didakt. Keep the Windows ZIP’s
            <code>mutool.exe</code>
            beside <code>didakt.exe</code>.
        </p>
        <p>
            For Cargo builds, source runs and macOS or Linux archives, run <code>mutool -v</code>. Install it
            only if missing.
        </p>
        <ul>
            <li>
                <strong>macOS or Linux with Homebrew</strong> — Run <code>brew install mupdf-tools</code>.
            </li>
            <li>
                <strong>Debian or Ubuntu</strong> — Run <code>sudo apt install mupdf-tools</code>. For
                internal PDF links on Ubuntu 24.04, use the Homebrew version.
            </li>
            <li>
                <strong>Windows</strong> — Copy <code>mutool.exe</code> from Didakt’s Windows ZIP to a folder
                already on your <code>PATH</code>. MuPDF may need the Microsoft Visual C++ x64
                Redistributable.
            </li>
        </ul>
    </section>

    <section id="terminal-compatibility">
        <h2>Terminal compatibility</h2>
        <p>Didakt detects your terminal’s graphics support to display PDF pages, figures and thumbnails.</p>
        <table aria-label="Terminal graphics support">
            <thead>
                <tr>
                    <th scope="col">Terminal</th><th scope="col">Protocol</th><th scope="col">Support</th>
                </tr>
            </thead>
            <tbody>
                {#each terminals as terminal}
                    <tr>
                        <th scope="row">
                            <a href={terminal.url} target="_blank" rel="noreferrer">{terminal.name}</a>
                            {#if terminal.version}
                                <span>≥ {terminal.version}</span>
                            {/if}
                        </th>
                        <td>
                            <a href={terminal.protocol.url} target="_blank" rel="noreferrer">
                                {terminal.protocol.name}
                            </a>
                        </td>
                        <td class={{ limited: terminal.support === 'Limited' }}>
                            {terminal.support ?? 'Built-in'}
                        </td>
                    </tr>
                {/each}
                <tr>
                    <th scope="row">No graphics support</th>
                    <td>Plain text</td>
                    <td class="fallback">Fallback</td>
                </tr>
            </tbody>
        </table>
        <p>
            Without graphics support, Didakt automatically falls back to searchable PDF text. Graphics support
            may vary inside terminal multiplexers.
        </p>
    </section>

    <section id="browse">
        <h2>Find a paper</h2>
        <p>
            Press <kbd>prefix</kbd> (default <kbd>Ctrl-x</kbd>), then the next key.
        </p>
        <ol>
            <li>
                Open <strong>Browse</strong> from the library tree or press <kbd>prefix</kbd> <kbd>n</kbd>.
            </li>
            <li>
                Pick a subject. Press <kbd>/</kbd> to search for papers or <kbd>f</kbd> to find a subject by name.
            </li>
            <li>
                In the results, read the abstract with <kbd>b</kbd> and open a paper with <kbd>Enter</kbd>.
            </li>
        </ol>
        <p>
            Open Settings with <kbd>prefix</kbd> <kbd>s</kbd> to choose providers or limit results to papers with
            readable PDFs.
        </p>
        {@render example(
            'browse',
            'Browse',
            'Two crow studies in Browse match the author search for Jelbert.',
            1582,
            720
        )}
        <h3>Follow a subject</h3>
        <p>
            Select a subject and press <kbd>s</kbd> to star it. Open <strong>What’s new</strong>
            to see recent papers from the subjects you follow. Press <kbd>f</kbd> to show unread papers and
            <kbd>m</kbd> to change a paper’s read status. Press <kbd>b</kbd> to browse more subjects.
        </p>
    </section>

    <section id="providers">
        <h2>Search providers</h2>
        <p>
            Didakt {version} covers 10 providers across 26 research fields. Press <kbd>u</kbd> in Browse or What’s
            new to choose providers for each view separately.
        </p>
        <dl class="providers">
            <dt>arXiv</dt>
            <dd>Preprints in physics, mathematics and computer science</dd>
            <dt>OpenAlex</dt>
            <dd>Research across disciplines</dd>
            <dt>Europe PMC</dt>
            <dd>Biomedical and life science articles and preprints</dd>
            <dt>DOAJ</dt>
            <dd>Articles in open access journals</dd>
            <dt>HAL</dt>
            <dd>Research in the sciences and humanities</dd>
            <dt>PsyArXiv</dt>
            <dd>Psychology and behavioral science preprints</dd>
            <dt>OSTI</dt>
            <dd>Energy research and technical reports</dd>
            <dt>World Bank</dt>
            <dd>Working papers on economics and development</dd>
            <dt>eLife</dt>
            <dd>Biology and medicine research articles</dd>
            <dt>USGS</dt>
            <dd>Scientific reports on geology, water and ecosystems</dd>
        </dl>
    </section>

    <section id="read">
        <h2>Read a PDF</h2>
        <p>
            Open two papers to compare them in separate tabs. Switch between them with
            <kbd>prefix</kbd> <kbd>[</kbd> and <kbd>prefix</kbd> <kbd>]</kbd>. Press <kbd>prefix</kbd>
            <kbd>p</kbd> to focus the PDF.
        </p>
        <p>
            Scroll with the wheel or <kbd>j</kbd> and <kbd>k</kbd>. Turn a page with the left and right
            arrows. Press <kbd>w</kbd> to fit the width or <kbd>0</kbd> to see a whole page. Select a thumbnail
            to jump to a figure.
        </p>
        <h3>Jump to a section</h3>
        <p>
            Press <kbd>t</kbd> to open <strong>Sections</strong>. If the PDF has an outline, type <kbd>/</kbd>
            to filter its headings. Press <kbd>Enter</kbd> to jump to a heading and <kbd>b</kbd> to go back. The
            playground includes a hand-built outline for each sample paper.
        </p>
        {@render example(
            'sections',
            'PDF sections',
            'The Sections panel beside the crow experiment diagrams on page 4.',
            1538,
            908
        )}
        <h3>Mark a passage</h3>
        <p>
            Select text and press <kbd>h</kbd> to highlight it. Press <kbd>c</kbd> to choose a color or
            <kbd>u</kbd> to remove the highlight. Press <kbd>Shift</kbd> + <kbd>A</kbd>
            to open <strong>Annotations</strong> and return to a passage.
        </p>
    </section>

    <section id="library">
        <h2>Queue and projects</h2>
        <p>
            Press <kbd>s</kbd> in a PDF to bookmark the paper. Find it in <strong>Saved papers</strong>
            by title, author or paper ID. Press <kbd>c</kbd> in that list to clear search and subject filters.
        </p>
        <h3 id="zotero">Import from Zotero</h3>
        <p>
            Export your library from Zotero as <strong>Zotero RDF</strong>. In <strong>Saved papers</strong>,
            press
            <kbd>i</kbd>, enter the RDF file path and review the import before confirming. This is a one-time
            import. Changes in Didakt won’t sync back to Zotero.
        </p>
        <h3>Set a reading order</h3>
        <p>
            Select a paper and press <kbd>a</kbd> for Actions. Choose <strong>Add to queue</strong>
            or <strong>Bookmark &amp; queue</strong>. In <strong>Reading queue</strong>, press <kbd>f</kbd> to
            finish the paper. Press <kbd>u</kbd> to undo a finish or removal.
        </p>
        <h3>Collect papers for a project</h3>
        <p>
            Open <strong>Manage projects</strong> and press <kbd>n</kbd> to name a project. Open it and press
            <kbd>+</kbd>
            to browse saved papers. Mark editions with <kbd>Space</kbd>
            and add them with <kbd>Enter</kbd>. Removing a paper from a project leaves it in your library.
        </p>
    </section>

    <section id="notes">
        <h2>Notes and notebooks</h2>
        <p>
            Open <strong>Notes</strong> with <kbd>prefix</kbd> <kbd>2</kbd> to write beside the paper. To keep
            a result traceable, open the page that reports it and choose
            <strong>Insert link to PDF page</strong> from <kbd>prefix</kbd> <kbd>a</kbd>. Find your paper
            notes together in <strong>All notes</strong>.
        </p>
        {@render example(
            'notes',
            'Paper notes',
            'A note compares the water level and the hidden connection in the U-tube on page 4.',
            1920,
            710
        )}
        <p>
            Use a project notebook to compare findings across papers. While editing, press
            <kbd>prefix</kbd> <kbd>i</kbd> to insert a source and <kbd>prefix</kbd> <kbd>g</kbd>
            to review your sources. Press <kbd>prefix</kbd> <kbd>e</kbd> to export the note as Markdown.
        </p>
        <p>
            The standard editor uses <kbd>Ctrl-u</kbd> to undo and <kbd>Ctrl-r</kbd> to redo. Vim mode adds
            Normal, Insert and Visual modes. See the <a href="/shortcuts/#notes">editor shortcuts</a>.
        </p>
    </section>

    <section id="cite">
        <h2>Citations and export</h2>
        <p>
            With a paper open, press <kbd>prefix</kbd> <kbd>3</kbd>.
            <strong>References</strong> lists earlier work the authors cited.
            <strong>Cited by</strong> looks forward to papers that cite this one. Coverage depends on the
            source. Press <kbd>Space</kbd> to filter for available PDFs.
        </p>
        {@render example(
            'citations',
            'Citations',
            'Citations shows the earlier string-pulling study under References.',
            1920,
            710
        )}
        <p>
            To cite one paper, choose <strong>Cite</strong> in Actions. Didakt formats the selected edition as APA
            7, BibTeX, IEEE or Chicago author-date. Check the authors and publication details against the PDF before
            submitting.
        </p>
        <p>
            To export a set, press <kbd>e</kbd> in a project’s paper list. Choose BibTeX for a
            <code>.bib</code>
            file or RIS for a reference manager. To export only works cited in a notebook, press <kbd>e</kbd> in
            Sources.
        </p>
    </section>

    <section id="chat">
        <h2>AI Chat</h2>
        <p>
            You can browse, read and take notes without connecting an assistant. To ask about a paper, open <strong>
                AI Chat
            </strong>
            with <kbd>prefix</kbd> <kbd>1</kbd>
            and connect your chosen provider.
        </p>
        <aside role="note" class="warning">
            <strong><TriangleAlert size={17} /> Warning</strong>
            Your provider receives your question and the paper context you send.
        </aside>
        <p>
            In chat, press <kbd>prefix</kbd> <kbd>e</kbd> to ask about the current page. Select a cited page
            to check the answer against the paper.
            <kbd>prefix</kbd> <kbd>f</kbd> focuses the citations in a reply.
        </p>
        <p>
            The <a href="/#playground">playground</a> uses scripted replies and never contacts a provider.
        </p>
    </section>

    <section id="help">
        <h2>Troubleshooting</h2>
        <h3>A PDF won’t open</h3>
        <p>
            On Windows, check that <code>mutool.exe</code> is beside <code>didakt.exe</code>. On macOS and
            Linux, check that <code>mutool</code> is on your <code>PATH</code>. If the command prints no path,
            install MuPDF tools and start Didakt again.
        </p>
        <Command command="command -v mutool" />
        <p>
            If only one paper fails, check whether the source offers an accessible PDF. Press <kbd>r</kbd> in the
            reader to retry.
        </p>
        <h3>My terminal doesn’t show PDF images</h3>
        <p>
            Try Ghostty or kitty outside your multiplexer. You can read and search the paper’s text in a
            terminal without graphics. Choose
            <strong>Open in PDF viewer</strong> to see figures or scanned pages.
        </p>
        <h3>A note won’t save</h3>
        <p>
            Keep the editor open. Use <kbd>prefix</kbd> <kbd>y</kbd> to keep a recovery copy. Check available
            disk space and write access, then retry a paper note with <kbd>prefix</kbd> <kbd>b</kbd>.
        </p>
    </section>
</Guide>

<style>
    :global(html:has(.docs-guide)) {
        --paper: #121518;
        --page: #1d2228;
        --rule: #2c3239;
        --ink: #f0f4f7;
        --secondary: #b8c3ce;
        --tint: #143139;
    }

    :global(body:has(.docs-guide) .masthead.wrap) {
        width: 100%;
        padding: 12px clamp(20px, 3vw, 56px);
    }

    :global(body:has(.docs-guide) .masthead .brand img) {
        width: clamp(132px, 13vw, 170px);
    }

    :global(.guide.wrap.docs-guide) {
        --body: system-ui, sans-serif;
        --rail: clamp(250px, 23vw, 340px);
        display: grid;
        width: 100%;
        padding: 0;
        grid-template-columns: var(--rail) minmax(0, 1fr);
        gap: 0;
        background: linear-gradient(to right, #0f1215 var(--rail), var(--paper) var(--rail));
    }

    :global(.guide.docs-guide > nav) {
        top: 18px;
        max-height: calc(100dvh - 36px);
        padding: 32px clamp(20px, 2.2vw, 38px);
        font: 450 15px/1.4 var(--body);
    }

    :global(.docs-guide > nav span) {
        margin: 28px 0 10px;
        font: 600 12px/1.5 var(--mono);
        letter-spacing: 0.11em;
        text-transform: uppercase;
        color: #97a7b6;
    }

    :global(.docs-guide > nav span:first-child) {
        margin-top: 0;
    }

    :global(.guide.docs-guide > nav a) {
        padding: 7px 12px;
        border-left-width: 1px;
    }

    :global(.guide.docs-guide > nav a[aria-current]) {
        box-shadow: inset 2px 0 var(--accent);
        font-weight: 600;
    }

    :global(.guide.docs-guide > article) {
        padding: 40px clamp(32px, 6vw, 112px) 80px;
        border-left: 1px solid var(--rule);
        color: #c3cdd7;
        font: 400 18px/1.7 var(--body);
    }

    :global(.guide.docs-guide article > header),
    :global(.docs-guide article > section) {
        max-width: 780px;
    }

    :global(.guide.docs-guide article > header) {
        margin-bottom: 32px;
    }

    :global(.guide.docs-guide article h1),
    :global(.guide.docs-guide article h2),
    :global(.guide.docs-guide article h3) {
        font-family: var(--body);
        color: var(--ink);
    }

    :global(.guide.docs-guide article h1) {
        margin-bottom: 10px;
        font-size: clamp(38px, 4vw, 54px);
        letter-spacing: -0.04em;
    }

    :global(.guide.docs-guide article > header p) {
        font-size: 1.1em;
        line-height: 1.5;
    }

    :global(.guide.docs-guide article > section) {
        padding-block: 32px 52px;
    }

    :global(.guide.docs-guide article h2) {
        margin-bottom: 22px;
        font-size: clamp(29px, 2.6vw, 36px);
    }

    :global(.guide.docs-guide article h3) {
        margin: 36px 0 14px;
        font-size: 1.28em;
        line-height: 1.35;
    }

    :global(.guide.docs-guide article h2 + h3) {
        margin-top: 0;
    }

    :global(.docs-guide article p + ul),
    :global(.docs-guide article p + ol),
    :global(.docs-guide article ul + p) {
        margin-top: 16px;
    }

    :global(.guide.docs-guide article p code),
    :global(.guide.docs-guide article li code) {
        padding: 0.12em 0.35em;
        border-radius: 4px;
        background: var(--page);
        color: #e0e6eb;
        -webkit-box-decoration-break: clone;
        box-decoration-break: clone;
    }

    :global(.docs-guide article .command) {
        display: grid;
        grid-template-columns: auto minmax(0, 1fr) auto;
        gap: 0 10px;
        padding: 0;
        border-radius: 8px;
        font-size: 15px;
    }

    :global(.docs-guide article .command::before) {
        content: '';
        grid-column: 1 / -1;
        height: 32px;
        border-radius: 7px 7px 0 0;
        border-bottom: 1px solid var(--rule);
        background:
            radial-gradient(circle at 20px center, #47535e 4px, transparent 4.5px),
            radial-gradient(circle at 34px center, #47535e 4px, transparent 4.5px),
            radial-gradient(circle at 48px center, #47535e 4px, transparent 4.5px), #15191d;
    }

    :global(.docs-guide article .command > span),
    :global(.docs-guide article .command > code) {
        align-self: start;
        padding-block: 16px;
    }

    :global(.docs-guide article .command > span) {
        margin-left: 18px;
    }

    :global(.docs-guide article .command > .copy) {
        margin-right: 6px;
        color: var(--secondary);
    }

    :global(.docs-guide article .command:has(+ .command)) {
        border-bottom: 0;
        border-bottom-right-radius: 0;
        border-bottom-left-radius: 0;
    }

    :global(.docs-guide article .command + .command) {
        border-top-right-radius: 0;
        border-top-left-radius: 0;
    }

    :global(.docs-guide article .command + .command::before) {
        display: none;
    }

    :global(.docs-guide article .command > .copy:focus-visible) {
        outline-offset: -3px;
    }

    :global(.docs-guide article .command .copy > [role='status']:empty) {
        position: absolute;
    }

    @media (max-width: 760px) {
        :global(.guide.wrap.docs-guide) {
            display: block;
            background: var(--paper);
        }

        :global(.guide.docs-guide > nav) {
            gap: 2px 6px;
            padding: 16px var(--edge);
            margin: 0;
            max-height: none;
            background: #0f1215;
            border-bottom: 1px solid var(--rule);
            font-size: 14px;
        }

        :global(.docs-guide > nav span) {
            display: none;
        }

        :global(.guide.docs-guide > nav a) {
            padding: 7px 8px;
            color: var(--secondary);
        }

        :global(.guide.docs-guide > nav a[aria-current]) {
            color: var(--accent);
        }

        :global(.guide.docs-guide > article) {
            padding: 26px var(--edge) 48px;
            border: 0;
            font-size: 16px;
        }

        :global(.docs-guide article .command) {
            gap: 0 6px;
            font-size: 13px;
        }

        :global(.docs-guide article .command > span) {
            margin-left: 10px;
        }
    }

    table {
        width: 100%;
        border-collapse: collapse;
        margin-block: 22px;
        font-size: 0.94em;
        line-height: 1.45;
    }

    th,
    td {
        border: 1px solid var(--rule);
        text-align: left;
        padding: 12px clamp(8px, 1.2vw, 18px);
    }

    thead,
    tbody tr:nth-child(even) {
        background: var(--tint);
    }

    tbody th {
        font-weight: 500;
    }

    th span {
        display: inline-block;
        font-size: 0.9em;
        color: var(--secondary);
    }

    td:last-child {
        white-space: nowrap;
    }

    td:last-child::before {
        content: '';
        display: inline-block;
        width: 0.7em;
        height: 0.7em;
        margin-right: 0.5em;
        vertical-align: 0.03em;
        border-radius: 50%;
        background: #32b86a;
    }

    td.limited::before {
        background: #f58b32;
    }

    td.fallback::before {
        background: #f3ca37;
    }

    @media (max-width: 520px) {
        table {
            font-size: 0.85em;
            overflow-wrap: anywhere;
        }

        th,
        td {
            padding: 9px 6px;
        }

        th span {
            display: block;
        }
    }

    .providers {
        display: grid;
        grid-template-columns: max-content 1fr;
        gap: 12px clamp(14px, 3vw, 36px);
        margin: 24px 0 0;
    }

    .providers dt {
        font-weight: 650;
        color: var(--ink);
    }

    .providers dd {
        margin: 0;
        color: var(--secondary);
    }

    aside {
        --tone: var(--accent);
        margin-block: 24px;
        padding: 4px 18px;
        border-left: 3px solid var(--tone);
        color: var(--secondary);
    }
    aside.warning {
        --tone: #f9bc60;
    }
    aside strong {
        display: flex;
        align-items: center;
        gap: 8px;
        color: var(--tone);
        margin-bottom: 5px;
    }

    figure {
        margin-block: 26px 30px;
    }

    figure img {
        display: block;
        width: 100%;
        height: auto;
        background: black;
        border-radius: 7px;
    }

    figcaption {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        justify-content: flex-end;
        gap: 10px 16px;
        margin-top: 10px;
        color: var(--secondary);
        line-height: 1.35;
        font-size: 14px;
    }

    figure figcaption a {
        display: inline-flex;
        align-items: center;
        gap: 9px;
        min-height: 40px;
        padding-inline: 14px;
        background: var(--page);
        border: 1px solid var(--rule);
        border-radius: 8px;
        font-size: 13px;
        font-weight: 550;
        text-decoration: none;
        color: var(--ink);
        transition:
            background 150ms,
            border-color 150ms;
    }

    figcaption :global(svg) {
        color: var(--accent);
    }

    figure figcaption a:hover {
        background: var(--tint);
        border-color: var(--accent);
    }
</style>
