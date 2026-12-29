//! Decides whether the computer may be used for training right now.

use std::{path::Path, process::Command};

#[derive(Debug, Clone, PartialEq)]
pub struct Readings {
    /// `None` when it cannot be read; that never counts as plugged in.
    pub plugged_in: Option<bool>,
    pub idle_seconds: Option<u64>,
    pub hot: bool,
    pub free_bytes: Option<u64>,
}

pub struct Rules {
    /// 0 means other use of the computer does not matter
    pub idle_minutes: u64,
    pub on_battery: bool,
}

const FREE_NEEDED: u64 = 5_000_000_000;

impl Rules {
    /// Why training may not run now. Starting needs the full idle time;
    /// continuing only needs that nobody touched the computer in the last minute.
    pub fn blocked(&self, r: &Readings, running: bool) -> Option<String> {
        if !self.on_battery && r.plugged_in != Some(true) {
            return Some(match r.plugged_in {
                None => "cannot tell whether the charger is connected".into(),
                _ => "the charger is not connected".into(),
            });
        }
        if r.hot {
            return Some("the computer is too warm".into());
        }
        match r.free_bytes {
            None => return Some("cannot read the free disk space".into()),
            Some(n) if n < FREE_NEEDED => {
                return Some("less than 5 GB of disk space is free".into());
            }
            _ => {}
        }
        let needed = if running { 60 } else { u64::MAX }.min(self.idle_minutes * 60);
        match r.idle_seconds {
            _ if needed == 0 => None,
            None => Some("cannot tell whether the computer is in use".into()),
            Some(s) if s < needed => Some("the computer is in use".into()),
            _ => None,
        }
    }
}

fn plugged_in(pmset: &str) -> Option<bool> {
    let first = pmset.lines().next()?;
    match () {
        _ if first.contains("'AC Power'") => Some(true),
        _ if first.contains("'Battery Power'") || first.contains("'UPS Power'") => Some(false),
        _ => None,
    }
}

/// Linux: what each power source says about itself. A computer without a
/// battery always counts as plugged in.
fn plugged_in_linux(sources: &[(String, String)]) -> Option<bool> {
    let battery = sources.iter().any(|(kind, _)| kind == "Battery");
    let mains = sources
        .iter()
        .any(|(kind, on)| kind != "Battery" && on == "1");
    Some(mains || !battery)
}

/// Memory of this computer in bytes. `None` when it cannot be read.
pub fn memory() -> Option<u64> {
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
        return Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024);
    }
    let mut ask = if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args([
            "-NoProfile",
            "-Command",
            "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory",
        ]);
        c
    } else {
        let mut c = Command::new("/usr/sbin/sysctl");
        c.args(["-n", "hw.memsize"]);
        c
    };
    let out = ask.output().ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

fn power_sources() -> Vec<(String, String)> {
    let read = |p: std::path::PathBuf| {
        let text = std::fs::read_to_string(p).unwrap_or_default();
        text.trim().to_string()
    };
    std::fs::read_dir("/sys/class/power_supply")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| (read(e.path().join("type")), read(e.path().join("online"))))
        .collect()
}

fn idle_seconds(ioreg: &str) -> Option<u64> {
    let line = ioreg.lines().find(|l| l.contains("\"HIDIdleTime\""))?;
    let nanoseconds: u64 = line.rsplit('=').next()?.trim().parse().ok()?;
    Some(nanoseconds / 1_000_000_000)
}

/// macOS lowers this limit below 100 when it has to cool down.
fn hot(therm: &str) -> bool {
    therm
        .lines()
        .filter(|l| l.contains("CPU_Speed_Limit"))
        .filter_map(|l| l.rsplit('=').next()?.trim().parse::<u32>().ok())
        .any(|limit| limit < 100)
}

fn free_bytes(df: &str) -> Option<u64> {
    let kilobytes: u64 = df.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()?;
    Some(kilobytes * 1024)
}

pub fn read(folder: &Path) -> Readings {
    let text = |command: &str, args: &[&str]| -> String {
        Command::new(command)
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let folder = folder.to_string_lossy();
    Readings {
        plugged_in: if cfg!(target_os = "linux") {
            plugged_in_linux(&power_sources())
        } else {
            plugged_in(&text("/usr/bin/pmset", &["-g", "batt"]))
        },
        idle_seconds: idle_seconds(&text(
            "/usr/sbin/ioreg",
            &["-c", "IOHIDSystem", "-d", "4", "-r"],
        )),
        hot: hot(&text("/usr/bin/pmset", &["-g", "therm"])),
        free_bytes: free_bytes(&text("/bin/df", &["-Pk", &folder])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: Readings = Readings {
        plugged_in: Some(true),
        idle_seconds: Some(1200),
        hot: false,
        free_bytes: Some(50_000_000_000),
    };
    const NIGHT: Rules = Rules {
        idle_minutes: 10,
        on_battery: false,
    };

    #[test]
    fn every_condition_can_block() {
        assert_eq!(NIGHT.blocked(&GOOD, false), None);
        for bad in [
            Readings {
                plugged_in: Some(false),
                ..GOOD
            },
            Readings {
                plugged_in: None,
                ..GOOD
            },
            Readings {
                idle_seconds: Some(5),
                ..GOOD
            },
            Readings {
                idle_seconds: None,
                ..GOOD
            },
            Readings { hot: true, ..GOOD },
            Readings {
                free_bytes: Some(1_000_000),
                ..GOOD
            },
            Readings {
                free_bytes: None,
                ..GOOD
            },
        ] {
            assert!(NIGHT.blocked(&bad, false).is_some(), "{bad:?}");
            assert!(NIGHT.blocked(&bad, true).is_some(), "{bad:?}");
        }
        // Five idle minutes are enough to continue but not to start.
        let five = Readings {
            idle_seconds: Some(300),
            ..GOOD
        };
        assert!(NIGHT.blocked(&five, false).is_some());
        assert_eq!(NIGHT.blocked(&five, true), None);
        let relaxed = Rules {
            idle_minutes: 0,
            on_battery: true,
        };
        let busy = Readings {
            plugged_in: Some(false),
            idle_seconds: None,
            ..GOOD
        };
        assert_eq!(relaxed.blocked(&busy, false), None);
    }

    #[test]
    fn readings_are_understood() {
        assert_eq!(plugged_in("Now drawing from 'AC Power'\n -Int"), Some(true));
        assert_eq!(plugged_in("Now drawing from 'Battery Power'"), Some(false));
        assert_eq!(plugged_in(""), None);
        let source = |kind: &str, on: &str| (kind.to_string(), on.to_string());
        let battery = source("Battery", "");
        assert_eq!(plugged_in_linux(&[]), Some(true));
        assert_eq!(
            plugged_in_linux(std::slice::from_ref(&battery)),
            Some(false)
        );
        assert_eq!(
            plugged_in_linux(&[battery.clone(), source("Mains", "0")]),
            Some(false)
        );
        assert_eq!(plugged_in_linux(&[battery, source("USB", "1")]), Some(true));
        assert_eq!(
            idle_seconds("  |   \"HIDIdleTime\" = 20111075333\n"),
            Some(20)
        );
        assert_eq!(idle_seconds("nothing"), None);
        assert!(hot("CPU_Scheduler_Limit = 100\nCPU_Speed_Limit = 60\n"));
        assert!(!hot("CPU_Speed_Limit \t= 100") && !hot("Note: none"));
        let df =
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/x 100 50 40 60% /\n";
        assert_eq!(free_bytes(df), Some(40_960));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn this_computer_can_be_read() {
        let r = read(Path::new("/"));
        assert!(r.free_bytes.is_some_and(|n| n > 0), "{r:?}");
    }
}
