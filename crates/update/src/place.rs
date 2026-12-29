//! How this Langrad came onto the computer, which decides how it is updated.

use crate::{installed_in, launch};
use serde::Serialize;
use std::path::Path;

/// Where the installers for users are.
const PAGE: &str = "https://uselangrad.github.io/langrad-app/";

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// By install.sh or install.ps1, in the folders `updates` describes
    Script,
    /// Langrad.app from the .dmg
    MacApp,
    /// By the setup program for Windows
    WindowsSetup,
    AppImage,
    /// By the package manager of a Linux system, which alone may change it
    Package,
    /// Built from the source, or copied by hand
    Other,
}

impl Place {
    pub fn here() -> Self {
        let program = launch::program();
        // An update of one of the others runs from Langrad's own folder. The
        // program it belongs to tells what the user has to do.
        let lasting = launch::lasting_program();
        let first = if installed_in(&lasting).is_some() || !lasting.exists() {
            program
        } else {
            &lasting
        };
        Self::of(
            std::env::consts::OS,
            first,
            cfg!(target_os = "linux") && {
                // The variable is also inherited by programs an AppImage starts.
                let inside = |dir| program.starts_with(Path::new(&dir));
                std::env::var_os("APPIMAGE").is_some()
                    && std::env::var_os("APPDIR").is_some_and(inside)
            },
        )
    }

    fn of(system: &str, program: &Path, app_image: bool) -> Self {
        let text = program.to_string_lossy();
        let under = |folders: &[&str]| folders.iter().any(|f| program.starts_with(f));
        match system {
            _ if installed_in(program).is_some() => Self::Script,
            "macos" if text.contains(".app/Contents/MacOS/") => Self::MacApp,
            "windows" if program.with_file_name("uninstall.exe").exists() => Self::WindowsSetup,
            "linux" if app_image => Self::AppImage,
            "linux" if under(&["/usr/local"]) => Self::Other,
            "linux" if under(&["/usr", "/bin", "/opt", "/nix", "/gnu", "/snap", "/app"]) => {
                Self::Package
            }
            _ => Self::Other,
        }
    }

    /// Whether Langrad may install updates by itself. Next to a .dmg or setup
    /// program they go to Langrad's own folder. A package belongs to the
    /// system, and an AppImage brings libraries that the files of a release
    /// do not have.
    pub fn can_update(self) -> bool {
        !matches!(self, Self::Package | Self::AppImage)
    }

    /// What the user does to get a newer version by hand.
    pub fn how_to_update(self) -> String {
        let how = match self {
            Self::Script => {
                return "To update, run the install script again. Your data stays".into();
            }
            Self::Other => {
                return "To update, get the new version from the place where you got this one. \
                        Your data stays"
                    .into();
            }
            Self::MacApp => {
                "download Langrad-mac.dmg, close Langrad and replace it in the Applications folder"
            }
            Self::WindowsSetup => {
                "download Langrad-windows-setup.exe, close Langrad and run the file"
            }
            Self::AppImage => {
                "download Langrad-linux.AppImage and use it in place of the file you have"
            }
            Self::Package => {
                "download Langrad-linux.deb and install it with: sudo apt install \
                 ./Langrad-linux.deb"
            }
        };
        format!("To update, {how}. Your data stays. The download page is {PAGE}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_is_recognised() {
        let of = |system: &str, program: &str| Place::of(system, Path::new(program), false);
        let app = "/Applications/Langrad.app/Contents/MacOS/langrad";
        assert_eq!(of("macos", app), Place::MacApp);
        assert_eq!(of("macos", "/x/target/debug/langrad"), Place::Other);
        for program in ["/usr/bin/langrad-window", "/opt/langrad/langrad"] {
            assert_eq!(of("linux", program), Place::Package);
        }
        assert_eq!(of("linux", "/usr/local/bin/langrad"), Place::Other);
        assert_eq!(of("linux", "/home/ann/langrad"), Place::Other);
        let mounted = Path::new("/tmp/.mount_x/usr/bin/langrad-window");
        assert_eq!(Place::of("linux", mounted, true), Place::AppImage);
        let dir = std::env::temp_dir().join(format!("langrad-place-of-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("langrad.exe");
        assert_eq!(Place::of("windows", &program, false), Place::Other);
        std::fs::write(dir.join("uninstall.exe"), "").unwrap();
        assert_eq!(Place::of("windows", &program, false), Place::WindowsSetup);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_package_is_left_to_the_system() {
        assert!(!Place::Package.can_update() && !Place::AppImage.can_update());
        assert!(Place::Script.can_update() && Place::MacApp.can_update());
        assert!(Place::Package.how_to_update().contains("apt install"));
        assert!(Place::MacApp.how_to_update().contains(PAGE));
    }
}
