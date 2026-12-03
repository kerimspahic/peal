use std::fs;
use std::io;

use peal_core::install::{Change, merge, remove, save, settings_path};
use serde_json::{Value, json};

pub fn run() -> io::Result<()> {
    let exe = fs::canonicalize(std::env::current_exe()?)?;
    if !exe.to_string_lossy().contains(".app/Contents/MacOS/") {
        return Err(io::Error::other(format!(
            "run this from the installed app, not {} (./build.sh install, then `peal install-hooks`)",
            exe.display()
        )));
    }
    let command = hook_command(&exe.to_string_lossy());
    let path = settings_path()?;

    let mut settings = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(err),
    };
    let changes = merge(&mut settings, &command, is_peal)?;

    if changes
        .iter()
        .any(|(_, change)| *change != Change::Unchanged)
    {
        save(&path, &settings, "peal")?;
    }
    for (event, change) in &changes {
        println!("{event:<18} {change:?}");
    }
    println!("Hooks run: {command}");
    Ok(())
}

pub fn uninstall() -> io::Result<()> {
    let path = settings_path()?;
    let mut settings: Value = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(err),
    };
    let removed = remove(&mut settings, is_peal);
    if removed.is_empty() {
        println!("No Peal hooks in {}", path.display());
        return Ok(());
    }
    save(&path, &settings, "peal")?;
    for event in &removed {
        println!("{event:<18} Removed");
    }
    Ok(())
}

/// The command Claude Code runs through `sh -c`, quoted so any path works,
/// including one with a `'` in it.
fn hook_command(exe: &str) -> String {
    format!("'{}' hook", exe.replace('\'', r"'\''"))
}

fn is_peal(command: &str) -> bool {
    command.ends_with("/peal' hook") || command.ends_with("/peal hook") || command == "peal hook"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_in_the_path_is_escaped_for_the_shell() {
        let command = hook_command("/Users/me/Kerim's Apps/Peal.app/Contents/MacOS/peal");
        assert_eq!(
            command,
            r"'/Users/me/Kerim'\''s Apps/Peal.app/Contents/MacOS/peal' hook"
        );
        assert!(is_peal(&command));
        let out = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                &format!("printf %s {}", command.trim_end_matches(" hook")),
            ])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            "/Users/me/Kerim's Apps/Peal.app/Contents/MacOS/peal"
        );
    }
}
