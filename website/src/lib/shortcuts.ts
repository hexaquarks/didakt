// Matches BINDINGS in app/src/workspace/shortcut_help.rs and the hints in keybindings.rs.
// Keep case and pane context distinct. A key can do different things in two panes.
export interface ShortcutSection {
    id: string;
    title: string;
    groups: { name: string; bindings: [string, string][] }[];
}

export const shortcuts: ShortcutSection[] = [
    {
        id: 'workspace',
        title: 'Workspace',
        groups: [
            {
                name: 'General',
                bindings: [
                    ['prefix ?', 'Show keybindings'],
                    ['prefix s', 'Open settings'],
                    ['prefix /', 'Workspace actions'],
                    ['/', 'Search in Keybindings'],
                    ['prefix A', 'About Didakt'],
                    ['prefix q / Ctrl+Q', 'Quit. In the tree or PDF, q and Ctrl+C also work.'],
                    ['prefix n / Ctrl+D', 'Open Browse for a new paper tab']
                ]
            },
            {
                name: 'Panes and tabs',
                bindings: [
                    ['prefix h/j/k/l', 'Move between panes'],
                    ['prefix H/J/K/L', 'Resize the focused pane'],
                    ['prefix =', 'Reset pane sizes to defaults'],
                    ['prefix [ / prefix ]', 'Previous or next paper'],
                    ['prefix { / prefix }', 'Move paper tab left or right'],
                    ['prefix P', 'Pin or unpin paper tab'],
                    ['prefix W', 'Paper tab menu'],
                    ['prefix w', 'Close paper tab'],
                    ['prefix c', 'Cycle pane'],
                    ['prefix z / prefix u', 'Zoom or restore pane'],
                    ['prefix t', 'Show or hide the tree'],
                    ['prefix r', 'Focus library tree'],
                    ['prefix p', 'Focus PDF preview'],
                    ['Ctrl+J', 'Focus chat or notes'],
                    ['prefix m', 'Switch between AI Chat and Notes'],
                    ['prefix 1', 'Focus AI Chat'],
                    ['prefix 2', 'Focus Notes'],
                    ['prefix 3', 'Focus Citations']
                ]
            }
        ]
    },
    {
        id: 'browse',
        title: 'Discovery',
        groups: [
            {
                name: 'Browse',
                bindings: [
                    ['Tab', 'Switch between Subjects and Papers'],
                    ['←/→ or h/l', 'Navigate subject branches'],
                    ['/', 'Search papers'],
                    ['g', 'Search all subjects'],
                    ['f', 'Filter subjects'],
                    ['v', 'Switch subject lists'],
                    ['u', 'Choose providers'],
                    ['t', 'Choose trending papers'],
                    ['x', 'Clear paper search'],
                    ['s', 'Star a subject or sort the paper list'],
                    ['d', 'Change the publication date filter'],
                    ['b', 'Open the abstract'],
                    ['i', 'Open findings'],
                    ['a', 'Actions for the selected paper']
                ]
            },
            {
                name: 'What’s new',
                bindings: [
                    ['a', 'Actions for the selected paper'],
                    ['f', 'Filter all or unread papers'],
                    ['u', 'Choose providers'],
                    ['s / g', 'Filter subjects or jump to a date'],
                    ['p', 'Open compact preview'],
                    ['m', 'Mark read or unread'],
                    ['r', 'Refresh starred subjects'],
                    ['c / Esc', 'Cycle or close coverage details'],
                    ['b', 'Browse subjects'],
                    ['+', 'Show more papers in the selected subject group'],
                    ['Enter / Esc', 'Activate selection / return to inbox']
                ]
            }
        ]
    },
    {
        id: 'library',
        title: 'Library',
        groups: [
            {
                name: 'Library tree',
                bindings: [
                    ['↓/↑ or j/k', 'Move down or up the tree'],
                    ['←/→ or h/l', 'Collapse or expand Following and projects'],
                    ['Enter', 'Open the selection or toggle Following']
                ]
            },
            {
                name: 'Saved papers',
                bindings: [
                    ['i', 'Import from Zotero'],
                    ['/', 'Search title, authors or paper ID'],
                    ['f', 'Choose saved subjects'],
                    ['c', 'Clear search and subjects'],
                    ['Enter / Esc', 'Open a paper or apply / cancel an edit'],
                    ['r', 'Retry loading the library'],
                    ['a', 'Actions for the selected paper'],
                    ['x', 'Remove selected saved paper']
                ]
            },
            { name: 'Filter saved papers', bindings: [['Space', 'Toggle the focused subject']] },
            {
                name: 'Reading queue',
                bindings: [
                    ['Enter', 'Open selected edition'],
                    ['/', 'Search the queue'],
                    ['Ctrl+C', 'Clear queue search'],
                    ['f', 'Finish selected paper'],
                    ['x', 'Remove selected paper from queue'],
                    ['u', 'Undo finish or removal'],
                    ['a', 'Actions for the selected edition']
                ]
            }
        ]
    },
    {
        id: 'reading',
        title: 'Reading',
        groups: [
            {
                name: 'PDF reader',
                bindings: [
                    ['←/→, PgUp/PgDn or h/l', 'Turn page'],
                    ['↑/↓ or j/k', 'Scroll page'],
                    ['+ or = / -', 'Zoom in or out'],
                    ['t / A', 'Open sections or annotations'],
                    ['p', 'Show or hide the page thumbnail grid'],
                    ['Tab', 'Focus the page grid or open drawer'],
                    ['Tab / Shift+Tab', 'Next or previous toolbar control'],
                    ['n / N', 'Next or previous Find match'],
                    ['Shift+arrows', 'Select PDF text'],
                    ['T', 'Open selected text actions'],
                    ['T, →, Enter', 'Remove the selected mark in Annotations'],
                    ['Esc', 'Dismiss the PDF viewer notice'],
                    ['t', 'Add selected text to notes'],
                    ['m', 'Switch between text and PDF when available'],
                    ['b / f', 'Jump back or forward'],
                    ['/', 'Find text in the PDF'],
                    ['i', 'Show paper details'],
                    ['v / V', 'Select the next or previous visible link'],
                    ['Enter', 'Follow PDF link, focus toolbar or activate control'],
                    ['h', 'Highlight selected text'],
                    ['U', 'Underline selected text'],
                    ['c', 'Choose annotation color'],
                    ['u', 'Remove annotation at selection'],
                    ['w', 'Fit PDF width'],
                    ['0', 'Fit whole PDF page'],
                    ['[ / ]', 'Pan PDF left / right'],
                    ['s', 'Add or remove a bookmark'],
                    ['o', 'Open queue for the selected paper'],
                    ['a', 'Actions for the displayed PDF page'],
                    ['r / Esc', 'Retry or return to results']
                ]
            },
            {
                name: 'Sections',
                bindings: [
                    ['/', 'Filter headings'],
                    ['↑/↓ or k/j', 'Move between headings'],
                    ['←/→ or h/l', 'Fold or expand a section'],
                    ['Enter', 'Jump to a heading'],
                    ['Esc', 'Clear the filter while editing or close the panel']
                ]
            },
            {
                name: 'Citations pane',
                bindings: [
                    ['←/→', 'References or Cited by'],
                    ['Space', 'Filter for available PDFs'],
                    ['Enter', 'Open a paper, show details or load more'],
                    ['y / n / a', 'Cite, notes or actions'],
                    ['e', 'Open externally']
                ]
            }
        ]
    },
    {
        id: 'projects',
        title: 'Projects',
        groups: [
            {
                name: 'Manage projects',
                bindings: [
                    ['n', 'New project in Manage projects'],
                    ['f', 'Switch between active and archived projects'],
                    ['a', 'Actions for the project or selected paper']
                ]
            },
            {
                name: 'Project papers',
                bindings: [
                    ['s', 'Cycle title, first author, newest and original order'],
                    ['+', 'Browse saved papers to add'],
                    ['x', 'Remove the selected edition from this project'],
                    ['e', 'Export bibliography']
                ]
            },
            {
                name: 'Add papers',
                bindings: [
                    ['Tab', 'Focus search or paper rows'],
                    ['Space', 'Toggle the selected edition'],
                    ['Enter', 'Add selected papers']
                ]
            }
        ]
    },
    {
        id: 'notes',
        title: 'Notes and notebooks',
        groups: [
            {
                name: 'Both editors',
                bindings: [
                    ['prefix y', 'Keep a recovery copy'],
                    ['Tab / Shift+Tab', 'Indent / outdent'],
                    ['prefix e', 'Export note as Markdown']
                ]
            },
            {
                name: 'Sources while editing',
                bindings: [
                    ['prefix i', 'Insert source'],
                    ['prefix g', 'Show Sources']
                ]
            },
            { name: 'Standard editor', bindings: [['Ctrl-u / Ctrl-r', 'Undo / redo']] },
            {
                name: 'Vim editor',
                bindings: [
                    ['h/j/k/l or arrows', 'Move the caret'],
                    ['w/b/e', 'Move by word'],
                    ['u / Ctrl-r', 'Undo / redo'],
                    ['i / Esc', 'Enter Insert or Normal mode'],
                    ['v / V / Ctrl-v', 'Select characters, lines or a block'],
                    ['/ or ?', 'Find next / previous'],
                    ['n / N', 'Next / previous match']
                ]
            },
            {
                name: 'Paper notes',
                bindings: [
                    ['prefix a', 'Reader actions'],
                    ['prefix b', 'Retry after an error']
                ]
            },
            {
                name: 'Notebook',
                bindings: [
                    ['o / prefix o', 'Open after appending'],
                    ['p', 'Project paper notes'],
                    ['e / g', 'Edit / show Sources'],
                    ['Enter', 'Write the first note'],
                    ['r', 'Retry loading']
                ]
            },
            {
                name: 'Notebook controls',
                bindings: [
                    ['g', 'Show Sources'],
                    ['r / k', 'Retry / keep recovery copy']
                ]
            },
            {
                name: 'Editing a notebook',
                bindings: [
                    ['prefix a', 'Focus editor / footer'],
                    ['Esc', 'Back or finish editing']
                ]
            },
            { name: 'Notebook footer', bindings: [['← / → / Enter', 'Choose / activate']] },
            {
                name: 'Notebook sources',
                bindings: [
                    ['j / k or ↓ / ↑', 'Select a citation'],
                    ['Enter / Esc', 'Open reader / go back']
                ]
            },
            { name: 'Bibliography', bindings: [['e', 'Export cited bibliography']] }
        ]
    },
    {
        id: 'chat',
        title: 'AI Chat',
        groups: [
            {
                name: 'Conversation',
                bindings: [
                    ['/login / /logout', 'Connect or disconnect a provider'],
                    ['/model', 'Choose a model'],
                    ['/level', 'Choose explanation level'],
                    ['←/→', 'Change level with empty draft'],
                    ['prefix d / prefix i', 'Change level while typing'],
                    ['↑/↓', 'Scroll transcript'],
                    ['Enter', 'Send question'],
                    ['Ctrl+J', 'Insert a line break'],
                    ['Esc', 'Cancel response or return to latest message'],
                    ['Ctrl+C', 'Clear draft when idle'],
                    ['prefix a', 'Actions for the reading pane'],
                    ['prefix e', 'Explain current PDF page'],
                    ['prefix f', 'Focus citations'],
                    ['prefix v', 'Select text with Shift+arrows'],
                    ['←/→, Enter, Esc', 'Select citation, open page, return to draft']
                ]
            },
            {
                name: 'Pickers and slash suggestions',
                bindings: [
                    ['↓ or Ctrl+N', 'Select next item'],
                    ['↑ or Ctrl+P', 'Select previous item'],
                    ['Tab / Enter', 'Complete or run a slash command']
                ]
            }
        ]
    }
];
