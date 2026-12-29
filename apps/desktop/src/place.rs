//! Remembers where the window was and how big.

use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE: &str = "window.json";

/// In pixels of the screen
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A screen: x, y, width and height
pub type Screen = (i32, i32, u32, u32);

impl Place {
    pub fn load(home: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(home.join(FILE)).ok()?).ok()
    }

    pub fn save(&self, home: &Path) -> anyhow::Result<()> {
        update::write_private(&home.join(FILE), &serde_json::to_vec(self)?)
    }

    /// Whether enough of its top is on a screen to take hold of it. A screen
    /// may have been unplugged since.
    pub fn reachable(&self, screens: &[Screen]) -> bool {
        let sane = |n: u32| (200..20_000).contains(&n);
        sane(self.width)
            && sane(self.height)
            && screens.iter().any(|&(x, y, w, h)| {
                let (x, y, w, h) = (x as i64, y as i64, w as i64, h as i64);
                let (left, top) = (self.x as i64, self.y as i64);
                let shown = (left + self.width as i64).min(x + w) - left.max(x);
                shown >= 100 && top >= y && top < y + h - 50
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_never_opens_out_of_sight() {
        let screens = [(0, 0, 1440, 900), (1440, -200, 1920, 1080)];
        let at = |x, y| Place {
            x,
            y,
            width: 800,
            height: 600,
        };
        assert!(at(100, 100).reachable(&screens));
        assert!(at(2000, -150).reachable(&screens));
        assert!(!at(2000, -150).reachable(&screens[..1]));
        assert!(!at(-750, 10).reachable(&screens));
        assert!(!at(10, 880).reachable(&screens));
        assert!(!at(i32::MAX, i32::MIN).reachable(&screens));
        assert!(!at(0, 0).reachable(&[]));
        let empty = Place::default();
        assert!(!empty.reachable(&screens));
    }

    #[test]
    fn is_remembered() {
        let home = std::env::temp_dir().join(format!("langrad-place-{}", std::process::id()));
        update::private_folder(&home).unwrap();
        assert_eq!(Place::load(&home), None);
        let place = Place {
            x: -5,
            y: 6,
            width: 700,
            height: 800,
        };
        place.save(&home).unwrap();
        assert_eq!(Place::load(&home), Some(place));
        std::fs::write(home.join(FILE), "{").unwrap();
        assert_eq!(Place::load(&home), None);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
