//! Folders and the Trash.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs, io};

use objc2::rc::autoreleasepool;
use objc2_foundation::{
    NSDate, NSDirectoryEnumerationOptions, NSFileManager, NSString, NSURL,
    NSURLAddedToDirectoryDateKey,
};

/// Where Finder looks for the Trash.
pub fn trash() -> PathBuf {
    env::home_dir().unwrap_or_default().join(".Trash")
}

/// Whether there is something in a folder that macOS does not let us list, like
/// the Trash. Every entry counts as a link to the folder.
pub fn has_contents(folder: &Path) -> bool {
    /// The folder's name, and its own "." entry.
    const OWN: u64 = 2;
    let Ok(info) = fs::symlink_metadata(folder) else { return false };
    let hidden = fs::symlink_metadata(folder.join(".DS_Store")).is_ok();
    info.nlink() > OWN + u64::from(hidden)
}

/// Up to `count` things in a folder, the ones that were added last first. The
/// first time, macOS may ask the user for permission, and this waits for that.
pub fn newest(folder: &str, count: usize) -> Result<Vec<String>, String> {
    autoreleasepool(|_| {
        // SAFETY: a constant string.
        let added = unsafe { NSURLAddedToDirectoryDateKey };
        let list = NSFileManager::defaultManager()
            .contentsOfDirectoryAtURL_includingPropertiesForKeys_options_error(
                &NSURL::fileURLWithPath(&NSString::from_str(folder)),
                Some(&objc2_foundation::NSArray::from_slice(&[added])),
                NSDirectoryEnumerationOptions::SkipsHiddenFiles,
            )
            .map_err(|e| e.localizedDescription().to_string())?;
        let mut dated: Vec<(f64, String)> = list
            .iter()
            .filter_map(|url| {
                let mut date = None;
                // SAFETY: the value of this key is a date.
                _ = unsafe { url.getResourceValue_forKey_error(&mut date, added) };
                let date = date.and_then(|d| d.downcast::<NSDate>().ok());
                let seconds = date.map_or(f64::MIN, |d| d.timeIntervalSince1970());
                Some((seconds, url.path()?.to_string()))
            })
            .collect();
        dated.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        Ok(dated.into_iter().take(count).map(|(_, path)| path).collect())
    })
}

/// Whether moving things from one place to the other is instant, and what people
/// expect when they drag. Between volumes Finder copies.
pub fn same_volume(a: &Path, b: &Path) -> bool {
    let volume = |p| fs::symlink_metadata(p).map(|m| m.dev()).ok();
    volume(a).is_some() && volume(a) == volume(b)
}

/// Moves or copies something into a folder. Never replaces anything there.
pub fn put(what: &Path, folder: &Path, copy: bool) -> Result<(), String> {
    if !copy && what.parent() == Some(folder) {
        return Ok(());
    }
    let name = what.file_name().ok_or("It has no name.")?;
    let url = |p: &Path| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
    let (from, to) = (url(what), url(&folder.join(name)));
    let files = NSFileManager::defaultManager();
    let result = if copy {
        files.copyItemAtURL_toURL_error(&from, &to)
    } else {
        files.moveItemAtURL_toURL_error(&from, &to)
    };
    result.map_err(|e| e.localizedDescription().to_string())
}

/// Has Finder empty the Trash, without asking again. Waits until that is done.
pub fn empty_trash() -> io::Result<()> {
    const SCRIPT: &str = r#"
with timeout of 3600 seconds
	tell application "Finder"
		set warns to warns before emptying of trash
		set warns before emptying of trash to false
		try
			empty trash
		on error message number code
			set warns before emptying of trash to warns
			error message number code
		end try
		set warns before emptying of trash to warns
	end tell
end timeout"#;
    let out = Command::new("/usr/bin/osascript")
        .args(["-e", SCRIPT])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("macstart-files-{}-{name}", std::process::id()));
        _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("in")).unwrap();
        dir
    }

    #[test]
    fn contents_are_noticed_without_listing_them() {
        let dir = temp("contents").join("in");
        assert!(!has_contents(&dir));
        fs::write(dir.join(".DS_Store"), "").unwrap();
        assert!(!has_contents(&dir), "Finder's own file does not count");
        fs::write(dir.join("a"), "").unwrap();
        assert!(has_contents(&dir));
        assert!(!has_contents(&dir.join("missing")));
        fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn newest_comes_first_and_hidden_files_are_left_out() {
        let dir = temp("newest").join("in");
        for name in ["b", ".hidden", "a", "c"] {
            fs::write(dir.join(name), "").unwrap();
            // The date has a resolution of one second.
            std::thread::sleep(std::time::Duration::from_millis(1100));
        }
        let list = newest(dir.to_str().unwrap(), 2).unwrap();
        let names: Vec<_> = list.iter().map(|p| p.rsplit('/').next().unwrap()).collect();
        assert_eq!(names, ["c", "a"]);
        assert!(newest("/does/not/exist", 2).is_err());
        fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn putting_moves_or_copies_but_never_replaces() {
        let dir = temp("put");
        let (file, into) = (dir.join("file"), dir.join("in"));
        fs::write(&file, "one").unwrap();
        put(&file, &into, true).unwrap();
        assert!(file.exists() && into.join("file").exists());
        fs::write(&file, "two").unwrap();
        assert!(put(&file, &into, false).is_err());
        assert!(put(&file, &into, true).is_err());
        assert_eq!(fs::read_to_string(into.join("file")).unwrap(), "one");
        fs::remove_file(into.join("file")).unwrap();
        put(&file, &into, false).unwrap();
        assert!(!file.exists() && into.join("file").exists());
        put(&into.join("file"), &into, false).expect("it is there already");
        assert!(same_volume(&into, &dir) && !same_volume(&into, &dir.join("missing")));
        fs::remove_dir_all(dir).unwrap();
    }
}
