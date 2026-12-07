//! The live activity: a ring counting down to the next meeting, then through it.

use notchbase_sdk::prelude::*;

use crate::Msg;
use crate::meeting::Meeting;
use crate::upcoming::Phase;

const RING: f32 = 13.0;
/// How wide a title may be in the live ear, in widths of an average lowercase letter at the callout size.
const ROOM: f32 = 16.0;

pub fn live(phase: Phase, lead_ms: u64) -> Live<Msg> {
    let (ring, until) = match phase {
        Phase::Soon(meeting) => (
            ring(1.0).size(RING).tone(Tone::Blue).counting_down(meeting.start.saturating_sub(lead_ms), meeting.start),
            meeting.start,
        ),
        Phase::Now(meeting) => {
            (ring(1.0).size(RING).tone(Tone::Green).counting_down(meeting.start, meeting.end), meeting.end)
        }
    };
    let meeting = phase.meeting();
    let countdown = || timer(until).remaining().tone(Tone::Secondary);
    let trailing = adaptive(countdown(), row![text(shortened(&meeting.title)).callout(), countdown()].spacing(6.0));
    Live::new(ring, trailing).controls(controls(meeting))
}

fn controls(meeting: &Meeting) -> Element<Msg> {
    let join = meeting.join.clone().map(|link| {
        let service = crate::join::service(&link);
        button("").icon(service.icon).tinted(service.color).on_press(Msg::Join(link)).into()
    });
    let hide = button("").icon(Icon::Xmark).on_press(Msg::Hide(meeting.id.clone())).into();
    row(join.into_iter().chain([hide])).spacing(6.0).into()
}

/// Cuts `title` to fit the ear, counting each letter by about how wide it draws rather than all as one, so
/// "Illinois" keeps more than "WWW MMM" does. The tool has no font to measure with, so this is an estimate.
pub fn shortened(title: &str) -> String {
    let mut used = 0.0;
    for (at, letter) in title.char_indices() {
        used += width(letter);
        if used > ROOM {
            return format!("{}\u{2026}", title[..at].trim_end());
        }
    }
    title.to_owned()
}

fn width(letter: char) -> f32 {
    match letter {
        'i' | 'l' | 'j' | 't' | 'f' | 'I' | '1' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' | ' ' => 0.5,
        'm' | 'w' | '@' | '%' => 1.5,
        'M' | 'W' => 1.7,
        '\u{1100}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' | '\u{ff00}'..='\u{ffef}' => 2.0,
        letter if letter.is_uppercase() => 1.2,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_titles_are_kept() {
        assert_eq!(shortened("Standup"), "Standup");
        assert_eq!(shortened(""), "");
    }

    #[test]
    fn long_titles_are_cut_short() {
        assert_eq!(shortened("Quarterly planning with the whole team"), "Quarterly planning\u{2026}");
    }

    #[test]
    fn narrow_letters_keep_more_and_wide_ones_less() {
        let narrow = "illlii tttfff iiiii jjjjj lllll iiiii llll jjjj";
        let wide = "WWW MMM QQQ RRR SSS TTT";
        let kept = |title: &str| shortened(title).trim_end_matches('\u{2026}').chars().count();
        assert!(kept(narrow) > 18, "narrow letters take little room: {}", shortened(narrow));
        assert!(kept(wide) < 18, "wide capitals take more: {}", shortened(wide));
        assert!(shortened(narrow).ends_with('\u{2026}') && shortened(wide).ends_with('\u{2026}'));
    }

    #[test]
    fn cuts_never_split_a_letter() {
        assert!(shortened("会議の準備と資料の確認をする予定").ends_with('\u{2026}'));
        assert_eq!(shortened("Ünïcödé title that is long enough to cut off"), "Ünïcödé title that i\u{2026}");
    }
}
