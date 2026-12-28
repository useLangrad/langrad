//! The project's programs run in the copy and can change it. Langrad itself
//! works there afterwards, without the sandbox.
#![cfg(target_os = "macos")]

use code::project::Copy;
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn links_left_by_a_test_do_not_lead_outside() {
    let root = std::env::temp_dir().canonicalize().unwrap();
    let root = Folder(root.join(format!("langrad-links-{}", std::process::id())));
    let project = root.0.join("p");
    fs::create_dir_all(project.join("src/deep")).unwrap();
    fs::create_dir_all(project.join("tests")).unwrap();
    let outside = root.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("a.rs"), "mine").unwrap();
    let manifest = "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    fs::write(project.join("Cargo.toml"), manifest).unwrap();
    for file in ["src/lib.rs", "src/a.rs", "src/deep/a.rs", "src/pipe.rs"] {
        fs::write(project.join(file), "\n").unwrap();
    }
    let test = format!(
        "use std::{{fs, os::unix::fs::symlink, process::Command}};\n\
         #[test]\nfn swap() {{\n\
         fs::remove_file(\"src/a.rs\").unwrap();\n\
         symlink(\"{0}/a.rs\", \"src/a.rs\").unwrap();\n\
         fs::remove_dir_all(\"src/deep\").unwrap();\n\
         symlink(\"{0}\", \"src/deep\").unwrap();\n\
         fs::remove_file(\"src/pipe.rs\").unwrap();\n\
         assert!(Command::new(\"/usr/bin/mkfifo\").arg(\"src/pipe.rs\").status().unwrap().success());\n}}\n",
        outside.display()
    );
    fs::write(project.join("tests/swap.rs"), test).unwrap();
    let copy = Copy::new(&project).unwrap();
    let run = copy.test(Duration::from_secs(200), &|| false).unwrap();
    assert!(run.finished && run.failing().is_empty(), "{}", run.log);
    for file in ["src/a.rs", "src/deep/a.rs", "src/pipe.rs"] {
        assert!(copy.write(file, "theirs").is_err(), "wrote {file}");
        assert!(copy.read(file).is_err(), "read {file}");
    }
    assert_eq!(fs::read_to_string(outside.join("a.rs")).unwrap(), "mine");
    copy.write("src/lib.rs", "// a").unwrap();
    assert_eq!(copy.read("src/lib.rs").unwrap(), "// a");
    // Other users of this computer cannot look into the copy.
    let folder = copy.project().join("../..");
    let mode = fs::metadata(folder).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0);
}
