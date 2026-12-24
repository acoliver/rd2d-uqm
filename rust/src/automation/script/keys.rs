//! Player controls and slots, and how key names are written back.

use super::MenuKey;
use serde::{Deserialize, Serialize};

impl Serialize for MenuKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl Serialize for PlayerKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// Gameplay controls read from `CurrentInputState.key[PlayerControls[0]]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PlayerKey {
    Thrust = 0,
    Down = 1,
    Left = 2,
    Right = 3,
    Weapon = 4,
    Special = 5,
    Escape = 6,
}

impl PlayerKey {
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "thrust" => Some(Self::Thrust),
            "down" => Some(Self::Down),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "weapon" => Some(Self::Weapon),
            "special" => Some(Self::Special),
            "escape" => Some(Self::Escape),
            _ => None,
        }
    }

    /// The canonical lowercase name, the inverse of [`Self::from_name`].
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Thrust => "thrust",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::Weapon => "weapon",
            Self::Special => "special",
            Self::Escape => "escape",
        }
    }

    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }
}

impl<'de> Deserialize<'de> for PlayerKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let name = String::deserialize(deserializer)?;
        Self::from_name(&name).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown player key '{name}'; expected one of: thrust, down, left, right, weapon, special, escape"
            ))
        })
    }
}

/// The local player a scripted player-key step writes.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(try_from = "u8", into = "u8")]
pub enum PlayerSlot {
    #[default]
    One,
    Two,
}

impl PlayerSlot {
    pub(super) fn is_one(&self) -> bool {
        *self == Self::One
    }

    /// The zero-based player index used by `InputControls::set_player_key`
    /// and the player control templates.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
        }
    }
}

impl TryFrom<u8> for PlayerSlot {
    type Error = &'static str;

    fn try_from(player: u8) -> Result<Self, Self::Error> {
        match player {
            1 => Ok(Self::One),
            2 => Ok(Self::Two),
            _ => Err("player must be 1 or 2"),
        }
    }
}

impl From<PlayerSlot> for u8 {
    fn from(player: PlayerSlot) -> Self {
        match player {
            PlayerSlot::One => 1,
            PlayerSlot::Two => 2,
        }
    }
}
