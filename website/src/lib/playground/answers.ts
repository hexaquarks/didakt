import { explainPage } from './explanations';
import type { Paper } from './papers';

export interface Answer {
    question: string;
    lead: string;
    detail: string;
    page: number;
    keywords: string;
}

const studies: Record<string, Answer[]> = {
    '0092895': [
        {
            question: 'How did the crows get the food?',
            lead: 'They raised the water level.',
            detail: 'The food floated just out of reach. Each stone the crows dropped into the tube brought it closer. Figure 1 shows all six setups.',
            page: 4,
            keywords: 'experiment setup figure apparatus method design food reward reach raise level'
        },
        {
            question: 'Could they tell which objects would work?',
            lead: 'They chose sinking objects 88% of the time.',
            detail: 'When the choice was between solid and hollow objects, 89% of their drops were solid. Both tests ran for 20 trials.',
            page: 5,
            keywords: 'object sinking float solid hollow choice stone percentage results'
        },
        {
            question: 'What fooled the crows?',
            lead: 'A hidden connection between tubes.',
            detail: 'Only one outer tube raised the reward in the middle. The birds dropped 48.9% of their stones into the connected tube, about what chance predicts.',
            page: 5,
            keywords: 'fail hidden chance connection connected fooled solve u-tube limitation'
        },
        {
            question: 'How many birds took part?',
            lead: 'Six started and four finished.',
            detail: 'Two lost interest after experiments 2 and 4. The first two tasks included all six birds. Only four tried the final U-tube task.',
            page: 4,
            keywords: 'sample participants birds'
        },
        {
            question: 'Did tube width matter?',
            lead: 'A narrower tube took fewer drops.',
            detail: 'It took two drops on average to reach food in the narrow tube and seven in the wide one. The crows showed no reliable preference on their first drop.',
            page: 5,
            keywords: 'tube width matter narrow wide volume efficient'
        }
    ],
    '0103049': [
        {
            question: 'Which bird solved the U-tube?',
            lead: 'Kitty passed the colored U-tube test.',
            detail: 'She dropped more stones into the connected tube. The follow-up with an uncovered connection gave the researchers reason to doubt that she understood the mechanism.',
            page: 6,
            keywords: 'kitty solve solved u-tube connection hidden mechanism color results'
        },
        {
            question: 'What changed in the follow-up?',
            lead: 'The birds had fewer objects to drop.',
            detail: 'With the same starting water level, the narrow tube could yield a reward before the birds ran out of objects. That gave them a reason to choose it.',
            page: 3,
            keywords: 'change changed design method apparatus narrow wide choice water'
        }
    ],
    '0009345': [
        {
            question: 'Why did the researchers use a mirror?',
            lead: 'The mirror let the birds see the food rise.',
            detail: 'The platform blocked their usual view. A mirror next to the apparatus restored visual feedback for a separate group.',
            page: 2,
            keywords: 'mirror vision feedback design method platform'
        },
        {
            question: 'Did experience make a difference?',
            lead: 'Practice helped, but the view still mattered.',
            detail: 'Experienced crows made more mistakes when they could no longer see the food clearly. Two inexperienced birds with a mirror matched the practiced group.',
            page: 1,
            keywords: 'experience practice performance results difference errors'
        }
    ],
    '0006368': [
        {
            question: 'What does choosing by exclusion mean?',
            lead: 'An empty tube can be enough information.',
            detail: 'Once a bird sees that one tube is empty, it can choose the other without looking inside first. The researchers recorded how often each species used this shortcut.',
            page: 1,
            keywords: 'empty exclusion meaning method choose'
        },
        {
            question: 'Which species found more food?',
            lead: 'Keas chose the baited tube more often.',
            detail: 'Ravens were more likely to use exclusion. Success rate and how much checking each bird did tell different parts of the story.',
            page: 1,
            keywords: 'species keas ravens success food results difference'
        }
    ],
    '0006471': [
        {
            question: 'How did the birds use three tools?',
            lead: 'The first tool put the second within reach.',
            detail: 'The birds could then retrieve a third tool long enough to get the food. The researchers varied which tools were accessible at the start.',
            page: 1,
            keywords: 'sequence three tools method setup reach food'
        },
        {
            question: 'Does this prove the crows planned ahead?',
            lead: 'The authors leave that question open.',
            detail: 'Four of six crows reliably used tools in sequence in the first experiment. The researchers also considered what prior experience could explain.',
            page: 10,
            keywords: 'plan planned experience results birds'
        }
    ],
    '0032904': [
        {
            question: 'Did the study test live birds?',
            lead: 'The authors simulated a bird.',
            detail: 'They used earlier scrub jay experiments as a benchmark. Their model could move cached food without attributing beliefs to an observer.',
            page: 1,
            keywords: 'simulation bird live theory mind model methods observer'
        },
        {
            question: 'What did the model reproduce?',
            lead: 'A watcher changed how often the bird moved food.',
            detail: 'The simulated bird’s behavior also varied with the observer’s dominance and how close the observer was to the hiding place.',
            page: 2,
            keywords: 'watcher dominance observer reproduce results distance food'
        }
    ]
};

export function questions(paper: Paper): Answer[] {
    return [
        ...(paper.sample
            ? [
                  {
                      question: 'What did the reviewers check?',
                      lead: 'In this fictional study',
                      detail: 'Two readers checked whether the authors ' + paper.sample.criterion + '.',
                      page: 1,
                      keywords: 'methods reviewers check'
                  },
                  {
                      question: 'What limits the result?',
                      lead: 'One limitation',
                      detail: paper.sample.limitation,
                      page: 2,
                      keywords: 'limits limitations weakness'
                  }
              ]
            : studies[paper.id]),
        {
            question: 'Summarize this paper.',
            lead: 'In brief',
            detail: paper.summary,
            page: 1,
            keywords: 'summary summarize summarise overview findings conclusion abstract'
        }
    ];
}

export function answerFor(paper: Paper, question: string, currentPage: number): Answer | undefined {
    const answers = questions(paper);
    const lower = question.toLowerCase().trim();
    const request = lower.match(/^(?:explain|summari[sz]e) (?:this |the current )?page(?: (\d+))?[.?!]?$/);

    if (request) {
        const page = request[1] ? Number(request[1]) : currentPage;
        if (page < 1 || page > paper.pages) {
            return;
        }

        if (paper.sample) {
            return {
                lead: 'Fictional sample',
                detail:
                    page === 1
                        ? paper.summary
                        : paper.sample.found +
                          ' of ' +
                          paper.sample.count +
                          ' reports met the criterion. ' +
                          paper.sample.limitation,
                page,
                question,
                keywords: ''
            };
        }
        return { ...explainPage(paper.id, page), question, keywords: '' };
    }

    const exact = answers.find((answer) => answer.question.toLowerCase() === lower);

    if (exact) {
        return exact;
    }

    const words = lower.match(/[a-z-]+/g) ?? [];
    let best: Answer | undefined;
    let bestScore = 0;

    for (const answer of answers) {
        const keywords = answer.keywords.split(' ');
        const score = words.filter((word) => keywords.includes(word)).length;

        if (score > bestScore) {
            best = answer;
            bestScore = score;
        }
    }

    return best;
}
