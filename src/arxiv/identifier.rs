use std::num::NonZeroU32;

use time::Month;

const YEAR_DIGITS: usize = 2;
const YEAR_MONTH_DIGITS: usize = 4;
const LEGACY_SEQUENCE_DIGITS: usize = 3;
const EARLY_MODERN_SEQUENCE_DIGITS: usize = 4;
const CURRENT_SEQUENCE_DIGITS: usize = 5;
const LEGACY_SUBJECT_LETTERS: usize = 2;

// arXiv records the submission month as YYMM in both identifier formats.
const FIRST_LEGACY_MONTH: &str = "9107";
const LAST_LEGACY_MONTH: &str = "0703";
const FIRST_MODERN_MONTH: &str = "0704";
const FIRST_FIVE_DIGIT_MONTH: &str = "1501";

pub(crate) fn valid_arxiv_id(id: &str) -> bool {
    if let Some((archive, number)) = id.split_once('/') {
        if !valid_archive(archive) || number.len() != YEAR_MONTH_DIGITS + LEGACY_SEQUENCE_DIGITS {
            return false;
        }

        let Some(year_month) = number.get(..YEAR_MONTH_DIGITS) else {
            return false;
        };
        let sequence = &number[YEAR_MONTH_DIGITS..];

        // Legacy identifiers span the rollover from 1999 to 2000.
        let legacy_month = year_month >= FIRST_LEGACY_MONTH || year_month <= LAST_LEGACY_MONTH;

        return legacy_month && valid_year_month(year_month) && valid_sequence(sequence);
    }

    let Some((year_month, sequence)) = id.split_once('.') else {
        return false;
    };

    if !valid_year_month(year_month) || year_month < FIRST_MODERN_MONTH {
        return false;
    }

    let sequence_digits = if year_month < FIRST_FIVE_DIGIT_MONTH {
        EARLY_MODERN_SEQUENCE_DIGITS
    } else {
        CURRENT_SEQUENCE_DIGITS
    };

    sequence.len() == sequence_digits && valid_sequence(sequence)
}

fn valid_archive(archive: &str) -> bool {
    let name = if let Some((name, subject)) = archive.split_once('.') {
        if subject.len() != LEGACY_SUBJECT_LETTERS
            || !subject.bytes().all(|byte| byte.is_ascii_uppercase())
        {
            return false;
        }

        name
    } else {
        archive
    };

    name.split('-')
        .all(|word| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase()))
}

fn valid_year_month(value: &str) -> bool {
    if value.len() != YEAR_MONTH_DIGITS || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }

    let month = &value[YEAR_DIGITS..];
    month
        .parse::<u8>()
        .is_ok_and(|month| Month::try_from(month).is_ok())
}

fn valid_sequence(value: &str) -> bool {
    value.bytes().all(|byte| byte.is_ascii_digit()) && value.parse::<NonZeroU32>().is_ok()
}
