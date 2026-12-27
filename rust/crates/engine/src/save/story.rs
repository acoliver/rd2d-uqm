//! Story flags that contradict each other, which only a damaged save can hold.

use crate::world::story::StoryState;
use crate::StoryKey;
use std::fmt;
use uqm_save::GAME_STATE_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoryError {
    /// The Melnorme bought more rainbow worlds than the player has found.
    RainbowWorldsOversold { sold: u32, found: u32 },
    /// The Thraddash become friendly in the conversation that names their culture.
    UnnamedThraddashCulture,
}

impl fmt::Display for StoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::RainbowWorldsOversold { sold, found } => write!(
                f,
                "{sold} rainbow worlds sold to the Melnorme, but only {found} found"
            ),
            Self::UnnamedThraddashCulture => {
                f.write_str("the Thraddash are friendly but their culture has no name")
            }
        }
    }
}

impl std::error::Error for StoryError {}

pub fn validate_restore(game_state: &[u8; GAME_STATE_BYTES]) -> Result<(), StoryError> {
    let story = StoryState::from_bytes(game_state);
    let found = story.get(StoryKey::RAINBOW_WORLD0).count_ones()
        + story.get(StoryKey::RAINBOW_WORLD1).count_ones();
    let sold = story.get(StoryKey::MELNORME_RAINBOW_COUNT);
    if sold > found {
        return Err(StoryError::RainbowWorldsOversold { sold, found });
    }
    if story.get(StoryKey::THRADD_MANNER) != 0 && story.get(StoryKey::THRADD_CULTURE) == 0 {
        return Err(StoryError::UnnamedThraddashCulture);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(flags: &[(StoryKey, u32)]) -> Result<(), StoryError> {
        let mut story = StoryState::new();
        for &(key, value) in flags {
            story.set(key, value);
        }
        validate_restore(&story.packed())
    }

    #[test]
    fn rainbow_worlds_sold_cannot_exceed_those_found() {
        let with_sold = |sold| {
            check(&[
                (StoryKey::RAINBOW_WORLD0, 0b1000_0001),
                (StoryKey::RAINBOW_WORLD1, 0b10),
                (StoryKey::MELNORME_RAINBOW_COUNT, sold),
            ])
        };
        for sold in 0..=3 {
            assert_eq!(with_sold(sold), Ok(()));
        }
        assert_eq!(
            with_sold(4),
            Err(StoryError::RainbowWorldsOversold { sold: 4, found: 3 })
        );
    }

    #[test]
    fn friendly_thraddash_need_a_named_culture() {
        assert_eq!(check(&[]), Ok(()));
        assert_eq!(
            check(&[(StoryKey::THRADD_MANNER, 1)]),
            Err(StoryError::UnnamedThraddashCulture)
        );
        for culture in 1..=3 {
            // The helix world conversation sets the culture flag while hostile.
            for manner in 0..=1 {
                let flags = [
                    (StoryKey::THRADD_MANNER, manner),
                    (StoryKey::THRADD_CULTURE, culture),
                ];
                assert_eq!(check(&flags), Ok(()));
            }
        }
    }
}
