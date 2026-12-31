//! Hair of strands one drawn pixel wide where DLSS makes the picture, and no blur over it close by.
//!
//! The engine draws no strand narrower than two pixels of its own picture, thins them out by an even pattern of dots, and blurs all hair behind its
//! upscaler, for the dots of that one. DLSS makes soft hair with small waves of it. So the two programs that do it (`emit/strands.rs` in the converter)
//! are told here how wide a strand is to be at least, as a part of those two pixels. For the engine's own upscaler, and FSR, all stays as the title
//! has it. Found out and measured by LarpSandwich Native (MochaMishu, GPL-3.0-or-later).
//!
//! `LARP_REMONO_RENDER_HAIR=game`: the title's own way with DLSS too.
use std::sync::OnceLock;

/// One pixel of two.
const NARROW: f32 = 0.5;

/// The word both programs ask for: nought is the title's own way.
pub(super) fn strands() -> u32 {
    static GAMES: OnceLock<bool> = OnceLock::new();
    let games = *GAMES.get_or_init(|| as_the_game(std::env::var("LARP_REMONO_RENDER_HAIR").ok().as_deref()));
    word(games, super::upscaler::is_dlss())
}

fn as_the_game(value: Option<&str>) -> bool {
    value.is_some_and(|v| ["game", "0", "off"].contains(&v.trim().to_ascii_lowercase().as_str()))
}

fn word(games: bool, dlss: bool) -> u32 {
    if dlss && !games { NARROW.to_bits() } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strands_are_narrow_with_dlss_alone_and_one_word_brings_back_the_games() {
        assert_eq!(f32::from_bits(word(false, true)), 0.5);
        assert_eq!([word(false, false), word(true, true), word(true, false)], [0; 3]);
        assert!(["game", " Game ", "0", "off"].into_iter().all(|v| as_the_game(Some(v))));
        assert!(![None, Some(""), Some("1"), Some("fine")].into_iter().any(as_the_game));
    }
}
