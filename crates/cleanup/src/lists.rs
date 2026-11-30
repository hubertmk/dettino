//! Spoken enumerations ("first…, second…, third…", "bullet point …") become list
//! lines. Deterministic, idempotent, and the last word on every output path.

const ORDINALS: &[&str] = &["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
const ADVERBS: &[&str] = &["firstly", "secondly", "thirdly"];
const CARDINALS: &[&str] = &["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];
/// Close an open ordinal list: "and finally, the offsite".
const CLOSERS: &[&str] = &["finally", "lastly", "last"];
const CONNECTIVES: &[&str] = &["and", "then"];
const CLAUSE_END: &[char] = &['.', '!', '?', ';', ':', ','];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    /// first, second, third; firstly, secondly
    Ordinal,
    /// number one, point two
    Number,
    /// "1." "2." as ASR writes them
    Digit,
    /// bullet point, next bullet, next point
    Bullet,
}

struct Tok<'a> {
    start: usize,
    end: usize,
    /// Lower-cased core without surrounding punctuation.
    word: String,
    /// Punctuation after the core ("," in "first,").
    trailing: &'a str,
    clause_start: bool,
    /// The token before is "and"/"then" sitting at a clause start.
    after_connective: bool,
}

struct Marker {
    family: Family,
    /// Byte where the item before this marker ends (the connective's start when there is one).
    boundary: usize,
    /// Byte where this marker's own item begins.
    item_start: usize,
}

fn push_tok<'a>(text: &'a str, toks: &mut Vec<Tok<'a>>, s: usize, e: usize, newline: bool) {
    let raw = &text[s..e];
    let core = raw.trim_matches(|c: char| !c.is_alphanumeric());
    let core_end = raw.rfind(core).map(|i| i + core.len()).unwrap_or(raw.len());
    let (clause_start, after_connective) = match toks.last() {
        None => (true, false),
        Some(p) => {
            let ends = newline || p.trailing.contains(CLAUSE_END);
            let connective = p.clause_start && CONNECTIVES.contains(&p.word.as_str());
            (ends || connective, connective && !ends)
        }
    };
    toks.push(Tok { start: s, end: e, word: core.to_lowercase(), trailing: &raw[core_end..], clause_start, after_connective });
}

fn tokenize(text: &str) -> Vec<Tok<'_>> {
    let mut toks: Vec<Tok> = Vec::new();
    let mut start: Option<usize> = None;
    let mut gap_has_newline = false;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                push_tok(text, &mut toks, s, i, gap_has_newline);
                gap_has_newline = false;
            }
            gap_has_newline |= c == '\n';
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        push_tok(text, &mut toks, s, text.len(), gap_has_newline);
    }
    toks
}

fn position(list: &[&str], w: &str) -> Option<usize> {
    list.iter().position(|x| *x == w).map(|i| i + 1)
}

/// A marker starting at token `i`: its family, value (0 for bullets) and token count.
fn marker_at(toks: &[Tok], i: usize, open: Option<(Family, usize)>) -> Option<(Family, usize, usize)> {
    let t = &toks[i];
    let w = t.word.as_str();
    let next = toks.get(i + 1).map(|n| n.word.as_str());
    let next_value = open.map(|(_, n)| n + 1).unwrap_or(1);
    // Two-word bullets are explicit commands and count anywhere. ASR sometimes joins
    // them ("Bulletpoint apples").
    if matches!((w, next), ("bullet", Some("point")) | ("new" | "next", Some("bullet"))) {
        return Some((Family::Bullet, 0, 2));
    }
    if matches!(w, "bulletpoint" | "bullet-point") {
        return Some((Family::Bullet, 0, 1));
    }
    if t.clause_start {
        if w == "bullet" || (matches!(w, "new" | "next") && next == Some("point")) {
            return Some((Family::Bullet, 0, if w == "bullet" { 1 } else { 2 }));
        }
        if let Some(v) = position(ORDINALS, w).or_else(|| position(ADVERBS, w)) {
            let after = toks.get(i + 2).map(|n| n.word.as_str());
            // Openers that only sound like markers: "first and foremost", "first things first".
            if matches!((next, after), (Some("and"), Some("foremost")) | (Some("things"), _)) {
                return None;
            }
            // "first of all …, second of all …" and "first off, …" enumerate; drop the idiom too.
            let len = match (next, after) {
                (Some("of"), Some("all")) => 3,
                (Some("off"), _) => 2,
                _ => 1,
            };
            return Some((Family::Ordinal, v, len));
        }
        if matches!(open, Some((Family::Ordinal, n)) if n >= 1) {
            if CLOSERS.contains(&w) {
                return Some((Family::Ordinal, next_value, 1));
            }
            // "first …, then …, then …": a joiner becomes the next step once a list is
            // open, unless a real marker follows it ("and then third").
            let next_is_marker = next.is_some_and(|n| position(ORDINALS, n).or_else(|| position(ADVERBS, n)).is_some() || CLOSERS.contains(&n));
            if matches!(w, "then" | "next") && !next_is_marker {
                return Some((Family::Ordinal, next_value, 1));
            }
            if w == "after" && next == Some("that") {
                return Some((Family::Ordinal, next_value, 2));
            }
        }
        if matches!(w, "number" | "point") {
            // A pause after the cardinal ("number one, apples") tells a list from
            // "number one priority".
            let paused = toks.get(i + 1).is_some_and(|n| n.trailing.contains(CLAUSE_END));
            if let Some(v) = next.and_then(|n| position(CARDINALS, n)).filter(|_| paused) {
                return Some((Family::Number, v, 2));
            }
        }
    }
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_digit()) && t.trailing.starts_with('.') && i + 1 < toks.len() {
        return Some((Family::Digit, w.parse().ok()?, 1));
    }
    None
}

/// The list marker a line starts with (`- `, `* `, `• ` or `12. `), if any.
fn marker_of(line: &str) -> Option<&str> {
    let l = line.trim_start();
    for m in ["- ", "* ", "• "] {
        if l.starts_with(m) {
            return Some(&l[..m.len()]);
        }
    }
    let digits = l.chars().take_while(|c| c.is_ascii_digit()).count();
    (digits > 0 && l[digits..].starts_with(". ")).then(|| &l[..digits + 2])
}

/// How many lines carry a list marker.
pub fn marked_lines(text: &str) -> usize {
    text.lines().filter(|l| marker_of(l).is_some()).count()
}

/// Lines that already carry list markers: `- `, `* `, `• ` or `1. `.
pub fn is_list(text: &str) -> bool {
    marked_lines(text) >= 2
}

/// Put the markers of `source` back onto a reply that kept its lines but lost or
/// changed some markers (small models keep "1." and drop "- "). Line by line: a source
/// line's marker replaces whatever marker the reply line has; lines the source left
/// unmarked are untouched. `None` when the line counts differ, which cannot be
/// repaired this way.
pub fn restore_markers(source: &str, reply: &str) -> Option<String> {
    let src: Vec<&str> = source.lines().collect();
    let rep: Vec<&str> = reply.lines().collect();
    if src.len() != rep.len() {
        return None;
    }
    let lines: Vec<String> = src
        .iter()
        .zip(&rep)
        .map(|(s, r)| match marker_of(s) {
            Some(m) => {
                let body = marker_of(r).map(|rm| r.trim_start()[rm.len()..].trim_start()).unwrap_or(r.trim());
                format!("{m}{body}")
            }
            None => r.to_string(),
        })
        .collect();
    Some(lines.join("\n"))
}

fn capitalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut done = false;
    for c in s.chars() {
        if !done && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            done = true;
        } else {
            if !done && c.is_alphanumeric() {
                done = true;
            }
            out.push(c);
        }
    }
    out
}

/// Item text between two boundaries: no surrounding spaces, no leading `,`/`:`, no
/// trailing `,` or `.` (a `?` or `!` stays), first letter capitalised.
fn item(text: &str) -> String {
    let t = text.trim().trim_start_matches([',', ':']).trim();
    let t = t.strip_suffix(['.', ',']).unwrap_or(t).trim_end();
    capitalize(t)
}

/// `Some(list)` when `text` is a spoken enumeration with at least two items: a lead-in
/// line (if any) followed by one `1. ` / `- ` line per item. `None` otherwise, and
/// `None` for text that already is a list.
pub fn format(text: &str) -> Option<String> {
    if is_list(text) {
        return None;
    }
    let toks = tokenize(text);
    let mut family: Option<Family> = None;
    let mut markers: Vec<Marker> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let open = family.map(|f| (f, markers.len()));
        if let Some((f, value, len)) = marker_at(&toks, i, open) {
            if family.is_none_or(|x| x == f) {
                if f != Family::Bullet && value != markers.len() + 1 {
                    break;
                }
                // The item before ends where its joiners begin ("…, and then third …").
                let mut first = i;
                while toks[first].after_connective {
                    first -= 1;
                }
                markers.push(Marker { family: f, boundary: toks[first].start, item_start: toks[i + len - 1].end });
                family = Some(f);
                i += len;
                continue;
            }
        }
        i += 1;
    }
    if markers.len() < 2 {
        return None;
    }
    let numbered = markers[0].family != Family::Bullet;
    let mut lines: Vec<String> = Vec::new();
    // The lead-in is a sentence: keep its own punctuation.
    let lead = text[..markers[0].boundary].trim();
    if !lead.is_empty() {
        lines.push(capitalize(lead));
    }
    let last = markers.len() - 1;
    let list_end = sentence_end(text, markers[last].item_start);
    for (n, m) in markers.iter().enumerate() {
        let end = markers.get(n + 1).map(|next| next.boundary).unwrap_or(list_end);
        let body = item(&text[m.item_start..end]);
        if body.is_empty() {
            return None;
        }
        lines.push(if numbered { format!("{}. {body}", n + 1) } else { format!("- {body}") });
    }
    // Speech after the list is text again, and may be another list.
    let rest = text[list_end..].trim();
    if !rest.is_empty() {
        lines.push(format(rest).unwrap_or_else(|| capitalize(rest)));
    }
    Some(lines.join("\n"))
}

/// Where the last item ends: after the first `.`, `!` or `?` that is followed by
/// whitespace and a new sentence (a capital letter or a digit, as ASR writes sentence
/// starts). Without one, at the end of the text.
fn sentence_end(text: &str, from: usize) -> usize {
    let rest = &text[from..];
    for (i, c) in rest.char_indices() {
        if !matches!(c, '.' | '!' | '?') {
            continue;
        }
        let after = &rest[i + c.len_utf8()..];
        let next = after.trim_start();
        if next.len() < after.len() && next.chars().next().is_some_and(|n| n.is_uppercase() || n.is_ascii_digit()) {
            return from + i + c.len_utf8();
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinals_make_a_numbered_list() {
        assert_eq!(
            format("first check the logs, second restart the service, third tell the team").as_deref(),
            Some("1. Check the logs\n2. Restart the service\n3. Tell the team")
        );
        assert_eq!(
            format("firstly, the budget. secondly, hiring. and finally, the offsite").as_deref(),
            Some("1. The budget\n2. Hiring\n3. The offsite")
        );
    }

    #[test]
    fn a_lead_in_sentence_stays_above_the_list() {
        assert_eq!(
            format("three things. first, the budget. second, hiring").as_deref(),
            Some("Three things.\n1. The budget\n2. Hiring")
        );
    }

    #[test]
    fn number_n_makes_a_numbered_list() {
        assert_eq!(format("number one, apples, number two, pears").as_deref(), Some("1. Apples\n2. Pears"));
        assert_eq!(format("point one: apples. point two: pears").as_deref(), Some("1. Apples\n2. Pears"));
    }

    #[test]
    fn number_n_without_a_pause_is_an_idiom() {
        assert_eq!(format("number one priority is sleep, number two is food"), None);
    }

    #[test]
    fn openers_that_are_idioms_are_not_markers() {
        assert_eq!(format("first and foremost, be kind. second, be honest"), None);
        assert_eq!(format("First things first, second nature"), None);
    }

    #[test]
    fn first_of_all_and_first_off_are_markers() {
        assert_eq!(format("first of all thanks, second of all sorry").as_deref(), Some("1. Thanks\n2. Sorry"));
        assert_eq!(format("first off, apples. second, pears").as_deref(), Some("1. Apples\n2. Pears"));
    }

    #[test]
    fn and_then_is_one_joiner() {
        assert_eq!(
            format("first apples, second pears, and then third milk").as_deref(),
            Some("1. Apples\n2. Pears\n3. Milk")
        );
        assert_eq!(format("first apples. and then second pears").as_deref(), Some("1. Apples\n2. Pears"));
    }

    #[test]
    fn bullet_commands_make_a_bulleted_list() {
        assert_eq!(format("bullet point apples bullet point pears").as_deref(), Some("- Apples\n- Pears"));
        assert_eq!(
            format("shopping. bullet apples, next bullet pears, next point milk").as_deref(),
            Some("Shopping.\n- Apples\n- Pears\n- Milk")
        );
    }

    #[test]
    fn bullet_point_written_as_one_word() {
        // Parakeet writes "Bulletpoint apples, bullet point pears." (seen on 2026-11-29).
        assert_eq!(format("Bulletpoint apples, bullet point pears.").as_deref(), Some("- Apples\n- Pears"));
        assert_eq!(format("bullet-point apples bullet-point pears").as_deref(), Some("- Apples\n- Pears"));
    }

    #[test]
    fn prose_after_the_last_item_drops_below_the_list() {
        // The last item ends with its sentence; what follows is text again.
        assert_eq!(
            format("first apples. second pears. That's all for now.").as_deref(),
            Some("1. Apples\n2. Pears\nThat's all for now.")
        );
        // Lower case after the period is the same sentence (ASR capitalises new ones).
        assert_eq!(format("first apples. second pears. e.g. the green ones").as_deref(), Some("1. Apples\n2. Pears. e.g. the green ones"));
    }

    #[test]
    fn a_second_list_after_the_first_is_its_own_list() {
        // Seen on 2026-11-30: three test sentences dictated in one hold.
        assert_eq!(
            format("Bullet point apples, bullet point pears. First, check the logs. Second, restart the service. Third, tell the team. The first time I saw it, I had second thoughts.").as_deref(),
            Some("- Apples\n- Pears\n1. Check the logs\n2. Restart the service\n3. Tell the team\nThe first time I saw it, I had second thoughts.")
        );
    }

    #[test]
    fn then_continues_a_list() {
        assert_eq!(
            format("first check the logs, then restart the service, then tell the team").as_deref(),
            Some("1. Check the logs\n2. Restart the service\n3. Tell the team")
        );
        assert_eq!(
            format("first, check the logs. next, restart. after that, tell the team").as_deref(),
            Some("1. Check the logs\n2. Restart\n3. Tell the team")
        );
        assert_eq!(
            format("first check the logs, and then restart the service").as_deref(),
            Some("1. Check the logs\n2. Restart the service")
        );
    }

    #[test]
    fn then_without_first_is_prose() {
        assert_eq!(format("check the logs, then restart the service"), None);
        assert_eq!(format("we went home, then we slept, then we ate"), None);
    }

    #[test]
    fn plain_items_are_never_a_list() {
        assert_eq!(format("apples, pears, milk"), None);
        assert_eq!(format("I need eggs, milk and bread"), None);
    }

    #[test]
    fn markers_the_model_dropped_are_restored_from_the_source() {
        // Seen 2026-11-30: given list lines, Gemma 4 E2B kept "1." but dropped "- ".
        let source = "- Apples\n- Pears\n1. Check the logs\n2. Restart the service";
        assert_eq!(
            restore_markers(source, "Apples.\nPears.\n1. Check the logs.\n2. Restart the service.").as_deref(),
            Some("- Apples.\n- Pears.\n1. Check the logs.\n2. Restart the service.")
        );
        assert_eq!(restore_markers(source, source).as_deref(), Some(source));
        // Another bullet style or renumbering: the source's marker wins.
        assert_eq!(restore_markers("1. A\n2. B", "* A\n* B").as_deref(), Some("1. A\n2. B"));
        // Lines without a marker in the source (lead-in, trailing text) are left alone.
        assert_eq!(restore_markers("Three things.\n1. A\n2. B", "Three things:\nA\nB").as_deref(), Some("Three things:\n1. A\n2. B"));
        // A different number of lines cannot be repaired line by line.
        assert_eq!(restore_markers(source, "Apples, pears.\n1. Check the logs.\n2. Restart the service."), None);
    }

    #[test]
    fn digit_markers_from_asr() {
        assert_eq!(format("1. check the logs 2. restart").as_deref(), Some("1. Check the logs\n2. Restart"));
    }

    #[test]
    fn ordinary_prose_is_not_a_list() {
        assert_eq!(format("the first time I saw it I had second thoughts"), None);
        assert_eq!(format("we won first place and then second place"), None);
        assert_eq!(format("one more thing, two if you count the dog"), None); // bare cardinals are the AI's job
        assert_eq!(format("bullet point apples"), None); // one item is not a list
    }

    #[test]
    fn no_list_without_first() {
        assert_eq!(format("second we leave third we eat"), None);
        assert_eq!(format("second, I disagree. third, so does she"), None);
    }

    #[test]
    fn out_of_order_markers_are_not_a_list() {
        assert_eq!(format("first we leave third we eat"), None);
    }

    #[test]
    fn already_a_list_is_unchanged() {
        assert!(is_list("1. Apples\n2. Pears"));
        assert!(is_list("- Apples\n- Pears"));
        assert!(!is_list("1. Apples"));
        assert!(!is_list("Apples and pears"));
        assert_eq!(format("1. Apples\n2. Pears"), None);
    }

    #[test]
    fn items_lose_a_trailing_period_but_keep_a_question_mark() {
        assert_eq!(format("first, is it ready? second, ship it.").as_deref(), Some("1. Is it ready?\n2. Ship it"));
    }

    #[test]
    fn markers_mid_clause_do_not_count() {
        // "first" after "the" is not a clause start even though "second" is.
        assert_eq!(format("take the first exit. second, turn left"), None);
    }
}
