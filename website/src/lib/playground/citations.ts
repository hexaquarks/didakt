import { paperById } from './papers';

export function citationFor(id: string, style: Style) {
    if (citations[id]) return citations[id][style];
    const paper = paperById(id);
    const [first, second] = paper.authors;
    const label = 'Fictional sample, Didakt playground';
    switch (style) {
        case 'BibTeX':
            return `@misc{${id},\n  title = {{${paper.title}}},\n  author = {${first} and ${second}},\n  year = {${paper.year}},\n  note = {${label}}\n}`;
        case 'APA 7':
            return `${first} & ${second} (${paper.year}). ${paper.title}. [${label}]`;
        case 'IEEE':
            return `[1] ${first} and ${second}, “${paper.title},” ${paper.year}. [${label}]`;
        case 'Chicago author-date':
            return `${first} and ${second}. ${paper.year}. “${paper.title}.” [${label}]`;
    }
}

// Generated from the sample records with didakt::citation::format_set.
export const styles = ['APA 7', 'BibTeX', 'IEEE', 'Chicago author-date'] as const;
export type Style = (typeof styles)[number];

export const citations: Record<string, Record<Style, string>> = {
    '0092895': {
        'APA 7':
            'Jelbert, S. A., Taylor, A. H., Cheke, L. G., Clayton, N. S., & Gray, R. D. (2014). Using the Aesop’s Fable Paradigm to Investigate Causal Understanding of Water Displacement by New Caledonian Crows. PLOS ONE, 9(3), e92895. https://doi.org/10.1371/journal.pone.0092895',
        BibTeX: '@article{jelbert2014using,\n  author = {Jelbert, Sarah A. and Taylor, Alex H. and Cheke, Lucy G. and Clayton, Nicola S. and Gray, Russell D.},\n  title = {{Using the Aesop’s Fable Paradigm to Investigate Causal Understanding of Water Displacement by New Caledonian Crows}},\n  year = {2014},\n  journal = {PLOS ONE},\n  volume = {9},\n  number = {3},\n  pages = {e92895},\n  doi = {10.1371/journal.pone.0092895},\n  url = {https://europepmc.org/article/PMC/PMC3966847}\n}',
        IEEE: '[1] S. A. Jelbert, A. H. Taylor, L. G. Cheke, N. S. Clayton, and R. D. Gray, “Using the Aesop’s Fable Paradigm to Investigate Causal Understanding of Water Displacement by New Caledonian Crows,” PLOS ONE, vol. 9, no. 3, p. e92895, 2014, doi: 10.1371/journal.pone.0092895.',
        'Chicago author-date':
            'Jelbert, Sarah A., Alex H. Taylor, Lucy G. Cheke, Nicola S. Clayton, and Russell D. Gray. 2014. “Using the Aesop’s Fable Paradigm to Investigate Causal Understanding of Water Displacement by New Caledonian Crows.” PLOS ONE 9 (3): e92895. https://doi.org/10.1371/journal.pone.0092895'
    },
    '0103049': {
        'APA 7':
            'Logan, C. J., Jelbert, S. A., Breen, A. J., Gray, R. D., & Taylor, A. H. (2014). Modifications to the Aesop’s Fable Paradigm Change New Caledonian Crow Performances. PLOS ONE, 9(7), e103049. https://doi.org/10.1371/journal.pone.0103049',
        BibTeX: '@article{logan2014modifications,\n  author = {Logan, Corina J. and Jelbert, Sarah A. and Breen, Alexis J. and Gray, Russell D. and Taylor, Alex H.},\n  title = {{Modifications to the Aesop’s Fable Paradigm Change New Caledonian Crow Performances}},\n  year = {2014},\n  journal = {PLOS ONE},\n  volume = {9},\n  number = {7},\n  pages = {e103049},\n  doi = {10.1371/journal.pone.0103049},\n  url = {https://europepmc.org/article/PMC/PMC4108369}\n}',
        IEEE: '[1] C. J. Logan, S. A. Jelbert, A. J. Breen, R. D. Gray, and A. H. Taylor, “Modifications to the Aesop’s Fable Paradigm Change New Caledonian Crow Performances,” PLOS ONE, vol. 9, no. 7, p. e103049, 2014, doi: 10.1371/journal.pone.0103049.',
        'Chicago author-date':
            'Logan, Corina J., Sarah A. Jelbert, Alexis J. Breen, Russell D. Gray, and Alex H. Taylor. 2014. “Modifications to the Aesop’s Fable Paradigm Change New Caledonian Crow Performances.” PLOS ONE 9 (7): e103049. https://doi.org/10.1371/journal.pone.0103049'
    },
    '0009345': {
        'APA 7':
            'Taylor, A. H., Medina, F. S., Holzhaider, J. C., Hearne, L. J., Hunt, G. R., & Gray, R. D. (2010). An Investigation into the Cognition Behind Spontaneous String Pulling in New Caledonian Crows. PLOS ONE, 5(2), e9345. https://doi.org/10.1371/journal.pone.0009345',
        BibTeX: '@article{taylor2010an,\n  author = {Taylor, Alex H. and Medina, Felipe S. and Holzhaider, Jennifer C. and Hearne, Lindsay J. and Hunt, Gavin R. and Gray, Russell D.},\n  title = {{An Investigation into the Cognition Behind Spontaneous String Pulling in New Caledonian Crows}},\n  year = {2010},\n  journal = {PLOS ONE},\n  volume = {5},\n  number = {2},\n  pages = {e9345},\n  doi = {10.1371/journal.pone.0009345},\n  url = {https://europepmc.org/article/PMC/PMC2825261}\n}',
        IEEE: '[1] A. H. Taylor, F. S. Medina, J. C. Holzhaider, L. J. Hearne, G. R. Hunt, and R. D. Gray, “An Investigation into the Cognition Behind Spontaneous String Pulling in New Caledonian Crows,” PLOS ONE, vol. 5, no. 2, p. e9345, 2010, doi: 10.1371/journal.pone.0009345.',
        'Chicago author-date':
            'Taylor, Alex H., Felipe S. Medina, Jennifer C. Holzhaider, Lindsay J. Hearne, Gavin R. Hunt, and Russell D. Gray. 2010. “An Investigation Into the Cognition Behind Spontaneous String Pulling in New Caledonian Crows.” PLOS ONE 5 (2): e9345. https://doi.org/10.1371/journal.pone.0009345'
    },
    '0006368': {
        'APA 7':
            'Schloegl, C., Dierks, A., Gajdon, G. K., Huber, L., Kotrschal, K., & Bugnyar, T. (2009). What You See Is What You Get? Exclusion Performances in Ravens and Keas. PLOS ONE, 4(8), e6368. https://doi.org/10.1371/journal.pone.0006368',
        BibTeX: '@article{schloegl2009what,\n  author = {Schloegl, Christian and Dierks, Anneke and Gajdon, Gyula K. and Huber, Ludwig and Kotrschal, Kurt and Bugnyar, Thomas},\n  title = {{What You See Is What You Get? Exclusion Performances in Ravens and Keas}},\n  year = {2009},\n  journal = {PLOS ONE},\n  volume = {4},\n  number = {8},\n  pages = {e6368},\n  doi = {10.1371/journal.pone.0006368},\n  url = {https://europepmc.org/article/PMC/PMC2715862}\n}',
        IEEE: '[1] C. Schloegl, A. Dierks, G. K. Gajdon, L. Huber, K. Kotrschal, and T. Bugnyar, “What You See Is What You Get? Exclusion Performances in Ravens and Keas,” PLOS ONE, vol. 4, no. 8, p. e6368, 2009, doi: 10.1371/journal.pone.0006368.',
        'Chicago author-date':
            'Schloegl, Christian, Anneke Dierks, Gyula K. Gajdon, Ludwig Huber, Kurt Kotrschal, and Thomas Bugnyar. 2009. “What You See Is What You Get? Exclusion Performances in Ravens and Keas.” PLOS ONE 4 (8): e6368. https://doi.org/10.1371/journal.pone.0006368'
    },
    '0006471': {
        'APA 7':
            'Wimpenny, J. H., Weir, A. A. S., Clayton, L., Rutz, C., & Kacelnik, A. (2009). Cognitive Processes Associated with Sequential Tool Use in New Caledonian Crows. PLOS ONE, 4(8), e6471. https://doi.org/10.1371/journal.pone.0006471',
        BibTeX: '@article{wimpenny2009cognitive,\n  author = {Wimpenny, Joanna H. and Weir, Alex A. S. and Clayton, Lisa and Rutz, Christian and Kacelnik, Alex},\n  title = {{Cognitive Processes Associated with Sequential Tool Use in New Caledonian Crows}},\n  year = {2009},\n  journal = {PLOS ONE},\n  volume = {4},\n  number = {8},\n  pages = {e6471},\n  doi = {10.1371/journal.pone.0006471},\n  url = {https://europepmc.org/article/PMC/PMC2714693}\n}',
        IEEE: '[1] J. H. Wimpenny, A. A. S. Weir, L. Clayton, C. Rutz, and A. Kacelnik, “Cognitive Processes Associated with Sequential Tool Use in New Caledonian Crows,” PLOS ONE, vol. 4, no. 8, p. e6471, 2009, doi: 10.1371/journal.pone.0006471.',
        'Chicago author-date':
            'Wimpenny, Joanna H., Alex A. S. Weir, Lisa Clayton, Christian Rutz, and Alex Kacelnik. 2009. “Cognitive Processes Associated with Sequential Tool Use in New Caledonian Crows.” PLOS ONE 4 (8): e6471. https://doi.org/10.1371/journal.pone.0006471'
    },
    '0032904': {
        'APA 7':
            'van der Vaart, E., Verbrugge, R., & Hemelrijk, C. K. (2012). Corvid Re-Caching without ‘Theory of Mind’: A Model. PLOS ONE, 7(3), e32904. https://doi.org/10.1371/journal.pone.0032904',
        BibTeX: '@article{vandervaart2012corvid,\n  author = {van der Vaart, Elske and Verbrugge, Rineke and Hemelrijk, Charlotte K.},\n  title = {{Corvid Re-Caching without ‘Theory of Mind’: A Model}},\n  year = {2012},\n  journal = {PLOS ONE},\n  volume = {7},\n  number = {3},\n  pages = {e32904},\n  doi = {10.1371/journal.pone.0032904},\n  url = {https://europepmc.org/article/PMC/PMC3291480}\n}',
        IEEE: '[1] E. van der Vaart, R. Verbrugge, and C. K. Hemelrijk, “Corvid Re-Caching without ‘Theory of Mind’: A Model,” PLOS ONE, vol. 7, no. 3, p. e32904, 2012, doi: 10.1371/journal.pone.0032904.',
        'Chicago author-date':
            'van der Vaart, Elske, Rineke Verbrugge, and Charlotte K. Hemelrijk. 2012. “Corvid Re-Caching Without ‘Theory of Mind’: A Model.” PLOS ONE 7 (3): e32904. https://doi.org/10.1371/journal.pone.0032904'
    }
};
