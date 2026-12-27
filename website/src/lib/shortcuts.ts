// Matches BINDINGS in src/workspace/shortcut_help.rs and the hints in keybindings.rs.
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
                    ['Ctrl-x ?', 'Show keybindings'],
                    ['Ctrl-x s', 'Open settings'],
                    ['Ctrl-x q / Ctrl+Q', 'Quit. In the tree or PDF, q and Ctrl+C also work.'],
                    ['Ctrl-x n / Ctrl+D', 'Open Browse for a new paper tab']
                ]
            },
            {
                name: 'Panes and tabs',
                bindings: [
                    ['Ctrl-x h/j/k/l', 'Move between panes'],
                    ['Ctrl-x H/J/K/L', 'Resize the focused pane'],
                    ['Ctrl-x =', 'Reset pane sizes to defaults'],
                    ['Ctrl-x [ / Ctrl-x ]', 'Previous or next paper'],
                    ['Ctrl-x { / Ctrl-x }', 'Move paper tab left or right'],
                    ['Ctrl-x P', 'Pin or unpin paper tab'],
                    ['Ctrl-x W', 'Paper tab menu'],
                    ['Ctrl-x w', 'Close paper tab'],
                    ['Ctrl-x c', 'Cycle pane'],
                    ['Ctrl-x z / Ctrl-x u', 'Zoom or restore pane'],
                    ['Ctrl-x t', 'Show or hide the tree'],
                    ['Ctrl-x r', 'Focus library tree'],
                    ['Ctrl-x p', 'Focus PDF preview'],
                    ['Ctrl+J', 'Focus chat or notes'],
                    ['Ctrl-x m', 'Switch between AI Chat and Notes'],
                    ['Ctrl-x 1/2/3', 'AI Chat, Notes or Citations']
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
                    ['←/→ or h/l', 'Collapse or expand Following'],
                    ['Enter', 'Open the selection or toggle Following']
                ]
            },
            {
                name: 'Saved papers',
                bindings: [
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
                    ['p', 'Show or hide page thumbnails'],
                    ['b / f', 'Jump back or forward'],
                    ['/', 'Find text in the PDF'],
                    ['i', 'Show paper details'],
                    ['v / V', 'Select the next or previous visible link'],
                    ['Enter', 'Follow PDF link, focus toolbar or activate control'],
                    ['h', 'Highlight selected text'],
                    ['c', 'Choose highlight color'],
                    ['u', 'Remove highlight at selection'],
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
                    ['Ctrl-x y', 'Keep a recovery copy'],
                    ['Tab / Shift+Tab', 'Indent / outdent'],
                    ['Ctrl-x e', 'Export note as Markdown']
                ]
            },
            {
                name: 'Sources while editing',
                bindings: [
                    ['Ctrl-x i', 'Insert source'],
                    ['Ctrl-x g', 'Show Sources']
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
                    ['Ctrl-x a', 'Reader actions'],
                    ['Ctrl-x b', 'Retry after an error']
                ]
            },
            {
                name: 'Notebook',
                bindings: [
                    ['o / Ctrl-x o', 'Open after appending'],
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
                    ['Ctrl-x a', 'Focus editor / footer'],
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
                    ['←/→', 'Change level with empty draft'],
                    ['Ctrl-x d / Ctrl-x i', 'Change level while typing'],
                    ['↑/↓', 'Scroll transcript'],
                    ['Enter', 'Send question'],
                    ['Ctrl-x a', 'Actions for the reading pane'],
                    ['Ctrl-x e', 'Explain current PDF page'],
                    ['Ctrl-x f', 'Focus citations'],
                    ['Ctrl-x v', 'Select text with Shift+arrows'],
                    ['←/→, Enter, Esc', 'Select citation, open page, return to draft']
                ]
            },
            {
                name: 'Pickers and slash suggestions',
                bindings: [
                    ['↓ or Ctrl+N', 'Select next item'],
                    ['↑ or Ctrl+P', 'Select previous item']
                ]
            }
        ]
    }
];
