use super::Paper;

#[derive(Clone, Copy)]
pub(super) struct SeriesTitle<'a> {
    pub starts_group: bool,
    pub name: &'a str,
    pub version: &'a str,
    pub subtitle: &'a str,
}

impl<'a> SeriesTitle<'a> {
    fn parse(title: &'a str) -> Option<Self> {
        let (prefix, subtitle) = [" — ", " – ", " - ", ": "]
            .into_iter()
            .find_map(|separator| title.split_once(separator))?;
        let (name, version) = prefix.trim().rsplit_once(' ')?;
        let (major, minor) = version.strip_prefix('v')?.split_once('.')?;
        let numeric =
            |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        if !numeric(major)
            || !numeric(minor)
            || name.trim().is_empty()
            || subtitle.trim().is_empty()
        {
            return None;
        }

        Some(Self {
            starts_group: true,
            name: name.trim(),
            version,
            subtitle: subtitle.trim(),
        })
    }
}

pub(super) fn shared_titles<'a>(
    papers: &[&'a Paper],
    version_width: usize,
) -> Vec<Option<SeriesTitle<'a>>> {
    let mut titles = vec![None; papers.len()];
    for (index, pair) in papers.windows(2).enumerate() {
        let (left, right) = (pair[0], pair[1]);
        if left
            .authors
            .first()
            .is_none_or(|name| name.trim().is_empty())
            || left.authors != right.authors
            || left.published_at.map(|date| date.year())
                != right.published_at.map(|date| date.year())
        {
            continue;
        }

        let (Some(first), Some(second)) = (
            SeriesTitle::parse(&left.title),
            SeriesTitle::parse(&right.title),
        ) else {
            continue;
        };
        if first.name == second.name
            && first.version != second.version
            && first.version.len().max(second.version.len()) <= version_width
        {
            titles[index].get_or_insert(first);
            titles[index + 1] = Some(SeriesTitle {
                starts_group: false,
                ..second
            });
        }
    }
    titles
}
