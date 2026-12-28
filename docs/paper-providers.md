# Paper provider matrix

Last evaluated **27 December 2026**. Didakt prioritizes papers readers can open, exact subject filters and reliable updates without a new account, paid service or local search index.

**✓ Implemented** in this tree   |   **◷ Separate work**   |   **✕ Deferred** under current constraints   |   **? Open question**

## Implemented sources

| Source | What it adds | Live PDFs | Example automated check |
| --- | --- | ---: | --- |
| ✓ arXiv | STEM preprints | Control | Existing provider |
| ✓ OpenAlex | Cross-disciplinary search and alternate copies | Control | Existing provider |
| ✓ Europe PMC | Biomedical and life sciences literature | Control | Existing provider |
| ✓ [HAL](https://api.archives-ouvertes.fr/docs/search) | Journal articles across humanities, social sciences and STEM | 6/6 | Paging, PDF reuse and recovery after a failed download |
| ✓ [PsyArXiv](https://www.psyarxiv.org/api) | Psychology and behavioral preprints | 3/3 | Check subject hierarchy and preprint version before download |
| ✓ [OSTI](https://www.osti.gov/api/v1/docs) | US Department of Energy reports and articles | 2/3 | Verify subject, document type and full-text identifier |
| ✓ [World Bank](https://documents.worldbank.org/en/publication/documents-reports/api) | Policy Research Working Papers | 3/4 | Preserve ranking and reject links to a different report |
| ✓ [eLife](https://github.com/elifesciences/developer-resources) | Published life sciences articles | 3/3 | Match the full author list to the verified edition |
| ✓ [USGS](https://pubs.usgs.gov/documentation/web_service_documentation) | Scientific Investigations Reports | 3/5 | Filter by series, release date, title and file size |

**Live sample.** We opened 20 of 24 selected files in MuPDF and extracted text beyond page one. One OSTI and two USGS files exceeded the 12 MiB evaluation limit. One older World Bank link returned an HTML server error. The three existing sources served as comparison controls. These small, deliberately varied samples cannot predict availability across a whole catalog.

**Added coverage.** Three HAL and two PsyArXiv papers had no match in the PDF-filtered OpenAlex lookups. The other 15 matched, sometimes through a different edition or host. Direct subject search and access to a specific copy were the main benefits for those sources.

**Offline checks.** We replayed 30 search pages and checked 389 provider filters across 306 subjects. Shared tests covered disabled sources, throttling, cancellation, metadata-only results, Following, citations and reopening saved copies. HAL also had a full search-to-reader restart check using captured data.

## Separate work

| Source | Status | Next action |
| --- | --- | --- |
| ◷ DOAJ | Implemented separately in `doaj-discovery`. Publication on hold. | Check that work before starting another integration. Four of six file attempts succeeded, all from one journal. |

## Tested and deferred

The first four rows are the highest priorities for a fresh look. A temporary error describes one observation. Recheck it before ruling out a service.

| Source | What we observed | Revisit when |
| --- | --- | --- |
| ✕ [ERIC](https://eric.ed.gov/?api=) | One education PDF opened. All five descriptor results lacked a complete publication date. | A reliable date-added feed can support Following. |
| ✕ [PLOS](https://api.plos.org/solr/faq/) | Both PDFs opened. All 14 sampled DOIs had the same PDF URL in OpenAlex. | A journal search adds coverage and meets [display terms](https://api.plos.org/api-display-policy/). |
| ✕ [OpenAIRE](https://graph.openaire.eu/docs/apis/graph-api/) | Legacy search mixed landing pages and external locations. No PDF verified. | Graph results identify permitted files for the right edition. |
| ✕ [Zenodo](https://developers.zenodo.org/) | First search returned `Retry-After`. We stopped immediately. | A paced sample can test paper deposits separately from datasets. |
| ✕ [INSPIRE](https://github.com/inspirehep/rest-api-doc) | One document link in five gravity results. A detector query timed out. | Reports or theses add readable work beyond arXiv. |
| ✕ [F1000Research](https://f1000research.com/developers) | Search returned DOIs only. One PDF opened and matched OpenAlex. | Search exposes subject and date without extra requests per record. |
| ✕ bioRxiv and medRxiv | Earlier bioRxiv file opened. medRxiv returned 403. The documented feeds lack native keyword ranking. | Supported search and file access are available together. |
| ✕ Semantic Scholar | Earlier anonymous request returned 429. | Permitted anonymous use supports reliable paging. |
| ✕ CORE | Four earlier requests returned 403. | Access terms allow a working keyless route. |
| ✕ Crossref and Unpaywall | Earlier joint study recovered four files from a 500-record cohort before stopping with 86 candidates untested. | Evaluate as alternate-copy lookups separately from search. |

## Candidates to investigate

These are research questions from documentation review. No live failure is implied. Start with the first three.

| Source | Question to resolve |
| --- | --- |
| ? [NASA NTRS](https://sti.nasa.gov/docs/20221122_OpenAPI_Documentation.pdf) | Can offline aerospace reports meet withdrawal and resynchronization rules? |
| ? Figshare | Can we reliably separate the primary paper from supplementary uploads? |
| ? SocArXiv and EdArXiv | Can OSF filter by community and retrieve the exact public preprint version? |
| ? EconBiz and EconStor | Can economics searches return working papers with stable direct files? |
| ? SSOAR and GESIS | Are exact social science filters and reusable copies available together? |
| ? PhilArchive and PhilPapers | Can philosophy categories return deposited manuscripts through supported search? |
| ? SciELO, Redalyc and AJOL | Which regional journals expose searchable records and authorized article PDFs? |
| ? J-STAGE and CiNii Research | Can Japanese journal searches identify open files and meet attribution terms? |
| ? OpenEdition, Érudit and Persée | Can readers search Francophone humanities articles without harvesting a catalog? |
| ? ACL Anthology and LingBuzz | Is there supported ranked linguistics search without building an index? |
| ? NOAA | Can marine and climate reports be searched directly beyond collection feeds? |
| ? Matilda | Does its cross-index search yield additional readable editions? |

## Poor fits under current constraints

| Source | Why the documented offering did not fit |
| --- | --- |
| ✕ Google Scholar and Paperity | No supported keyless search-to-file route established. Avoid scraping. |
| ✕ BASE, Dimensions, Lens and Scilit | Access depends on registration, approval, credentials or licensing. |
| ✕ USDA PubAg and Springer Nature Open Access | Documented APIs require a key. |
| ✕ DataCite and OpenCitations | Useful for identifiers or citation links. Paper discovery still needs a verified file source. |
| ✕ DOAB and OAPEN | Primarily books, outside the paper search scope. |

## Updating this matrix

Before repeating a probe, check what changed in the relevant row. Record the date, query, sample size, failures, overlap and a public source link. Distinguish documentation review, live transfers and offline tests. Count a PDF only after it opens with readable body text. Respect service limits and stop on access restrictions.

When adding a provider, update its row alongside the [provider list](../src/discovery.rs), [repository definitions](../src/discovery/repository.rs) and [subject mappings](../data/catalog/repositories.tsv). Keep the [taxonomy checks](../tools/taxonomy/README.md) in sync.
