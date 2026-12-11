//! Item format masks (E04-007): applied when a value is rendered, parsed when it is submitted.
//!
//! Two small, Oracle-inspired mask languages are supported:
//!
//! **Number masks** — `9` (digit), `0` (digit, shown even when it is a leading zero), `G`
//! (group separator) and `D` (decimal separator) take their characters from the application
//! locale (`id-ID`: `1.234.567,50`; `en-US`: `1,234,567.50`). `,` and `.` are literal group and
//! decimal separators whatever the locale. An optional `FM` prefix is accepted and ignored.
//! Examples: `999G999G999G990`, `999G990D00`, `9,990.00`.
//!
//! **Date masks** — `YYYY`, `MM`, `MON` (Jan … Dec), `DD`, and optionally `HH24`, `MI`, `SS`,
//! separated by `-`, `/`, `.`, `:`, `,` or spaces. Examples: `DD-MON-YYYY`, `DD/MM/YYYY HH24:MI`.
//!
//! Parsing is strict: a submitted value that does not follow the mask is rejected rather than
//! guessed, so `1.5` is not silently read as fifteen under `id-ID` grouping.

use std::fmt;

use rust_decimal::{Decimal, RoundingStrategy};
use serde::Serialize;
use time::{Date, Month};

/// A parsed, supported format mask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatMask {
    Number(NumberMask),
    Date(DateMask),
}

/// Why a mask or a value was not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct MaskError(String);

impl MaskError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// Group and decimal separators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Separators {
    pub group: char,
    pub decimal: char,
}

/// Languages that write `1.234,5`. Everything else uses `1,234.5`.
const DOT_GROUP_LANGUAGES: &[&str] = &[
    "id", "de", "es", "it", "pt", "nl", "tr", "da", "el", "ro", "hr", "sl", "sr", "vi", "is",
];

impl Separators {
    /// Separators of a BCP 47 locale such as `id-ID`; `en` style when unknown or absent.
    #[must_use]
    pub fn for_locale(locale: Option<&str>) -> Self {
        let lang = locale
            .and_then(|l| l.split(['-', '_']).next())
            .map(str::to_ascii_lowercase);
        if lang.is_some_and(|l| DOT_GROUP_LANGUAGES.contains(&l.as_str())) {
            Self {
                group: '.',
                decimal: ',',
            }
        } else {
            Self::LITERAL
        }
    }

    const LITERAL: Self = Self {
        group: ',',
        decimal: '.',
    };
}

impl FormatMask {
    /// Parses a mask; the kind is recognised from its characters.
    ///
    /// # Errors
    /// When the text is neither a valid number mask nor a valid date mask.
    pub fn parse(mask: &str) -> Result<Self, MaskError> {
        let body = strip_fm(mask);
        if !body.is_empty() && body.chars().all(|c| "90GD,.".contains(c)) {
            return NumberMask::parse(mask).map(Self::Number);
        }
        DateMask::parse(mask).map(Self::Date)
    }

    /// Formats a canonical value (decimal text, `YYYY-MM-DD`, ISO timestamp) for display.
    /// Values that do not fit the mask are returned unchanged.
    #[must_use]
    pub fn format(&self, canonical: &str, locale: Option<&str>) -> String {
        match self {
            Self::Number(m) => m.format(canonical, locale),
            Self::Date(m) => m.format(canonical),
        }
    }

    /// Parses user input into the canonical form.
    ///
    /// # Errors
    /// When the input does not follow the mask.
    pub fn parse_value(&self, input: &str, locale: Option<&str>) -> Result<String, MaskError> {
        match self {
            Self::Number(m) => m.parse_value(input, locale),
            Self::Date(m) => m.parse_value(input),
        }
    }
}

fn strip_fm(mask: &str) -> &str {
    if mask.len() >= 2 && mask[..2].eq_ignore_ascii_case("fm") {
        &mask[2..]
    } else {
        mask
    }
}

// --- numbers -------------------------------------------------------------------------

/// A number mask, reduced to what rendering and parsing need. Serialised for the runtime UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct NumberMask {
    /// Digits after the decimal separator (always shown).
    pub decimals: u32,
    /// Whether thousands are grouped.
    pub grouping: bool,
    /// Integer digits always shown (leading zeros), at least 1.
    pub min_integer_digits: u32,
    /// `G`/`D` (locale separators) rather than literal `,`/`.`.
    pub locale_separators: bool,
}

impl NumberMask {
    fn parse(mask: &str) -> Result<Self, MaskError> {
        let body = strip_fm(mask);
        let uses_locale = body.contains(['G', 'D']);
        let uses_literal = body.contains([',', '.']);
        if uses_locale && uses_literal {
            return Err(MaskError::new(
                "number masks use either G and D or literal `,` and `.`, not both",
            ));
        }
        let mut seen_decimal = false;
        let mut decimals = 0u32;
        let mut integer_digits = 0u32;
        let mut first_zero: Option<u32> = None;
        let mut grouping = false;
        let mut previous: Option<char> = None;
        for c in body.chars() {
            match c {
                '9' | '0' if seen_decimal => decimals += 1,
                '9' | '0' => {
                    if c == '0' && first_zero.is_none() {
                        first_zero = Some(integer_digits);
                    }
                    integer_digits += 1;
                }
                'G' | ',' => {
                    if seen_decimal || !matches!(previous, Some('9' | '0')) {
                        return Err(MaskError::new(
                            "a group separator must follow a digit of the integer part",
                        ));
                    }
                    grouping = true;
                }
                'D' | '.' => {
                    if seen_decimal {
                        return Err(MaskError::new("a number mask has one decimal separator"));
                    }
                    seen_decimal = true;
                }
                _ => return Err(MaskError::new(format!("unexpected `{c}` in number mask"))),
            }
            previous = Some(c);
        }
        if integer_digits + decimals == 0 {
            return Err(MaskError::new("a number mask needs at least one 9 or 0"));
        }
        if seen_decimal && decimals == 0 {
            return Err(MaskError::new(
                "the decimal separator must be followed by digits",
            ));
        }
        if decimals > 12 {
            return Err(MaskError::new("a number mask allows at most 12 decimals"));
        }
        let min_integer_digits = first_zero.map_or(1, |z| (integer_digits - z).max(1));
        Ok(Self {
            decimals,
            grouping,
            min_integer_digits,
            locale_separators: uses_locale,
        })
    }

    fn separators(&self, locale: Option<&str>) -> Separators {
        if self.locale_separators {
            Separators::for_locale(locale)
        } else {
            Separators::LITERAL
        }
    }

    fn format(&self, canonical: &str, locale: Option<&str>) -> String {
        let Ok(value) = canonical.trim().parse::<Decimal>() else {
            return canonical.to_owned();
        };
        let sep = self.separators(locale);
        let mut rounded =
            value.round_dp_with_strategy(self.decimals, RoundingStrategy::MidpointAwayFromZero);
        rounded.rescale(self.decimals);
        let text = rounded.abs().to_string();
        let (int, frac) = text.split_once('.').unwrap_or((text.as_str(), ""));
        let width = self.min_integer_digits as usize;
        let int = format!("{int:0>width$}");
        let int = if self.grouping {
            group(&int, sep.group)
        } else {
            int
        };
        let sign = if rounded.is_sign_negative() && !rounded.is_zero() {
            "-"
        } else {
            ""
        };
        if frac.is_empty() {
            format!("{sign}{int}")
        } else {
            format!("{sign}{int}{}{frac}", sep.decimal)
        }
    }

    fn parse_value(&self, input: &str, locale: Option<&str>) -> Result<String, MaskError> {
        let sep = self.separators(locale);
        let bad = || {
            MaskError::new(format!(
                "enter a number like {}",
                self.format("1234567.5", locale)
            ))
        };
        let s = input.trim();
        let (negative, s) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s.strip_prefix('+').unwrap_or(s)),
        };
        let (int, frac) = match s.split_once(sep.decimal) {
            Some((i, f)) => (i, Some(f)),
            None => (s, None),
        };
        if int.contains(sep.group) {
            if !self.grouping {
                return Err(bad());
            }
            let mut groups = int.split(sep.group);
            let first = groups.next().unwrap_or_default();
            let first_ok = (1..=3).contains(&first.len());
            if !first_ok || !groups.all(|g| g.len() == 3) {
                return Err(bad());
            }
        }
        let digits: String = int.chars().filter(|c| *c != sep.group).collect();
        let frac = frac.unwrap_or_default();
        let all_digits = |t: &str| t.chars().all(|c| c.is_ascii_digit());
        if (digits.is_empty() && frac.is_empty()) || !all_digits(&digits) || !all_digits(frac) {
            return Err(bad());
        }
        if frac.len() > self.decimals as usize {
            return Err(MaskError::new(if self.decimals == 0 {
                "enter a whole number".to_owned()
            } else {
                format!("enter at most {} decimals", self.decimals)
            }));
        }
        let digits = digits.trim_start_matches('0');
        let int = if digits.is_empty() { "0" } else { digits };
        let frac = frac.trim_end_matches('0');
        let is_zero = int == "0" && frac.is_empty();
        let sign = if negative && !is_zero { "-" } else { "" };
        Ok(if frac.is_empty() {
            format!("{sign}{int}")
        } else {
            format!("{sign}{int}.{frac}")
        })
    }
}

fn group(int: &str, separator: char) -> String {
    let len = int.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(c);
    }
    out
}

// --- dates ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    Year,
    Month,
    MonthName,
    Day,
    Hour,
    Minute,
    Second,
    Literal(char),
}

/// A date (or date-time) mask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateMask {
    tokens: Vec<Token>,
    text: String,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

impl DateMask {
    fn parse(mask: &str) -> Result<Self, MaskError> {
        let mut tokens = Vec::new();
        let mut rest = mask;
        while !rest.is_empty() {
            let (token, len) = [
                ("YYYY", Token::Year),
                ("MON", Token::MonthName),
                ("MM", Token::Month),
                ("DD", Token::Day),
                ("HH24", Token::Hour),
                ("MI", Token::Minute),
                ("SS", Token::Second),
            ]
            .iter()
            .find(|(t, _)| rest.starts_with(t))
            .map(|(t, tok)| (*tok, t.len()))
            .or_else(|| {
                let c = rest.chars().next()?;
                "-/.:, "
                    .contains(c)
                    .then_some((Token::Literal(c), c.len_utf8()))
            })
            .ok_or_else(|| {
                MaskError::new(format!(
                    "unsupported format mask `{mask}`: use number masks (9, 0, G, D) or date \
                     masks (YYYY, MM, MON, DD, HH24, MI, SS)"
                ))
            })?;
            if !matches!(token, Token::Literal(_)) && tokens.contains(&token) {
                return Err(MaskError::new(format!("`{mask}` repeats a date element")));
            }
            tokens.push(token);
            rest = &rest[len..];
        }
        let has = |t: Token| tokens.contains(&t);
        let month = has(Token::Month) || has(Token::MonthName);
        if !(has(Token::Year) && month && has(Token::Day)) {
            return Err(MaskError::new("a date mask needs YYYY, MM or MON, and DD"));
        }
        if has(Token::Month) && has(Token::MonthName) {
            return Err(MaskError::new("a date mask uses MM or MON, not both"));
        }
        if (has(Token::Hour) || has(Token::Second)) && !has(Token::Minute)
            || has(Token::Minute) && !has(Token::Hour)
        {
            return Err(MaskError::new("a time needs HH24 and MI"));
        }
        Ok(Self {
            tokens,
            text: mask.to_owned(),
        })
    }

    fn has_time(&self) -> bool {
        self.tokens.contains(&Token::Hour)
    }

    fn format(&self, canonical: &str) -> String {
        let Some(parts) = DateParts::from_canonical(canonical) else {
            return canonical.to_owned();
        };
        let mut out = String::new();
        for token in &self.tokens {
            match token {
                Token::Year => out.push_str(&format!("{:04}", parts.year)),
                Token::Month => out.push_str(&format!("{:02}", parts.month)),
                Token::MonthName => out.push_str(MONTHS[usize::from(parts.month) - 1]),
                Token::Day => out.push_str(&format!("{:02}", parts.day)),
                Token::Hour => out.push_str(&format!("{:02}", parts.hour)),
                Token::Minute => out.push_str(&format!("{:02}", parts.minute)),
                Token::Second => out.push_str(&format!("{:02}", parts.second)),
                Token::Literal(c) => out.push(*c),
            }
        }
        out
    }

    fn parse_value(&self, input: &str) -> Result<String, MaskError> {
        let bad = || MaskError::new(format!("enter a date as {}", self.text));
        let mut p = DateParts::default();
        let mut rest = input.trim();
        let take_digits = |rest: &mut &str, max: usize| -> Option<u32> {
            let n = rest
                .chars()
                .take(max)
                .take_while(char::is_ascii_digit)
                .count();
            if n == 0 {
                return None;
            }
            let (digits, tail) = rest.split_at(n);
            *rest = tail;
            digits.parse().ok()
        };
        for token in &self.tokens {
            match token {
                Token::Year => {
                    let before = rest.len();
                    let y = take_digits(&mut rest, 4).ok_or_else(bad)?;
                    if before - rest.len() != 4 {
                        return Err(bad());
                    }
                    p.year = i32::try_from(y).map_err(|_| bad())?;
                }
                Token::Month => p.month = small(take_digits(&mut rest, 2)).ok_or_else(bad)?,
                Token::MonthName => {
                    let name: String = rest.chars().take(3).collect();
                    let index = MONTHS
                        .iter()
                        .position(|m| m.eq_ignore_ascii_case(&name))
                        .ok_or_else(bad)?;
                    p.month = u8::try_from(index + 1).map_err(|_| bad())?;
                    rest = &rest[name.len()..];
                }
                Token::Day => p.day = small(take_digits(&mut rest, 2)).ok_or_else(bad)?,
                Token::Hour => p.hour = small(take_digits(&mut rest, 2)).ok_or_else(bad)?,
                Token::Minute => p.minute = small(take_digits(&mut rest, 2)).ok_or_else(bad)?,
                Token::Second => p.second = small(take_digits(&mut rest, 2)).ok_or_else(bad)?,
                Token::Literal(c) => rest = rest.strip_prefix(*c).ok_or_else(bad)?,
            }
        }
        if !rest.is_empty() {
            return Err(bad());
        }
        let month = Month::try_from(p.month).map_err(|_| bad())?;
        Date::from_calendar_date(p.year, month, p.day)
            .map_err(|_| MaskError::new("enter a date that exists"))?;
        if p.hour > 23 || p.minute > 59 || p.second > 59 {
            return Err(MaskError::new("enter a valid time"));
        }
        let date = format!("{:04}-{:02}-{:02}", p.year, p.month, p.day);
        Ok(if self.has_time() {
            format!("{date}T{:02}:{:02}:{:02}", p.hour, p.minute, p.second)
        } else {
            date
        })
    }
}

fn small(v: Option<u32>) -> Option<u8> {
    v.and_then(|v| u8::try_from(v).ok())
}

#[derive(Debug, Default)]
struct DateParts {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
}

impl DateParts {
    /// `YYYY-MM-DD`, optionally followed by `T` or a space and `HH:MM[:SS]` (fractions and
    /// offsets are ignored).
    fn from_canonical(s: &str) -> Option<Self> {
        let s = s.trim();
        let date = s.get(..10)?;
        let mut d = date.split('-');
        let year = d.next()?.parse().ok()?;
        let month: u8 = d.next()?.parse().ok()?;
        let day: u8 = d.next()?.parse().ok()?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let mut parts = Self {
            year,
            month,
            day,
            ..Self::default()
        };
        if let Some(time) = s
            .get(11..)
            .filter(|_| matches!(s.as_bytes().get(10), Some(b'T' | b' ')))
        {
            let mut t = time.split(':');
            parts.hour = t.next()?.get(..2)?.parse().ok()?;
            parts.minute = t.next()?.get(..2)?.parse().ok()?;
            parts.second = t.next().and_then(|v| v.get(..2)?.parse().ok()).unwrap_or(0);
        }
        Some(parts)
    }
}

impl fmt::Display for FormatMask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(m) => write!(f, "number mask ({} decimals)", m.decimals),
            Self::Date(m) => write!(f, "date mask `{}`", m.text),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn number(mask: &str) -> NumberMask {
        match FormatMask::parse(mask).unwrap() {
            FormatMask::Number(m) => m,
            FormatMask::Date(_) => panic!("{mask} is a number mask"),
        }
    }

    #[test]
    fn recognises_mask_kinds_and_rejects_others() {
        assert!(matches!(
            FormatMask::parse("999G999G999G990"),
            Ok(FormatMask::Number(_))
        ));
        assert!(matches!(
            FormatMask::parse("DD-MON-YYYY"),
            Ok(FormatMask::Date(_))
        ));
        for bad in [
            "",
            "abc",
            "999G9D9.9",
            "G999",
            "99D",
            "9D9D9",
            "D99G9",
            "YYYY-MM",
            "DD/MM/YY",
            "YYYY-MM-DD HH24",
            "YYYY-MM-MON-DD",
            "YYYY-MM-DD-DD",
            "999x",
        ] {
            assert!(FormatMask::parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn number_masks_format_by_locale() {
        let m = FormatMask::parse("999G999G999G990").unwrap();
        assert_eq!(m.format("10000000", Some("id-ID")), "10.000.000");
        assert_eq!(m.format("10000000", Some("en-US")), "10,000,000");
        assert_eq!(m.format("10000000", None), "10,000,000");
        assert_eq!(m.format("0", Some("id-ID")), "0");
        assert_eq!(m.format("-1234.5", Some("id-ID")), "-1.235");
        let m = FormatMask::parse("FM999G990D00").unwrap();
        assert_eq!(m.format("1234.5", Some("id-ID")), "1.234,50");
        assert_eq!(m.format("0.005", Some("en")), "0.01");
        assert_eq!(m.format("-0.001", Some("en")), "0.00");
        let m = FormatMask::parse("9,990.00").unwrap();
        assert_eq!(
            m.format("1234.5", Some("id-ID")),
            "1,234.50",
            "literal separators"
        );
        assert_eq!(number("0000").min_integer_digits, 4);
        assert_eq!(FormatMask::parse("0000").unwrap().format("7", None), "0007");
        assert_eq!(m.format("not a number", None), "not a number");
    }

    #[test]
    fn number_masks_parse_strictly() {
        let m = FormatMask::parse("999G999G990D00").unwrap();
        let id = Some("id-ID");
        assert_eq!(m.parse_value("1.234.567,5", id).unwrap(), "1234567.5");
        assert_eq!(m.parse_value(" 1234567,50 ", id).unwrap(), "1234567.5");
        assert_eq!(m.parse_value("-0,00", id).unwrap(), "0");
        assert_eq!(m.parse_value("+12", id).unwrap(), "12");
        assert_eq!(m.parse_value(",5", id).unwrap(), "0.5");
        assert_eq!(m.parse_value("007", id).unwrap(), "7");
        for bad in [
            "1.5",
            "12.34.567",
            "1.2345",
            "1,234",
            "abc",
            "",
            "-",
            "1 000",
            "1,2,3",
        ] {
            assert!(m.parse_value(bad, id).is_err(), "{bad}");
        }
        assert_eq!(
            m.parse_value("1,234.5", Some("en")).unwrap(),
            "1234.5",
            "en grouping"
        );
        let whole = FormatMask::parse("999G990").unwrap();
        assert_eq!(
            whole.parse_value("1,5", id).unwrap_err().to_string(),
            "enter a whole number"
        );
        assert!(whole.parse_value("1.000", id).is_ok());
        let plain = FormatMask::parse("99990").unwrap();
        assert!(
            plain.parse_value("1.000", id).is_err(),
            "no grouping in mask"
        );
    }

    #[test]
    fn date_masks_format_and_parse() {
        let m = FormatMask::parse("DD-MON-YYYY").unwrap();
        assert_eq!(m.format("2026-12-08", None), "08-Dec-2026");
        assert_eq!(m.parse_value("8-dec-2026", None).unwrap(), "2026-12-08");
        assert_eq!(m.parse_value("08-DEC-2026", None).unwrap(), "2026-12-08");
        assert!(m.parse_value("31-Feb-2026", None).is_err());
        assert!(m.parse_value("08-Dex-2026", None).is_err());
        assert!(m.parse_value("08-Dec-26", None).is_err());
        assert!(m.parse_value("08-Dec-2026x", None).is_err());
        let m = FormatMask::parse("DD/MM/YYYY HH24:MI").unwrap();
        assert_eq!(
            m.format("2026-12-08T10:30:00.000000000", None),
            "08/12/2026 10:30"
        );
        assert_eq!(m.format("2026-12-08", None), "08/12/2026 00:00");
        assert_eq!(
            m.parse_value("8/12/2026 9:05", None).unwrap(),
            "2026-12-08T09:05:00"
        );
        assert!(m.parse_value("08/12/2026 24:00", None).is_err());
        assert!(m.parse_value("2026-12-08", None).is_err());
        assert_eq!(m.format("garbage", None), "garbage");
    }
}
