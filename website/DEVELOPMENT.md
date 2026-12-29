# Didakt website

Run these commands from `website/` with Node.js 24 or later and npm. Keep the parent checkout in place.
The build reads the original wordmark from `../docs/assets/didakt-dark.svg` and the license from `../LICENSE`.

```sh
npm ci
npm run dev
```

## Check the site

```sh
npm run format:check
npm run check
npx playwright install chromium webkit
npm test
```

Playwright builds the site and starts a temporary server on `127.0.0.1:4183`.
It runs the same journeys in desktop Chromium and a phone viewport in WebKit.
The tests block external requests and replace the clipboard with an in-page copy target.

For a local preview, run `npm run build` followed by `npm run preview`.
The static output in `build/` expects the site root and directory indexes.
Serve the files over HTTP so the PDF worker can load. No runtime server code or credentials are needed.

## How the sample works

SvelteKit prerenders the pages. The playground models a Didakt session in TypeScript.
The native terminal, graphics and storage code stay in the Rust crate.
The layout owns one `Workspace` so navigation preserves notes and reading positions.
A reload or reset starts a new session. Search only covers the sample library.

PDF.js loads as the reader comes into view. It draws nearby pages and their selectable text.
The older papers use CCITT images. The build copies the matching decoder from PDF.js to
`/decoders/` and includes its license in `/licenses.txt`.

## Updating content

- Check the current release and Homebrew formula before changing `src/lib/site.ts`.
  Compare shortcuts with `../app/src/workspace/shortcut_help.rs` and `../app/src/workspace/keybindings.rs`.
  The playground lists its smaller set of commands separately in `Overlay.svelte`.
- The six PLOS ONE papers live in `static/papers/`. See [license notices](src/routes/licenses.txt/+server.ts)
  for attribution. Check the article and figure licenses before replacing a paper.
- Keep titles, authors, page counts, section locations and citation links in `src/lib/playground/papers.ts`
  consistent with the PDFs. These editions have the same page dimensions and no embedded bookmarks.
  The sample outline measures headings from the top and left as fractions of the page.
  The images in `static/guide/` show the linked playground examples at double resolution.
  The four citation formats in `citations.ts` come from `format_set` in `../app/src/citation.rs`.
- Check each answer in `answers.ts` and `explanations.ts` against the cited page.
  The playground uses scripted answers and sends no questions to a provider.
